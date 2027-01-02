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
use crate::metrics::PlatformMetrics;
use crate::protocol::{
    Appearance, Capabilities, Mutation, NativeParent, Size, TextMeasurer, WidgetId, WindowId,
};
use crate::reactive::{dispose_scope, Scope, Signal};
use crate::view::Handlers;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};

#[path = "../tree/mod.rs"]
pub mod tree;

#[path = "../handle.rs"]
pub mod handle;

pub use focus_ring::{RingPlace, SurfaceCounts};
pub use handle::{spawn_local, SetterError, SignalSetter, SpawnError, UiClosed, UiHandle};
use tree::{AppEvent, NodeId, Tree};

/// What a builder-layer node hosts. Reconciliation must never pair a plain
/// `Column` element with a `Dyn`/keyed host (all three are virtual
/// columns): a host's children belong to its rebuild effect, not to the
/// surrounding element tree.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HostRole {
    /// A regular element node.
    None,
    /// Virtual container owned by a `Dyn` rebuild effect.
    Dyn,
    /// Virtual container owned by a keyed-list effect.
    Keyed,
    /// A composite node (an ops client's), whose expansion belongs to its
    /// rebuild effect (`tree::composite`).
    Composite,
}

/// Builder-layer state of a `Dyn` or keyed host node. The tree knows
/// nothing of hosts; the builder keeps this beside it, by node id.
struct Host {
    role: HostRole,
    /// The reactive scope owning the host's current subtree.
    scope: Option<Scope>,
    /// Wakes the host's rebuild effect, which ran while the host was in no
    /// window and built nothing: written once it is in one again.
    wake: Option<Signal<u64>>,
}

/// The builder layer's state for one of its windows. Geometry (size,
/// scale) lives in the tree.
struct WindowState {
    id: WindowId,
    root: NodeId,
    size_signal: Signal<Size>,
    appearance_signal: Signal<Appearance>,
    scope: Scope,
    /// Cleared when the window starts closing.
    open: bool,
    /// Consulted when the user asks to close the window (see
    /// `on_close_requested`), with the registration that installed it.
    close_handler: Option<(u64, Rc<dyn Fn() -> CloseDecision>)>,
    /// `Theme::system` for the core's metrics, provided as the window's
    /// theme when the app sets none, and replaced when the metrics change.
    system_theme: Option<Signal<crate::theme::Theme>>,
    /// The window's own title: the app's, from its spec or
    /// [`WindowHandle::set_title`].
    title: String,
    /// Titles claimed by the content shown (a page's title where the idiom
    /// puts it in the title bar), each with its claimant; the last one is
    /// the window's, ahead of its own.
    title_claims: Vec<(u64, String)>,
    /// The title last sent to the backend.
    shown_title: String,
}

pub(crate) struct CoreInner {
    /// The node tree, layout and native emission. The builder layer below
    /// is its client.
    tree: Tree,
    /// The platform whose keyboard receives the app's input
    /// ([`UiCore::set_keyboard_platform`]); `None`: the host's.
    keyboard_platform: Option<crate::theme::Platform>,
    /// Builder-layer hosts (`Dyn`, keyed lists), by node.
    hosts: HashMap<NodeId, Host>,
    /// Where a mounted view said it is among its siblings
    /// ([`View::key`](crate::view::View::key)), by its node.
    places: tree::store::ByNode<Rc<crate::view::Place>>,
    /// The control that a node is, for one whose tier was resolved as it was
    /// mounted: the node may be a composition, or a rebuild host if the tier
    /// follows the theme.
    controls: HashMap<NodeId, crate::view::ElementKind>,
    /// The keys of each keyed list's rows, as its driver has them.
    list_keys: HashMap<NodeId, Rc<dyn std::any::Any>>,
    /// Nodes that publish the width layout gave them
    /// ([`Interaction::shown_width`](crate::view::Interaction)).
    shown_widths: Vec<(NodeId, crate::reactive::Signal<f32>)>,
    /// The layout (`Tree::layouts`) the widths above were last settled
    /// against.
    widths_settled_at: Option<u64>,
    /// The next builder-layer node id (in the reserved range).
    next_node: u64,
    handlers: HashMap<WidgetId, Handlers>,
    /// The press going on in a press area (`press.rs`).
    press: Option<press::Held>,
    /// What assistive technology asks for (`assist.rs`).
    assist: assist::Assist,
    windows: Vec<WindowState>,
    timers: HashMap<u64, Timer>,
    next_file_dialog: u64,
    downloads: downloads::Downloads,
    file_dialogs: HashMap<u64, PendingFileDialog>,
    /// Running, quitting, or ended; see [`Lifecycle`].
    lifecycle: Lifecycle,
    capabilities: Capabilities,
    /// The timer armed by `ALUMINIUM_SMOKE_MS`, whose tick closes every
    /// window.
    smoke_timer: Option<u64>,
    /// When the smoke timer was armed, for the tick's acknowledgment line.
    smoke_armed_at: Option<std::time::Instant>,
    /// Focus handles bound to mounted widgets, unbound on unmount.
    focus_handles: HashMap<WidgetId, FocusHandle>,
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
    /// [`request_quit`] was called: ask every window to close, then quit,
    /// when the current batch finishes (WS-1 Phase D).
    quit_request_pending: bool,
    /// A quit waiting for the ops client's windows to answer their close
    /// requests (see `quit_requested`).
    client_quit: Option<ClientQuit>,
    /// Quit when the last open window closes (the default).
    quit_on_last_window_closed: bool,
    /// Counter for close-handler registrations.
    next_close_handler: u64,
    /// Events for the ops client (see `handle.rs`), until delivered.
    /// See [`PanicPolicy`].
    panic_policy: PanicPolicy,
    /// The message of the panic that stopped the core, until taken.
    panic: Option<String>,
    /// The queue [`UiHandle`]s post to.
    shared: std::sync::Arc<handle::Shared>,
    /// Local tasks (see [`spawn_local`]), by id.
    tasks: HashMap<u64, handle::TaskSlot>,
    next_task: u64,
    /// Events for the ops client, held until the batch finishes.
    app_events: Vec<AppEvent>,
    /// The ops client's named batches ([`Op::Batch`](tree::Op::Batch)).
    batches: batches::Batches,
    /// Where finished batches' app events go; `None` keeps them for
    /// [`UiCore::take_app_events`].
    app_event_sink: Option<AppEventSink>,
    /// Menus, alerts, the environment and animation (WS-1 Phase C); the
    /// logic lives in `view::presentation`.
    presentation: crate::view::presentation::PresentationState,
    /// Whether the last `KeyDown` the core handled was consumed by its
    /// handler ([`UiCore::key_consumed`]).
    key_consumed: bool,
    /// Composites, op themes and adopted nodes (WS-3 Phase B).
    composite: tree::composite::host::HostState,
    /// The components that own wave 6 widgets (W6-A2).
    owners: events::WidgetOwners,
    /// The app shell an ops client set with the wave 6 ops (W6-A2).
    shell_ops: shell_ops::ShellOps,
}

