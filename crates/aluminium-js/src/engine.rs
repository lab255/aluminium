//! The QuickJS host: engine lifecycle, the module loader, and the host
//! functions that connect the JavaScript `aluminium` module to a core
//! through the tree-ops seam (`docs/BINDINGS.md`).
//!
//! # How a script runs
//!
//! [`load_app`] creates a [`UiCore`] with no windows and installs this
//! engine as its ops client: the core's app-event sink hands every event
//! batch to the JS runtime, as JSON. The entry module is evaluated; its
//! `run(...)` calls declare windows, which the JS runtime then builds into
//! op batches (`Op[]` as JSON) and sends back through the host. The views,
//! the reconciler and the signals all live in JavaScript
//! (`packages/aluminium-ts`), the same code Node and Bun will run.
//!
//! Ops sent while the script loads are applied to the core at once, so the
//! backend's first batch shows the whole UI. Ops sent while JS handles an
//! event batch (inside the sink, which must not call into the core) are
//! posted through the core's [`UiHandle`] and applied in its next drain,
//! the one the backend's waker asks for.
//!
//! # Threading and re-entrancy
//!
//! Everything runs on the main thread. rquickjs's synchronous [`Context`]
//! guards the runtime with a `RefCell`, so [`Context::with`] must never be
//! entered while another `with` is active on the same thread. All JS entry
//! points therefore go through [`Engine::with_js`], which keeps a
//! thread-local stack of the currently active raw context: nested entries
//! (a host function calling back into JS) reuse the active context instead
//! of re-locking.
//!
//! # Lifetimes
//!
//! Every engine is intentionally leaked (one per [`load_app`] call): a
//! `Persistent` must never outlive its runtime, and the core's sink, which
//! holds the engine weakly, can be dropped in any order. The engine never
//! holds the core strongly, so dropping the app tears the core down.
//!
//! # Errors
//!
//! Every uncaught JavaScript error — a throwing root or `Dyn` builder, an
//! unknown view kind, a failing handler, effect, prop closure or timer
//! callback, an unhandled promise rejection — is printed to stderr with an
//! `aluminium:` prefix *and* recorded in the app's [`ErrorLog`]. The app keeps
//! running (one broken handler must not take the UI down), but the log lets
//! `alu run` exit non-zero so CI catches it.

#[cfg(feature = "dev")]
use crate::dev::{self, Dev};
#[cfg(feature = "react")]
use crate::react;
use crate::sourcemap;
use crate::transpile::{is_compiled, transpile_mapped};
use aluminium_capi::platform::CapabilityWatch;
use aluminium_core::headless::{headless_capabilities, HeadlessUi};
use aluminium_core::tree::{AppEvent, Op};
use aluminium_core::{AluError, App, Backend, Capabilities, Platform, UiCore, UiHandle};
use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::module::Declared;
use rquickjs::prelude::Func;
use rquickjs::{
    Context, Ctx, Error as JsError, Exception, Function, Module, Persistent, Runtime, Value,
};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::rc::{Rc, Weak};

/// The built-in modules: the `aluminium` package, served from the embedded
/// sources. They import each other relatively.
const BUILTINS: [(&str, &str); 7] = [
    (
        "aluminium",
        include_str!("../../../packages/aluminium-ts/index.js"),
    ),
    (
        "aluminium/reactive.js",
        include_str!("../../../packages/aluminium-ts/reactive.js"),
    ),
    (
        "aluminium/schema.js",
        include_str!("../../../packages/aluminium-ts/schema.js"),
    ),
    (
        "aluminium/ui.js",
        include_str!("../../../packages/aluminium-ts/ui.js"),
    ),
    (
        "aluminium/shell.js",
        include_str!("../../../packages/aluminium-ts/shell.js"),
    ),
    (
        "aluminium/rows.js",
        include_str!("../../../packages/aluminium-ts/rows.js"),
    ),
    (
        "aluminium/cells.js",
        include_str!("../../../packages/aluminium-ts/cells.js"),
    ),
];

/// The package's name on npm. An app may import it by this name or by the
/// short one, `aluminium`: both are the same modules.
pub(crate) const PACKAGE: &str = "@able.online/aluminium";

/// The runtime globals (`console`, timers, the host object), evaluated once
/// per engine.
const PRELUDE_JS: &str = include_str!("prelude.js");

/// Longest timer delay: Win32's `USER_TIMER_MAXIMUM` (about 24.8 days), the
/// smallest limit among the native backends. Longer delays are clamped.
const MAX_TIMER_MS: u64 = 0x7FFF_FFFF;

/// How many error messages an [`ErrorLog`] keeps; later ones are counted.
const MAX_LOGGED_ERRORS: usize = 100;

/// How many drains [`ScriptUi`] runs after an action before giving up on
/// work that keeps posting more work.
const MAX_SETTLE_DRAINS: usize = 1000;

thread_local! {
    /// Stack of contexts currently entered via [`Engine::with_js`]. Non-empty
    /// exactly while JavaScript is executing on this thread.
    static ACTIVE_CTX: RefCell<Vec<NonNull<rquickjs::qjs::JSContext>>> =
        const { RefCell::new(Vec::new()) };
    /// Every engine created on this thread, for [`thread_timer_usage`].
    static ENGINES: RefCell<Vec<Weak<Engine>>> = const { RefCell::new(Vec::new()) };
}

/// Timer slots and JS timer callbacks held by every script engine created
/// on this thread, summed: `(slots, callbacks)`. Diagnostics for tests,
/// which need it when [`load_app`] fails and returns no [`ScriptRuntime`].
#[doc(hidden)]
pub fn thread_timer_usage() -> (usize, usize) {
    let engines: Vec<Rc<Engine>> =
        ENGINES.with(|list| list.borrow().iter().filter_map(Weak::upgrade).collect());
    engines
        .into_iter()
        .fold((0, 0), |(slots, callbacks), engine| {
            let runtime = ScriptRuntime { engine };
            (
                slots + runtime.timer_slots(),
                callbacks + runtime.timer_callbacks(),
            )
        })
}

/// Pops the active-context stack even on unwind.
struct CtxStackGuard;

impl Drop for CtxStackGuard {
    fn drop(&mut self) {
        ACTIVE_CTX.with(|stack| {
            stack.borrow_mut().pop();
        });
    }
}

/// Uncaught JavaScript errors reported while an app ran. Cheap to clone; all
/// clones share one log. See the module docs for what counts.
#[derive(Clone, Default)]
pub struct ErrorLog {
    inner: Rc<ErrorLogInner>,
}

#[derive(Default)]
struct ErrorLogInner {
    count: Cell<usize>,
    messages: RefCell<Vec<String>>,
}

impl ErrorLog {
    /// How many errors were reported.
    pub fn count(&self) -> usize {
        self.inner.count.get()
    }

    /// True when no error was reported.
    pub fn is_empty(&self) -> bool {
        self.count() == 0
    }

    /// The reported messages, oldest first, each as `context: message` with
    /// stack frames mapped to the TypeScript source. Only the first 100 are
    /// kept; [`count`](Self::count) covers all of them.
    pub fn messages(&self) -> Vec<String> {
        self.inner.messages.borrow().clone()
    }

    fn push(&self, message: String) {
        self.inner.count.set(self.inner.count.get() + 1);
        let mut messages = self.inner.messages.borrow_mut();
        if messages.len() < MAX_LOGGED_ERRORS {
            messages.push(message);
        }
    }
}

/// A loaded script: the app, plus the log its JavaScript reports uncaught
/// errors to. Run the app on a backend, or drive it headless; check the
/// log afterwards.
#[non_exhaustive]
pub struct ScriptApp {
    /// The app, ready to run.
    pub app: ScriptCore,
    /// Every uncaught JavaScript error.
    pub errors: ErrorLog,
    /// Introspection into the script's runtime state.
    pub runtime: ScriptRuntime,
}

