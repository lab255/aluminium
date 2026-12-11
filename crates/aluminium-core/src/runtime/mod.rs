//! The widget runtime: instantiates [`View`](crate::view::View) trees into live widgets, wires
//! reactivity to protocol mutations, runs layout, and dispatches events.
//!
//! Backends drive a [`UiCore`]:
//!
//! ```text
//! let core = UiCore::new(app);
//! core.set_measurer(platform_measurer);
//! apply(core.init());                     // create windows + initial tree
//! loop {
//!     let event = next_native_event();
//!     apply(core.handle_event(event));    // mutations to apply, in order
//! }
//! ```
//!
//! `handle_event` is not reentrant: backends deliver one event at a time from
//! the main thread and apply the returned batch before the next event.

use crate::app::App;
use crate::layout::MeasureCtx;
use crate::metrics::{DefaultMetrics, PlatformMetrics};
use crate::protocol::{
    Appearance, Capabilities, HeuristicMeasurer, Mutation, NativeParent, Prop, Rect, Size,
    TextMeasurer, WidgetId, WindowId,
};
use crate::reactive::{Scope, Signal};
use crate::view::{ElementKind, Handlers};
use slotmap::{new_key_type, SlotMap};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};

new_key_type! {
    struct LKey;
}

/// What a logical node hosts. Reconciliation must never pair a plain
/// `Column` element with a `Dyn`/keyed host (all three share
/// `ElementKind::Column`): a host's children belong to its rebuild effect,
/// not to the surrounding element tree.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HostRole {
    /// A regular element node.
    None,
    /// Virtual container owned by a `Dyn` rebuild effect.
    Dyn,
    /// Virtual container owned by a keyed-list effect.
    Keyed,
}

/// A node in the logical tree. Every view element gets one; only native
/// element kinds also own a `WidgetId`.
struct LNode {
    /// The logical parent; `None` for a window root.
    parent: Option<LKey>,
    children: Vec<LKey>,
    taffy: taffy::NodeId,
    kind: ElementKind,
    widget: Option<WidgetId>,
    native_parent: NativeParent,
    window: WindowId,
    /// For `Dyn`/keyed hosts: the reactive scope owning the current subtree.
    dyn_scope: Option<Scope>,
    host_role: HostRole,
    /// The user left `min_height` at `Auto`, so the pre-layout pass may
    /// toggle this node's minimum between min-content and 0 depending on
    /// whether a `Scroll` currently lives below it. An explicit user
    /// minimum (even an explicit 0) is never touched.
    relax_min_height: bool,
    /// Last value applied per prop discriminant, so a reactive re-fire that
    /// recomputes an identical value is a no-op (see [`set_prop`]).
    applied_props: Vec<Prop>,
    /// `.hidden(..)` is currently true for this node (see `interaction.rs`).
    hidden: bool,
}

struct WindowState {
    id: WindowId,
    root: LKey,
    size: (f32, f32),
    /// Size the root style was last pinned to; skips the per-relayout root
    /// `set_style` (which would invalidate taffy's root cache) when unchanged.
    last_layout_size: Option<(f32, f32)>,
    size_signal: Signal<Size>,
    appearance_signal: Signal<Appearance>,
    scope: Scope,
    open: bool,
    /// Backing scale factor; frame edges snap to multiples of `1 / scale`.
    scale: f32,
    /// Consulted when the user asks to close the window (see
    /// `on_close_requested`), with the registration that installed it.
    close_handler: Option<(u64, Rc<dyn Fn() -> CloseDecision>)>,
}

