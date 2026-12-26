//! Programmatic focus: [`FocusHandle`].

use super::CoreInner;
use crate::protocol::WidgetId;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// A handle for moving keyboard focus to a widget from code.
///
/// Create one while building, bind it with `.focus_handle(&handle)` on a
/// focusable widget, and call [`FocusHandle::focus`] from an event handler
/// (for example, to return focus to a text input after submitting it).
/// Clones share the same binding.
///
/// ```
/// use aluminium_core::prelude::*;
///
/// fn search() -> View {
///     let field = FocusHandle::new();
///     Column::new()
///         .child(TextInput::new().focus_handle(&field))
///         .child(Button::new("Search").on_click({
///             let field = field.clone();
///             move || field.focus()
///         }))
///         .into()
/// }
/// ```
#[derive(Clone, Default)]
pub struct FocusHandle {
    slot: Rc<FocusSlot>,
}

#[derive(Default)]
struct FocusSlot {
    /// The bound widget and the core that owns it.
    target: RefCell<Option<(WidgetId, Weak<RefCell<CoreInner>>)>>,
    /// `focus()` was called while unbound: request focus on binding.
    pending: Cell<bool>,
    /// State a component keeps for the widget across rebuilds (see
    /// [`FocusHandle::take_carried`]).
    carry: RefCell<Option<Rc<dyn std::any::Any>>>,
    /// Drop, rather than take over, the state a previous handle carries
    /// when this one binds (see [`FocusHandle::decline_carried`]).
    decline: Cell<bool>,
    /// How to focus what the handle is attached to when that is not a
    /// widget: a toolbar search field (see [`FocusHandle::set_action`]).
    action: RefCell<Option<Rc<dyn Fn()>>>,
    /// Told when the handle binds to a widget and when that widget goes.
    /// The mounted widget owns its handle, and so owns this.
    observer: RefCell<Option<Rc<dyn MountObserver>>>,
}

/// Follows the widget a [`FocusHandle`] is bound to (a log view's
/// receiver).
pub(crate) trait MountObserver {
    /// `handle` was bound to a widget of `ui`'s core. `previous`: what the
    /// widget's previous handle told, when the widget already existed.
    fn mounted(
        &self,
        handle: &FocusHandle,
        ui: super::UiHandle,
        previous: Option<Rc<dyn MountObserver>>,
    );
    /// The widget was destroyed, or took another handle. Returns a timer of
    /// the widget's core to stop. That core may be borrowed: do not call
    /// into it, or run app code.
    fn unmounted(&self) -> Option<u64>;
    /// Whether the widget's text ends in an unfinished line.
    fn ends_mid_line(&self) -> bool;
}

/// A [`FocusHandle`] that does not keep its binding alive.
pub(crate) struct WeakFocusHandle(Weak<FocusSlot>);

impl WeakFocusHandle {
    pub(crate) fn upgrade(&self) -> Option<FocusHandle> {
        self.0.upgrade().map(|slot| FocusHandle { slot })
    }
}

impl std::fmt::Debug for FocusHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FocusHandle")
            .field("widget", &self.widget())
            .finish()
    }
}