impl CoreInner {
    /// A fresh node id for the builder layer.
    fn alloc_node(&mut self) -> NodeId {
        let id = NodeId(self.next_node);
        self.next_node += 1;
        id
    }

    /// Forget builder-layer state for nodes and widgets the tree removed
    /// or detached. Slotted nodes whose composite is gone are removed for
    /// good, and so are the slots of removed composites.
    fn forget(&mut self, removed: tree::store::Removed) {
        let mut queue = vec![removed];
        while let Some(removed) = queue.pop() {
            let lost = tree::composite::host::orphans_without_owner(self, &removed);
            let mut doomed = Vec::new();
            for node in &removed.nodes {
                for callback in self.composite.forget_stale(*node) {
                    // No row will name it any more.
                    drop(self.shell_ops.registration(callback));
                }
                doomed.extend(self.composite.forget_node(*node));
                doomed.extend(self.shell_ops.forget_node(*node));
            }
            doomed.extend(lost);
            for (node, widget) in &removed.detached {
                self.forget_downloads(*widget);
                self.disown(*widget);
                let handlers = self.handlers.remove(widget);
                let focus = self.focus_handles.remove(widget);
                if let Some(handle) = &focus {
                    let timer = focus::unbind(handle, *widget, self);
                    self.stop_timer(timer);
                }
                self.composite.park(*node, handlers, focus);
            }
            self.forget_widgets(removed);
            for node in doomed {
                if let Ok(key) = self.tree.key(node) {
                    self.tree.nodes[key].slot_owner = None;
                    queue.push(self.tree.remove(key));
                }
            }
        }
    }

    /// `window` closed: its file dialogs' callbacks are dropped once the
    /// core is released.
    pub(crate) fn park_file_dialogs(&mut self, window: WindowId) {
        let dialogs: Vec<_> = self
            .file_dialogs
            .extract_if(|_, dialog| dialog.window == window)
            .collect();
        self.presentation.park(dialogs);
    }

    /// Native widget `id` is gone: so are the component that owned it (W6-C)
    /// and what watched its frame (W6-D). A node attached again registers
    /// both for its new widget.
    fn disown(&mut self, id: WidgetId) {
        let owner = self.owners.own(id, None);
        self.presentation.park(owner);
        let observer = self.tree.frame_observers.remove(&id);
        self.presentation.park(observer);
    }

    fn forget_widgets(&mut self, removed: tree::store::Removed) {
        for node in removed.nodes {
            self.hosts.remove(&node);
            self.places.remove(&node);
            self.controls.remove(&node);
            let keys = self.list_keys.remove(&node);
            self.presentation.park(keys);
        }
        for id in removed.widgets {
            // App closures (and what they capture) are dropped once the
            // core is released: their `Drop` may touch the UI.
            self.forget_downloads(id);
            let handlers = self.handlers.remove(&id);
            self.presentation.park(handlers);
            self.disown(id);
            if let Some(handle) = self.focus_handles.remove(&id) {
                let timer = focus::unbind(&handle, id, self);
                self.stop_timer(timer);
            }
        }
    }
}

impl CoreInner {
    /// Stop a timer whose owner went with a widget, while the core is
    /// borrowed (see [`MountObserver::unmounted`]).
    fn stop_timer(&mut self, id: Option<u64>) {
        if let Some((id, timer)) = id.and_then(|id| Some((id, self.timers.remove(&id)?))) {
            self.presentation.park(timer);
            self.tree.mutations.push(Mutation::StopTimer { id });
        }
    }
}

/// Where a core is in its life. Every state but `Running` is terminal:
/// new work is refused (`open_window`, `spawn_local`, `apply_ops`, posts
/// through a `UiHandle`, timers) and every `WindowHandle` reports closed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Lifecycle {
    Running,
    /// The app asked to quit (`quit()`, or the last window closed under
    /// the policy); the batch in progress ends with `Quit`, then the core
    /// tears down.
    Quitting,
    /// Teardown has begun: `Quit` was sent, a panic was contained, or the
    /// last `UiCore` clone dropped. Later calls return nothing.
    Ended,
}

impl CoreInner {
    /// Whether the core still accepts new work.
    fn running(&self) -> bool {
        self.lifecycle == Lifecycle::Running
    }

    /// Ask to quit when the current batch ends. Posts are refused from now
    /// on; what is queued is dropped at teardown.
    fn request_quit(&mut self) {
        if self.lifecycle == Lifecycle::Running {
            self.lifecycle = Lifecycle::Quitting;
            self.shared.refuse_posts();
        }
    }
}

