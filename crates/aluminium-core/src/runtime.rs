//! The widget runtime: instantiates [`View`] trees into live widgets, wires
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
use crate::protocol::{
    Appearance, Event, FileDialogKind, FileDialogOptions, HeuristicMeasurer, Mutation,
    NativeParent, Prop, Rect, Size, TextMeasurer, WidgetId, WidgetKind, WindowAppearance, WindowId,
};
use crate::reactive::{batch, create_scope, dispose_scope, effect, run_in_scope, Scope, Signal};
use crate::style::Style;
use crate::view::{Element, ElementKind, Handlers, KeyedDriver, View, ViewNode};
use slotmap::{new_key_type, SlotMap};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::rc::Weak;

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
}

struct PendingFileDialog {
    window: WindowId,
    callback: Box<dyn FnOnce(Option<PathBuf>)>,
}

thread_local! {
    /// Window whose UI is currently being built (for `use_window_size`).
    static CURRENT_WINDOW: RefCell<Option<Signal<Size>>> = const { RefCell::new(None) };
    static CURRENT_APPEARANCE: RefCell<Option<Signal<Appearance>>> = const { RefCell::new(None) };
    static CURRENT_CORE: RefCell<Option<Weak<RefCell<CoreInner>>>> = const { RefCell::new(None) };
    static CURRENT_WINDOW_ID: RefCell<Option<WindowId>> = const { RefCell::new(None) };
}

struct CurrentCoreGuard(Option<Weak<RefCell<CoreInner>>>);
impl CurrentCoreGuard {
    fn enter(core: &Rc<RefCell<CoreInner>>) -> Self {
        Self(CURRENT_CORE.with(|slot| slot.replace(Some(Rc::downgrade(core)))))
    }
}
impl Drop for CurrentCoreGuard {
    fn drop(&mut self) {
        CURRENT_CORE.with(|slot| *slot.borrow_mut() = self.0.take());
    }
}

struct CurrentWindowGuard(Option<WindowId>);
impl CurrentWindowGuard {
    fn enter(window: Option<WindowId>) -> Self {
        Self(CURRENT_WINDOW_ID.with(|slot| slot.replace(window)))
    }
}
impl Drop for CurrentWindowGuard {
    fn drop(&mut self) {
        CURRENT_WINDOW_ID.with(|slot| *slot.borrow_mut() = self.0.take());
    }
}

pub(crate) fn current_window_size() -> Option<Signal<Size>> {
    CURRENT_WINDOW.with(|w| *w.borrow())
}
pub(crate) fn current_appearance() -> Option<Signal<Appearance>> {
    CURRENT_APPEARANCE.with(|v| *v.borrow())
}

pub(crate) fn current_window_appearance_setter() -> Option<impl Fn(WindowAppearance) + Clone> {
    let window = CURRENT_WINDOW_ID.with(|slot| *slot.borrow())?;
    let core = CURRENT_CORE.with(|slot| slot.borrow().clone())?;
    Some(move |appearance| {
        let strong = core.upgrade().expect("UI core is no longer alive");
        strong
            .borrow_mut()
            .mutations
            .push(Mutation::SetWindowAppearance { window, appearance });
    })
}

pub(crate) fn set_current_window_appearance(appearance: WindowAppearance) {
    let window = CURRENT_WINDOW_ID.with(|slot| {
        slot.borrow().expect(
            "set_window_appearance() must be called while building a window or handling one of its events",
        )
    });
    CURRENT_CORE.with(|slot| {
        let core = slot.borrow().clone().expect(
            "set_window_appearance() must be called while building a window or handling one of its events",
        );
        let strong = core.upgrade().expect("UI core is no longer alive");
        strong
            .borrow_mut()
            .mutations
            .push(Mutation::SetWindowAppearance { window, appearance });
    });
}

pub(crate) fn request_file_dialog(
    kind: FileDialogKind,
    options: FileDialogOptions,
    callback: impl FnOnce(Option<PathBuf>) + 'static,
) {
    let window = CURRENT_WINDOW_ID.with(|slot| {
        slot.borrow().expect(
            "file dialogs must be requested while building a window or handling one of its events",
        )
    });
    CURRENT_CORE.with(|slot| {
        let core = slot.borrow().clone().expect(
            "file dialogs must be requested while building a window or handling one of its events",
        );
        let strong = core.upgrade().expect("UI core is no longer alive");
        let mut inner = strong.borrow_mut();
        let id = inner.next_file_dialog;
        inner.next_file_dialog += 1;
        inner.file_dialogs.insert(
            id,
            PendingFileDialog {
                window,
                callback: Box::new(callback),
            },
        );
        inner.mutations.push(Mutation::ShowFileDialog {
            id,
            window,
            kind,
            options,
        });
    });
}