/// A script's app: a core with the script's windows already in it, and the
/// script attached as its ops client. Dropping it (run or not) releases
/// the script's timers and their callbacks.
pub struct ScriptCore {
    core: UiCore,
    engine: Rc<Engine>,
    teardown: Rc<AppTeardown>,
}

impl ScriptCore {
    /// Build and open the script's windows, the moment the app starts
    /// running (as a Rust app's window builders run at `init`). Their ops
    /// are applied at once, so the backend's first batch shows them.
    fn open_windows(&self, capabilities: Capabilities) {
        self.engine.tell_capabilities(capabilities);
        let start = self
            .engine
            .runtime
            .borrow()
            .as_ref()
            .map(|r| r.start.clone());
        let Some(start) = start else { return };
        *self.engine.loading_core.borrow_mut() = Some(self.core.clone());
        if let Err(message) = self.engine.call_js::<(), ()>(&start, ()) {
            self.engine
                .report("error while opening the windows", &message);
        }
        self.engine.loading_core.borrow_mut().take();
    }

    /// Tell the script what the backend declared once it has started, if
    /// that is not what was known before. Keep the result for the run.
    fn watch_capabilities(&self) -> CapabilityWatch {
        let engine = Rc::downgrade(&self.engine);
        aluminium_capi::platform::when_started(&self.core, move |capabilities| {
            if let Some(engine) = engine.upgrade() {
                engine.tell_capabilities(capabilities);
            }
        })
    }

    /// The core the script drives.
    pub fn core(&self) -> &UiCore {
        &self.core
    }

    /// Run on the platform's native backend (or the headless one when
    /// `ALUMINIUM_HEADLESS` is set) until the app quits.
    pub fn run(self) -> Result<(), AluError> {
        self.open_windows(aluminium_capi::platform::capabilities());
        let watch = self.watch_capabilities();
        let ScriptCore { core, teardown, .. } = self;
        let result = aluminium_capi::platform::run(core);
        drop(watch);
        drop(teardown);
        result
    }

    /// Run on `backend` until the app quits. The script's timers and
    /// callbacks are released when this returns, whether or not the
    /// backend closed the windows.
    pub fn run_with(self, backend: impl Backend) -> Result<(), AluError> {
        // The first render goes by the platform's backend; what `backend`
        // declares once it has started counts from then on.
        self.open_windows(aluminium_capi::platform::capabilities());
        let watch = self.watch_capabilities();
        let ScriptCore { core, teardown, .. } = self;
        let result = backend.run(core);
        drop(watch);
        drop(teardown);
        result
    }

    /// Drive the app with the headless reference backend, for tests: the
    /// first batch is applied, and every action of the returned driver runs
    /// the work it causes to completion.
    pub fn headless(self) -> ScriptUi {
        self.headless_with(headless_capabilities())
    }

    /// [`ScriptCore::headless`] for a backend that declares only
    /// `capabilities` (to check what the core lowers for one that lacks a
    /// feature).
    ///
    /// The keyboard is this host's, not the reference backend's macOS one:
    /// the script and its tests write shortcuts for the host they run on.
    pub fn headless_with(self, capabilities: Capabilities) -> ScriptUi {
        self.core.set_keyboard_platform(Platform::current());
        #[cfg(feature = "dev")]
        if let Some(dev) = self.engine.dev() {
            dev.runs_headless();
        }
        self.open_windows(capabilities);
        let ScriptCore { core, teardown, .. } = self;
        let mut ui = HeadlessUi::from_core(core, capabilities);
        let batch = ui.core().init();
        ui.apply_mutations(batch);
        let mut ui = ScriptUi {
            ui,
            _teardown: teardown,
        };
        ui.settle();
        ui
    }
}

/// A script app on the headless backend ([`ScriptCore::headless`]).
///
/// The script answers events from the core's app-event sink, where it may
/// not call into the core, so its answers are posted and applied in the
/// core's next drain. A native backend's waker asks for that drain; the
/// headless driver has no event loop, so each action here runs the drains
/// itself (`settle`) before returning, and the UI is up to date when the
/// action returns. Reads go to the [`HeadlessUi`] through `Deref`.
pub struct ScriptUi {
    ui: HeadlessUi,
    _teardown: Rc<AppTeardown>,
}

impl std::ops::Deref for ScriptUi {
    type Target = HeadlessUi;
    fn deref(&self) -> &HeadlessUi {
        &self.ui
    }
}