/// A quit asked of the ops client's windows: it happens once every one of
/// them has closed, and is refused if one is still open once the client's
/// answers have run.
struct ClientQuit {
    /// The client windows asked to close.
    waiting: Vec<WindowId>,
    /// Their `CloseRequested` events have gone to the client, so the next
    /// drain runs its answers.
    delivered: bool,
}

impl CoreInner {
    /// Settle a pending client quit after the client's ops ran: quit once
    /// every asked window has closed; with `final_answer`, a window still
    /// open refuses it.
    fn settle_client_quit(&mut self, final_answer: bool) {
        let Some(pending) = &mut self.client_quit else {
            return;
        };
        let tree = &self.tree;
        pending.waiting.retain(|w| tree.window(*w).is_some());
        if pending.waiting.is_empty() {
            self.client_quit = None;
            self.request_quit();
        } else if final_answer && pending.delivered {
            self.client_quit = None;
        }
    }
}

/// A registered timer: its callback, and the window that was current when
/// it was registered, which is current again while it ticks (M8).
struct Timer {
    window: Option<WindowId>,
    /// Whether a reactive scope owned the timer when it was registered.
    /// A scope stops its timers when disposed; a timer with no owner (one
    /// started in a handler) stops with its window instead.
    scoped: bool,
    /// Whether idle detection ignores the timer: see
    /// [`IntervalHandle::set_background`](crate::timer::IntervalHandle::set_background).
    background: bool,
    callback: Rc<RefCell<dyn FnMut()>>,
}

struct PendingFileDialog {
    window: WindowId,
    /// Receives every chosen path (empty when cancelled).
    callback: Box<dyn FnOnce(Vec<PathBuf>)>,
}

mod assist;
mod batches;
mod client;
mod context;
pub mod downloads;
mod events;
mod focus;
mod focus_ring;
pub(crate) mod held;
mod interaction;
mod matching;
pub(crate) mod modal_focus;
pub(crate) mod mount;
pub(crate) mod overlay;
mod panic;
mod press;
mod props;
mod reconcile;
pub(crate) mod shell_ops;
pub(crate) use shell_ops::client_window_shell;
#[cfg(test)]
pub(crate) use shell_ops::window_shell;
mod theme_at;
mod windows;

pub(crate) use assist::press_after_focus;
pub use events::{OwnerReply, WidgetOwner};
pub use focus::FocusHandle;
pub(crate) use focus::{FocusMark, MountObserver, WeakFocusHandle};
pub use panic::PanicPolicy;
pub use windows::{
    on_close_requested, open_window, quit, quit_on_last_window_closed, request_quit,
    try_open_window, CloseDecision, OpenWindowError, WindowHandle,
};

pub use crate::timer::try_interval;
use context::CURRENT_CORE;
pub(crate) use context::{
    after_batch, core_context, current_appearance, current_measurer,
    current_window_appearance_setter, current_window_size, hold_anchor, register_timer,
    request_file_dialog, set_current_window_appearance, with_current_host, TimerRegistration,
};
pub(crate) use reconcile::reused_editor_text;

/// Steps the frame-snapping contact search has taken on this thread. Not
/// part of the API: complexity tests compare it at two tree sizes instead of
/// timing the layout pass.
#[cfg(test)]
pub(crate) fn __snapping_operations() -> u64 {
    tree::snapping::operation_count()
}
pub use context::{
    try_open_file_dialog, try_save_file_dialog, try_set_window_appearance, try_use_appearance,
    try_use_appearance_setter, try_use_window_size, ui_handle, ContextError, TimerError,
};
use std::any::Any;
use std::panic::{catch_unwind, AssertUnwindSafe};

type AppEventSink = Rc<RefCell<dyn FnMut(Vec<AppEvent>)>>;

/// The platform-agnostic UI engine a backend drives. Cheap to clone.
#[derive(Clone)]
pub struct UiCore {
    /// Closes the handle queue and tears the core down when the last clone
    /// drops (effects may keep `inner` alive past that). First, so it drops
    /// while `inner` and `app` are still alive.
    _queue: Rc<client::QueueOwner>,
    inner: Rc<RefCell<CoreInner>>,
    app: Rc<App>,
    /// The native row step's dispatcher (`rows/step.rs`), outside `inner`
    /// so a request made while it runs needs no borrow.
    row_step: Rc<crate::rows::RowStep>,
    /// The count that `inner` keeps, outside it, so that reading it needs no
    /// borrow (`focus_ring.rs`).
    surfaces: Rc<Cell<SurfaceCounts>>,
}

impl UiCore {
    pub fn new(app: App) -> Self {
        let app = Rc::new(app);
        let shared = handle::Shared::new();
        let inner = Rc::new(RefCell::new(CoreInner {
            tree: Tree::new(),
            keyboard_platform: None,
            hosts: HashMap::new(),
            places: tree::store::ByNode::default(),
            controls: HashMap::new(),
            list_keys: HashMap::new(),
            next_node: NodeId::RESERVED,
            handlers: HashMap::new(),
            press: None,
            assist: Default::default(),
            windows: Vec::new(),
            timers: HashMap::new(),
            next_file_dialog: 1,
            downloads: Default::default(),
            file_dialogs: HashMap::new(),
            lifecycle: Lifecycle::Running,
            capabilities: Capabilities::default(),
            smoke_timer: None,
            smoke_armed_at: None,
            focus_handles: HashMap::new(),
            app: Rc::downgrade(&app),
            next_window: 1,
            pending_closes: Vec::new(),
            quit_request_pending: false,
            shown_widths: Vec::new(),
            widths_settled_at: None,
            client_quit: None,
            quit_on_last_window_closed: !app.keep_running_without_windows,
            next_close_handler: 1,
            panic_policy: PanicPolicy::default(),
            panic: None,
            shared: shared.clone(),
            tasks: HashMap::new(),
            next_task: 1,
            app_events: Vec::new(),
            batches: batches::Batches::default(),
            app_event_sink: None,
            presentation: Default::default(),
            key_consumed: false,
            composite: Default::default(),
            owners: Default::default(),
            shell_ops: Default::default(),
        }));
        let surfaces = inner.borrow().presentation.chrome.surfaces.clone();
        let core = UiCore {
            _queue: Rc::new(client::QueueOwner {
                shared,
                inner: Rc::downgrade(&inner),
            }),
            inner,
            app,
            row_step: Rc::default(),
            surfaces,
        };
        if cfg!(debug_assertions) {
            crate::headless::detached::trace_core(&core);
        }
        core
    }

