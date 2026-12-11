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
use crate::layout::{self, MeasureCtx};
use crate::metrics::{DefaultMetrics, PlatformMetrics};
use crate::protocol::{
    Appearance, Capabilities, HeuristicMeasurer, Mutation, NativeParent, Prop, Rect, Size,
    TextMeasurer, WidgetId, WindowId,
};
use crate::reactive::{create_scope, run_in_scope, Scope, Signal};
use crate::style::Style;
use crate::view::{ElementKind, Handlers};
use slotmap::{new_key_type, SlotMap};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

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
    timers: HashMap<u64, Rc<RefCell<dyn FnMut()>>>,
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
    /// Menus, alerts, the environment and animation (WS-1 Phase C); the
    /// logic lives in `view::presentation`.
    presentation: crate::view::presentation::PresentationState,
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

struct PendingFileDialog {
    window: WindowId,
    /// Receives every chosen path (empty when cancelled).
    callback: Box<dyn FnOnce(Vec<PathBuf>)>,
}

mod context;
mod events;
mod focus;
mod interaction;
mod layout_pass;
mod mount;
mod order;
mod props;
mod reconcile;
mod snapping;

pub use focus::FocusHandle;

/// Steps the frame-snapping contact search has taken on this thread. Not
/// part of the API: complexity tests compare it at two tree sizes instead of
/// timing the layout pass.
#[cfg(test)]
pub(crate) fn __snapping_operations() -> u64 {
    snapping::operation_count()
}

pub(crate) use context::{
    current_appearance, current_window_appearance_setter, current_window_size, register_timer,
    request_file_dialog, set_current_window_appearance, with_current_host, TimerRegistration,
};
use context::{CurrentWindowGuard, CURRENT_APPEARANCE, CURRENT_CORE, CURRENT_WINDOW};
use layout_pass::relayout_if_dirty;
use mount::mount_view;

/// The platform-agnostic UI engine a backend drives. Cheap to clone.
#[derive(Clone)]
pub struct UiCore {
    inner: Rc<RefCell<CoreInner>>,
    app: Rc<App>,
}

impl UiCore {
    pub fn new(app: App) -> Self {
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
                presentation: Default::default(),
            })),
            app: Rc::new(app),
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
        let _dispatch = self.inner.borrow_mut().presentation.enter_dispatch();
        crate::view::presentation::init_app(&mut *self.inner.borrow_mut());
        for (i, spec) in self.app.windows.iter().enumerate() {
            let window = WindowId(i as u32 + 1);
            let root_style = Style::default();
            let root_key = {
                let mut inner = self.inner.borrow_mut();
                inner.mutations.push(Mutation::CreateWindow {
                    window,
                    title: spec.title.clone(),
                    width: spec.width,
                    height: spec.height,
                    min_width: spec.min_width,
                    min_height: spec.min_height,
                    titlebar_transparent: spec.titlebar_transparent,
                    background: spec.background,
                    movable_by_background: spec.movable_by_background,
                    appearance: spec.appearance,
                });
                let root_taffy_style =
                    layout::to_taffy(ElementKind::Column, &root_style, &*inner.metrics);
                let taffy_root = inner
                    .taffy
                    .new_leaf(root_taffy_style)
                    .expect("taffy new_leaf");
                inner.nodes.insert(LNode {
                    parent: None,
                    children: Vec::new(),
                    taffy: taffy_root,
                    kind: ElementKind::Column,
                    widget: None,
                    native_parent: NativeParent::Window(window),
                    window,
                    dyn_scope: None,
                    host_role: HostRole::None,
                    relax_min_height: true,
                    applied_props: Vec::new(),
                    hidden: false,
                })
            };
            // The window scope owns everything created while building this
            // window's UI, including the size signal. Register the window
            // state BEFORE mounting: `Dyn` effects run during the mount and
            // may look the window up (e.g. `use_breakpoint`).
            let (scope, (size_signal, appearance_signal)) = create_scope(|| {
                (
                    crate::reactive::signal(Size::new(spec.width, spec.height)),
                    crate::reactive::signal(Appearance::Light),
                )
            });
            {
                let mut inner = self.inner.borrow_mut();
                inner.windows.push(WindowState {
                    id: window,
                    root: root_key,
                    size: (spec.width, spec.height),
                    last_layout_size: None,
                    size_signal,
                    appearance_signal,
                    scope,
                    open: true,
                    scale: 1.0,
                });
                inner.layout_dirty = true;
            }
            let builder = spec.builder.clone();
            let rc = self.inner.clone();
            run_in_scope(scope, || {
                let _current_window = CurrentWindowGuard::enter(Some(window));
                CURRENT_WINDOW.with(|w| *w.borrow_mut() = Some(size_signal));
                CURRENT_APPEARANCE.with(|w| *w.borrow_mut() = Some(appearance_signal));
                CURRENT_CORE.with(|w| *w.borrow_mut() = Some(Rc::downgrade(&self.inner)));
                crate::theme::provide_app_theme(&self.app);
                let view = builder();
                mount_view(&rc, view, root_key);
                CURRENT_WINDOW.with(|w| *w.borrow_mut() = None);
                CURRENT_APPEARANCE.with(|w| *w.borrow_mut() = None);
                CURRENT_CORE.with(|w| *w.borrow_mut() = None);
            });
        }
        if let Some(builder) = self.app.menu_bar.clone() {
            crate::view::presentation::install_menu_bar(context::host_handle(&self.inner), builder);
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
        context::release_parked(&self.inner);
        if self.inner.borrow().quitting {
            return Vec::new();
        }
        let _dispatch = self.inner.borrow_mut().presentation.enter_dispatch();
        self.finish()
    }

    /// Completions the core owes the app (requests the backend cannot
    /// answer), each in its window, once the outermost entry point is
    /// finishing; never inside a nested dispatch.
    fn run_owed_completions(&self) {
        if !self.inner.borrow().presentation.is_outermost_dispatch() {
            return;
        }
        let _current_core = context::CurrentCoreGuard::enter(&self.inner);
        loop {
            // Its own statement: the core is released before the callback.
            let next = crate::view::presentation::take_next_deferred(&mut *self.inner.borrow_mut());
            context::release_parked(&self.inner);
            let Some((window, complete)) = next else {
                break;
            };
            let _current_window = CurrentWindowGuard::enter(Some(window));
            crate::reactive::batch(complete);
        }
    }

    /// Relayout if needed and drain pending mutations.
    fn finish(&self) -> Vec<Mutation> {
        self.run_owed_completions();
        context::release_parked(&self.inner);
        relayout_if_dirty(&self.inner);
        let mut inner = self.inner.borrow_mut();
        // Focus requests go last, after the frames that place their targets.
        let focus = std::mem::take(&mut inner.pending_focus);
        for id in focus {
            if inner.widget_lookup.contains_key(&id) {
                inner.mutations.push(Mutation::Focus { id });
            }
        }
        // The batch's animation, if any, covers the whole batch.
        if let Some(animation) = inner.presentation.take_batch_animation() {
            if !inner.mutations.is_empty() {
                let transaction = crate::view::presentation::transaction(animation);
                inner.mutations.insert(0, transaction);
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
