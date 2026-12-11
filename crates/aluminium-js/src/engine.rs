//! The QuickJS host: engine lifecycle, the module loader, and the host
//! functions that bind the JavaScript `aluminium` module to real
//! aluminium-core signals and effects.
//!
//! # Threading and re-entrancy
//!
//! Everything runs on the main thread. rquickjs's synchronous [`Context`]
//! guards the runtime with a `RefCell`, so [`Context::with`] must never be
//! entered while another `with` is active on the same thread. All JS entry
//! points therefore go through [`Engine::with_js`], which keeps a
//! thread-local stack of the currently active raw context: nested entries
//! (e.g. a core effect created *while* JS is executing, whose first run must
//! call back into JS) reuse the active context instead of re-locking.
//!
//! # Lifetimes
//!
//! JS closures (dynamic props, handlers, `Dyn` builders) are stored as
//! [`Persistent`] function handles inside `'static` Rust closures owned by
//! the core for the app's whole life. Each such closure also owns an
//! `Rc<Engine>`, so the QuickJS runtime outlives the UI. In addition every
//! engine is intentionally leaked (one per [`build_app`](crate::build_app)
//! call): a `Persistent` must never outlive its runtime, and closures owned
//! by thread-local reactive state can be dropped during thread teardown in
//! an unspecified order — a leaked runtime makes those drops always safe.
//!
//! # Errors
//!
//! Every uncaught JavaScript error — a throwing root or `Dyn` builder, an
//! unknown view kind, a failing handler, effect, prop closure or timer
//! callback, an unhandled promise rejection — is printed to stderr with an
//! `aluminium:` prefix *and* recorded in the app's [`ErrorLog`]. The app keeps
//! running (one broken handler must not take the UI down), but the log lets
//! `alu run` exit non-zero so CI catches it.

use crate::descriptor;
use crate::sourcemap;
use crate::transpile::{is_typescript, transpile_mapped};
use aluminium_core::reactive::{self, Scope, Signal};
use aluminium_core::{AluError, App, IntervalHandle, Size, Window};
use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::module::Declared;
use rquickjs::prelude::Func;
use rquickjs::{
    Context, Ctx, Error as JsError, Exception, Function, Module, Object, Persistent, Runtime, Value,
};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::rc::{Rc, Weak};

/// The JavaScript source of the built-in `aluminium` module.
const ALUMINIUM_JS: &str = include_str!("../../../packages/aluminium-ts/index.js");

/// The runtime globals (`console`, timers), evaluated once per engine.
const PRELUDE_JS: &str = include_str!("prelude.js");

/// Longest timer delay: Win32's `USER_TIMER_MAXIMUM` (about 24.8 days), the
/// smallest limit among the native backends. Longer delays are clamped.
const MAX_TIMER_MS: u64 = 0x7FFF_FFFF;

/// How many error messages an [`ErrorLog`] keeps; later ones are counted.
const MAX_LOGGED_ERRORS: usize = 100;

/// Default window geometry, mirroring [`Window::new`].
const DEFAULT_WIDTH: f32 = 480.0;
const DEFAULT_HEIGHT: f32 = 360.0;
const DEFAULT_MIN_WIDTH: f32 = 200.0;
const DEFAULT_MIN_HEIGHT: f32 = 150.0;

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

/// A loaded script app: the [`App`] to run plus the log its JavaScript
/// reports uncaught errors to. Check the log after the app returns.
#[non_exhaustive]
pub struct ScriptApp {
    pub app: App,
    pub errors: ErrorLog,
    /// Introspection into the script's runtime state.
    pub runtime: ScriptRuntime,
}

/// A read-only view of a loaded script's runtime state, for embedders and
/// tests. Cheap to clone.
#[derive(Clone)]
pub struct ScriptRuntime {
    engine: Rc<Engine>,
}