impl FocusHandle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Request keyboard focus for the bound widget. The request is sent with
    /// the current mutation batch; the backend reports the change with
    /// `FocusChanged`. Called before the widget is mounted, the request
    /// waits for it.
    pub fn focus(&self) {
        let target = self.slot.target.borrow().clone();
        match target.and_then(|(id, core)| Some((id, core.upgrade()?))) {
            Some((id, core)) => request_focus(&core, id),
            None => {
                let action = self.slot.action.borrow().clone();
                match action {
                    Some(focus) => focus(),
                    None => self.slot.pending.set(true),
                }
            }
        }
    }

    /// [`Self::focus`] if the handle is bound now (to a live widget, or
    /// attached to something focusable); otherwise nothing, and no request
    /// waits for a later mount. For focus the core gives back on its own,
    /// which must not land later on a widget remounted meanwhile.
    pub(crate) fn focus_if_mounted(&self) {
        let live = self
            .slot
            .target
            .borrow()
            .as_ref()
            .is_some_and(|(_, core)| core.upgrade().is_some());
        if live || self.slot.action.borrow().is_some() {
            self.focus();
        }
    }

    /// Attach the handle to something that is not a widget, focused by
    /// `focus` (a native toolbar search field); `None` detaches it. A
    /// focus request made while neither is attached runs when one is.
    pub(crate) fn set_action(&self, focus: Option<Rc<dyn Fn()>>) {
        let run = focus.clone().filter(|_| self.slot.pending.replace(false));
        *self.slot.action.borrow_mut() = focus;
        if let Some(run) = run {
            run();
        }
    }

    /// Scroll the bound widget into view in every scroll view containing
    /// it (`Mutation::ScrollToVisible`, applied after the batch so its
    /// frame is current). Does nothing while unbound. For keyboard
    /// navigation in lists.
    pub fn scroll_to_visible(&self) {
        self.emit(|id| crate::protocol::Mutation::ScrollToVisible { id });
    }

    /// Queue the mutation `make` builds for the bound widget in the current
    /// batch. `false` (and nothing sent) while unbound or with the core
    /// busy. Used by web view and log view handles.
    ///
    /// The effects of signal writes made before the call (a prop the same
    /// handler set) run first, so their mutations precede this one, as in
    /// the program.
    pub(crate) fn emit(&self, make: impl FnOnce(WidgetId) -> crate::protocol::Mutation) -> bool {
        self.emit_if(|_| true, make)
    }

    /// [`emit`](Self::emit), where the widget's backend has what `has`
    /// asks for; `false` (and nothing sent) where it has not.
    pub(crate) fn emit_if(
        &self,
        has: impl FnOnce(&crate::protocol::Capabilities) -> bool,
        make: impl FnOnce(WidgetId) -> crate::protocol::Mutation,
    ) -> bool {
        crate::reactive::flush_queued();
        let target = self.slot.target.borrow().clone();
        let Some((id, core)) = target.and_then(|(id, core)| Some((id, core.upgrade()?))) else {
            return false;
        };
        let Ok(mut inner) = core.try_borrow_mut() else {
            return false;
        };
        if !has(&inner.capabilities) {
            return false;
        }
        inner.tree.mutations.push(make(id));
        true
    }

    /// Make `owner` the [`WidgetOwner`](super::WidgetOwner) of the bound
    /// widget, which hears its events after the app's own handlers (W6-C:
    /// a table's rows core). It goes with the widget. `false` while
    /// unbound or with the core busy.
    pub(crate) fn own(&self, owner: Rc<dyn super::WidgetOwner>) -> bool {
        let target = self.slot.target.borrow().clone();
        let Some((id, core)) = target.and_then(|(id, core)| Some((id, core.upgrade()?))) else {
            return false;
        };
        let Ok(mut inner) = core.try_borrow_mut() else {
            return false;
        };
        let replaced = inner.owners.own(id, Some(owner));
        inner.presentation.park(replaced);
        true
    }

    /// Queue `mutations` for the bound widget's core in the current batch,
    /// in order, without running queued effects first (W6-C: a rows core
    /// sends its output in the order it made it). `false` (and nothing
    /// sent) while unbound or with the core busy.
    pub(crate) fn emit_all(&self, mutations: Vec<crate::protocol::Mutation>) -> bool {
        let target = self.slot.target.borrow().clone();
        let Some((_, core)) = target.and_then(|(id, core)| Some((id, core.upgrade()?))) else {
            return false;
        };
        let Ok(mut inner) = core.try_borrow_mut() else {
            return false;
        };
        inner.tree.mutations.extend(mutations);
        true
    }

    /// Give the bound widget a natural height (`Tree::set_natural_height`):
    /// a table's rows' height (W6-C). `false` while unbound or busy.
    pub(crate) fn set_natural_height(&self, height: Option<f32>) -> bool {
        let target = self.slot.target.borrow().clone();
        let Some((id, core)) = target.and_then(|(id, core)| Some((id, core.upgrade()?))) else {
            return false;
        };
        let Ok(mut inner) = core.try_borrow_mut() else {
            return false;
        };
        inner.tree.set_natural_height(id, height);
        true
    }

    /// The cell of the bound table whose content holds widget `id`.
    pub(crate) fn cell_of_widget(&self, id: WidgetId) -> Option<crate::protocol::CellKey> {
        let core = self.slot.target.borrow().as_ref()?.1.upgrade()?;
        let inner = core.try_borrow().ok()?;
        inner.tree.cell_of_widget(id)
    }

    /// Mount `content` in hosted cell `cell` of the bound table, as a cell
    /// root in a scope under `parent` (W6-C). `None` while unbound.
    pub(crate) fn mount_cell(
        &self,
        cell: crate::protocol::CellKey,
        parent: Option<crate::reactive::Scope>,
        content: Rc<dyn Fn() -> crate::view::View>,
    ) -> Option<super::mount::CellRoot> {
        let core = self.slot.target.borrow().as_ref()?.1.upgrade()?;
        super::mount::mount_cell(&core, cell, parent, content)
    }

    /// Whether the bound widget has keyboard focus, as last reported by the
    /// backend. Not reactive: read it in a handler, or use `.on_focus()` to
    /// track focus in a signal.
    pub fn is_focused(&self) -> bool {
        let target = self.slot.target.borrow();
        match target.as_ref() {
            Some((id, core)) => core
                .upgrade()
                .is_some_and(|core| core.borrow().tree.focused == Some(*id)),
            None => false,
        }
    }

    /// Make `owner` the owner of the widget this handle is bound to, and
    /// `frame` the observer of its frame (W6-D: a cell grid, from its
    /// `MountObserver::mounted`). Returns the widget's frame and its
    /// window's scale if layout placed it already; `None` while unbound or
    /// with the core busy.
    pub(crate) fn own_widget(
        &self,
        owner: Rc<dyn super::WidgetOwner>,
        frame: Rc<dyn Fn(crate::protocol::Rect, f32)>,
    ) -> Option<Option<(crate::protocol::Rect, f32)>> {
        let target = self.slot.target.borrow().clone();
        let (id, core) = target.and_then(|(id, core)| Some((id, core.upgrade()?)))?;
        let mut inner = core.try_borrow_mut().ok()?;
        let replaced = inner.owners.own(id, Some(owner));
        inner.tree.frame_observers.insert(id, frame);
        let placed = inner.tree.frames.get(&id).copied().and_then(|rect| {
            let node = inner.tree.node_of(id)?;
            let window = inner.tree.window_of(node)?;
            Some((rect, inner.tree.window(window)?.scale))
        });
        drop(inner);
        // An owner's captures are dropped with the core released.
        drop(replaced);
        Some(placed)
    }

    /// The widget Tab (`forward`) or Shift-Tab moves the focus to from the
    /// bound one: the next (or previous) focusable, enabled and shown widget
    /// of its window in document order, which is the native Tab order
    /// (wrapping round). `None` while unbound, with the core busy, or with
    /// nothing else to focus.
    pub(crate) fn neighbour(&self, forward: bool) -> Option<WidgetId> {
        let target = self.slot.target.borrow().clone();
        let (id, core) = target.and_then(|(id, core)| Some((id, core.upgrade()?)))?;
        let inner = core.try_borrow().ok()?;
        let tree = &inner.tree;
        let window = tree.window_of(tree.node_of(id)?)?;
        let mut order = Vec::new();
        collect_focusable(tree, tree.window(window)?.root, &mut order);
        if !forward {
            order.reverse();
        }
        let at = order.iter().position(|w| *w == id)?;
        let next = order[(at + 1) % order.len()];
        (next != id).then_some(next)
    }

    /// Whether something in the bound widget asked for the focus in this
    /// batch: an `.autofocus()` mounted with it, or a handle's request.
    pub(crate) fn asked_inside(&self) -> bool {
        let target = self.slot.target.borrow().clone();
        let Some((id, core)) = target.and_then(|(id, core)| Some((id, core.upgrade()?))) else {
            return false;
        };
        let Ok(inner) = core.try_borrow() else {
            return false;
        };
        let Some(node) = inner.tree.node_of(id) else {
            return false;
        };
        let mut asked = inner.tree.pending_focus.iter();
        asked.any(|w| *w != id && inner.widget_within(*w, node))
    }

    /// Give the focus to one of the focusable, enabled and shown widgets in
    /// the bound one (itself left out), which `pick` chooses from them in
    /// document order. Returns whether it chose one.
    pub(crate) fn focus_inside(&self, pick: impl FnOnce(&[WidgetId]) -> Option<WidgetId>) -> bool {
        let target = self.slot.target.borrow().clone();
        let Some((id, core)) = target.and_then(|(id, core)| Some((id, core.upgrade()?))) else {
            return false;
        };
        let mut inside = Vec::new();
        {
            let Ok(inner) = core.try_borrow() else {
                return false;
            };
            if let Some(&key) = inner.tree.widget_lookup.get(&id) {
                collect_focusable(&inner.tree, key, &mut inside);
            }
        }
        inside.retain(|w| *w != id);
        let Some(chosen) = pick(&inside) else {
            return false;
        };
        request_focus(&core, chosen);
        true
    }

    /// The widget this handle is bound to, if it is mounted.
    pub fn widget(&self) -> Option<WidgetId> {
        self.slot.target.borrow().as_ref().map(|(id, _)| *id)
    }

    /// Keep `state` for the bound widget across rebuilds: when a rebuild
    /// binds a new handle to the same widget (the reconciler reused it),
    /// the new handle carries the old one's state; it is dropped with the
    /// widget. For components whose widget outlives their build, such as a
    /// list that remembers the row last clicked.
    pub(crate) fn set_carried(&self, state: Rc<dyn std::any::Any>) {
        *self.slot.carry.borrow_mut() = Some(state);
    }

    /// Take the state this handle carries (see
    /// [`FocusHandle::set_carried`]), leaving none: whoever takes it owns it,
    /// so nothing it holds outlives its use.
    pub(crate) fn take_carried(&self) -> Option<Rc<dyn std::any::Any>> {
        self.slot.carry.borrow_mut().take()
    }

    /// Drop whatever state a previous handle carries for the widget when
    /// this one binds to it, instead of carrying it over: for a build that
    /// knows before mounting that the old state no longer applies (a list
    /// built with no rows), so it is released at once.
    pub(crate) fn decline_carried(&self) {
        self.slot.decline.set(true);
        drop(self.take_carried());
    }

    /// Where the focus stands, for a cell grid handing its focus to
    /// another view of the same grid (W6-D): the bound widget, its window
    /// and how many commands that can move the focus the core has sent. `None` when unbound,
    /// or the core is busy.
    pub(crate) fn focus_mark(&self) -> Option<FocusMark> {
        let target = self.slot.target.borrow();
        let (widget, core) = target.as_ref()?;
        let strong = core.upgrade()?;
        let inner = strong.try_borrow().ok()?;
        Some(FocusMark {
            widget: *widget,
            window: inner.window_of_widget(*widget)?,
            moves: inner.tree.focus_moves,
            core: core.clone(),
        })
    }

    /// Focus the bound widget if, since `mark`, nothing else asked for or
    /// took the focus: the widget is in `mark`'s window of the same core,
    /// the core sent nothing that can move the focus, the focus is on
    /// nothing (or still on the widget `mark` was taken from, now gone),
    /// and the window is not behind an alert, file dialog, context menu
    /// or modal surface. Never moves the focus to another window. Whether
    /// it asked.
    pub(crate) fn focus_after(&self, mark: &FocusMark) -> bool {
        let Some((widget, core)) = self.slot.target.borrow().clone() else {
            return false;
        };
        let Some(strong) = core.upgrade() else {
            return false;
        };
        let Some(marked) = mark.core.upgrade() else {
            return false;
        };
        if !Rc::ptr_eq(&strong, &marked) {
            return false;
        }
        let free = {
            let Ok(inner) = strong.try_borrow() else {
                return false;
            };
            let unfocused = match inner.tree.focused {
                None => true,
                Some(f) => f == mark.widget || inner.window_of_widget(f).is_none(),
            };
            // Sent since the mark, or still queued in this batch (the
            // check may run before the batch it was marked in is sent).
            inner.tree.focus_moves == mark.moves
                && !inner.tree.mutations.iter().any(crate::tree::moves_focus)
                && inner.tree.pending_focus.is_empty()
                && unfocused
                && inner.window_of_widget(widget) == Some(mark.window)
                && !blocked(&inner, mark.window)
        };
        if free {
            request_focus(&strong, widget);
        }
        free
    }

    /// Tell `observer` when the handle's widget mounts and goes.
    pub(crate) fn set_observer(&self, observer: Rc<dyn MountObserver>) {
        *self.slot.observer.borrow_mut() = Some(observer);
    }

    pub(crate) fn downgrade(&self) -> WeakFocusHandle {
        WeakFocusHandle(Rc::downgrade(&self.slot))
    }

    fn same(&self, other: &FocusHandle) -> bool {
        Rc::ptr_eq(&self.slot, &other.slot)
    }
}