macro_rules! settled {
    ($( $(#[$doc:meta])* fn $name:ident($($arg:ident: $ty:ty),*); )*) => {
        $(
            $(#[$doc])*
            pub fn $name(&mut self, $($arg: $ty),*) {
                self.ui.$name($($arg),*);
                self.settle();
            }
        )*
    };
}

impl ScriptUi {
    /// Run posted work until none is left (what a backend's waker does).
    pub fn settle(&mut self) {
        for _ in 0..MAX_SETTLE_DRAINS {
            if !self.ui.core().has_posted_work() {
                return;
            }
            self.ui.flush();
        }
        panic!("posted work never settled after {MAX_SETTLE_DRAINS} drains");
    }

    /// The headless driver itself, for actions not wrapped here; call
    /// [`ScriptUi::settle`] after them.
    pub fn driver(&mut self) -> &mut HeadlessUi {
        &mut self.ui
    }

    settled! {
        /// [`HeadlessUi::flush`], then settle.
        fn flush();
        /// [`HeadlessUi::click`], then settle.
        fn click(label: &str);
        /// [`HeadlessUi::type_text`], then settle.
        fn type_text(id: aluminium_core::WidgetId, text: &str);
        /// [`HeadlessUi::submit`], then settle.
        fn submit(id: aluminium_core::WidgetId);
        /// [`HeadlessUi::toggle`], then settle.
        fn toggle(label: &str);
        /// [`HeadlessUi::flip`], then settle.
        fn flip(id: aluminium_core::WidgetId);
        /// [`HeadlessUi::set_slider`], then settle.
        fn set_slider(id: aluminium_core::WidgetId, value: f64);
        /// [`HeadlessUi::select`], then settle.
        fn select(id: aluminium_core::WidgetId, index: usize);
        /// [`HeadlessUi::spin`], then settle.
        fn spin(id: aluminium_core::WidgetId, up: bool);
        /// [`HeadlessUi::commit_number`], then settle.
        fn commit_number(id: aluminium_core::WidgetId, value: f64);
        /// [`HeadlessUi::resize`], then settle.
        fn resize(window: aluminium_core::WindowId, width: f32, height: f32);
        /// [`HeadlessUi::request_close`], then settle.
        fn request_close(window: aluminium_core::WindowId);
        /// [`HeadlessUi::advance_timers`], then settle.
        fn advance_timers(ms: u64);
        /// [`HeadlessUi::request_quit`] (the platform's Quit), then settle:
        /// the script's windows answer their close requests.
        fn request_quit();
    }
}

/// A read-only view of a loaded script's runtime state, for embedders and
/// tests. Cheap to clone.
#[derive(Clone)]
pub struct ScriptRuntime {
    engine: Rc<Engine>,
}

impl ScriptRuntime {
    /// Host-side timer slots: timers started on the core and not yet
    /// finished, stopped or torn down.
    pub fn timer_slots(&self) -> usize {
        self.engine.timers.borrow().len()
    }

    /// Timer callbacks the JavaScript side still holds, each with whatever
    /// its closure captured.
    pub fn timer_callbacks(&self) -> usize {
        let count = self.engine.timer_count.borrow().clone();
        count.map_or(0, |count| {
            self.engine
                .call_js::<(), u32>(&count, ())
                .map_or(0, |n| n as usize)
        })
    }

    /// Collect garbage, then evaluate `source` as a global script and
    /// return its value as a string. For tests that probe what the runtime
    /// still holds (a `WeakRef` to something an app captured); not part of
    /// the stable API.
    #[doc(hidden)]
    pub fn collect_and_eval(&self, source: &str) -> Result<String, String> {
        self.engine._runtime.run_gc();
        self.eval(source)
    }

    /// Bytes that the runtime's live objects take, after a collection. For
    /// tests, as [`ScriptRuntime::collect_and_eval`].
    #[doc(hidden)]
    pub fn collected_bytes(&self) -> i64 {
        self.engine._runtime.run_gc();
        self.engine._runtime.memory_usage().memory_used_size
    }

    /// [`ScriptRuntime::collect_and_eval`] without the collection.
    #[doc(hidden)]
    pub fn eval(&self, source: &str) -> Result<String, String> {
        self.engine.with_js(|ctx| {
            ctx.eval::<rquickjs::Coerced<String>, _>(source)
                .map(|text| text.0)
                .map_err(|e| js_error_message(ctx, e))
        })
    }
}

/// An unhandled promise rejection waiting for the end of a microtask drain.
///
/// The promise and the reason are *retained* until the entry is reported or
/// discarded. Entries are matched by heap address, and an address is only an
/// identity while its object is alive: once QuickJS frees a promise, the next
/// allocation can reuse the address, and a later "handled" notification for
/// an unrelated promise would erase this entry.
struct Rejection {
    /// Identity of the reason when it is an object, to match it against the
    /// exception the entry module failed with.
    reason: Option<usize>,
    text: String,
    /// Keeps `promise` alive, so its address stays unique.
    _promise: Persistent<Value<'static>>,
    /// Keeps the reason alive, so its address stays unique.
    _reason: Persistent<Value<'static>>,
}

/// Unhandled rejections waiting for the end of a microtask drain, in the
/// order they were recorded, keyed by promise identity. Generic so tests can
/// drive it without a JS runtime.
///
/// `Promise.reject(e).catch(f)` records and un-records synchronously, so a
/// loop of them can leave thousands pending at once; un-recording must not
/// rescan or shift the whole set. Handled entries become tombstones (found
/// through `index`) and are compacted away by [`PendingRejections::take`],
/// which also gives back the storage a burst grew.
struct PendingRejections<T = Rejection> {
    slots: Vec<Option<(usize, T)>>,
    /// Slot of each live entry, by promise identity.
    index: HashMap<usize, usize>,
    /// Slots visited, for the tests' linearity checks.
    #[cfg(test)]
    visits: usize,
}

/// Slots and index entries a drained [`PendingRejections`] keeps allocated.
const RETAINED_REJECTION_CAPACITY: usize = 64;

impl<T> Default for PendingRejections<T> {
    fn default() -> Self {
        PendingRejections {
            slots: Vec::new(),
            index: HashMap::new(),
            #[cfg(test)]
            visits: 0,
        }
    }
}

impl<T> PendingRejections<T> {
    fn visit(&mut self, _slots: usize) {
        #[cfg(test)]
        {
            self.visits += _slots;
        }
    }

    fn push(&mut self, promise: usize, entry: T) {
        self.visit(1);
        self.index.insert(promise, self.slots.len());
        self.slots.push(Some((promise, entry)));
    }

    /// Un-record the rejection of `promise`, if it is pending.
    fn remove(&mut self, promise: usize) -> Option<T> {
        let slot = self.index.remove(&promise)?;
        self.visit(1);
        self.slots[slot].take().map(|(_, entry)| entry)
    }

    /// Un-record every pending rejection `matches` accepts. Linear; only
    /// used once, when the entry module fails.
    fn remove_where(&mut self, mut matches: impl FnMut(&T) -> bool) -> Vec<T> {
        self.visit(self.slots.len());
        let mut removed = Vec::new();
        for slot in &mut self.slots {
            if slot.as_ref().is_some_and(|(_, entry)| matches(entry)) {
                let (promise, entry) = slot.take().expect("checked above");
                self.index.remove(&promise);
                removed.push(entry);
            }
        }
        removed
    }

    /// Take every live entry, in recording order, leaving the set empty and
    /// its storage back to a small size.
    fn take(&mut self) -> Vec<T> {
        self.visit(self.slots.len());
        self.index.clear();
        let live = self
            .slots
            .drain(..)
            .flatten()
            .map(|(_, entry)| entry)
            .collect();
        self.slots.shrink_to(RETAINED_REJECTION_CAPACITY);
        self.index.shrink_to(RETAINED_REJECTION_CAPACITY);
        live
    }
}

/// A live QuickJS runtime, attached to a core as its ops client.
pub(crate) struct Engine {
    /// Kept for ownership; the context holds its own reference too.
    _runtime: Runtime,
    context: Context,
    /// This engine's context pointer, for [`ACTIVE_CTX`] ownership checks:
    /// the stack is shared by every engine on the thread, so a frame may
    /// only be reused when it is this engine's own.
    raw_ctx: NonNull<rquickjs::qjs::JSContext>,
    /// Unhandled promise rejections recorded by the host tracker, keyed by
    /// promise identity. Entries are removed when a rejection is handled
    /// (the tracker fires unhandled-then-handled for e.g.
    /// `Promise.reject(e).catch(f)`), so survivors are only reported after
    /// a microtask drain leaves the job queue empty.
    rejections: Rc<RefCell<PendingRejections>>,
    /// Every uncaught error, for the caller's exit status.
    errors: ErrorLog,
    /// The core being loaded: ops sent while the script loads are applied
    /// to it directly, so the backend's first batch shows the whole UI.
    /// Cleared once loading ends; the engine never keeps the core alive.
    loading_core: RefCell<Option<UiCore>>,
    /// Posts ops to the core once loading is over.
    handle: RefCell<Option<UiHandle>>,
    /// The JS runtime's `loaded()`, `start()` and `dispatch(events)`.
    runtime: RefCell<Option<JsRuntime>>,
    /// Host-side timer slots, by JS timer id: whether each repeats. A
    /// one-shot slot is freed when its tick passes through the sink.
    timers: RefCell<BTreeMap<u32, bool>>,
    /// The prelude's `count()`: how many callbacks it holds.
    timer_count: RefCell<Option<Persistent<Function<'static>>>>,
    /// The prelude's `reset()`: drop every callback.
    timer_reset: RefCell<Option<Persistent<Function<'static>>>>,
    /// The entry module's directory: a font registered by a relative path
    /// (`registerFont`) is looked up there, not in the working directory.
    entry_dir: RefCell<Option<std::path::PathBuf>>,
    /// What the script knows of the backend.
    told: Cell<Option<Capabilities>>,
    /// Dev mode, for an app that has it.
    #[cfg(feature = "dev")]
    dev: RefCell<Option<Rc<Dev>>>,
}

/// How much stack a script may use before its call is a `RangeError`: the
/// engine's own default. Unoptimised it needs far more for the same script:
/// on Windows the gallery takes under 256 KiB with QuickJS optimised, and
/// 1.25 MiB without optimisation. Less than a Rust thread's 2 MiB either way.
const SCRIPT_STACK: usize = if cfg!(debug_assertions) {
    1536 * 1024
} else {
    1024 * 1024
};

impl Engine {
    /// Create a runtime + context with the module loader, the host
    /// functions and the prelude installed.
    pub(crate) fn new() -> Result<Rc<Engine>, AluError> {
        let runtime = Runtime::new()
            .map_err(|e| AluError::Script(format!("failed to create the JS runtime: {e}")))?;
        let context = Context::full(&runtime)
            .map_err(|e| AluError::Script(format!("failed to create the JS context: {e}")))?;
        runtime.set_max_stack_size(SCRIPT_STACK);
        runtime.set_loader(AluResolver::default(), AluLoader::default());

        // Errors thrown inside `.then` callbacks and async function bodies
        // never fail the job itself — the engine catches them and rejects
        // the derived promise — so the only way to see them is the host
        // rejection tracker. Record them here; `with_js` reports whatever
        // survives each microtask drain.
        let rejections: Rc<RefCell<PendingRejections>> = Rc::default();
        let tracked = rejections.clone();
        runtime.set_host_promise_rejection_tracker(Some(Box::new(
            move |ctx: Ctx<'_>, promise: Value<'_>, reason: Value<'_>, is_handled: bool| {
                let key = value_identity(&promise);
                if is_handled {
                    // Every pending entry retains its promise, so an entry
                    // with this address *is* this promise.
                    let removed = tracked.borrow_mut().remove(key);
                    // Release the retained handles outside the borrow.
                    drop(removed);
                } else {
                    let rejection = Rejection {
                        reason: reason.is_object().then(|| value_identity(&reason)),
                        text: thrown_text(&reason),
                        _promise: Persistent::save(&ctx, promise),
                        _reason: Persistent::save(&ctx, reason),
                    };
                    tracked.borrow_mut().push(key, rejection);
                }
            },
        )));

        let raw_ctx = context.with(|ctx| ctx.as_raw());
        let engine = Rc::new(Engine {
            _runtime: runtime,
            context,
            raw_ctx,
            rejections,
            errors: ErrorLog::default(),
            loading_core: RefCell::new(None),
            handle: RefCell::new(None),
            runtime: RefCell::new(None),
            timers: RefCell::new(BTreeMap::new()),
            timer_count: RefCell::new(None),
            timer_reset: RefCell::new(None),
            entry_dir: RefCell::new(None),
            told: Cell::new(None),
            #[cfg(feature = "dev")]
            dev: RefCell::new(None),
        });

        // Pin the runtime for the life of the thread/process: `Persistent`
        // handles must never outlive it (see the module docs).
        std::mem::forget(engine.clone());

        let weak = Rc::downgrade(&engine);
        ENGINES.with(|list| list.borrow_mut().push(weak.clone()));
        engine
            .context
            .with(|ctx| {
                install_host_functions(&ctx, weak)?;
                ctx.eval::<(), _>(PRELUDE_JS)
            })
            .map_err(|e| AluError::Script(format!("failed to install the JS runtime: {e}")))?;
        Ok(engine)
    }

    /// Report an uncaught error: print it and record it in the error log.
    pub(crate) fn report(&self, context: &str, message: &str) {
        #[cfg(feature = "dev")]
        if let Some(dev) = self.dev() {
            // Whoever drives the session shows it.
            dev.tell(self, context, message);
            return self.record(context, message);
        }
        eprintln!("aluminium: {context}: {message}");
        self.record(context, message);
    }

    pub(crate) fn record(&self, context: &str, message: &str) {
        self.errors.push(format!("{context}: {message}"));
    }

    /// Report an error of the app's that reached the host.
    fn report_thrown<'js>(&self, ctx: &Ctx<'js>, context: &str, error: Value<'js>) {
        #[cfg(feature = "dev")]
        if let Some(dev) = self.dev() {
            self.record(context, &thrown_text(&error));
            return dev.reported(self, ctx, context, error);
        }
        let _ = ctx;
        self.report(context, &thrown_text(&error));
    }

    #[cfg(feature = "dev")]
    pub(crate) fn dev(&self) -> Option<Rc<Dev>> {
        self.dev.borrow().clone()
    }

    /// Turn dev mode on, before the app's modules are loaded.
    #[cfg(feature = "dev")]
    fn set_dev(&self, dev: Rc<Dev>) {
        let runtime = &self._runtime;
        runtime.set_loader(
            AluResolver {
                dev: Some(dev.clone()),
            },
            AluLoader {
                dev: Some(dev.clone()),
                #[cfg(feature = "react")]
                development: true,
            },
        );
        let of = Rc::downgrade(&dev);
        runtime.set_interrupt_handler(Some(Box::new(move || {
            of.upgrade().is_some_and(|dev| dev.interrupt())
        })));
        *self.dev.borrow_mut() = Some(dev);
    }

    /// The error of a load that is returned is not reported as well.
    #[cfg(feature = "dev")]
    pub(crate) fn forget_rejection(&self, thrown: &Value<'_>) {
        let identity = thrown.is_object().then(|| value_identity(thrown));
        let removed = self
            .rejections
            .borrow_mut()
            .remove_where(|r| identity.is_some() && r.reason == identity);
        drop(removed);
    }

    /// Enter JavaScript. Re-entrant: when called while JS is already active
    /// on this thread (a host function calling back into JS), the active
    /// context is reused instead of re-locking the runtime.
    pub(crate) fn with_js<R>(&self, f: impl for<'js> FnOnce(&Ctx<'js>) -> R) -> R {
        let reused = ACTIVE_CTX.with(|stack| stack.borrow().last().copied());
        // Only reuse the active context when it is this engine's own — the
        // stack is shared by every engine on the thread, and running on a
        // foreign context would evaluate modules and restore `Persistent`
        // handles on the wrong runtime. A foreign top-of-stack falls
        // through to a fresh entry: locking this engine's context is safe
        // because it is a different runtime's lock.
        if reused == Some(self.raw_ctx) {
            // SAFETY: `raw_ctx` was pushed by an enclosing `with_js` frame
            // on this same thread and stays valid for that frame's whole
            // dynamic extent, which contains this call. The runtime is
            // single-threaded, so no other lock holder can exist.
            let ctx = unsafe { Ctx::from_raw(self.raw_ctx) };
            f(&ctx)
        } else {
            self.context.with(|ctx| {
                ACTIVE_CTX.with(|stack| stack.borrow_mut().push(ctx.as_raw()));
                let _guard = CtxStackGuard;
                #[cfg(feature = "dev")]
                let dev = self.dev();
                #[cfg(feature = "dev")]
                if let Some(dev) = &dev {
                    dev.start(None);
                }
                let out = f(&ctx);
                #[cfg(feature = "dev")]
                if let Some(dev) = &dev {
                    dev.recover(self, &ctx);
                }
                // Drain microtasks (promise jobs) queued by this JS entry.
                // `drain_jobs` stops at a job that failed at the engine level
                // (a throwing thenable) and hands back its exception, already
                // taken off the context so it cannot poison a later call:
                // surface it, then carry on with the jobs left in the queue.
                while let Err(failed) = ctx.drain_jobs() {
                    let context = "uncaught error in promise job";
                    match failed.into_value(&ctx) {
                        Ok(value) => self.report_thrown(&ctx, context, value),
                        Err(e) => {
                            self.report(context, &format!("unknown JavaScript exception ({e})"))
                        }
                    }
                    #[cfg(feature = "dev")]
                    if let Some(dev) = &dev {
                        dev.recover(self, &ctx);
                    }
                }
                self.report_unhandled_rejections(&ctx);
                #[cfg(feature = "dev")]
                if let Some(dev) = &dev {
                    // A job that was ended says nothing.
                    dev.recover(self, &ctx);
                    dev.stop();
                }
                out
            })
        }
    }

    /// Call a persisted JS function, converting the result and formatting
    /// any thrown exception into a readable message.
    pub(crate) fn call_js<A, R>(
        &self,
        f: &Persistent<Function<'static>>,
        args: A,
    ) -> Result<R, String>
    where
        A: for<'js> rquickjs::function::IntoArgs<'js>,
        R: for<'js> rquickjs::FromJs<'js>,
    {
        self.with_js(|ctx| {
            let func = f.clone().restore(ctx).map_err(|e| e.to_string())?;
            func.call::<A, R>(args).map_err(|e| {
                #[cfg(feature = "dev")]
                if let (true, Some(dev)) = (e.is_exception(), self.dev()) {
                    let thrown = ctx.catch();
                    dev.threw(&thrown);
                    return thrown_text(&thrown);
                }
                js_error_message(ctx, e)
            })
        })
    }

    /// Evaluate the entry module (transpiling TypeScript first) and drive
    /// its top-level execution to completion.
    pub(crate) fn eval_entry(&self, path: &Path) -> Result<(), AluError> {
        let canonical = path
            .canonicalize()
            .map_err(|e| AluError::Script(format!("cannot open {}: {e}", path.display())))?;
        let source = std::fs::read_to_string(&canonical)
            .map_err(|e| AluError::Script(format!("cannot read {}: {e}", canonical.display())))?;
        self.set_entry_dir(&canonical);
        let name = canonical.to_string_lossy().into_owned();
        let code = if is_compiled(&canonical) {
            let (code, map) = transpile_mapped(&source, &canonical)?;
            sourcemap::register(self.raw_ctx.as_ptr() as usize, &name, map);
            code
        } else {
            source
        };
        self.with_js(|ctx| -> Result<(), AluError> {
            let promise = Module::evaluate(ctx.clone(), name.as_str(), code)
                .map_err(|e| AluError::Script(js_error_message(ctx, e)))?;
            // Rejection reporting happens in `with_js` AFTER its microtask
            // drain — reporting here would flag rejections that a queued
            // microtask handles a moment later. (`finish` executes no jobs
            // once the module promise has settled.)
            promise.finish::<()>().map_err(|e| {
                if !e.is_exception() {
                    return AluError::Script(e.to_string());
                }
                // A throwing module body also rejects the module's
                // evaluation promises, which the tracker records as
                // unhandled. This error is returned to the caller, so it
                // must not be reported a second (and third) time.
                let thrown = ctx.catch();
                let text = thrown_text(&thrown);
                let identity = thrown.is_object().then(|| value_identity(&thrown));
                let removed = self
                    .rejections
                    .borrow_mut()
                    .remove_where(|r| match identity {
                        Some(id) => r.reason == Some(id),
                        None => r.text == text,
                    });
                drop(removed);
                AluError::Script(text)
            })
        })
    }

    /// Print promise rejections that survived a microtask drain. Deferred
    /// until the job queue is empty because a rejection may be handled by
    /// a later job (or synchronously: the tracker fires unhandled-then-
    /// handled for `Promise.reject(e).catch(f)`).
    fn report_unhandled_rejections(&self, ctx: &Ctx<'_>) {
        let survived = self.rejections.borrow_mut().take();
        for rejection in survived {
            let context = "uncaught error in promise (async handler?)";
            #[cfg(feature = "dev")]
            if self.dev().is_some() {
                if let Ok(reason) = rejection._reason.restore(ctx) {
                    self.report_thrown(ctx, context, reason);
                }
                continue;
            }
            let _ = ctx;
            self.report(context, &rejection.text);
        }
    }

    /// Send an op batch to the core: applied at once while the script
    /// loads, posted afterwards (the sink may not call into the core, and
    /// outside it the posted work is drained just the same).
    fn send(&self, mut ops: Vec<Op>) {
        self.resolve_font_paths(&mut ops);
        if let Some(core) = self.loading_core.borrow().as_ref() {
            match core.apply_ops(&ops) {
                Ok(()) => {}
                // `registerFont` sends its op as a batch of its own, so a
                // font the core refuses drops nothing else.
                Err(aluminium_core::tree::OpError::Font { family, reason }) => self.report(
                    "registerFont()",
                    &format!("font family {family:?}: {reason}"),
                ),
                // The package hears of a batch it named, as an event.
                Err(_) if matches!(ops.first(), Some(Op::Batch { .. })) => {}
                Err(error) => self.report(
                    "the core rejected an op batch (a bug in aluminium)",
                    &error.to_string(),
                ),
            }
            return;
        }
        let handle = self.handle.borrow().clone();
        // A closed core means the app is over; its last ops have nowhere to
        // go, and that is not an error.
        if let Some(handle) = handle {
            let _ = handle.post_ops(ops);
        }
    }

    pub(crate) fn set_entry_dir(&self, entry: &Path) {
        *self.entry_dir.borrow_mut() = entry.parent().map(Path::to_path_buf);
    }

    /// Make each relative font path in `ops` relative to the entry module,
    /// so an app finds the fonts it ships beside it wherever it is run
    /// from.
    fn resolve_font_paths(&self, ops: &mut [Op]) {
        let Some(dir) = self.entry_dir.borrow().clone() else {
            return;
        };
        for op in ops {
            if let Op::RegisterFont {
                source: aluminium_core::fonts::FontSource::Path(path),
                ..
            } = op
            {
                if path.is_relative() {
                    *path = dir.join(&*path);
                }
            }
        }
    }

    /// Start JS timer `id` on the core.
    fn start_timer(&self, id: u32, ms: u64, repeat: bool) {
        self.timers.borrow_mut().insert(id, repeat);
        self.send(vec![Op::StartTimer {
            id: u64::from(id),
            ms,
            repeat,
        }]);
    }

    /// Stop JS timer `id` on the core. Unknown ids are ignored.
    fn stop_timer(&self, id: u32) {
        if self.timers.borrow_mut().remove(&id).is_some() {
            self.send(vec![Op::StopTimer { id: u64::from(id) }]);
        }
    }

    /// Say what the backend can do, unless the script knows.
    fn tell_capabilities(&self, capabilities: Capabilities) {
        if self.told.replace(Some(capabilities)) == Some(capabilities) {
            return;
        }
        let tell = self
            .runtime
            .borrow()
            .as_ref()
            .map(|r| r.capabilities.clone());
        let Some(tell) = tell else { return };
        let json = aluminium_capi::platform::capabilities_json(&capabilities);
        if let Err(message) = self.call_js::<(String,), ()>(&tell, (json,)) {
            self.report("error while reading the backend's capabilities", &message);
        }
    }

    /// The core's event sink: hand a batch of app events to the JS
    /// runtime's `dispatch`.
    fn deliver(&self, events: Vec<AppEvent>) {
        {
            // The core stopped a one-shot timer when it fired.
            let mut timers = self.timers.borrow_mut();
            for event in &events {
                if let AppEvent::Timer { id } = event {
                    if let Ok(id) = u32::try_from(*id) {
                        if timers.get(&id) == Some(&false) {
                            timers.remove(&id);
                        }
                    }
                }
            }
        }
        // Never drops the batch: an event that cannot be encoded arrives as
        // an `Undeliverable` naming it. The encoder writes JSON, so UTF-8.
        let json = aluminium_capi::encode_events(aluminium_capi::ALU_FORMAT_JSON, &events);
        self.dispatch_json(String::from_utf8(json).unwrap_or_default());
    }

    /// Hand the script events, as JSON.
    pub(crate) fn dispatch_json(&self, json: String) {
        let dispatch = self.runtime.borrow().as_ref().map(|r| r.dispatch.clone());
        let Some(dispatch) = dispatch else { return };
        if let Err(message) = self.call_js::<(String,), ()>(&dispatch, (json,)) {
            self.report("uncaught error while dispatching events", &message);
        }
    }

    /// App teardown: stop every timer and release every JS callback, with
    /// whatever its closure captured. The engine itself is pinned for the
    /// thread's life (see the module docs), so anything left here would
    /// outlive the app, which matters to embedders that load several.
    fn teardown_timers(&self) {
        let ids: Vec<u32> = self.timers.borrow().keys().copied().collect();
        for id in ids {
            self.stop_timer(id);
        }
        let reset = self.timer_reset.borrow().clone();
        if let Some(reset) = reset {
            if let Err(message) = self.call_js::<(), ()>(&reset, ()) {
                self.report("error while releasing timers", &message);
            }
        }
    }
}