struct CoreInner {
    taffy: taffy::TaffyTree<MeasureCtx>,
    nodes: SlotMap<LKey, LNode>,
    widget_lookup: HashMap<WidgetId, LKey>,
    handlers: HashMap<WidgetId, Handlers>,
    windows: Vec<WindowState>,
    mutations: Vec<Mutation>,
    /// Index into `mutations` of each still-pending `Create`, so mount-time
    /// `set_prop` calls merge into it in O(1). Cleared when a batch drains.
    pending_creates: HashMap<WidgetId, usize>,
    layout_dirty: bool,
    measurer: Rc<dyn TextMeasurer>,
    metrics: Rc<dyn PlatformMetrics>,
    next_widget: u64,
    next_timer: u64,
    timers: HashMap<u64, Timer>,
    next_file_dialog: u64,
    file_dialogs: HashMap<u64, PendingFileDialog>,
    /// Last text value known to be in the native widget (from either
    /// direction), used to suppress caret-destroying echo writes.
    native_text: HashMap<WidgetId, String>,
    frames: HashMap<WidgetId, Rect>,
    scroll_content: HashMap<WidgetId, Size>,
    quitting: bool,
    capabilities: Capabilities,
    /// The timer armed by `ALUMINIUM_SMOKE_MS`, whose tick closes every
    /// window.
    smoke_timer: Option<u64>,
    /// When the smoke timer was armed, for the tick's acknowledgment line.
    smoke_armed_at: Option<std::time::Instant>,
    /// The `Hidden` value last sent for each widget (absent means visible).
    hidden_applied: HashMap<WidgetId, bool>,
    /// `LineLimit` and `Truncation` of labels, keyed by taffy node, which
    /// the measure pass applies on top of `layout::measure`.
    text_policies: HashMap<taffy::NodeId, TextPolicy>,
    /// Focus requests to append after the batch's layout (`.autofocus()`,
    /// `FocusHandle::focus`).
    pending_focus: Vec<WidgetId>,
    /// The widget with keyboard focus, as last reported by the backend.
    focused: Option<WidgetId>,
    /// Focus handles bound to mounted widgets, unbound on unmount.
    focus_handles: HashMap<WidgetId, FocusHandle>,
    /// Text inputs whose input method has marked text.
    composition: HashMap<WidgetId, Composition>,
    /// The latest programmatic text of each editable input: what the app
    /// wants it to show, whether that value was sent, held back during a
    /// composition, or suppressed as an echo of what the input already has.
    wanted_text: HashMap<WidgetId, String>,
    /// The app this core was made from (for its theme). Weak: effects
    /// keep this state alive until the thread's locals are destroyed, and
    /// the app (whose builders own embedders' teardown) must drop with the
    /// last `UiCore` instead.
    app: Weak<App>,
    /// The id the next window gets; ids are never reused.
    next_window: u32,
    /// Windows to close when the current batch finishes
    /// ([`WindowHandle::close`]).
    pending_closes: Vec<WindowId>,
    /// Quit when the last open window closes (the default).
    quit_on_last_window_closed: bool,
    /// Counter for close-handler registrations.
    next_close_handler: u64,
    /// See [`PanicPolicy`].
    panic_policy: PanicPolicy,
    /// The message of the panic that stopped the core, until taken.
    panic: Option<String>,
}

/// IME state of one composing text input, from `TextEdit::composing`.
#[derive(Default)]
struct Composition {
    /// Programmatic text was held back while composing; the edit that ends
    /// the composition is answered with the wanted text.
    held: bool,
}

/// Label text policies that change measurement.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
struct TextPolicy {
    /// `0` means no limit.
    line_limit: u32,
    truncation: crate::protocol::Truncation,
}

/// A registered timer: its callback, and the window that was current when
/// it was registered, which is current again while it ticks (M8).
struct Timer {
    window: Option<WindowId>,
    /// Whether a reactive scope owned the timer when it was registered.
    /// A scope stops its timers when disposed; a timer with no owner (one
    /// started in a handler) stops with its window instead.
    scoped: bool,
    callback: Rc<RefCell<dyn FnMut()>>,
}

struct PendingFileDialog {
    window: WindowId,
    callback: Box<dyn FnOnce(Option<PathBuf>)>,
}

mod context;
mod events;
mod focus;
mod interaction;
mod layout_pass;
mod mount;
mod order;
mod panic;
mod props;
mod reconcile;
mod snapping;
mod windows;