impl ScriptRuntime {
    /// Host-side timer slots: timers started on (or queued for) the core.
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

/// A JavaScript timer as the host tracks it.
enum TimerSlot {
    /// Created during module evaluation, before a UI core exists; started
    /// when the first window builds.
    Pending { ms: u64, repeat: bool },
    /// Registered with the core. The per-timer scope parents the core
    /// interval's cleanup, so clearing the timer frees everything.
    Active {
        scope: Scope,
        handle: IntervalHandle,
    },
}

/// One `run(options, root)` call recorded from JavaScript.
pub(crate) struct RunCall {
    title: String,
    width: Option<f32>,
    height: Option<f32>,
    min_width: Option<f32>,
    min_height: Option<f32>,
    root: Persistent<Function<'static>>,
}

/// A live QuickJS runtime bound to the aluminium-core reactive system.
pub(crate) struct Engine {
    /// Kept for ownership; the context holds its own reference too.
    _runtime: Runtime,
    context: Context,
    /// This engine's context pointer, for [`ACTIVE_CTX`] ownership checks:
    /// the stack is shared by every engine on the thread, so a frame may
    /// only be reused when it is this engine's own.
    raw_ctx: NonNull<rquickjs::qjs::JSContext>,
    /// JSON-valued signals handed out to JavaScript, by handle.
    signals: RefCell<HashMap<u32, Signal<String>>>,
    next_handle: Cell<u32>,
    /// `run(...)` calls recorded during module evaluation.
    runs: RefCell<Vec<RunCall>>,
    /// True once [`build_app`] has collected the startup `run(...)` calls;
    /// later calls must fail loudly instead of leaking into `runs`.
    started: Cell<bool>,
    /// Unhandled promise rejections recorded by the host tracker, keyed by
    /// promise identity. Entries are removed when a rejection is handled
    /// (the tracker fires unhandled-then-handled for e.g.
    /// `Promise.reject(e).catch(f)`), so survivors are only reported after
    /// a microtask drain leaves the job queue empty.
    rejections: Rc<RefCell<PendingRejections>>,
    /// Every uncaught error, for the caller's exit status.
    errors: ErrorLog,
    /// Root scope that owns every timer, so a timer's lifetime follows
    /// `setTimeout`/`clearTimeout` semantics instead of whichever reactive
    /// scope happened to be current when it was created.
    timer_root: Scope,
    /// JavaScript timers by their JS-visible id.
    timers: RefCell<BTreeMap<u32, TimerSlot>>,
    /// The prelude's tick dispatcher, `fire(id)`.
    timer_fire: RefCell<Option<Persistent<Function<'static>>>>,
    /// The prelude's `count()`: how many callbacks it holds.
    timer_count: RefCell<Option<Persistent<Function<'static>>>>,
    /// The prelude's `reset()`: drop every callback.
    timer_reset: RefCell<Option<Persistent<Function<'static>>>>,
    /// Windows whose UI was built and whose scope is not yet disposed. When
    /// the last one closes, the app is over and its timers are torn down
    /// (as they are when the app is dropped; see [`AppTeardown`]).
    open_windows: Cell<usize>,
}

impl Engine {
    /// Create a runtime + context with the module loader and the `__alu_*`
    /// host functions installed.
    pub(crate) fn new() -> Result<Rc<Engine>, AluError> {
        let runtime = Runtime::new()
            .map_err(|e| AluError::Script(format!("failed to create the JS runtime: {e}")))?;
        let context = Context::full(&runtime)
            .map_err(|e| AluError::Script(format!("failed to create the JS context: {e}")))?;
        runtime.set_loader(AluResolver, AluLoader);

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
        let (timer_root, ()) = reactive::create_scope(|| ());
        let engine = Rc::new(Engine {
            _runtime: runtime,
            context,
            raw_ctx,
            signals: RefCell::new(HashMap::new()),
            next_handle: Cell::new(1),
            runs: RefCell::new(Vec::new()),
            started: Cell::new(false),
            rejections,
            errors: ErrorLog::default(),
            timer_root,
            timers: RefCell::new(BTreeMap::new()),
            timer_fire: RefCell::new(None),
            timer_count: RefCell::new(None),
            timer_reset: RefCell::new(None),
            open_windows: Cell::new(0),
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
        eprintln!("aluminium: {context}: {message}");
        self.errors.push(format!("{context}: {message}"));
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
                let out = f(&ctx);
                // Drain microtasks (promise jobs) queued by this JS entry.
                // `execute_pending_job` also returns true for a job that
                // failed at the engine level (a throwing thenable), leaving
                // its exception pending on the context — surface it instead
                // of letting it poison a later call.
                while ctx.execute_pending_job() {
                    // SAFETY: the context is valid for this `with` scope.
                    if unsafe { rquickjs::qjs::JS_HasException(ctx.as_raw().as_ptr()) } {
                        self.report("uncaught error in promise job", &exception_text(&ctx));
                    }
                }
                self.report_unhandled_rejections();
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
            func.call::<A, R>(args)
                .map_err(|e| js_error_message(ctx, e))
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
        let name = canonical.to_string_lossy().into_owned();
        let code = if is_typescript(&canonical) {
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
    fn report_unhandled_rejections(&self) {
        let survived = self.rejections.borrow_mut().take();
        for rejection in survived {
            self.report(
                "uncaught error in promise (async handler?)",
                &rejection.text,
            );
        }
    }

    /// Start (or, during module evaluation, queue) the JS timer `id`.
    fn start_timer(self: &Rc<Self>, id: u32, ms: u64, repeat: bool) {
        if !self.started.get() {
            self.timers
                .borrow_mut()
                .insert(id, TimerSlot::Pending { ms, repeat });
            return;
        }
        let weak = Rc::downgrade(self);
        let (scope, handle) = reactive::run_in_scope(self.timer_root, || {
            reactive::create_scope(|| {
                aluminium_core::interval(ms, move || fire_timer(&weak, id, repeat))
            })
        });
        self.timers
            .borrow_mut()
            .insert(id, TimerSlot::Active { scope, handle });
    }

    /// Start the timers queued during module evaluation. Called when a
    /// window builds, the first moment a UI core is available.
    pub(crate) fn start_pending_timers(self: &Rc<Self>) {
        let pending: Vec<(u32, u64, bool)> = self
            .timers
            .borrow()
            .iter()
            .filter_map(|(id, slot)| match slot {
                TimerSlot::Pending { ms, repeat } => Some((*id, *ms, *repeat)),
                TimerSlot::Active { .. } => None,
            })
            .collect();
        for (id, ms, repeat) in pending {
            self.start_timer(id, ms, repeat);
        }
    }

    /// Track a window whose UI is being built. Must be called inside the
    /// window's reactive scope: its disposal (the window closing) counts the
    /// window back out, and the last one out tears the timers down.
    pub(crate) fn track_window(self: &Rc<Self>) {
        self.open_windows.set(self.open_windows.get() + 1);
        let weak = Rc::downgrade(self);
        reactive::on_cleanup(move || {
            let Some(engine) = weak.upgrade() else { return };
            let open = engine.open_windows.get().saturating_sub(1);
            engine.open_windows.set(open);
            if open == 0 {
                engine.teardown_timers();
            }
        });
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

    /// Cancel the JS timer `id` and free its scope. Unknown ids are ignored.
    fn stop_timer(&self, id: u32) {
        // Take the slot out first: disposing runs cleanups, which must not
        // find the map borrowed.
        let slot = self.timers.borrow_mut().remove(&id);
        if let Some(TimerSlot::Active { scope, handle }) = slot {
            handle.cancel();
            drop(handle);
            reactive::dispose_scope(scope);
        }
    }

    /// Register a JSON-valued signal and return its JS-side handle. The
    /// registry entry is removed when the creating reactive scope is
    /// disposed (e.g. a `Dyn` rebuild), so stale JS handles fail cleanly.
    pub(crate) fn register_signal(self: &Rc<Self>, sig: Signal<String>) -> u32 {
        let id = self.next_handle.get();
        self.next_handle.set(id + 1);
        self.signals.borrow_mut().insert(id, sig);
        let weak = Rc::downgrade(self);
        reactive::on_cleanup(move || {
            if let Some(engine) = weak.upgrade() {
                engine.signals.borrow_mut().remove(&id);
            }
        });
        id
    }

    /// Look up a live signal handle or throw a descriptive JS exception.
    fn live_signal(&self, ctx: &Ctx<'_>, id: u32) -> rquickjs::Result<Signal<String>> {
        let sig = self.signals.borrow().get(&id).copied();
        match sig {
            Some(sig) if sig.try_get().is_some() => Ok(sig),
            _ => Err(Exception::throw_message(
                ctx,
                &format!(
                    "aluminium signal #{id} is no longer alive — it was created inside a \
                     Dyn/Show/List subtree that has since been rebuilt; create app state \
                     outside the builder instead"
                ),
            )),
        }
    }
}

/// Build an [`App`] from a TypeScript or JavaScript entry file.
///
/// The script is executed on QuickJS; its `run(options, root)` calls (via
/// the built-in `aluminium` module) become windows of the returned app. The
/// caller picks the backend: `app.run_with(HeadlessBackend)` for CI, or the
/// platform backend via the umbrella crate's `AppExt::run`.
///
/// The JS engine stays alive for the life of the returned app — view
/// closures call back into JavaScript whenever the UI updates.
///
/// Uncaught errors are printed to stderr but not returned; use
/// [`load_app`] to also get the [`ErrorLog`].
pub fn build_app(path: &Path) -> Result<App, AluError> {
    load_app(path).map(|script| script.app)
}

/// Like [`build_app`], also returning the [`ErrorLog`] that the app's
/// uncaught JavaScript errors are recorded in. Errors that stop the script
/// from loading at all (transpile errors, a throwing module body, no `run`
/// call) are returned as `Err` instead.
pub fn load_app(path: &Path) -> Result<ScriptApp, AluError> {
    let engine = Engine::new()?;
    // Before evaluating: the module can create timers and then fail (throw,
    // or never call `run`), and the early return must release them too.
    let teardown = Rc::new(AppTeardown(Rc::downgrade(&engine)));
    engine.eval_entry(path)?;
    let runs: Vec<RunCall> = engine.runs.borrow_mut().drain(..).collect();
    // Startup is over: `__alu_run` rejects later calls with a JS exception
    // (which the handler/effect error paths print) instead of accepting a
    // window that would never open.
    engine.started.set(true);
    if runs.is_empty() {
        return Err(AluError::Script(format!(
            "{}: the script never called run(...) from the 'aluminium' module",
            path.display()
        )));
    }
    let mut app = App::new();
    for call in runs {
        let eng = engine.clone();
        let root = call.root;
        let teardown = teardown.clone();
        let window = Window::new(call.title, move || {
            let _app_alive = &teardown;
            descriptor::build_root(&eng, &root)
        })
        .size(
            call.width.unwrap_or(DEFAULT_WIDTH),
            call.height.unwrap_or(DEFAULT_HEIGHT),
        )
        .min_size(
            call.min_width.unwrap_or(DEFAULT_MIN_WIDTH),
            call.min_height.unwrap_or(DEFAULT_MIN_HEIGHT),
        );
        app = app.window(window);
    }
    Ok(ScriptApp {
        app,
        errors: engine.errors.clone(),
        runtime: ScriptRuntime {
            engine: engine.clone(),
        },
    })
}

/// Shared by every window builder of one app, so it drops with the app:
/// when `run_with` returns, or when an app is dropped running or unrun. If
/// loading fails, it drops on the early return instead.
/// Closing the last window is not the only way an app ends (a backend can
/// return with windows still open), and the engine is pinned for the
/// thread's life, so this is what releases the timers then.
struct AppTeardown(Weak<Engine>);

impl Drop for AppTeardown {
    fn drop(&mut self) {
        if let Some(engine) = self.0.upgrade() {
            engine.teardown_timers();
        }
    }
}

/// A core tick for JS timer `id`: free a one-shot timer, then let the
/// prelude's dispatcher call the JS callback.
fn fire_timer(weak: &Weak<Engine>, id: u32, repeat: bool) {
    let Some(engine) = weak.upgrade() else { return };
    if !repeat {
        engine.stop_timer(id);
    }
    let fire = engine.timer_fire.borrow().clone();
    let Some(fire) = fire else { return };
    if let Err(message) = engine.call_js::<(u32,), ()>(&fire, (id,)) {
        engine.report("uncaught error in timer callback", &message);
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

/// Install the `__alu_*` host functions on `globalThis`.
///
/// Every closure names the registration lifetime `'js` explicitly so its
/// `Ctx`/`Function` parameters unify (rquickjs requires a single `'js`).
fn install_host_functions<'js>(ctx: &Ctx<'js>, weak: Weak<Engine>) -> rquickjs::Result<()> {
    let globals = ctx.globals();

    let w = weak.clone();
    globals.set(
        "__alu_signal_new",
        Func::from(
            move |ctx: Ctx<'js>, json: String| -> rquickjs::Result<u32> {
                let engine = engine_of(&w, &ctx)?;
                Ok(engine.register_signal(reactive::signal(json)))
            },
        ),
    )?;

    let w = weak.clone();
    globals.set(
        "__alu_signal_get",
        Func::from(move |ctx: Ctx<'js>, id: u32| -> rquickjs::Result<String> {
            let engine = engine_of(&w, &ctx)?;
            // `.get()` subscribes the currently-running effect (a core prop
            // effect, a Dyn rebuild, or a JS effect) — this is the bridge's
            // whole dependency-tracking story.
            Ok(engine.live_signal(&ctx, id)?.get())
        }),
    )?;

    let w = weak.clone();
    globals.set(
        "__alu_signal_set",
        Func::from(
            move |ctx: Ctx<'js>, id: u32, json: String| -> rquickjs::Result<()> {
                let engine = engine_of(&w, &ctx)?;
                engine.live_signal(&ctx, id)?.set(json);
                Ok(())
            },
        ),
    )?;

    let w = weak.clone();
    globals.set(
        "__alu_effect",
        Func::from(
            move |ctx: Ctx<'js>, f: Function<'js>| -> rquickjs::Result<()> {
                engine_of(&w, &ctx)?; // fail fast if the engine is gone
                let persistent = Persistent::save(&ctx, f);
                let weak = w.clone();
                reactive::effect(move || {
                    let Some(engine) = weak.upgrade() else { return };
                    if let Err(message) = engine.call_js::<(), ()>(&persistent, ()) {
                        engine.report("uncaught error in effect", &message);
                    }
                });
                Ok(())
            },
        ),
    )?;

    globals.set(
        "__alu_batch",
        Func::from(move |f: Function<'js>| -> rquickjs::Result<()> {
            reactive::batch(|| f.call::<_, ()>(()))
        }),
    )?;

    let w = weak.clone();
    globals.set(
        "__alu_use_window_size",
        Func::from(move |ctx: Ctx<'js>| -> rquickjs::Result<u32> {
            let engine = engine_of(&w, &ctx)?;
            // Panics with a clear message when called outside UI building,
            // matching the Rust API's contract.
            let size = aluminium_core::use_window_size();
            let mirror = reactive::signal(size_json(size.get_untracked()));
            reactive::effect(move || {
                // Both signals live in the current build scope, so they are
                // disposed together; the tracked read keeps this in sync.
                mirror.set(size_json(size.get()));
            });
            Ok(engine.register_signal(mirror))
        }),
    )?;

    let w = weak.clone();
    globals.set(
        "__alu_use_breakpoint",
        Func::from(move |ctx: Ctx<'js>| -> rquickjs::Result<u32> {
            let engine = engine_of(&w, &ctx)?;
            let breakpoint = aluminium_core::use_breakpoint();
            let mirror = reactive::signal(breakpoint_json(breakpoint.get_untracked()));
            reactive::effect(move || {
                // The memo has an equality cutoff, so this effect (and any
                // JS subscriber) runs only when the breakpoint changes.
                mirror.set(breakpoint_json(breakpoint.get()));
            });
            Ok(engine.register_signal(mirror))
        }),
    )?;