pub(crate) struct TimerRegistration {
    pub id: u64,
    core: Weak<RefCell<CoreInner>>,
    active: Rc<std::cell::Cell<bool>>,
}
impl TimerRegistration {
    pub fn cancel(&self) {
        if !self.active.replace(false) {
            return;
        }
        if let Some(core) = self.core.upgrade() {
            let mut inner = core.borrow_mut();
            inner.timers.remove(&self.id);
            inner.mutations.push(Mutation::StopTimer { id: self.id });
        }
    }
}
pub(crate) fn register_timer(ms: u64, f: impl FnMut() + 'static) -> TimerRegistration {
    assert!(ms > 0, "interval duration must be non-zero");
    CURRENT_CORE.with(|slot| {
        let core = slot
            .borrow()
            .clone()
            .expect("interval() must be called while building a view");
        let strong = core.upgrade().expect("UI core is no longer alive");
        let id = {
            let mut inner = strong.borrow_mut();
            let id = inner.next_timer;
            inner.next_timer += 1;
            inner.timers.insert(id, Rc::new(RefCell::new(f)));
            inner.mutations.push(Mutation::StartTimer { id, ms });
            id
        };
        TimerRegistration {
            id,
            core,
            active: Rc::new(std::cell::Cell::new(true)),
        }
    })
}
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
                taffy: taffy::TaffyTree::new(),
                nodes: SlotMap::with_key(),
                widget_lookup: HashMap::new(),
                handlers: HashMap::new(),
                windows: Vec::new(),
                mutations: Vec::new(),
                pending_creates: HashMap::new(),
                layout_dirty: false,
                measurer: Rc::new(HeuristicMeasurer),
                next_widget: 1,
                next_timer: 1,
                timers: HashMap::new(),
                next_file_dialog: 1,
                file_dialogs: HashMap::new(),
                native_text: HashMap::new(),
                frames: HashMap::new(),
                scroll_content: HashMap::new(),
                quitting: false,
            })),
            app: Rc::new(app),
        }
    }

    /// Install the backend's text measurer. Call before [`UiCore::init`].
    pub fn set_measurer(&self, measurer: impl TextMeasurer + 'static) {
        self.inner.borrow_mut().measurer = Rc::new(measurer);
    }

    /// Build all windows and their initial widget trees. Returns the initial
    /// mutation batch (window creations, widget creations, first layout).
    pub fn init(&self) -> Vec<Mutation> {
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
                let taffy_root = inner
                    .taffy
                    .new_leaf(layout::to_taffy(ElementKind::Column, &root_style))
                    .expect("taffy new_leaf");
                inner.nodes.insert(LNode {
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
                let view = builder();
                mount_view(&rc, view, root_key);
                CURRENT_WINDOW.with(|w| *w.borrow_mut() = None);
                CURRENT_APPEARANCE.with(|w| *w.borrow_mut() = None);
                CURRENT_CORE.with(|w| *w.borrow_mut() = None);
            });
        }
        self.finish()
    }

    /// Process one backend event and return the resulting mutation batch.
    pub fn handle_event(&self, event: Event) -> Vec<Mutation> {
        if self.inner.borrow().quitting {
            return Vec::new();
        }
        let _current_core = CurrentCoreGuard::enter(&self.inner);
        let event_window = match &event {
            Event::Clicked { id }
            | Event::HoverChanged { id, .. }
            | Event::TextChanged { id, .. }
            | Event::Submitted { id }
            | Event::Toggled { id, .. }
            | Event::ValueChanged { id, .. }
            | Event::SelectionChanged { id, .. } => {
                let inner = self.inner.borrow();
                inner
                    .widget_lookup
                    .get(id)
                    .map(|key| inner.nodes[*key].window)
            }
            Event::WindowAppearanceChanged { window, .. }
            | Event::WindowResized { window, .. }
            | Event::WindowCloseRequested { window } => Some(*window),
            Event::FileDialogCompleted { id, .. } => self
                .inner
                .borrow()
                .file_dialogs
                .get(id)
                .map(|dialog| dialog.window),
            Event::AppearanceChanged(_) | Event::Tick { .. } => None,
        };
        let _current_window = CurrentWindowGuard::enter(event_window);
        match event {
            Event::Clicked { id } => {
                let handler = self
                    .inner
                    .borrow()
                    .handlers
                    .get(&id)
                    .and_then(|h| h.on_click.clone());
                if let Some(h) = handler {
                    batch(|| h());
                }
            }
            Event::HoverChanged { id, hovered } => {
                let handler = self
                    .inner
                    .borrow()
                    .handlers
                    .get(&id)
                    .and_then(|h| h.on_hover.clone());
                if let Some(h) = handler {
                    batch(|| h(hovered));
                }
            }
            Event::AppearanceChanged(value) => {
                let signals: Vec<_> = self
                    .inner
                    .borrow()
                    .windows
                    .iter()
                    .map(|w| w.appearance_signal)
                    .collect();
                batch(|| signals.into_iter().for_each(|signal| signal.set(value)));
            }
            Event::WindowAppearanceChanged { window, appearance } => {
                let signal = self
                    .inner
                    .borrow()
                    .windows
                    .iter()
                    .find(|w| w.id == window)
                    .map(|w| w.appearance_signal);
                if let Some(signal) = signal {
                    batch(|| signal.set(appearance));
                }
            }
            Event::Tick { id } => {
                let cb = self.inner.borrow().timers.get(&id).cloned();
                if let Some(cb) = cb {
                    batch(|| (cb.borrow_mut())());
                }
            }
            Event::TextChanged { id, text } => {
                {
                    // Record only for live widgets — events for destroyed
                    // ids must not grow the map.
                    let mut inner = self.inner.borrow_mut();
                    if !inner.widget_lookup.contains_key(&id) {
                        return self.finish();
                    }
                    inner.native_text.insert(id, text.clone());
                }
                let (writeback, handler) = {
                    let inner = self.inner.borrow();
                    let h = inner.handlers.get(&id);
                    (
                        h.and_then(|h| h.input_writeback.clone()),
                        h.and_then(|h| h.on_input.clone()),
                    )
                };
                batch(|| {
                    if let Some(w) = writeback {
                        w(text.clone());
                    }
                    if let Some(h) = handler {
                        h(text);
                    }
                });
            }
            Event::Submitted { id } => {
                let handler = self
                    .inner
                    .borrow()
                    .handlers
                    .get(&id)
                    .and_then(|h| h.on_submit.clone());
                if let Some(h) = handler {
                    batch(|| h());
                }
            }
            Event::Toggled { id, value } => {
                let (writeback, handler) = {
                    let inner = self.inner.borrow();
                    let h = inner.handlers.get(&id);
                    (
                        h.and_then(|h| h.toggle_writeback.clone()),
                        h.and_then(|h| h.on_toggle.clone()),
                    )
                };
                batch(|| {
                    if let Some(w) = writeback {
                        w(value);
                    }
                    if let Some(h) = handler {
                        h(value);
                    }
                });
            }
            Event::ValueChanged { id, value } => {
                let (writeback, handler) = {
                    let inner = self.inner.borrow();
                    let h = inner.handlers.get(&id);
                    (
                        h.and_then(|h| h.change_writeback.clone()),
                        h.and_then(|h| h.on_change.clone()),
                    )
                };
                batch(|| {
                    if let Some(w) = writeback {
                        w(value);
                    }
                    if let Some(h) = handler {
                        h(value);
                    }
                });
            }
            Event::SelectionChanged { id, index } => {
                let (writeback, handler) = {
                    let inner = self.inner.borrow();
                    let h = inner.handlers.get(&id);
                    (
                        h.and_then(|h| h.select_writeback.clone()),
                        h.and_then(|h| h.on_select.clone()),
                    )
                };
                batch(|| {
                    if let Some(w) = writeback {
                        w(index);
                    }
                    if let Some(h) = handler {
                        h(index);
                    }
                });
            }
            Event::WindowResized {
                window,
                width,
                height,
            } => {
                let signal = {
                    let mut inner = self.inner.borrow_mut();
                    // `open` filter: a resize for an already-closed window
                    // must not touch its disposed size signal.
                    let Some(w) = inner.windows.iter_mut().find(|w| w.id == window && w.open)
                    else {
                        return Vec::new();
                    };
                    if w.size == (width, height) {
                        return Vec::new();
                    }
                    w.size = (width, height);
                    inner.layout_dirty = true;
                    inner
                        .windows
                        .iter()
                        .find(|w| w.id == window)
                        .map(|w| w.size_signal)
                };
                if let Some(signal) = signal {
                    // Rebuilds of breakpoint-dependent views happen here.
                    batch(|| signal.set(Size::new(width, height)));
                }
            }
            Event::WindowCloseRequested { window } => {
                let (scope, root) = {
                    let mut inner = self.inner.borrow_mut();
                    let Some(w) = inner.windows.iter_mut().find(|w| w.id == window && w.open)
                    else {
                        return Vec::new();
                    };
                    w.open = false;
                    (w.scope, w.root)
                };
                // Tear down the window's reactive state and widgets.
                unmount_children(&self.inner, root);
                dispose_scope(scope);
                let mut inner = self.inner.borrow_mut();
                inner
                    .file_dialogs
                    .retain(|_, dialog| dialog.window != window);
                inner.mutations.push(Mutation::CloseWindow { window });
                if inner.windows.iter().all(|w| !w.open) {
                    inner.quitting = true;
                }
                drop(inner);
            }
            Event::FileDialogCompleted { id, path } => {
                let callback = self
                    .inner
                    .borrow_mut()
                    .file_dialogs
                    .remove(&id)
                    .map(|dialog| dialog.callback);
                if let Some(callback) = callback {
                    batch(|| callback(path));
                }
            }
        }
        self.finish()
    }

    /// Relayout if needed and drain pending mutations.
    fn finish(&self) -> Vec<Mutation> {
        relayout_if_dirty(&self.inner);
        let mut inner = self.inner.borrow_mut();
        let mut out = std::mem::take(&mut inner.mutations);
        inner.pending_creates.clear();
        if inner.quitting {
            out.push(Mutation::Quit);
        }
        out
    }
}