/// The JS runtime's entry points, from `attach`.
struct JsRuntime {
    loaded: Persistent<Function<'static>>,
    start: Persistent<Function<'static>>,
    dispatch: Persistent<Function<'static>>,
    stop: Persistent<Function<'static>>,
    capabilities: Persistent<Function<'static>>,
}

/// Build an app from a TypeScript or JavaScript entry file.
///
/// The script is executed on QuickJS; its `run(options, root)` calls (via
/// the built-in `aluminium` module) become the app's windows. The caller
/// picks the backend: [`ScriptCore::run`] for the platform's, or
/// [`ScriptCore::run_with`] / [`ScriptCore::headless`] for CI and tests.
///
/// The JS engine stays alive for the life of the returned app: the script
/// answers the core's events.
///
/// Uncaught errors are printed to stderr but not returned; use
/// [`load_app`] to also get the [`ErrorLog`].
pub fn build_app(path: &Path) -> Result<ScriptCore, AluError> {
    load_app(path).map(|script| script.app)
}

/// Like [`build_app`], also returning the [`ErrorLog`] that the app's
/// uncaught JavaScript errors are recorded in. Errors that stop the script
/// from loading at all (transpile errors, a throwing module body, no `run`
/// call) are returned as `Err` instead.
pub fn load_app(path: &Path) -> Result<ScriptApp, AluError> {
    let engine = Engine::new()?;
    let core = UiCore::new(App::new());
    load(engine, core, path)
}