    /// Install the backend's text measurer. Call before [`UiCore::init`].
    pub fn set_measurer(&self, measurer: impl TextMeasurer + 'static) {
        let mut inner = self.inner.borrow_mut();
        inner.tree.measurer = Rc::new(measurer);
        // Nodes an ops client prepared before the backend took over keep
        // the old measurer's scroll gutter until re-derived.
        inner.tree.refresh_metrics();
    }

    /// Install the backend's answers about its native widgets (how far
    /// each scroll view is scrolled), so an overlay anchored inside a
    /// scrolled view opens at the anchor's on-screen box. Without it the
    /// core takes every scroll view as scrolled to the top.
    pub fn set_native_geometry(&self, geometry: impl crate::protocol::NativeGeometry + 'static) {
        self.inner.borrow_mut().tree.geometry = Some(Rc::new(geometry));
    }

    /// The number input `id` on screen needs `width` points for its text and
    /// both its buttons, as the backend measured that very control: with its
    /// range, digits, font and the app's stylesheet. Layout uses it for this
    /// one instead of the metrics' minimum, which is one for all. The next
    /// [`UiCore::flush`] moves what changed. Ids the core does not know, or
    /// that are no number input, are ignored.
    pub fn set_number_input_min_width(&self, id: WidgetId, width: f32) {
        let mut inner = self.inner.borrow_mut();
        inner.tree.set_measured_min_width(id, width.max(0.0));
    }

    /// Install the backend's platform metrics (control sizes, body font,
    /// system colours). Until a backend calls this, layout uses
    /// [`DefaultMetrics`](crate::metrics::DefaultMetrics). Nodes that exist
    /// already (an ops client's first batch, or a running UI after `init`,
    /// on a theme change) are re-derived: the next flush re-lays out every
    /// window and moves what changed with `SetFrame` only.
    ///
    /// Callable at any time, also after `init` (the platform's text size,
    /// density or contrast changed): every window is measured again and,
    /// for an app that sets no theme of its own, the system theme the
    /// windows read ([`Theme::system`](crate::theme::Theme::system)) is
    /// rebuilt for the new platform and layout metrics, so token spacing
    /// and themed sizes follow. Effects that read the theme run now; the
    /// resulting `SetProp` and `SetFrame` mutations are returned by the
    /// next [`UiCore::flush`] (or the next event's batch). Nothing is
    /// created or destroyed unless app code rebuilds on the theme.
    pub fn set_metrics(&self, metrics: impl PlatformMetrics + 'static) {
        let themes = {
            let mut inner = self.inner.borrow_mut();
            inner.tree.metrics = Rc::new(metrics);
            inner.tree.refresh_metrics();
            let theme = system_theme(&*inner.tree.metrics);
            inner
                .windows
                .iter()
                .filter(|w| w.open)
                .filter_map(|w| w.system_theme)
                // And what the ops client built.
                .chain(inner.composite.system_themes())
                .filter(|signal| signal.with_untracked(|old| *old != theme))
                .map(|signal| (signal, theme.clone()))
                .collect::<Vec<_>>()
        };
        // Effects that read the theme run with this core current, as in an
        // event, and release the core before running.
        let _current_core = context::CurrentCoreGuard::enter(&self.inner);
        crate::view::presentation::refresh_calendar_locale();
        crate::view::presentation::metrics_changed();
        if themes.is_empty() {
            return;
        }
        crate::reactive::batch(|| {
            for (signal, theme) in themes {
                signal.set(theme);
            }
        });
    }

    /// The platform metrics the core lays out with: the backend's, from
    /// [`UiCore::set_metrics`], or
    /// [`DefaultMetrics`](crate::metrics::DefaultMetrics) until it calls it.
    pub fn metrics(&self) -> Rc<dyn PlatformMetrics> {
        self.inner.borrow().tree.metrics.clone()
    }

    /// The platform whose keyboard the app's input comes from: the
    /// backend's own. Menu role shortcuts are this platform's, and
    /// shortcuts written in the binary's convention
    /// ([`Shortcut::primary`](crate::protocol::Shortcut::primary),
    /// [`Modifiers::PRIMARY`](crate::protocol::Modifiers::PRIMARY)) are
    /// sent in it. A native backend runs on its platform and need not set
    /// it (the default is the host's); the headless reference backends set
    /// [`Platform::MacOS`](crate::theme::Platform::MacOS), so they answer
    /// the same on every host.
    ///
    /// Independent of [`UiCore::set_metrics`]: a test driver that lays out
    /// with another platform's metrics keeps its own keyboard. Set it
    /// before `init`.
    pub fn set_keyboard_platform(&self, platform: crate::theme::Platform) {
        self.inner.borrow_mut().keyboard_platform = Some(platform);
    }