fn native_kind(kind: ElementKind) -> Option<WidgetKind> {
    match kind {
        ElementKind::Label => Some(WidgetKind::Label),
        ElementKind::Button => Some(WidgetKind::Button),
        ElementKind::TextInput => Some(WidgetKind::TextInput),
        ElementKind::Checkbox => Some(WidgetKind::Checkbox),
        ElementKind::Slider => Some(WidgetKind::Slider),
        ElementKind::Scroll => Some(WidgetKind::Scroll),
        ElementKind::TextArea => Some(WidgetKind::TextArea),
        ElementKind::Image => Some(WidgetKind::Image),
        ElementKind::ProgressBar => Some(WidgetKind::ProgressBar),
        ElementKind::Select => Some(WidgetKind::Select),
        ElementKind::Switch => Some(WidgetKind::Switch),
        ElementKind::RadioGroup => Some(WidgetKind::RadioGroup),
        ElementKind::NumberInput => Some(WidgetKind::NumberInput),
        ElementKind::Divider => Some(WidgetKind::Divider),
        ElementKind::Surface => Some(WidgetKind::Surface),
        ElementKind::SecureInput => Some(WidgetKind::SecureInput),
        ElementKind::Column | ElementKind::Row | ElementKind::Spacer => None,
    }
}

fn is_measured(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::Label
            | WidgetKind::Button
            | WidgetKind::Checkbox
            | WidgetKind::RadioGroup
            | WidgetKind::Select
    )
}

/// Does this prop change the widget's intrinsic size?
fn affects_measure(prop: &Prop) -> bool {
    matches!(
        prop,
        Prop::Text(_)
            | Prop::FontSize(_)
            | Prop::Bold(_)
            | Prop::Wrap(_)
            | Prop::Items(_)
            | Prop::FontFamily(_)
    )
}

/// Mount a view under `parent`, creating logical nodes, taffy nodes, native
/// widgets, and reactive effects. Borrows `rc.inner` only in short scopes so
/// effects (which run immediately) can re-borrow.
fn mount_view(rc: &Rc<RefCell<CoreInner>>, view: View, parent: LKey) {
    match view.node {
        ViewNode::Element(el) => mount_element(rc, *el, parent),
        ViewNode::Dyn(dv) => {
            // Host container: a virtual column with the Dyn's style.
            let host = insert_node(rc, ElementKind::Column, &dv.style, parent);
            rc.borrow_mut().nodes[host].host_role = HostRole::Dyn;
            spawn_dyn_effect(rc, host, dv.builder);
        }
        ViewNode::Keyed(kv) => {
            let host = insert_node(rc, ElementKind::Column, &Style::default(), parent);
            rc.borrow_mut().nodes[host].host_role = HostRole::Keyed;
            spawn_keyed_effect(rc, host, kv.driver);
        }
    }
}

fn spawn_dyn_effect(rc: &Rc<RefCell<CoreInner>>, host: LKey, builder: Rc<dyn Fn() -> View>) {
    spawn_rebuild_effect(rc, host, move |rc, host| {
        let view = builder();
        reconcile_children(rc, host, vec![view]);
    });
}

fn spawn_keyed_effect(
    rc: &Rc<RefCell<CoreInner>>,
    host: LKey,
    driver: Rc<RefCell<dyn KeyedDriver>>,
) {
    spawn_rebuild_effect(rc, host, move |rc, host| {
        let plan = driver.borrow_mut().plan();
        keyed_reconcile(rc, host, plan);
    });
}