/// [`load_app`] with React's development build, which else only dev mode has:
/// for the tests of React apps, which count what it does twice.
#[doc(hidden)]
#[cfg(all(feature = "dev", feature = "react"))]
pub fn load_app_with_development_react(path: &Path) -> Result<ScriptApp, AluError> {
    let engine = Engine::new()?;
    engine._runtime.set_loader(
        AluResolver::default(),
        AluLoader {
            dev: None,
            development: true,
        },
    );
    load(engine, UiCore::new(App::new()), path)
}

/// [`load_app`] with the dev mode that `make` gives for the app's core. The
/// cell gets the engine's id, for [`on_engine`].
#[cfg(feature = "dev")]
pub(crate) fn load_app_with(
    path: &Path,
    make: impl FnOnce(
        &UiCore,
    ) -> Result<(Rc<Dev>, std::sync::Arc<std::sync::OnceLock<usize>>), AluError>,
) -> Result<ScriptApp, AluError> {
    let engine = Engine::new()?;
    let core = UiCore::new(App::new());
    let (dev, id) = make(&core)?;
    let _ = id.set(engine.raw_ctx.as_ptr() as usize);
    engine.set_dev(dev);
    load(engine, core, path)
}

/// Call `f` with the engine that has this id, if it is of this thread.
#[cfg(feature = "dev")]
pub(crate) fn on_engine(id: usize, f: impl FnOnce(&Rc<Engine>)) {
    let found = ENGINES.with(|list| {
        let list = list.borrow();
        let mut engines = list.iter().filter_map(Weak::upgrade);
        engines.find(|e| e.raw_ctx.as_ptr() as usize == id)
    });
    if let Some(engine) = found {
        f(&engine);
    }
}