    /// The platform whose keyboard conventions apply
    /// ([`UiCore::set_keyboard_platform`]; the host's until set).
    pub fn keyboard_platform(&self) -> crate::theme::Platform {
        self.inner
            .borrow()
            .keyboard_platform
            .unwrap_or_else(host_platform)
    }

    /// Whether [`UiCore::set_keyboard_platform`] was called.
    pub(crate) fn keyboard_platform_set(&self) -> bool {
        self.inner.borrow().keyboard_platform.is_some()
    }

    /// Who handles plain Return while a clickable control has focus, by
    /// the convention of the installed metrics' platform (see
    /// [`ReturnKey`](crate::theme::ReturnKey)).
    pub fn return_key(&self) -> crate::theme::ReturnKey {
        crate::theme::ReturnKey::for_platform(self.inner.borrow().tree.metrics.platform())
    }

    /// How many table cell roots are mounted (W6-C), for leak tests.
    #[doc(hidden)]
    pub fn tree_cell_roots(&self) -> usize {
        self.inner.borrow().tree.cells.len()
    }

    /// The polish tag a component gave widget `id` (`.polish_tag`), if
    /// any. Core-only metadata, for polish assertions on any backend.
    pub fn polish_tag(&self, id: WidgetId) -> Option<&'static str> {
        self.inner.borrow().handlers.get(&id)?.polish_tag
    }

    /// Which of its row's own texts the hosted label `id` is drawn as, for a
    /// backend whose platform draws a selection in a state the core does not
    /// hear of (AppKit's grey one while the window is not the key one). It
    /// gives such a label that text's colour from the [`TableLook`] for as
    /// long, and then the one the core sent last. `None` for a label that is
    /// the app's: its colour stays, whatever it is.
    ///
    /// [`TableLook`]: crate::protocol::TableLook
    pub fn row_text(&self, id: WidgetId) -> Option<crate::rows::RowText> {
        self.inner.borrow().handlers.get(&id)?.row_text()
    }

    /// Every live widget tagged `tag`, in document order.
    pub fn widgets_with_polish_tag(&self, tag: &str) -> Vec<WidgetId> {
        let order = self.document_order();
        let inner = self.inner.borrow();
        order
            .into_iter()
            .flat_map(|(_, ids)| ids)
            .filter(|id| {
                inner
                    .handlers
                    .get(id)
                    .is_some_and(|h| h.polish_tag == Some(tag))
            })
            .collect()
    }

    /// The native widgets of every open window in document order, grouped
    /// by native parent (parents with no native children are left out).
    ///
    /// The contract requires native sibling order to equal this order after
    /// every batch; the headless backend asserts it, and native test drivers
    /// can compare their own trees against it.
    pub fn document_order(&self) -> Vec<(NativeParent, Vec<WidgetId>)> {
        self.inner.borrow().tree.document_order()
    }

    /// The native parent of widget `id`, also of one hosted in a table's
    /// cell, which [`document_order`](Self::document_order) leaves out. For
    /// test drivers.
    pub fn native_parent(&self, id: WidgetId) -> Option<NativeParent> {
        self.inner.borrow().tree.native_parent(id)
    }

    /// Declare what the backend supports. Call before [`UiCore::init`].
    /// Until a backend calls this, every capability reads as unsupported.
    pub fn set_capabilities(&self, capabilities: Capabilities) {
        let changed = {
            let mut inner = self.inner.borrow_mut();
            inner.capabilities = capabilities;
            let changed = inner.tree.capabilities != capabilities;
            if changed {
                inner.tree.capabilities = capabilities;
                // Text an ops client prepared before the backend declared its
                // capabilities is re-measured as the backend will show it.
                inner.tree.refresh_metrics();
            }
            changed
        };
        // Composites an ops client prepared expand now, with these.
        tree::composite::host::ready(&self.inner, changed);
    }

    /// Whether the handler of the last [`Event::KeyDown`] the core handled
    /// consumed the key (a surface's `on_key_press` returned `true`).
    ///
    /// Read it right after delivering the `KeyDown`. A consumed key has one
    /// owner, the focused surface: the backend does nothing more with it
    /// (Space does not click the surface, Return does not fire the window's
    /// default button, Escape not its cancel button, and no key equivalent
    /// matches). See "Keyboard dispatch" in `docs/BACKEND_CONTRACT.md`.
    ///
    /// [`Event::KeyDown`]: crate::protocol::Event::KeyDown
    pub fn key_consumed(&self) -> bool {
        self.inner.borrow().key_consumed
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
        let _dispatch = self.inner.borrow_mut().presentation.enter_dispatch();
        // WS-1 D2: the core is current for all of startup (start hooks, the
        // menu bar and status items too), with no window current.
        let _current_core = context::CurrentCoreGuard::enter(&self.inner);
        let _no_window = context::CurrentWindowGuard::enter(None);
        tree::composite::host::ready(&self.inner, false);
        let app = self.app.clone();
        crate::view::presentation::init_app(&mut *self.inner.borrow_mut(), app.on_reopen.clone());
        crate::view::chrome::init_standard_menu_bar(
            &mut *self.inner.borrow_mut(),
            app.standard_menu_bar,
        );
        crate::view::chrome::init_activation_policy(
            &mut *self.inner.borrow_mut(),
            app.activation_policy,
        );
        {
            let mut inner = self.inner.borrow_mut();
            let prohibited = app.activation_policy == crate::protocol::ActivationPolicy::Prohibited;
            inner.tree.never_activated = prohibited && !inner.capabilities.activation_policy;
            inner.tree.menu_presentation = app.menu_presentation;
        }
        let app_scope = crate::view::presentation::app_scope(&mut *self.inner.borrow_mut());
        crate::app::run_start_hooks(&app, app_scope);
        for spec in &app.windows {
            self.build_window(spec);
        }
        if let Some(builder) = app.menu_bar.clone() {
            crate::view::presentation::install_menu_bar(context::host_handle(&self.inner), builder);
        }
        // What an ops client asked for before now (W6-A2): its commands,
        // toolbars and alerts.
        shell_ops::init(&self.inner);
        let app_scope = crate::view::presentation::app_scope(&mut *self.inner.borrow_mut());
        if let Some(app_scope) = app_scope {
            crate::view::chrome::install_status_items(
                context::host_handle(&self.inner),
                app_scope,
                app.status_items.clone(),
            );
        }
        if let Some(ms) = smoke_ms_from_env() {
            self.arm_smoke_timer(ms);
        }
        self.finish()
    }

    /// Drain the mutations caused by signal writes made outside
    /// [`UiCore::handle_event`] (from a callback the app owns, or a test),
    /// after relayout. Returns nothing once the core is quitting.
    ///
    /// Work posted through a [`UiHandle`] runs first, as in
    /// [`UiCore::wake`].
    pub fn flush(&self) -> Vec<Mutation> {
        self.contain(|| {
            context::release_parked(&self.inner);
            if !self.inner.borrow().running() {
                return self.quit_batch();
            }
            let _dispatch = self.inner.borrow_mut().presentation.enter_dispatch();
            self.run_abandoned_effects();
            self.drain_queue();
            self.finish()
        })
    }

    /// Effects a panic left queued (it unwound out of the flush running
    /// them, and an embedder caught it under `PanicPolicy::Unwind`) run
    /// when the core is next entered, with this core current, so their
    /// mutations join this batch (H10).
    fn run_abandoned_effects(&self) {
        let _current_core = context::CurrentCoreGuard::enter(&self.inner);
        crate::reactive::flush_pending();
    }

    /// For a call made while quitting: `[Quit]` (after what is pending) if
    /// quitting began outside a call, as [`UiCore::apply_ops`] can, and
    /// nothing once `Quit` was sent.
    fn quit_batch(&self) -> Vec<Mutation> {
        if self.inner.borrow().lifecycle == Lifecycle::Ended {
            return Vec::new();
        }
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
            let _current_window = context::CurrentWindowGuard::enter(window);
            crate::reactive::batch(complete);
        }
    }

    /// Lay out, and publish the widths that changed
    /// ([`Interaction::shown_width`](crate::view::Interaction)), until what
    /// reads them leaves the layout as it is, so the batch shows the
    /// settled state. At most [`WIDTH_PASSES`] times: content that changes
    /// the width it reads would never settle. It keeps the last width it
    /// was told until something else changes the layout.
    fn settle_widths(&self) {
        for pass in 0..=WIDTH_PASSES {
            self.settle_cells();
            let changed = {
                let mut inner = self.inner.borrow_mut();
                if inner.shown_widths.is_empty() || inner.lifecycle != Lifecycle::Running {
                    return;
                }
                inner.tree.relayout_if_dirty();
                let now = Some(inner.tree.layouts);
                if std::mem::replace(&mut inner.widths_settled_at, now) == now
                    || pass == WIDTH_PASSES
                {
                    return;
                }
                let CoreInner {
                    shown_widths, tree, ..
                } = &mut *inner;
                shown_widths.retain(|(node, _)| tree.key(*node).is_ok());
                shown_widths
                    .iter()
                    .filter_map(|&(node, signal)| Some((signal, tree.laid_out_width(node)?)))
                    .collect::<Vec<_>>()
            };
            let _current_core = context::CurrentCoreGuard::enter(&self.inner);
            let mut published = false;
            crate::reactive::batch(|| {
                for (signal, width) in changed {
                    // A disposed pane's signal has nothing left to tell.
                    if signal
                        .try_get()
                        .is_some_and(|told| (told - width).abs() > 0.01)
                    {
                        published = true;
                        let _ = signal.try_set(width);
                    }
                }
            });
            context::release_parked(&self.inner);
            if !published {
                return;
            }
        }
    }

    /// Have the owner of each table cell whose content changed measure it
    /// again, so its row fits it before anything is laid out. A cell in a
    /// table in a cell takes a pass for each table round it.
    fn settle_cells(&self) {
        for _ in 0..=WIDTH_PASSES {
            let mut changed: Vec<(Rc<dyn events::WidgetOwner>, _, Vec<_>)> = vec![];
            {
                let mut inner = self.inner.borrow_mut();
                if inner.lifecycle != Lifecycle::Running {
                    return;
                }
                for cell in inner.tree.changed_cells() {
                    match changed
                        .iter_mut()
                        .find(|(_, table, _)| *table == cell.table)
                    {
                        Some((.., cells)) => cells.push(cell),
                        None => {
                            if let Some(owner) = inner.owners.owner(cell.table) {
                                changed.push((owner, cell.table, vec![cell]));
                            }
                        }
                    }
                }
            }
            if changed.is_empty() {
                return;
            }
            let _current_core = context::CurrentCoreGuard::enter(&self.inner);
            for (owner, _, cells) in &changed {
                owner.hosted_changed(cells);
            }
            context::release_parked(&self.inner);
        }
    }

    /// Relayout if needed and drain pending mutations.
    fn finish(&self) -> Vec<Mutation> {
        self.settle_widths();
        loop {
            self.run_owed_completions();
            // Again for what the completions changed.
            self.settle_widths();
            if !overlay::close_unanchored(&self.inner) {
                break;
            }
        }
        self.close_pending_windows();
        let quit_requested = std::mem::take(&mut self.inner.borrow_mut().quit_request_pending);
        if quit_requested && self.inner.borrow().running() {
            self.quit_requested();
        }
        context::release_parked(&self.inner);
        self.settle_focus();
        downloads::drain(&self.inner);
        let mut inner = self.inner.borrow_mut();
        modal_focus::drop_unreachable(&mut inner);
        assist::dialog_came(&mut inner);
        let mut out = inner.tree.finish();
        inner.download_batch(&self.inner, &mut out);
        inner.presentation.chrome.batches += 1;
        // The batch's animation, if any, covers the whole batch.
        if let Some(animation) = inner.presentation.take_batch_animation() {
            if !out.is_empty() {
                out.insert(0, crate::view::presentation::transaction(animation));
            }
        }
        let quitting = inner.lifecycle == Lifecycle::Quitting;
        if quitting {
            out.push(Mutation::Quit);
        }
        if let Some(pending) = &mut inner.client_quit {
            pending.delivered = true;
        }
        drop(inner);
        // The teardown answers the requests still open; the client hears
        // those with the rest of the last batch, while its sink is there.
        let panicked = match quitting {
            true => self.dispose_after_quit(),
            false => None,
        };
        self.deliver_app_events();
        if let Some(payload) = panicked {
            std::panic::resume_unwind(payload);
        }
        out
    }

    /// The app has quit: dispose every window's reactive scope (running its
    /// cleanups) and drop the local tasks now, rather than whenever the
    /// last reference to the core's state goes (effects can keep it alive
    /// until the thread exits). The tree is left as the backend last saw
    /// it; the backend is stopping, so mutations the teardown causes are
    /// dropped. Returns a panic to raise again under
    /// `PanicPolicy::Unwind`.
    fn dispose_after_quit(&self) -> Option<Box<dyn Any + Send>> {
        let panicked = teardown(&self.inner);
        self.drop_pending_mutations();
        if let Some(payload) = panicked {
            if self.inner.borrow().panic_policy == PanicPolicy::Unwind {
                return Some(payload);
            }
            let message = panic::message(&*payload);
            self.inner.borrow_mut().panic.get_or_insert(message);
        }
        None
    }

    /// The backend is stopping: nothing the teardown caused is sent.
    fn drop_pending_mutations(&self) {
        let mut inner = self.inner.borrow_mut();
        inner.tree.mutations.clear();
        inner.tree.pending_creates.clear();
        inner.tree.pending_focus.clear();
    }
}