/// Install the reactive effect that (re)builds a `Dyn`/keyed host's subtree.
/// On every run the previous subtree's reactive scope is disposed first —
/// its dyn-prop effects, nested rebuild effects, and signals die and its
/// cleanups run, exactly as a full unmount — while the native widgets stay
/// alive for the reconciler, which then patches them against the freshly
/// built views instead of tearing the subtree down.
fn spawn_rebuild_effect(
    rc: &Rc<RefCell<CoreInner>>,
    host: LKey,
    body: impl Fn(&Rc<RefCell<CoreInner>>, LKey) + 'static,
) {
    let rc = rc.clone();
    // The scope that owns this host (and its effect). Rebuilds run during a
    // reactive flush, where no scope is current — the fresh subtree scope
    // must still be parented HERE so that disposing an ancestor (outer Dyn
    // rebuild, window close) reaches it.
    let owner = crate::reactive::current_scope();
    effect(move || {
        let old_scope = {
            let mut inner = rc.borrow_mut();
            let Some(node) = inner.nodes.get_mut(host) else {
                return; // host was unmounted; effect will be disposed
            };
            node.dyn_scope.take()
        };
        // Dispose the old subtree's reactive state before building the new
        // one (a reused host's scope may already be dead from an ancestor's
        // rebuild; disposing again is a no-op).
        if let Some(scope) = old_scope {
            dispose_scope(scope);
        }
        // Rebuild inside a fresh scope. Reads inside the builder body track
        // as dependencies of *this* effect; reads inside child effects
        // don't (they switch the observer).
        let (window_signal, appearance, window) = {
            let inner = rc.borrow();
            let win = inner.nodes[host].window;
            let state = inner.windows.iter().find(|w| w.id == win);
            (
                state.map(|w| w.size_signal),
                state.map(|w| w.appearance_signal),
                win,
            )
        };
        let prev_window =
            CURRENT_WINDOW.with(|w| std::mem::replace(&mut *w.borrow_mut(), window_signal));
        let prev_appearance =
            CURRENT_APPEARANCE.with(|v| std::mem::replace(&mut *v.borrow_mut(), appearance));
        let prev_core = CURRENT_CORE.with(|v| v.borrow_mut().replace(Rc::downgrade(&rc)));
        let _current_window = CurrentWindowGuard::enter(Some(window));
        let build = || create_scope(|| body(&rc, host));
        let (scope, ()) = match owner {
            Some(o) if crate::reactive::scope_is_alive(o) => run_in_scope(o, build),
            _ => build(),
        };
        CURRENT_WINDOW.with(|w| *w.borrow_mut() = prev_window);
        CURRENT_APPEARANCE.with(|v| *v.borrow_mut() = prev_appearance);
        CURRENT_CORE.with(|v| *v.borrow_mut() = prev_core);
        if let Some(node) = rc.borrow_mut().nodes.get_mut(host) {
            node.dyn_scope = Some(scope);
        }
        // Note: no unconditional relayout. Structural changes and real prop
        // or style changes each mark `layout_dirty` themselves, so a rebuild
        // that reconciles to an identical tree costs nothing further.
    });
}

/// Positionally reconcile the children of `host` against freshly built
/// views. A child whose shape matches the view at the same index is patched
/// in place — same taffy node, same native widget, style/props/handlers
/// updated, children reconciled recursively. At the first mismatch the
/// remaining old children are unmounted and the remaining views mounted
/// fresh (positional prefix semantics).
fn reconcile_children(rc: &Rc<RefCell<CoreInner>>, host: LKey, views: Vec<View>) {
    let old: Vec<LKey> = rc.borrow().nodes[host].children.clone();
    let parent_is_row = rc.borrow().nodes[host].kind == ElementKind::Row;
    let new_len = views.len();
    let mut fell_back = false;
    for (idx, view) in views.into_iter().enumerate() {
        if !fell_back && idx < old.len() {
            match try_patch(rc, old[idx], view, parent_is_row) {
                Ok(()) => continue,
                Err(view) => {
                    unmount_tail(rc, host, idx);
                    fell_back = true;
                    mount_view(rc, *view, host);
                }
            }
        } else {
            mount_view(rc, view, host);
        }
    }
    if !fell_back {
        unmount_tail(rc, host, new_len);
    }
}

/// Attempt to reuse the existing node `key` for `view`. Returns the view
/// back on a structural mismatch so the caller can mount it fresh.
fn try_patch(
    rc: &Rc<RefCell<CoreInner>>,
    key: LKey,
    view: View,
    parent_is_row: bool,
) -> Result<(), Box<View>> {
    let (kind, role) = {
        let inner = rc.borrow();
        let node = &inner.nodes[key];
        (node.kind, node.host_role)
    };
    match view.node {
        ViewNode::Element(el) if role == HostRole::None && el.kind == kind => {
            patch_element(rc, key, *el, parent_is_row).map_err(|el| {
                Box::new(View {
                    node: ViewNode::Element(el),
                })
            })
        }
        ViewNode::Dyn(dv) if role == HostRole::Dyn => {
            // Reuse the host container. The new builder's effect disposes
            // whatever remains of the old subtree scope and reconciles the
            // host's existing children on its first run, so reuse cascades
            // through nested Dyns.
            patch_style(rc, key, ElementKind::Column, &dv.style, parent_is_row);
            spawn_dyn_effect(rc, key, dv.builder);
            Ok(())
        }
        ViewNode::Keyed(kv) if role == HostRole::Keyed => {
            // A fresh driver has no key memory; its first plan degrades to
            // the positional pass — the soundest reuse available when the
            // keyed host itself was rebuilt by an ancestor.
            spawn_keyed_effect(rc, key, kv.driver);
            Ok(())
        }
        node => Err(Box::new(View { node })),
    }
}