    let w = weak.clone();
    globals.set(
        "__alu_run",
        Func::from(
            move |ctx: Ctx<'js>,
                  options: Object<'js>,
                  root: Function<'js>|
                  -> rquickjs::Result<()> {
                let engine = engine_of(&w, &ctx)?;
                if engine.started.get() {
                    return Err(Exception::throw_message(
                        &ctx,
                        "run() must be called during module evaluation; windows cannot be \
                         opened after startup",
                    ));
                }
                let title = match options.get::<_, Option<String>>("title")? {
                    Some(title) => title,
                    None => {
                        return Err(Exception::throw_type(
                            &ctx,
                            "run(): options.title is required and must be a string",
                        ))
                    }
                };
                let dim = |key: &str| -> rquickjs::Result<Option<f32>> {
                    Ok(options.get::<_, Option<f64>>(key)?.map(|v| v as f32))
                };
                engine.runs.borrow_mut().push(RunCall {
                    title,
                    width: dim("width")?,
                    height: dim("height")?,
                    min_width: dim("minWidth")?,
                    min_height: dim("minHeight")?,
                    root: Persistent::save(&ctx, root),
                });
                Ok(())
            },
        ),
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
                  fire: Function<'js>,
                  count: Function<'js>,
                  reset: Function<'js>|
                  -> rquickjs::Result<()> {
                let engine = engine_of(&w, &ctx)?;
                *engine.timer_fire.borrow_mut() = Some(Persistent::save(&ctx, fire));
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

    let w = weak.clone();
    globals.set(
        "__alu_timer_stop",
        Func::from(move |ctx: Ctx<'js>, id: u32| -> rquickjs::Result<()> {
            engine_of(&w, &ctx)?.stop_timer(id);
            Ok(())
        }),
    )?;

    Ok(())
}

fn size_json(size: Size) -> String {
    format!("{{\"width\":{},\"height\":{}}}", size.width, size.height)
}

fn breakpoint_json(bp: aluminium_core::Breakpoint) -> String {
    match bp {
        aluminium_core::Breakpoint::Compact => "\"compact\"".to_string(),
        aluminium_core::Breakpoint::Medium => "\"medium\"".to_string(),
        aluminium_core::Breakpoint::Expanded => "\"expanded\"".to_string(),
    }
}

// ---------------------------------------------------------------------------
// Module loading

/// Resolves `"aluminium"` (built-in) plus relative and absolute file
/// imports. Relative specifiers resolve against the importing module's
/// directory, trying the name as written, then with `.ts`, then `.js`.
struct AluResolver;

impl Resolver for AluResolver {
    fn resolve<'js>(
        &mut self,
        _ctx: &Ctx<'js>,
        base: &str,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        if name == "aluminium" {
            return Ok(name.to_string());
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
                "only 'aluminium' and relative './…' or '../…' imports are supported",
            ));
        };
        resolve_with_extensions(&candidate).ok_or_else(|| {
            JsError::new_resolving_message(
                base,
                name,
                "file not found (tried the path as written, then with .ts and .js)",
            )
        })
    }
}

/// Try `path`, `path.ts`, `path.js`; return the canonical path of the first
/// existing regular file.
fn resolve_with_extensions(path: &Path) -> Option<String> {
    let mut candidates = vec![path.to_path_buf()];
    if path.extension().is_none() {
        let mut ts = path.as_os_str().to_owned();
        ts.push(".ts");
        candidates.push(PathBuf::from(ts));
        let mut js = path.as_os_str().to_owned();
        js.push(".js");
        candidates.push(PathBuf::from(js));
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

/// Loads the built-in `aluminium` module from the embedded source and file
/// modules from disk, transpiling TypeScript on the way in.
struct AluLoader;

impl Loader for AluLoader {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<Module<'js, Declared>> {
        if name == "aluminium" {
            return Module::declare(ctx.clone(), "aluminium", ALUMINIUM_JS);
        }
        let path = Path::new(name);
        let source = std::fs::read_to_string(path)
            .map_err(|e| JsError::new_loading_message(name, e.to_string()))?;
        let code = if is_typescript(path) {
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