/// The focusable, enabled and shown widgets of `key`'s subtree, in document
/// order.
fn collect_focusable(
    tree: &crate::tree::store::Tree,
    key: crate::tree::store::LKey,
    out: &mut Vec<WidgetId>,
) {
    use crate::view::ElementKind as K;
    let node = &tree.nodes[key];
    if node.hidden {
        return;
    }
    let kind_focusable = matches!(
        node.kind,
        K::Button
            | K::TextInput
            | K::SecureInput
            | K::TextArea
            | K::Checkbox
            | K::Switch
            | K::Slider
            | K::Select
            | K::RadioGroup
            | K::NumberInput
            | K::CellGrid
            | K::DatePicker
            | K::ColorWell
            | K::Table
            | K::DatePicker
            | K::ColorWell
    );
    let focusable = node.explicit_focusable.unwrap_or(kind_focusable)
        || node
            .applied_props
            .contains(&crate::protocol::Prop::Focusable(true));
    let disabled = node
        .applied_props
        .contains(&crate::protocol::Prop::Enabled(false));
    if let (true, false, Some(widget)) = (focusable, disabled, node.widget) {
        out.push(widget);
    }
    for child in &node.children {
        collect_focusable(tree, *child, out);
    }
}

/// See [`FocusHandle::focus_mark`].
pub(crate) struct FocusMark {
    widget: WidgetId,
    window: crate::protocol::WindowId,
    moves: u64,
    core: Weak<RefCell<CoreInner>>,
}