/// Patch an existing same-kind node from a freshly built element: style,
/// props (routed through the equality cutoff, so unchanged values are
/// free), event handlers, and children. Returns the element back if its
/// prop shape doesn't cover everything the node already has applied —
/// reuse would then freeze a prop the new element never sets (e.g. a
/// conditional `.bold()` that is gone this time), so the caller remounts.
fn patch_element(
    rc: &Rc<RefCell<CoreInner>>,
    key: LKey,
    el: Element,
    parent_is_row: bool,
) -> Result<(), Box<Element>> {
    let Element {
        kind,
        style,
        mut props,
        dyn_props,
        handlers,
        children,
        reserve_bold,
        min_lines,
    } = el;
    patch_style(rc, key, kind, &style, parent_is_row);
    patch_measure_policy(rc, key, reserve_bold, min_lines);
    let widget = rc.borrow().nodes[key].widget;
    if let Some(id) = widget {
        if kind == ElementKind::Surface {
            if handlers.on_click.is_some() {
                props.push(Prop::Clickable(true));
            }
            if handlers.on_hover.is_some() {
                props.push(Prop::Hoverable(true));
            }
        }
        // Rebind events to the new closures.
        rc.borrow_mut().handlers.insert(id, handlers);
        // Prop discriminants supplied by THIS build; dyn-prop effects report
        // theirs during their first run (which executes synchronously below).
        let seen: Rc<RefCell<Vec<std::mem::Discriminant<Prop>>>> = Rc::new(RefCell::new(
            Vec::with_capacity(props.len() + dyn_props.len()),
        ));
        for prop in &props {
            seen.borrow_mut().push(std::mem::discriminant(prop));
            set_prop(rc, id, prop.clone());
        }
        for dyn_prop in &dyn_props {
            let rc = rc.clone();
            let dyn_prop = dyn_prop.clone();
            let mut report = Some(seen.clone());
            effect(move || {
                let prop = dyn_prop();
                if let Some(seen) = report.take() {
                    seen.borrow_mut().push(std::mem::discriminant(&prop));
                }
                set_prop(&rc, id, prop);
            });
        }
        let stale = {
            let seen = seen.borrow();
            let inner = rc.borrow();
            let node = &inner.nodes[key];
            let missing = node
                .applied_props
                .iter()
                .any(|p| !seen.contains(&std::mem::discriminant(p)));
            // Editable text is tracked in `native_text`, not `applied_props`.
            let editable = matches!(
                kind,
                ElementKind::TextInput | ElementKind::SecureInput | ElementKind::TextArea
            );
            missing
                || (editable
                    && inner.native_text.contains_key(&id)
                    && !seen.contains(&std::mem::discriminant(&Prop::Text(String::new()))))
        };
        if stale {
            // Give the element back for a fresh mount. Props patched so far
            // are transient (this widget is about to be destroyed), and the
            // effects created above go inert once the id is unmounted.
            let handlers = rc.borrow_mut().handlers.remove(&id).unwrap_or_default();
            props.retain(|p| !matches!(p, Prop::Clickable(_) | Prop::Hoverable(_)));
            return Err(Box::new(Element {
                kind,
                style,
                props,
                dyn_props,
                handlers,
                children,
                reserve_bold,
                min_lines,
            }));
        }
    } else {
        // Virtual node: children only; dynamic props/handlers don't apply.
        debug_assert!(dyn_props.is_empty());
    }
    reconcile_children(rc, key, children);
    Ok(())
}

/// Update the taffy style of an existing node, calling `set_style` (which
/// invalidates taffy's caches for the subtree) only on an actual change.
fn patch_style(
    rc: &Rc<RefCell<CoreInner>>,
    key: LKey,
    kind: ElementKind,
    style: &Style,
    parent_is_row: bool,
) {
    let mut inner = rc.borrow_mut();
    let CoreInner {
        taffy,
        nodes,
        measurer,
        layout_dirty,
        ..
    } = &mut *inner;
    let mut new_style = layout::to_taffy(kind, style);
    if kind == ElementKind::Scroll {
        new_style.scrollbar_width = measurer.scrollbar_inset();
    }
    if kind == ElementKind::Divider {
        layout::divider_axis(&mut new_style, style, parent_is_row);
    }
    let node = &mut nodes[key];
    let new_relax = style.min_height == crate::style::Dim::Auto;
    let needs_update = {
        let current = taffy.style(node.taffy).expect("taffy style");
        // The pre-layout scroll pass may have relaxed this node's auto
        // minimum height to 0; keep whatever it decided (it re-decides on
        // every relayout) so an unchanged style compares equal here.
        if node.relax_min_height
            && new_relax
            && matches!(kind, ElementKind::Column | ElementKind::Row)
        {
            new_style.min_size.height = current.min_size.height;
        }
        *current != new_style
    };
    node.relax_min_height = new_relax;
    if needs_update {
        taffy
            .set_style(node.taffy, new_style)
            .expect("taffy set_style");
        *layout_dirty = true;
    }
}

/// Reconcile a keyed host: `plan` pairs each new slot with the old child
/// index that carried the same key (if any). Reused subtrees are patched
/// and re-ordered logically (taffy child order); reordering emits no
/// protocol mutations of its own — the native widgets simply receive new
/// frames on the next layout, which is what determines visual order.
fn keyed_reconcile(rc: &Rc<RefCell<CoreInner>>, host: LKey, plan: Vec<(Option<usize>, View)>) {
    let old: Vec<LKey> = rc.borrow().nodes[host].children.clone();
    // No key memory at all (first run, or a fresh driver after an ancestor
    // rebuilt this host): the positional pass is the soundest reuse.
    if !old.is_empty() && plan.iter().all(|(from, _)| from.is_none()) {
        let views = plan.into_iter().map(|(_, view)| view).collect();
        return reconcile_children(rc, host, views);
    }
    let mut used = vec![false; old.len()];
    let mut new_children: Vec<LKey> = Vec::with_capacity(plan.len());
    for (from, view) in plan {
        let reusable = from.filter(|&i| i < old.len() && !used[i]);
        let view = match reusable {
            Some(i) => match try_patch(rc, old[i], view, false) {
                Ok(()) => {
                    used[i] = true;
                    new_children.push(old[i]);
                    continue;
                }
                Err(view) => *view,
            },
            None => view,
        };
        // Fresh mount lands appended under `host`; claim it for its slot.
        mount_view(rc, view, host);
        let mounted = rc.borrow_mut().nodes[host]
            .children
            .pop()
            .expect("mount_view appends a child");
        new_children.push(mounted);
    }
    let mut inner = rc.borrow_mut();
    for (i, &child) in old.iter().enumerate() {
        if !used[i] {
            remove_subtree(&mut inner, child);
        }
    }
    let CoreInner {
        taffy,
        nodes,
        layout_dirty,
        ..
    } = &mut *inner;
    // `children` still lists the surviving old keys in old order (fresh
    // mounts were popped right back off); install the new order in both
    // the logical and the taffy tree when it differs.
    if nodes[host].children != new_children {
        let taffy_children: Vec<taffy::NodeId> =
            new_children.iter().map(|k| nodes[*k].taffy).collect();
        let host_taffy = nodes[host].taffy;
        taffy
            .set_children(host_taffy, &taffy_children)
            .expect("taffy set_children");
        nodes[host].children = new_children;
        *layout_dirty = true;
    }
}