fn load(engine: Rc<Engine>, core: UiCore, path: &Path) -> Result<ScriptApp, AluError> {
    *engine.handle.borrow_mut() = Some(core.handle());
    *engine.loading_core.borrow_mut() = Some(core.clone());
    let weak = Rc::downgrade(&engine);
    core.set_app_event_sink(move |events| {
        if let Some(engine) = weak.upgrade() {
            engine.deliver(events);
        }
    });
    // Before evaluating: the module can create timers and then fail (throw,
    // or never call `run`), and the early return must release them too.
    let teardown = Rc::new(AppTeardown(Rc::downgrade(&engine)));
    let loaded = load_windows(&engine, path);
    engine.loading_core.borrow_mut().take();
    loaded?;
    Ok(ScriptApp {
        app: ScriptCore {
            core,
            engine: engine.clone(),
            teardown,
        },
        errors: engine.errors.clone(),
        runtime: ScriptRuntime {
            engine: engine.clone(),
        },
    })
}

/// Evaluate the entry module, and check that it declared windows with
/// `run(...)`. They open when the app runs ([`ScriptCore`]).
fn load_windows(engine: &Rc<Engine>, path: &Path) -> Result<(), AluError> {
    #[cfg(feature = "dev")]
    match engine.dev() {
        Some(dev) => dev::start(engine, &dev)?,
        None => engine.eval_entry(path)?,
    }
    #[cfg(not(feature = "dev"))]
    engine.eval_entry(path)?;
    let never_ran = || {
        AluError::Script(format!(
            "{}: the script never called run(...) from '{PACKAGE}'",
            path.display()
        ))
    };
    let loaded = engine.runtime.borrow().as_ref().map(|r| r.loaded.clone());
    let loaded = loaded.ok_or_else(never_ran)?;
    let windows = engine
        .call_js::<(), u32>(&loaded, ())
        .map_err(AluError::Script)?;
    if windows == 0 {
        return Err(never_ran());
    }
    Ok(())
}

/// Shared by the app and its headless driver, so it drops with the app:
/// when a run returns, or when an app is dropped running or unrun. If
/// loading fails, it drops on the early return instead.
/// Closing the last window is not the only way an app ends (a backend can
/// return with windows still open), and the engine is pinned for the
/// thread's life, so this is what ends the app then: windows still open
/// run their cleanups and dispose their scopes (the JS runtime's `stop`),
/// and the timers are released.
struct AppTeardown(Weak<Engine>);

impl Drop for AppTeardown {
    fn drop(&mut self) {
        if let Some(engine) = self.0.upgrade() {
            // Windows still open run their cleanups first, as an explicit
            // close would; a cleanup may stop its timers.
            let stop = engine.runtime.borrow().as_ref().map(|r| r.stop.clone());
            if let Some(stop) = stop {
                if let Err(message) = engine.call_js::<(), ()>(&stop, ()) {
                    engine.report("error while closing the windows", &message);
                }
            }
            engine.teardown_timers();
            engine.handle.borrow_mut().take();
            #[cfg(feature = "dev")]
            if let Some(dev) = engine.dev() {
                dev.over();
            }
        }
    }
}

/// Clamp a JavaScript delay to what core timers accept: at least 1ms (the
/// HTML spec treats negative and NaN delays as 0), at most
/// [`MAX_TIMER_MS`].
fn timer_ms(delay: f64) -> u64 {
    if delay.is_nan() || delay < 1.0 {
        1
    } else {
        (delay as u64).min(MAX_TIMER_MS)
    }
}

/// Format a call failure: pending-exception details when there are any,
/// otherwise the rquickjs error itself.
pub(crate) fn js_error_message(ctx: &Ctx<'_>, err: JsError) -> String {
    if err.is_exception() {
        exception_text(ctx)
    } else {
        err.to_string()
    }
}

/// Render the pending exception (message plus JS stack when available).
fn exception_text(ctx: &Ctx<'_>) -> String {
    thrown_text(&ctx.catch())
}

/// Render a thrown value — an exception or a promise rejection reason — as
/// its message plus the JS stack when available.
fn thrown_text(value: &Value<'_>) -> String {
    if let Some(exception) = value.as_object().cloned().and_then(Exception::from_object) {
        let message = exception
            .message()
            .unwrap_or_else(|| "unknown error".to_string());
        match exception.stack() {
            Some(stack) if !stack.trim().is_empty() => {
                let owner = value.ctx().as_raw().as_ptr() as usize;
                format!(
                    "{message}\n{}",
                    sourcemap::rewrite_stack(owner, stack.trim_end())
                )
            }
            _ => message,
        }
    } else if let Ok(text) = value.get::<rquickjs::Coerced<String>>() {
        format!("exception: {}", text.0)
    } else {
        "unknown JavaScript exception".to_string()
    }
}

/// Identity of a JS heap value, for keying tracker entries by promise. Only
/// meaningful while the value is alive (see [`Rejection`]).
fn value_identity(value: &Value<'_>) -> usize {
    // SAFETY: reading the pointer half of the tagged union is always
    // defined; promises are heap objects, so this is their address.
    unsafe { value.as_raw().u.ptr as usize }
}

/// Upgrade the engine reference inside a host function, or throw.
fn engine_of(weak: &Weak<Engine>, ctx: &Ctx<'_>) -> rquickjs::Result<Rc<Engine>> {
    weak.upgrade()
        .ok_or_else(|| Exception::throw_message(ctx, "the aluminium engine has shut down"))
}