/// How many times one batch lays out again for widths it published
/// (`UiCore::settle_widths`): a pane's content that changes columns takes
/// one, a split inside it another.
const WIDTH_PASSES: usize = 4;

/// Tear the core down, once: at quit, after a contained panic, or when the
/// last [`UiCore`] clone drops (never on a clone). The core is `Ended`
/// from the first step, so nothing the teardown runs can add work. The
/// order is fixed:
///
/// 1. dispose every open window's reactive scope, running its cleanups
///    with that window current;
/// 2. shut down app-level state (`shutdown_app_state`);
/// 3. cancel the local tasks (drop their futures), and drop the timers no
///    scope owned and the closures still queued by `UiHandle`s;
/// 4. release deferred drops.
///
/// Every step runs outside any `CoreInner` borrow, and each window's
/// cleanups and each dropped task or closure under its own `catch_unwind`,
/// so one panic cannot skip the rest. Returns the first panic's payload.
fn teardown(inner: &Rc<RefCell<CoreInner>>) -> Option<Box<dyn Any + Send>> {
    let (scopes, shared) = {
        let Ok(mut core) = inner.try_borrow_mut() else {
            return None;
        };
        if core.lifecycle == Lifecycle::Ended {
            return None;
        }
        core.lifecycle = Lifecycle::Ended;
        let scopes: Vec<(WindowId, Scope)> = core
            .windows
            .iter_mut()
            .filter(|w| w.open)
            .map(|w| {
                w.open = false;
                (w.id, w.scope)
            })
            .collect();
        (scopes, core.shared.clone())
    };
    let queued = shared.close();
    let mut first: Option<Box<dyn Any + Send>> = None;
    let mut guarded = |f: &mut dyn FnMut()| {
        if let Err(payload) = catch_unwind(AssertUnwindSafe(f)) {
            first.get_or_insert(payload);
        }
    };
    // Teardown code sees this core as current, so what it calls is refused
    // as "ended" rather than "no core".
    let _core = context::CurrentCoreGuard::enter(inner);
    for (window, scope) in scopes {
        // Cleanups run as when the user closes a window, so window-scoped
        // setters keep working.
        let _window = context::CurrentWindowGuard::enter(Some(window));
        guarded(&mut || dispose_scope(scope));
    }
    // A direct quit leaves the widget tree intact. Release download
    // listeners now, outside the borrow, just as for removed views.
    let mut downloads = Some(std::mem::take(&mut inner.borrow_mut().downloads));
    guarded(&mut || drop(downloads.take()));
    guarded(&mut || shutdown_app_state(inner));
    guarded(&mut || shell_ops::shutdown(inner));
    // The composite host's scopes: composites, op themes, token styles.
    let host_scopes = inner
        .try_borrow_mut()
        .map(|mut core| core.composite.take_scopes())
        .unwrap_or_default();
    for scope in host_scopes {
        guarded(&mut || dispose_scope(scope));
    }
    let tasks = inner
        .try_borrow_mut()
        .map(|mut core| std::mem::take(&mut core.tasks))
        .unwrap_or_default();
    for task in tasks.into_values() {
        let mut task = Some(task);
        guarded(&mut || drop(task.take()));
    }
    let timers = inner
        .try_borrow_mut()
        .map(|mut core| std::mem::take(&mut core.timers))
        .unwrap_or_default();
    for timer in timers.into_values() {
        let mut timer = Some(timer);
        guarded(&mut || drop(timer.take()));
    }
    for message in queued {
        let mut message = Some(message);
        guarded(&mut || drop(message.take()));
    }
    guarded(&mut || release_deferred_drops(inner));
    // A panic that unwound out of a flush left the effects queued after
    // the one that panicked; this core's are dead now (H10).
    crate::reactive::discard_dead_pending();
    first
}