fn mount_element(rc: &Rc<RefCell<CoreInner>>, el: Element, parent: LKey) {
    let Element {
        kind,
        style,
        mut props,
        dyn_props,
        handlers,
        children,
        reserve_bold,
        min_lines,
    } = el;

    let key = insert_node(rc, kind, &style, parent);
    let widget_kind = native_kind(kind);

    if let Some(wkind) = widget_kind {
        if wkind == WidgetKind::Surface {
            if handlers.on_click.is_some() {
                props.push(Prop::Clickable(true));
            }
            if handlers.on_hover.is_some() {
                props.push(Prop::Hoverable(true));
            }
        }
        let id = {
            let mut inner = rc.borrow_mut();
            let id = WidgetId(inner.next_widget);
            inner.next_widget += 1;
            let native_parent = inner.nodes[key].native_parent;
            inner.nodes[key].widget = Some(id);
            inner.widget_lookup.insert(id, key);
            if let Some(Prop::Text(t)) = props.iter().find(|p| matches!(p, Prop::Text(_))) {
                if matches!(
                    wkind,
                    WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::TextArea
                ) {
                    inner.native_text.insert(id, t.clone());
                }
            }
            // Attach measurement context for text-sized widgets.
            if is_measured(wkind) {
                let text = props
                    .iter()
                    .find_map(|p| match p {
                        Prop::Text(t) => Some(t.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                let items = props
                    .iter()
                    .find_map(|p| match p {
                        Prop::Items(i) => Some(i.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                let mut text_style = style.text_style();
                text_style.bold |= reserve_bold;
                let ctx = MeasureCtx {
                    kind: wkind,
                    text,
                    items,
                    text_style,
                    wrap: style.wrap,
                    reserve_bold,
                    min_lines,
                };
                let taffy_node = inner.nodes[key].taffy;
                inner
                    .taffy
                    .set_node_context(taffy_node, Some(ctx))
                    .expect("taffy set_node_context");
            }
            inner.handlers.insert(id, handlers);
            // Seed the per-prop cutoff with the mount-time props (last
            // occurrence wins, matching backend apply order) so a reactive
            // re-fire recomputing an identical value is a no-op — and so
            // the reconciler knows exactly what this node has applied.
            // Editable-text `Text` stays out: `native_text` is authoritative
            // for it.
            let editable = matches!(
                kind,
                ElementKind::TextInput | ElementKind::SecureInput | ElementKind::TextArea
            );
            let mut seeded: Vec<Prop> = Vec::with_capacity(props.len());
            for p in &props {
                if editable && matches!(p, Prop::Text(_)) {
                    continue;
                }
                match seeded
                    .iter_mut()
                    .find(|q| std::mem::discriminant(&**q) == std::mem::discriminant(p))
                {
                    Some(q) => *q = p.clone(),
                    None => seeded.push(p.clone()),
                }
            }
            inner.nodes[key].applied_props = seeded;
            let create_index = inner.mutations.len();
            inner.mutations.push(Mutation::Create {
                id,
                kind: wkind,
                parent: native_parent,
                props,
            });
            inner.pending_creates.insert(id, create_index);
            inner.layout_dirty = true;
            id
        };

        // One effect per dynamic prop: tracks its closure's reads and patches
        // the native widget (merging into a pending Create when possible).
        for dyn_prop in dyn_props {
            let rc = rc.clone();
            effect(move || {
                let prop = dyn_prop();
                set_prop(&rc, id, prop);
            });
        }
    } else {
        // Virtual node: children only; dynamic props/handlers don't apply.
        debug_assert!(dyn_props.is_empty());
    }

    for child in children {
        mount_view(rc, child, key);
    }
}

/// Insert a logical + taffy node under `parent` (appended as last child).
fn insert_node(
    rc: &Rc<RefCell<CoreInner>>,
    kind: ElementKind,
    style: &Style,
    parent: LKey,
) -> LKey {
    let mut inner = rc.borrow_mut();
    let mut taffy_style = layout::to_taffy(kind, style);
    if kind == ElementKind::Scroll {
        // Reserve the platform's permanent scrollbar gutter (0 on overlay-
        // scroller platforms) so content never lays out under the bar.
        taffy_style.scrollbar_width = inner.measurer.scrollbar_inset();
    }
    if kind == ElementKind::Divider {
        // 1pt thick along the parent stack's main axis, stretched across
        // the cross axis.
        let parent_is_row = inner.nodes[parent].kind == ElementKind::Row;
        layout::divider_axis(&mut taffy_style, style, parent_is_row);
    }
    let taffy_node = inner.taffy.new_leaf(taffy_style).expect("taffy new_leaf");
    let (parent_taffy, native_parent, window) = {
        let p = &inner.nodes[parent];
        let native_parent = if p.kind == ElementKind::Scroll {
            NativeParent::ScrollContent(p.widget.expect("scroll node has a widget"))
        } else if p.kind == ElementKind::Surface {
            NativeParent::SurfaceContent(p.widget.expect("surface node has a widget"))
        } else {
            p.native_parent
        };
        (p.taffy, native_parent, p.window)
    };
    inner
        .taffy
        .add_child(parent_taffy, taffy_node)
        .expect("taffy add_child");
    let key = inner.nodes.insert(LNode {
        children: Vec::new(),
        taffy: taffy_node,
        kind,
        widget: None,
        native_parent,
        window,
        dyn_scope: None,
        host_role: HostRole::None,
        relax_min_height: style.min_height == crate::style::Dim::Auto,
        applied_props: Vec::new(),
    });
    inner.nodes[parent].children.push(key);
    inner.layout_dirty = true;
    key
}

/// Keep measurement-only text policies in sync when a reconciled label is
/// reused. These flags never reach a backend; they affect only intrinsic size.
fn patch_measure_policy(
    rc: &Rc<RefCell<CoreInner>>,
    key: LKey,
    reserve_bold: bool,
    min_lines: usize,
) {
    let mut inner = rc.borrow_mut();
    let live_bold = inner.nodes[key]
        .applied_props
        .iter()
        .find_map(|prop| match prop {
            Prop::Bold(value) => Some(*value),
            _ => None,
        })
        .unwrap_or(false);
    let taffy_node = inner.nodes[key].taffy;
    let Some(ctx) = inner.taffy.get_node_context_mut(taffy_node) else {
        return;
    };
    let measured_bold = live_bold || reserve_bold;
    if ctx.reserve_bold == reserve_bold
        && ctx.min_lines == min_lines
        && ctx.text_style.bold == measured_bold
    {
        return;
    }
    ctx.reserve_bold = reserve_bold;
    ctx.min_lines = min_lines;
    ctx.text_style.bold = measured_bold;
    inner
        .taffy
        .mark_dirty(taffy_node)
        .expect("taffy mark_dirty");
    inner.layout_dirty = true;
}

/// Apply a (possibly reactive) prop change to a widget.
fn set_prop(rc: &Rc<RefCell<CoreInner>>, id: WidgetId, prop: Prop) {
    let mut inner = rc.borrow_mut();
    let Some(&key) = inner.widget_lookup.get(&id) else {
        return; // widget unmounted; the effect will be disposed shortly
    };

    let kind = inner.nodes[key].kind;
    let editable_text = matches!(
        kind,
        ElementKind::TextInput | ElementKind::SecureInput | ElementKind::TextArea
    ) && matches!(prop, Prop::Text(_));

    // Controlled-input echo suppression: don't push a text value the native
    // widget already has (it would reset the caret).
    if editable_text {
        if let Prop::Text(t) = &prop {
            if inner.native_text.get(&id) == Some(t) {
                return;
            }
            inner.native_text.insert(id, t.clone());
        }
    } else {
        // Unchanged-prop cutoff: reactive re-fires routinely recompute an
        // identical value (a timer tick re-rendering a static label); an
        // equal prop must cost nothing — no re-measure, no relayout, no
        // mutation. Editable-text `Text` is excluded because the native
        // value drifts under user edits; `native_text` above is
        // authoritative for it.
        let applied = &mut inner.nodes[key].applied_props;
        match applied
            .iter_mut()
            .find(|p| std::mem::discriminant(&**p) == std::mem::discriminant(&prop))
        {
            Some(p) if *p == prop => return,
            Some(p) => *p = prop.clone(),
            None => applied.push(prop.clone()),
        }
    }

    // Keep the measurement context in sync for size-affecting props.
    if affects_measure(&prop) {
        let taffy_node = inner.nodes[key].taffy;
        if let Some(ctx) = inner.taffy.get_node_context_mut(taffy_node) {
            match &prop {
                Prop::Text(t) => ctx.text = t.clone(),
                Prop::FontSize(s) => ctx.text_style.size = *s,
                Prop::Bold(b) => ctx.text_style.bold = *b || ctx.reserve_bold,
                Prop::FontFamily(f) => ctx.text_style.family = *f,
                Prop::Wrap(w) => ctx.wrap = *w,
                Prop::Items(i) => ctx.items = i.clone(),
                _ => {}
            }
            inner
                .taffy
                .mark_dirty(taffy_node)
                .expect("taffy mark_dirty");
            inner.layout_dirty = true;
        }
    }

    // Merge into a pending Create for the same widget if one is in flight
    // (initial mount): backends then see a single fully-specified Create.
    if let Some(&idx) = inner.pending_creates.get(&id) {
        if let Mutation::Create { props, .. } = &mut inner.mutations[idx] {
            props.retain(|p| std::mem::discriminant(p) != std::mem::discriminant(&prop));
            props.push(prop);
            return;
        }
    }
    inner.mutations.push(Mutation::SetProp { id, prop });
}

/// Remove all children of `host`: destroy native widgets leaf-first, drop
/// logical + taffy nodes, and clear lookup entries. `host` itself survives.
fn unmount_children(rc: &Rc<RefCell<CoreInner>>, host: LKey) {
    unmount_tail(rc, host, 0);
}

/// Remove the children of `host` from index `start` on (see
/// [`unmount_children`]). No-op when `start` is past the last child.
fn unmount_tail(rc: &Rc<RefCell<CoreInner>>, host: LKey, start: usize) {
    let mut inner = rc.borrow_mut();
    let node = &mut inner.nodes[host];
    if start >= node.children.len() {
        return;
    }
    let removed = node.children.split_off(start);
    for child in removed {
        remove_subtree(&mut inner, child);
    }
    // Any removal reshapes the taffy tree, whether or not a native widget
    // was involved (virtual columns and spacers still occupy layout space).
    inner.layout_dirty = true;
}

fn remove_subtree(inner: &mut CoreInner, key: LKey) {
    let Some(node) = inner.nodes.get_mut(key) else {
        return;
    };
    let children = std::mem::take(&mut node.children);
    for child in children {
        remove_subtree(inner, child);
    }
    let node = inner.nodes.remove(key).expect("node exists");
    if let Some(id) = node.widget {
        inner.mutations.push(Mutation::Destroy { id });
        inner.widget_lookup.remove(&id);
        inner.handlers.remove(&id);
        inner.native_text.remove(&id);
        inner.frames.remove(&id);
        inner.scroll_content.remove(&id);
    }
    // Detach from the taffy parent then drop the taffy node. Children were
    // already removed recursively above, so this removes a leaf.
    let _ = inner.taffy.remove(node.taffy);
}

/// Round to whole logical points for crisp native rendering.
fn rounded(r: Rect) -> Rect {
    Rect::new(r.x.round(), r.y.round(), r.width.round(), r.height.round())
}

fn relayout_if_dirty(rc: &Rc<RefCell<CoreInner>>) {
    let dirty = {
        let inner = rc.borrow();
        inner.layout_dirty
    };
    if !dirty {
        return;
    }
    let mut inner = rc.borrow_mut();
    let CoreInner {
        taffy,
        nodes,
        windows,
        mutations,
        measurer,
        frames,
        scroll_content,
        layout_dirty,
        ..
    } = &mut *inner;
    *layout_dirty = false;
    let measurer = measurer.clone();

    for window in windows.iter_mut() {
        if !window.open {
            continue;
        }
        let (w, h) = window.size;
        let root = window.root;
        let root_taffy = nodes[root].taffy;

        // Pin the root to the window's content size (skipped when unchanged:
        // `set_style` would needlessly invalidate the root's taffy cache).
        if window.last_layout_size != Some((w, h)) {
            window.last_layout_size = Some((w, h));
            let mut root_style = layout::to_taffy(ElementKind::Column, &Style::default());
            root_style.size = taffy::Size {
                width: taffy::prelude::length(w),
                height: taffy::prelude::length(h),
            };
            taffy
                .set_style(root_taffy, root_style)
                .expect("taffy set_style");
        }

        // Flexbox's implicit `min-height: min-content` would keep any
        // ancestor stack of a Scroll from shrinking, so scrolling would
        // never activate for nested viewports. Relax auto min-heights to 0
        // on exactly those ancestors (explicit user minimums are kept).
        relax_scroll_ancestors(nodes, taffy, root);

        taffy
            .compute_layout_with_measure(
                root_taffy,
                taffy::Size {
                    width: taffy::AvailableSpace::Definite(w),
                    height: taffy::AvailableSpace::Definite(h),
                },
                |known, available, _node, ctx, _style| {
                    layout::measure(known, available, ctx.map(|c| &*c), measurer.as_ref())
                },
            )
            .expect("taffy compute_layout");

        let mut emitter = FrameEmitter {
            nodes,
            taffy,
            frames,
            scroll_content,
            mutations,
        };
        emitter.emit(root, 0.0, 0.0);
    }
}

/// Returns whether the subtree at `key` contains a `Scroll`, and relaxes the
/// implicit min-content minimum height (auto → 0) on every `Column`/`Row`
/// ancestor of one. Only `auto` minimums are touched — an explicit
/// `min_height` from the user survives — and `set_style` is only called on
/// an actual change, so already-relaxed nodes don't re-dirty the tree.
fn relax_scroll_ancestors(
    nodes: &SlotMap<LKey, LNode>,
    taffy: &mut taffy::TaffyTree<MeasureCtx>,
    key: LKey,
) -> bool {
    let node = &nodes[key];
    let (kind, taffy_node, eligible) = (node.kind, node.taffy, node.relax_min_height);
    let mut contains = kind == ElementKind::Scroll;
    for &child in &node.children {
        contains |= relax_scroll_ancestors(nodes, taffy, child);
    }
    // Two-way: relax while a Scroll lives below, restore min-content when it
    // no longer does (a Dyn may swap the Scroll out; its host node — and any
    // ancestor — must not keep the relaxed minimum, or identical trees would
    // lay out differently and overlap). Eligibility is recorded at creation,
    // never inferred from the current style, so a user's explicit
    // `min_height(0.0)` is indistinguishable-proof.
    if eligible && matches!(kind, ElementKind::Column | ElementKind::Row) {
        let auto_min: taffy::Dimension = taffy::prelude::auto();
        let desired = if contains {
            taffy::prelude::length(0.0_f32)
        } else {
            auto_min
        };
        let style = taffy.style(taffy_node).expect("taffy style");
        if style.min_size.height != desired {
            let mut style = style.clone();
            style.min_size.height = desired;
            taffy.set_style(taffy_node, style).expect("taffy set_style");
        }
    }
    contains
}

/// Walks the logical tree accumulating positions; emits `SetFrame` for real
/// widgets whose frame changed, and scroll content sizes. Split borrows of
/// [`CoreInner`] so the traversal never clones per-node child lists.
struct FrameEmitter<'a> {
    nodes: &'a SlotMap<LKey, LNode>,
    taffy: &'a taffy::TaffyTree<MeasureCtx>,
    frames: &'a mut HashMap<WidgetId, Rect>,
    scroll_content: &'a mut HashMap<WidgetId, Size>,
    mutations: &'a mut Vec<Mutation>,
}

impl FrameEmitter<'_> {
    fn emit(&mut self, key: LKey, origin_x: f32, origin_y: f32) {
        let nodes = self.nodes;
        let node = &nodes[key];
        let layout = *self.taffy.layout(node.taffy).expect("taffy layout");
        let abs_x = origin_x + layout.location.x;
        let abs_y = origin_y + layout.location.y;

        if let Some(id) = node.widget {
            let frame = rounded(Rect::new(
                abs_x,
                abs_y,
                layout.size.width,
                layout.size.height,
            ));
            if self.frames.get(&id) != Some(&frame) {
                self.frames.insert(id, frame);
                self.mutations.push(Mutation::SetFrame { id, frame });
            }
            if node.kind == ElementKind::Scroll {
                let content = Size::new(
                    layout.content_size.width.max(layout.size.width).round(),
                    layout.content_size.height.max(layout.size.height).round(),
                );
                if self.scroll_content.get(&id) != Some(&content) {
                    self.scroll_content.insert(id, content);
                    self.mutations.push(Mutation::SetScrollContentSize {
                        id,
                        width: content.width,
                        height: content.height,
                    });
                }
            }
        }

        // Children of a scroll live in its content coordinate space (origin
        // 0,0); everyone else accumulates within the same native-parent space.
        let (cx, cy) = if matches!(node.kind, ElementKind::Scroll | ElementKind::Surface) {
            (0.0, 0.0)
        } else {
            (abs_x, abs_y)
        };
        for &child in &node.children {
            self.emit(child, cx, cy);
        }
    }
}