/// Install the private host functions the prelude wraps into the host
/// object (`globalThis[Symbol.for('aluminium.host')]`) and the timer
/// globals. The prelude captures them and deletes them from `globalThis`.
fn install_host_functions<'js>(ctx: &Ctx<'js>, weak: Weak<Engine>) -> rquickjs::Result<()> {
    let globals = ctx.globals();

    let w = weak.clone();
    globals.set(
        "__alu_host_send",
        Func::from(
            move |ctx: Ctx<'js>, json: String| -> rquickjs::Result<bool> {
                let engine = engine_of(&w, &ctx)?;
                match aluminium_capi::decode_ops(aluminium_capi::ALU_FORMAT_JSON, json.as_bytes()) {
                    Ok(ops) => engine.send(ops),
                    Err(error) => {
                        engine.report(
                            "the aluminium module sent a malformed op batch (a bug in aluminium)",
                            &error,
                        );
                        return Ok(false);
                    }
                }
                Ok(true)
            },
        ),
    )?;

    let w = weak.clone();
    globals.set(
        "__alu_host_report",
        Func::from(
            move |ctx: Ctx<'js>, context: String, error: Value<'js>| -> rquickjs::Result<()> {
                let engine = engine_of(&w, &ctx)?;
                let message = match error.as_string() {
                    Some(text) => text.to_string()?,
                    None => thrown_text(&error),
                };
                #[cfg(feature = "dev")]
                if engine.dev().is_some() {
                    // The package told the session itself.
                    engine.record(&context, &message);
                    return Ok(());
                }
                engine.report(&context, &message);
                Ok(())
            },
        ),
    )?;

    let w = weak.clone();
    globals.set(
        "__alu_host_attach",
        Func::from(
            move |ctx: Ctx<'js>,
                  loaded: Function<'js>,
                  start: Function<'js>,
                  dispatch: Function<'js>,
                  stop: Function<'js>,
                  capabilities: Function<'js>|
                  -> rquickjs::Result<()> {
                let engine = engine_of(&w, &ctx)?;
                *engine.runtime.borrow_mut() = Some(JsRuntime {
                    loaded: Persistent::save(&ctx, loaded),
                    start: Persistent::save(&ctx, start),
                    dispatch: Persistent::save(&ctx, dispatch),
                    stop: Persistent::save(&ctx, stop),
                    capabilities: Persistent::save(&ctx, capabilities),
                });
                Ok(())
            },
        ),
    )?;

    let w = weak.clone();
    globals.set(
        "__alu_host_teardown",
        Func::from(move |ctx: Ctx<'js>| -> rquickjs::Result<()> {
            engine_of(&w, &ctx)?.teardown_timers();
            Ok(())
        }),
    )?;

    globals.set(
        "__alu_platform",
        match Platform::current() {
            Platform::MacOS => "macos",
            Platform::Windows => "windows",
            _ => "linux",
        },
    )?;

    globals.set(
        "__alu_print",
        Func::from(|stream: u32, text: String| {
            // A closed pipe (`alu run app.ts | head`) must not panic the app,
            // so write errors are ignored rather than unwrapped.
            if stream == 2 {
                let _ = writeln!(std::io::stderr().lock(), "{text}");
            } else {
                let _ = writeln!(std::io::stdout().lock(), "{text}");
            }
        }),
    )?;

    globals.set(
        "__alu_map_stack",
        Func::from(|ctx: Ctx<'js>, stack: String| {
            sourcemap::rewrite_stack(ctx.as_raw().as_ptr() as usize, &stack)
        }),
    )?;

    let w = weak.clone();
    globals.set(
        "__alu_timer_install",
        Func::from(
            move |ctx: Ctx<'js>,
                  count: Function<'js>,
                  reset: Function<'js>|
                  -> rquickjs::Result<()> {
                let engine = engine_of(&w, &ctx)?;
                *engine.timer_count.borrow_mut() = Some(Persistent::save(&ctx, count));
                *engine.timer_reset.borrow_mut() = Some(Persistent::save(&ctx, reset));
                Ok(())
            },
        ),
    )?;

    let w = weak.clone();
    globals.set(
        "__alu_timer_start",
        Func::from(
            move |ctx: Ctx<'js>, id: u32, delay: f64, repeat: bool| -> rquickjs::Result<()> {
                let engine = engine_of(&w, &ctx)?;
                engine.start_timer(id, timer_ms(delay), repeat);
                Ok(())
            },
        ),
    )?;

    let w = weak;
    globals.set(
        "__alu_timer_stop",
        Func::from(move |ctx: Ctx<'js>, id: u32| -> rquickjs::Result<()> {
            engine_of(&w, &ctx)?.stop_timer(id);
            Ok(())
        }),
    )?;

    Ok(())
}

// ---------------------------------------------------------------------------
// Module loading

/// Resolves the built-in modules (`"aluminium"`, or [`PACKAGE`], and the files
/// it imports relatively) plus relative and absolute file imports. Relative specifiers resolve against the importing module's
/// directory, trying the name as written, then as [`resolve_with_extensions`] does.
#[derive(Default)]
struct AluResolver {
    #[cfg(feature = "dev")]
    dev: Option<Rc<Dev>>,
}

impl Resolver for AluResolver {
    fn resolve<'js>(
        &mut self,
        _ctx: &Ctx<'js>,
        base: &str,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        let module = module_name(name);
        if builtin(&module).is_some() {
            return Ok(module.into_owned());
        }
        #[cfg(feature = "react")]
        {
            // The app's own modules get a `react` in dev mode whose contexts
            // stay after a reload.
            #[cfg(feature = "dev")]
            let own = |dev: &Rc<Dev>| dev.is_of_version(base);
            #[cfg(feature = "dev")]
            let name = match &self.dev {
                Some(dev) if name == "react" && own(dev) => react::DEV_REACT,
                _ => name,
            };
            if let Some(found) = react::resolve(base, name) {
                return found.map_err(|why| JsError::new_resolving_message(base, name, why));
            }
        }
        #[cfg(feature = "dev")]
        if let Some(dev) = &self.dev {
            if let Some(resolved) = dev.resolve(base, name) {
                return resolved;
            }
            let own = |name: &str| dev::BUILTINS.iter().any(|(n, _)| *n == name);
            if own(&module) {
                return Ok(module.into_owned());
            }
            // They import each other, and the modules every app has.
            if own(base) || builtin(base).is_some() {
                let resolved = name.replacen("./", "aluminium/", 1);
                if own(&resolved) || builtin(&resolved).is_some() {
                    return Ok(resolved);
                }
                if name == "./index.js" {
                    return Ok("aluminium".to_string());
                }
            }
        }
        // A built-in module's relative imports name other built-ins.
        if builtin(base).is_some() {
            if name == "./index.js" {
                return Ok("aluminium".to_string());
            }
            if let Some(file) = name.strip_prefix("./") {
                let resolved = format!("aluminium/{file}");
                if builtin(&resolved).is_some() {
                    return Ok(resolved);
                }
            }
            return Err(JsError::new_resolving_message(
                base,
                name,
                "not a module of the aluminium package",
            ));
        }
        let candidate = if name.starts_with("./") || name.starts_with("../") {
            let base_dir = Path::new(base).parent().unwrap_or_else(|| Path::new(""));
            base_dir.join(name)
        } else if Path::new(name).is_absolute() {
            PathBuf::from(name)
        } else {
            return Err(JsError::new_resolving_message(
                base,
                name,
                format!(
                    "only {} and relative './…' or '../…' imports are supported",
                    packages()
                ),
            ));
        };
        resolve_with_extensions(&candidate).ok_or_else(|| {
            JsError::new_resolving_message(
                base,
                name,
                match nearby(&candidate, name) {
                    Some(near) => format!("file not found, but '{near}' is there: import it by that name"),
                    None => "file not found (tried the path as written, then with .ts, .js, .tsx and .jsx)".into(),
                },
            )
        })
    }
}