/// Teardown step 2: app-level state that outlives any one window (menu-bar
/// scope, environment signal, pending alert, context-menu and owed
/// callbacks), torn down by `presentation::shutdown` with the core
/// released.
fn shutdown_app_state(inner: &Rc<RefCell<CoreInner>>) {
    let state = inner
        .try_borrow_mut()
        .map(|mut core| core.presentation.take_for_shutdown());
    if let Ok(mut state) = state {
        crate::view::presentation::shutdown(&mut state);
    }
}

/// Teardown step 4: values whose drop was deferred until no `CoreInner`
/// borrow is held: the bin is taken under a short borrow and dropped
/// after it ends.
fn release_deferred_drops(inner: &Rc<RefCell<CoreInner>>) {
    context::release_parked(inner);
}

/// The platform metrics of the core that is building a window or handling
/// an event on this thread, if any. `None` while that core is mutably
/// borrowed, which callers treat like "no core".
pub(crate) fn current_metrics() -> Option<Rc<dyn PlatformMetrics>> {
    let core = CURRENT_CORE.with(|slot| slot.borrow().clone())?.upgrade()?;
    let metrics = core.try_borrow().ok()?.tree.metrics.clone();
    Some(metrics)
}

/// [`Theme::system`](crate::theme::Theme::system) for `metrics`: the
/// preset of their platform with their layout table.
pub(crate) fn system_theme(metrics: &dyn PlatformMetrics) -> crate::theme::Theme {
    crate::theme::Theme::system_for(Some(crate::theme::PlatformContext {
        platform: metrics.platform(),
        layout: metrics.layout_metrics(),
    }))
}