pub use focus::FocusHandle;
pub use panic::PanicPolicy;
pub use windows::{
    on_close_requested, open_window, quit, quit_on_last_window_closed, try_open_window,
    CloseDecision, OpenWindowError, WindowHandle,
};

pub use crate::timer::try_interval;
use context::CURRENT_CORE;
pub(crate) use context::{
    current_appearance, current_window_appearance_setter, current_window_size, register_timer,
    request_file_dialog, set_current_window_appearance, TimerRegistration,
};
pub use context::{
    try_open_file_dialog, try_save_file_dialog, try_set_window_appearance, ContextError, TimerError,
};
use layout_pass::relayout_if_dirty;

/// The platform-agnostic UI engine a backend drives. Cheap to clone.
#[derive(Clone)]
pub struct UiCore {
    inner: Rc<RefCell<CoreInner>>,
    app: Rc<App>,
}

impl UiCore {
    pub fn new(app: App) -> Self {
        let app = Rc::new(app);
        UiCore {
            inner: Rc::new(RefCell::new(CoreInner {
                taffy: {
                    // The layout pass snaps edges to device pixels itself,
                    // at each window's scale, so taffy must not pre-round
                    // to whole points.
                    let mut taffy = taffy::TaffyTree::new();
                    taffy.disable_rounding();
                    taffy
                },
                nodes: SlotMap::with_key(),
                widget_lookup: HashMap::new(),
                handlers: HashMap::new(),
                windows: Vec::new(),
                mutations: Vec::new(),
                pending_creates: HashMap::new(),
                layout_dirty: false,
                measurer: Rc::new(HeuristicMeasurer),
                metrics: Rc::new(DefaultMetrics),
                next_widget: 1,
                next_timer: 1,
                timers: HashMap::new(),
                next_file_dialog: 1,
                file_dialogs: HashMap::new(),
                native_text: HashMap::new(),
                frames: HashMap::new(),
                scroll_content: HashMap::new(),
                quitting: false,
                capabilities: Capabilities::default(),
                smoke_timer: None,
                smoke_armed_at: None,
                hidden_applied: HashMap::new(),
                text_policies: HashMap::new(),
                pending_focus: Vec::new(),
                focused: None,
                focus_handles: HashMap::new(),
                composition: HashMap::new(),
                wanted_text: HashMap::new(),
                app: Rc::downgrade(&app),
                next_window: 1,
                pending_closes: Vec::new(),
                quit_on_last_window_closed: true,
                next_close_handler: 1,
                panic_policy: PanicPolicy::default(),
                panic: None,
            })),
            app,
        }
    }

    /// Install the backend's text measurer. Call before [`UiCore::init`].
    pub fn set_measurer(&self, measurer: impl TextMeasurer + 'static) {
        self.inner.borrow_mut().measurer = Rc::new(measurer);
    }

    /// Install the backend's platform metrics (control sizes, body font,
    /// system colours). Call before [`UiCore::init`]. Until a backend calls
    /// this, layout uses [`DefaultMetrics`].
    pub fn set_metrics(&self, metrics: impl PlatformMetrics + 'static) {
        self.inner.borrow_mut().metrics = Rc::new(metrics);
    }

    /// Declare what the backend supports. Call before [`UiCore::init`].
    /// Until a backend calls this, every capability reads as unsupported.
    pub fn set_capabilities(&self, capabilities: Capabilities) {
        self.inner.borrow_mut().capabilities = capabilities;
    }

    /// The capabilities the backend declared with
    /// [`UiCore::set_capabilities`].
    pub fn capabilities(&self) -> Capabilities {
        self.inner.borrow().capabilities
    }

    /// Build all windows and their initial widget trees. Returns the initial
    /// mutation batch (window creations, widget creations, first layout).
    pub fn init(&self) -> Vec<Mutation> {
        self.contain(|| self.init_windows())
    }