/// Try `path`, then with `.ts`, `.js`, `.tsx` and `.jsx` if it has no
/// extension; return the canonical path of the first existing regular file.
fn resolve_with_extensions(path: &Path) -> Option<String> {
    let mut candidates = vec![path.to_path_buf()];
    if path.extension().is_none() {
        candidates.extend([".ts", ".js", ".tsx", ".jsx"].map(|end| {
            let mut name = path.as_os_str().to_owned();
            name.push(end);
            PathBuf::from(name)
        }));
    }
    for candidate in candidates {
        if candidate.is_file() {
            if let Ok(canonical) = candidate.canonicalize() {
                return Some(canonical.to_string_lossy().into_owned());
            }
        }
    }
    None
}

/// The name by which to import the file that `name`, which is no file at
/// `path`, may have meant: TypeScript takes `./a.js` for `./a.tsx`, and no
/// runtime that reads the file itself does.
fn nearby(path: &Path, name: &str) -> Option<String> {
    let stem = [".js", ".jsx", ".ts", ".tsx"]
        .iter()
        .find_map(|end| name.strip_suffix(end))?;
    let end = ["ts", "tsx", "js", "jsx"]
        .into_iter()
        .find(|end| path.with_extension(end).is_file())?;
    Some(format!("{stem}.{end}"))
}

/// `name` with the package's name on npm made the one that [`BUILTINS`] has.
fn module_name(name: &str) -> Cow<'_, str> {
    match name.strip_prefix(PACKAGE) {
        Some(file) if file.is_empty() || file.starts_with('/') => format!("aluminium{file}").into(),
        _ => name.into(),
    }
}

/// The packages an app can import, for an error.
pub(crate) fn packages() -> String {
    #[cfg(feature = "react")]
    return react::known();
    #[cfg(not(feature = "react"))]
    format!("'{PACKAGE}'")
}

/// The source of built-in module `name`, if it is one.
fn builtin(name: &str) -> Option<&'static str> {
    BUILTINS
        .iter()
        .find(|(builtin, _)| *builtin == name)
        .map(|(_, source)| *source)
}

/// Loads the built-in modules from the embedded source and file
/// modules from disk, transpiling TypeScript on the way in.
#[derive(Default)]
struct AluLoader {
    #[cfg(feature = "dev")]
    dev: Option<Rc<Dev>>,
    /// Whether React is its development build.
    #[cfg(all(feature = "dev", feature = "react"))]
    development: bool,
}

impl Loader for AluLoader {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<Module<'js, Declared>> {
        if let Some(source) = builtin(name) {
            return Module::declare(ctx.clone(), name, source);
        }
        #[cfg(feature = "react")]
        {
            #[cfg(feature = "dev")]
            let development = self.development;
            #[cfg(not(feature = "dev"))]
            let development = false;
            if let Some(source) = react::source(name, development) {
                return Module::declare(ctx.clone(), name, source);
            }
        }
        #[cfg(feature = "dev")]
        if let Some(dev) = &self.dev {
            if let Some((_, source)) = dev::BUILTINS.iter().find(|(n, _)| *n == name) {
                return Module::declare(ctx.clone(), name, *source);
            }
            if let Some(code) = dev.load(ctx.as_raw().as_ptr() as usize, name) {
                return Module::declare(ctx.clone(), name, code?);
            }
        }
        let path = Path::new(name);
        let source = std::fs::read_to_string(path)
            .map_err(|e| JsError::new_loading_message(name, e.to_string()))?;
        let code = if is_compiled(path) {
            let (code, map) = transpile_mapped(&source, path)
                .map_err(|e| JsError::new_loading_message(name, e.to_string()))?;
            sourcemap::register(ctx.as_raw().as_ptr() as usize, name, map);
            code
        } else {
            source
        };
        Module::declare(ctx.clone(), name, code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drained_rejection_set_gives_back_its_storage() {
        let mut pending = PendingRejections::<u32>::default();
        for key in 0..16_384 {
            pending.push(key, key as u32);
        }
        for key in 0..16_384 {
            assert_eq!(pending.remove(key), Some(key as u32));
        }
        assert!(pending.take().is_empty());
        assert!(
            pending.slots.capacity() <= RETAINED_REJECTION_CAPACITY,
            "slots capacity {}",
            pending.slots.capacity()
        );
        assert!(
            pending.index.capacity() <= 2 * RETAINED_REJECTION_CAPACITY,
            "index capacity {}",
            pending.index.capacity()
        );
    }

    #[test]
    fn a_drain_reports_survivors_in_recording_order() {
        let mut pending = PendingRejections::<&str>::default();
        pending.push(1, "a");
        pending.push(2, "b");
        pending.push(3, "c");
        assert_eq!(pending.remove(2), Some("b"));
        assert_eq!(pending.remove(2), None, "already removed");
        assert_eq!(pending.remove_where(|entry| *entry == "c"), vec!["c"]);
        pending.push(4, "d");
        assert_eq!(pending.take(), vec!["a", "d"]);
        assert!(pending.take().is_empty());
    }

    /// A job that throws at the engine level (here a microtask) is reported
    /// once, in queue order, the jobs queued after it still run, and its
    /// exception does not leak into the next JS entry. rquickjs 0.15 moved
    /// this from `execute_pending_job` plus a pending exception to
    /// `drain_jobs` returning the exception; the behaviour is unchanged.
    #[test]
    fn a_throwing_job_is_reported_and_the_rest_of_the_queue_runs() {
        let engine = Engine::new().expect("engine");
        engine
            .with_js(|ctx| {
                ctx.eval::<(), _>(
                    "globalThis.ran = [];
                     queueMicrotask(() => { throw new Error('first'); });
                     queueMicrotask(() => { ran.push('a'); });
                     queueMicrotask(() => { throw new Error('second'); });
                     queueMicrotask(() => { ran.push('b'); });",
                )
            })
            .expect("script runs");
        let messages = engine.errors.messages();
        assert_eq!(messages.len(), 2, "{messages:?}");
        assert!(
            messages[0].starts_with("uncaught error in promise job: first"),
            "{messages:?}"
        );
        assert!(
            messages[1].starts_with("uncaught error in promise job: second"),
            "{messages:?}"
        );
        let (ran, next) = engine.with_js(|ctx| {
            let ran: Vec<String> = ctx.eval("ran").expect("ran");
            // The next entry must not see a leftover exception.
            let next: rquickjs::Result<i32> = ctx.eval("1 + 1");
            (ran, next.map_err(|e| e.to_string()))
        });
        assert_eq!(ran, ["a", "b"]);
        assert_eq!(next, Ok(2));
        assert_eq!(engine.errors.messages().len(), 2);
    }

    /// Slots the rejection tracker visits while a script rejects `n`
    /// promises and then catches them, all `n` pending at once.
    fn rejection_visits(n: usize) -> usize {
        let engine = Engine::new().expect("engine");
        engine.rejections.borrow_mut().visits = 0;
        engine
            .with_js(|ctx| {
                ctx.eval::<(), _>(format!(
                    "const ps = [];
                     for (let i = 0; i < {n}; i++) ps.push(Promise.reject(new Error('r' + i)));
                     for (const p of ps) p.catch(() => {{}});"
                ))
            })
            .expect("script runs");
        assert!(engine.errors.is_empty(), "{:?}", engine.errors.messages());
        let visits = engine.rejections.borrow().visits;
        visits
    }

    #[test]
    fn catching_pending_rejections_visits_each_slot_a_bounded_number_of_times() {
        // Deterministic stand-in for a timing ratio: record, un-record and
        // the end-of-drain compaction each visit a slot once, so about 3n.
        // Rescanning the pending set per catch would be ~n^2/2.
        for n in [2_000, 8_000] {
            let visits = rejection_visits(n);
            assert!(visits <= 4 * n, "{n} rejections: {visits} slot visits");
        }
    }
}