/// Provide `theme` as the current scope's theme, as the app's theme is.
/// The theme module provides themes from an `App` only, so a stand-in app
/// carries it.
pub(crate) fn provide_system_theme(theme: Signal<crate::theme::Theme>) {
    let mut carrier = App::new();
    carrier.theme = Some(theme.into());
    crate::theme::provide_app_theme(&carrier);
}

/// Who handles plain Return while a clickable control has focus, by the
/// convention of the backend's platform ([`PlatformMetrics::platform`]).
/// Themed controls built from surfaces read this to decide whether to
/// take Return. Outside a core, the platform this binary was built for.
/// The platform of the backend the current core runs on
/// ([`PlatformMetrics::platform`]); outside a core, the host's
/// ([`host_platform`]). Shortcuts and the primary modifier the core
/// chooses follow it, as themes do.
pub(crate) fn keyboard_platform() -> crate::theme::Platform {
    CURRENT_CORE
        .with(|slot| slot.borrow().clone())
        .and_then(|core| core.upgrade())
        .and_then(|core| core.try_borrow().ok()?.keyboard_platform)
        .unwrap_or_else(host_platform)
}

#[cfg(test)]
thread_local! {
    /// A host platform a test stands in for the one the binary runs on.
    static HOST_OVERRIDE: std::cell::Cell<Option<crate::theme::Platform>> = const { std::cell::Cell::new(None) };
}

/// The platform the binary runs on, whose convention
/// [`Modifiers::PRIMARY`](crate::protocol::Modifiers::PRIMARY) and
/// [`Shortcut::primary`](crate::protocol::Shortcut::primary) follow.
/// Tests may stand in another ([`with_host_platform`]).
pub(crate) fn host_platform() -> crate::theme::Platform {
    #[cfg(test)]
    if let Some(p) = HOST_OVERRIDE.with(std::cell::Cell::get) {
        return p;
    }
    crate::theme::Platform::current()
}

/// Run `f` as if the binary ran on `host`.
#[cfg(test)]
pub(crate) fn with_host_platform<R>(host: crate::theme::Platform, f: impl FnOnce() -> R) -> R {
    let before = HOST_OVERRIDE.with(|h| h.replace(Some(host)));
    let out = f();
    HOST_OVERRIDE.with(|h| h.set(before));
    out
}

/// A shortcut written in the host's convention, for the current backend's
/// platform (see [`Modifiers::for_platform`](crate::protocol::Modifiers::for_platform)).
pub(crate) fn platform_shortcut(shortcut: crate::protocol::Shortcut) -> crate::protocol::Shortcut {
    shortcut.for_platform(host_platform(), keyboard_platform())
}

pub fn return_key() -> crate::theme::ReturnKey {
    let platform = current_metrics()
        .map(|m| m.platform())
        .unwrap_or_else(crate::theme::Platform::current);
    crate::theme::ReturnKey::for_platform(platform)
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
    /// Whether the timer `id` (a [`Mutation::StartTimer`] id) is a
    /// background timer, which idle detection ignores
    /// ([`IntervalHandle::set_background`](crate::timer::IntervalHandle::set_background)).
    /// `false` for an unknown id, and for client and smoke-hook timers.
    pub(crate) fn is_background_timer(&self, id: u64) -> bool {
        self.inner
            .borrow()
            .timers
            .get(&id)
            .is_some_and(|timer| timer.background)
    }

    /// Start the smoke-hook timer (see [`SMOKE_ENV`]).
    fn arm_smoke_timer(&self, ms: u64) {
        let mut inner = self.inner.borrow_mut();
        let id = inner.tree.alloc_timer();
        inner.smoke_timer = Some(id);
        inner.smoke_armed_at = Some(std::time::Instant::now());
        inner.tree.mutations.push(Mutation::StartTimer { id, ms });
    }
}

#[cfg(test)]
mod tests;