    fn init_windows(&self) -> Vec<Mutation> {
        let app = self.app.clone();
        for spec in &app.windows {
            self.build_window(spec);
        }
        if let Some(ms) = smoke_ms_from_env() {
            self.arm_smoke_timer(ms);
        }
        self.finish()
    }

    /// Drain the mutations caused by signal writes made outside
    /// [`UiCore::handle_event`] (from a callback the app owns, or a test),
    /// after relayout. Returns nothing once the core is quitting.
    pub fn flush(&self) -> Vec<Mutation> {
        self.contain(|| {
            if self.inner.borrow().quitting {
                return Vec::new();
            }
            self.finish()
        })
    }

    /// Relayout if needed and drain pending mutations.
    fn finish(&self) -> Vec<Mutation> {
        self.close_pending_windows();
        relayout_if_dirty(&self.inner);
        let mut inner = self.inner.borrow_mut();
        // Focus requests go last, after the frames that place their targets.
        let focus = std::mem::take(&mut inner.pending_focus);
        for id in focus {
            if inner.widget_lookup.contains_key(&id) {
                inner.mutations.push(Mutation::Focus { id });
            }
        }
        let mut out = std::mem::take(&mut inner.mutations);
        inner.pending_creates.clear();
        if inner.quitting {
            out.push(Mutation::Quit);
        }
        out
    }
}

/// The platform metrics of the core that is building a window or handling
/// an event on this thread, if any. `None` while that core is mutably
/// borrowed, which callers treat like "no core".
pub(crate) fn current_metrics() -> Option<Rc<dyn PlatformMetrics>> {
    let core = CURRENT_CORE.with(|slot| slot.borrow().clone())?.upgrade()?;
    let metrics = core.try_borrow().ok()?.metrics.clone();
    Some(metrics)
}

/// Environment variable that turns on the smoke hook: after `init`, the core
/// arms a timer for this many milliseconds whose tick closes every window,
/// so a native run exits cleanly through `Quit`. Used by CI smoke jobs.
pub const SMOKE_ENV: &str = "ALUMINIUM_SMOKE_MS";

/// When the smoke timer fires, the core writes one line to stderr,
/// `ALUMINIUM_SMOKE_ELAPSED_MS=<n>`: the whole milliseconds from arming the
/// timer (during `init`) to the tick that closes every window. It
/// acknowledges that the backend's event loop really ran the timer, and for
/// how long, measured in the process; CI's smoke runner requires it.
pub const SMOKE_ELAPSED: &str = "ALUMINIUM_SMOKE_ELAPSED_MS";

/// Largest delay [`SMOKE_ENV`] accepts: Win32's `USER_TIMER_MAXIMUM`
/// (about 24.8 days), the smallest timer limit of the native backends. A
/// larger value would not fit the native timer, so it is rejected rather than
/// truncated into a much shorter (or zero) interval.
pub const SMOKE_MAX_MS: u64 = 0x7FFF_FFFF;

fn smoke_ms_from_env() -> Option<u64> {
    let raw = std::env::var(SMOKE_ENV).ok()?;
    match raw.trim().parse::<u64>() {
        Ok(ms) if (1..=SMOKE_MAX_MS).contains(&ms) => Some(ms),
        _ => {
            eprintln!(
                "aluminium: ignoring {SMOKE_ENV}={raw:?}; expected milliseconds from 1 to {SMOKE_MAX_MS}"
            );
            None
        }
    }
}

impl UiCore {
    /// Start the smoke-hook timer (see [`SMOKE_ENV`]).
    fn arm_smoke_timer(&self, ms: u64) {
        let mut inner = self.inner.borrow_mut();
        let id = inner.next_timer;
        inner.next_timer += 1;
        inner.smoke_timer = Some(id);
        inner.smoke_armed_at = Some(std::time::Instant::now());
        inner.mutations.push(Mutation::StartTimer { id, ms });
    }
}

#[cfg(test)]
mod tests;