/// Whether `window` is behind something modal: an alert of its own or of
/// the app, a file dialog, a context menu, or a modal surface shown in it
/// (`Prop::Modal`, a modal overlay or a drawn alert).
fn blocked(inner: &CoreInner, window: crate::protocol::WindowId) -> bool {
    inner.presentation.blocks_window(window)
        || inner.file_dialogs.values().any(|d| d.window == window)
        || inner.tree.nodes.values().any(|n| {
            n.window == Some(window)
                && !n.hidden
                && n.applied_props
                    .iter()
                    .any(|p| matches!(p, crate::protocol::Prop::Modal(true)))
        })
}

/// Queue a `Focus` mutation for the end of the current batch.
pub(super) fn request_focus(core: &Rc<RefCell<CoreInner>>, id: WidgetId) {
    let mut inner = core.borrow_mut();
    // The tree sends requests for its own widgets only, after the frames
    // that place them. One its owner made outside is placed already.
    if inner.tree.node_of(id).is_none() {
        if inner.window_of_widget(id).is_some() {
            inner
                .tree
                .mutations
                .push(crate::protocol::Mutation::Focus { id });
        }
        return;
    }
    if !inner.tree.pending_focus.contains(&id) {
        inner.tree.pending_focus.push(id);
    }
}

/// Bind `handle` to the mounted widget `id`, replacing whatever handle the
/// widget had. A focus request made while unbound is issued now.
pub(super) fn bind(core: &Rc<RefCell<CoreInner>>, id: WidgetId, handle: Option<FocusHandle>) {
    let previous = match &handle {
        Some(h) => core.borrow_mut().focus_handles.insert(id, h.clone()),
        None => core.borrow_mut().focus_handles.remove(&id),
    };
    let mut told = None;
    if let Some(previous) = previous {
        if handle.as_ref().is_some_and(|h| h.same(&previous)) {
            return;
        }
        told = previous.slot.observer.borrow().clone();
        let timer = unbind(&previous, id, core.as_ptr());
        if timer.is_some() {
            core.borrow_mut().stop_timer(timer);
            super::context::release_parked(core);
        }
        // The widget outlives the build that bound `previous`: its
        // component state carries over to the new handle.
        let state = previous.slot.carry.borrow_mut().take();
        if let (Some(handle), Some(state)) = (&handle, state) {
            if !handle.slot.decline.get() {
                *handle.slot.carry.borrow_mut() = Some(state);
            }
        }
    }
    if let Some(handle) = handle {
        *handle.slot.target.borrow_mut() = Some((id, Rc::downgrade(core)));
        if handle.slot.pending.replace(false) {
            request_focus(core, id);
        }
        let observer = handle.slot.observer.borrow().clone();
        if let Some(observer) = observer {
            let shared = core.borrow().shared.clone();
            observer.mounted(&handle, super::UiHandle { shared }, told);
        }
    }
}

/// Detach `handle` from widget `id` of `core` (the widget is going away or
/// rebinding). Does nothing if the handle is bound elsewhere by now: to
/// another widget, or to one of another core, whose ids may be the same.
/// `core` is only compared, as it may be borrowed. Returns a timer of that
/// core for the caller to stop.
pub(super) fn unbind(handle: &FocusHandle, id: WidgetId, core: *const CoreInner) -> Option<u64> {
    let mut target = handle.slot.target.borrow_mut();
    let bound = target.as_ref().is_some_and(|(bound, owner)| {
        *bound == id
            && owner
                .upgrade()
                .is_some_and(|owner| std::ptr::eq(owner.as_ptr(), core))
    });
    if !bound {
        return None;
    }
    *target = None;
    drop(target);
    let observer = handle.slot.observer.borrow().clone();
    observer.and_then(|observer| observer.unmounted())
}
