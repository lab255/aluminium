//! The per-window overlay layer (WS-1 Phase D), runtime side.
//!
//! Each window's root holds its content and, after it, a layer node
//! absolutely positioned over the whole window. An overlay is a host node
//! in that layer whose content is built once, in its own reactive scope
//! under the window's scope, and unmounted when the overlay closes. Showing
//! or closing one overlay never rebuilds another (`view::overlay` has the
//! public API).

use super::context::{CURRENT_CORE, CURRENT_WINDOW_ID};
use super::focus::FocusHandle;
use super::focus_ring::SurfaceCounts;
use super::modal_focus::{ModalFocus, ModalState, ReturnTo};
use super::mount::{insert_node, set_host, spawn_dyn_effect};
use super::tree::NodeId;
use super::{CoreInner, HostRole};
use crate::protocol::{WidgetId, WindowId};
use crate::reactive::{create_scope, dispose_scope, run_in_scope, signal, untrack, Scope, Signal};
use crate::style::Style;
use crate::tree::store::FocusTarget;
use crate::view::{Column, ElementKind, View};
use std::any::Any;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

/// One shown (or closed but not yet swept) overlay.
pub(crate) struct OverlayRecord {
    pub(super) window: WindowId,
    pub(super) host: NodeId,
    scope: Scope,
    open: Signal<bool>,
    /// A modal one's focus.
    pub(super) modal: Option<ModalState>,
    /// Where closing a modal one returns the focus to.
    pub(super) returns: Option<Rc<ReturnTo>>,
    /// A popover's anchor, without which it closes.
    anchor: Option<AnchorWatch>,
}

/// The anchor of an open popover, to close it when that is lost
/// ([`AnchorLost`](crate::view::AnchorLost)).
struct AnchorWatch {
    anchor: FocusHandle,
    /// The widget it was bound to last: a rebuild may bind another handle to
    /// the same widget.
    widget: Option<WidgetId>,
    /// Whether it has been on show, and enabled at the end of a batch, since
    /// the popover opened: only then is it lost by being hidden or disabled.
    shown: bool,
    enabled: bool,
    close: Rc<dyn Fn()>,
}

impl AnchorWatch {
    /// Whether the anchor is gone, or is hidden or disabled and was not before.
    fn lost(&mut self, inner: &CoreInner) -> bool {
        self.widget = self.anchor.widget().or(self.widget);
        let Some(widget) = self.widget else {
            return false;
        };
        if inner.window_of_widget(widget).is_none() {
            return true;
        }
        let shown = inner.shows_widget(widget);
        let enabled = !inner.tree.is_disabled(widget);
        if (self.shown && !shown) || (self.enabled && !enabled) {
            return true;
        }
        (self.shown, self.enabled) = (shown, enabled);
        false
    }
}

/// Close the popovers that lost their anchors in this batch, for the end of
/// it. Whether there were any: `on_dismiss` may have changed something else.
pub(super) fn close_unanchored(rc: &Rc<RefCell<CoreInner>>) -> bool {
    let (lost, closed) = {
        let mut inner = rc.borrow_mut();
        if !inner.presentation.is_outermost_dispatch() || !inner.running() {
            return false;
        }
        let mut overlays = std::mem::take(&mut inner.presentation.chrome.overlays);
        let (mut lost, mut closed) = (Vec::new(), Vec::new());
        for record in &mut overlays {
            let open = record.is_open();
            let Some(watch) = &mut record.anchor else {
                continue;
            };
            if !open {
                // Holds the app's closures no longer than it must.
                closed.extend(record.anchor.take());
            } else if watch.lost(&inner) {
                lost.push((record.window, watch.close.clone()));
                closed.extend(record.anchor.take());
            }
        }
        inner.presentation.chrome.overlays = overlays;
        (lost, closed)
    };
    drop(closed);
    let any = !lost.is_empty();
    let _current_core = super::context::CurrentCoreGuard::enter(rc);
    for (window, close) in lost {
        let _current_window = super::context::CurrentWindowGuard::enter(Some(window));
        crate::reactive::batch(|| close());
    }
    super::context::release_parked(rc);
    any
}

impl OverlayRecord {
    pub(super) fn is_open(&self) -> bool {
        self.open.try_get().unwrap_or(false)
    }
}

/// The style of the layer: over the whole window, out of the content's
/// flow.
fn layer_style() -> Style {
    Style {
        absolute: Some([Some(0.0); 4]),
        ..Style::default()
    }
}

/// Create `window`'s overlay layer as the last child of its root `root`.
/// Called before the window's builder runs, so `show_overlay` works in it.
pub(crate) fn create_layer(rc: &Rc<RefCell<CoreInner>>, window: WindowId, root: NodeId) {
    let layer = insert_node(
        rc,
        ElementKind::Column,
        &layer_style(),
        Vec::new(),
        root,
        None,
    );
    rc.borrow_mut()
        .presentation
        .chrome
        .overlay_layers
        .insert(window, layer);
}

/// Create the layer of an ops client's `window`. It stays the last child
/// of `root`, whose content the client edits, or a composite builds again.
pub(crate) fn create_client_layer(rc: &Rc<RefCell<CoreInner>>, window: WindowId, root: NodeId) {
    create_layer(rc, window, root);
    let mut inner = rc.borrow_mut();
    let layer = inner.presentation.chrome.overlay_layers[&window];
    if let Ok(key) = inner.tree.key(layer) {
        inner.tree.set_overlay_layer(key);
    }
}

/// Forget `window`'s layer and overlays (its tree and scope are going).
pub(crate) fn forget_window(
    presentation: &mut crate::view::presentation::PresentationState,
    window: WindowId,
) {
    let chrome = &mut presentation.chrome;
    chrome.overlay_layers.remove(&window);
    chrome.overlays.retain(|r| r.window != window);
}

/// Makes what an overlay shows.
type Content = Rc<dyn Fn() -> View>;

/// The flyout of a control that an ancestor's rebuild took away, until the
/// end of the batch: for the control that has taken over its widget by then.
pub(crate) struct LeftOpen {
    /// The widget of the control.
    of: WidgetId,
    /// Its flyout, which only `view::overlay` knows more of.
    flyout: RefCell<Option<Box<dyn Any>>>,
}

impl LeftOpen {
    /// The flyout, once.
    fn take<F: 'static>(&self) -> Option<F> {
        let flyout = self.flyout.take()?;
        flyout.downcast::<F>().ok().map(|flyout| *flyout)
    }
}

/// A shown overlay, as `view::overlay` holds it.
#[derive(Clone)]
pub(crate) struct OverlayMount {
    core: Weak<RefCell<CoreInner>>,
    window: Option<WindowId>,
    /// What it shows, which the overlay's own effect holds: it reaches this
    /// mount.
    content: Weak<RefCell<Content>>,
    /// `None` for a mount that was never shown, which owns no signal.
    open: Option<Signal<bool>>,
    /// The overlay's host node.
    host: Option<NodeId>,
    /// The widget focused when it was shown.
    opener: Option<WidgetId>,
    /// A modal one's: where closing it returns the focus to.
    returns: Option<Rc<ReturnTo>>,
}

impl OverlayMount {
    /// A mount that was never shown: closed from the start. It allocates
    /// nothing in the reactive runtime.
    pub(crate) fn closed() -> Self {
        Self {
            core: Weak::new(),
            window: None,
            content: Weak::new(),
            open: None,
            host: None,
            opener: None,
            returns: None,
        }
    }

    /// Run `close` once `anchor`, which this overlay points at, is lost;
    /// `None` for an overlay that stays then. In place of what was watched
    /// before.
    pub(crate) fn watch_anchor(&self, watch: Option<(FocusHandle, Rc<dyn Fn()>)>) {
        let (Some(host), Some(core)) = (self.host, self.core.upgrade()) else {
            return;
        };
        let watch = watch.map(|(anchor, close)| AnchorWatch {
            widget: anchor.widget(),
            // As it is now, but for a build, which goes by the end of it.
            shown: anchor.widget().is_some_and(|widget| {
                let inner = core.try_borrow();
                inner.is_ok_and(|inner| inner.shows_widget(widget))
            }),
            enabled: false,
            anchor,
            close,
        });
        let before = core.try_borrow_mut().ok().and_then(|mut inner| {
            let overlays = &mut inner.presentation.chrome.overlays;
            let record = overlays.iter_mut().find(|record| record.host == host)?;
            std::mem::replace(&mut record.anchor, watch)
        });
        drop(before);
    }

    /// Unmount the overlay's content. Returns whether it was open.
    pub(crate) fn close(&self) -> bool {
        let Some(open) = self.open else {
            return false;
        };
        let was_open = open.try_get().unwrap_or(false);
        if was_open {
            let _ = open.try_set(false);
            if let Some(core) = self.core.upgrade() {
                super::context::release_parked(&core);
            }
        }
        was_open
    }

    /// Whether keyboard focus, as the backend last reported it, is on
    /// nothing or inside this open overlay: closing it then leaves focus
    /// nowhere, unless someone puts it back.
    pub(crate) fn holds_focus(&self) -> bool {
        self.sees(|inner, host| {
            let focused = inner.tree.focused;
            focused.is_none_or(|id| inner.widget_within(id, host))
        })
    }

    /// Whether the last focus request of this batch is for something
    /// outside: it moves the focus on purpose, if that can take it when the
    /// batch ends.
    pub(crate) fn asked_elsewhere(&self) -> bool {
        self.sees(|inner, host| {
            let last = inner.tree.pending_focus.last();
            last.is_some_and(|target| match target {
                FocusTarget::Widget(id) => !inner.widget_within(*id, host),
                FocusTarget::ToolbarItem { .. } => true,
            })
        })
    }

    /// Whether something outside was asked for that can take the focus now.
    pub(crate) fn focus_moves_on(&self) -> bool {
        self.asked_elsewhere() && self.sees(|inner, _| super::modal_focus::asked(inner))
    }

    /// `test` on this overlay's host, while it is open.
    fn sees(&self, test: impl FnOnce(&CoreInner, NodeId) -> bool) -> bool {
        let (Some(host), Some(core)) = (self.host, self.core.upgrade()) else {
            return false;
        };
        let Ok(inner) = core.try_borrow() else {
            return false;
        };
        self.is_open() && test(&inner, host)
    }

    /// Whether the focus is on a widget in the overlay.
    pub(crate) fn has_focus(&self) -> bool {
        self.sees(|inner, host| {
            let focused = inner.tree.focused;
            focused.is_some_and(|id| inner.widget_within(id, host))
        })
    }

    pub(crate) fn is_modal(&self) -> bool {
        self.returns.is_some()
    }

    /// Count this dialog or popover ([`SurfaceCounts`]).
    pub(crate) fn count(&self, count: impl FnOnce(&mut SurfaceCounts)) {
        if let Some(core) = self.core.upgrade() {
            if let Ok(inner) = core.try_borrow() {
                let surfaces = &inner.presentation.chrome.surfaces;
                let mut now = surfaces.get();
                count(&mut now);
                surfaces.set(now);
            }
        }
    }

    /// Run `refocus` at the end of the batch if nothing asked for by then
    /// can take the focus.
    pub(crate) fn or_else(&self, refocus: impl Fn() + 'static) {
        if let Some(core) = self.core.upgrade() {
            super::modal_focus::or_else(&core, Rc::new(refocus));
        }
    }

    /// Ask for focus on the widget that had it when the overlay was
    /// shown, if it is still there.
    pub(crate) fn refocus_opener(&self) {
        if super::held::early() {
            // The opener may be about to go.
            let mount = self.clone();
            return super::held::hold(move || mount.refocus_opener());
        }
        if let Some(id) = self.opener {
            self.refocus(id);
        }
    }

    /// Ask for focus on the widget `id`, if it is still there.
    pub(crate) fn refocus(&self, id: WidgetId) {
        let Some(core) = self.core.upgrade() else {
            return;
        };
        let live = core
            .try_borrow()
            .is_ok_and(|inner| inner.window_of_widget(id).is_some());
        if live {
            super::focus::request_focus(&core, id);
        }
    }

    /// End the reactive scope of what the overlay shows, whose widgets stay
    /// as they are: [`OverlayMount::go_on_with`] makes them another
    /// content's, or [`OverlayMount::close`] takes them down. Between the
    /// two nothing in them follows anything.
    fn suspend(&self) {
        let (Some(host), Some(core)) = (self.host, self.core.upgrade()) else {
            return;
        };
        let scope = core.try_borrow_mut().ok().and_then(|mut inner| {
            let host = inner.hosts.get_mut(&host)?;
            host.scope.take()
        });
        if let Some(scope) = scope {
            dispose_scope(scope);
        }
    }

    /// Show `content` from now on, patched over what is shown.
    pub(crate) fn go_on_with(&self, content: Content) {
        let Some(slot) = self.content.upgrade() else {
            return;
        };
        let before = slot.replace(content);
        drop(before);
        if let Some(open) = self.open.filter(|open| open.try_get() == Some(true)) {
            open.update(|_| {});
        }
    }

    /// The control with the widget `of` goes, and leaves `flyout`, which
    /// this overlay shows, for the one that takes over the widget
    /// ([`left_open`]). If none has by the end of the batch `close` gets it
    /// back. Whether it could be left.
    pub(crate) fn leave_open<F: 'static>(
        &self,
        of: WidgetId,
        flyout: F,
        close: fn(F),
    ) -> Result<(), F> {
        let (Some(window), Some(core)) = (self.window, self.core.upgrade()) else {
            return Err(flyout);
        };
        if core.try_borrow_mut().is_err() {
            return Err(flyout);
        }
        self.suspend();
        let left = Rc::new(LeftOpen {
            of,
            flyout: RefCell::new(Some(Box::new(flyout))),
        });
        let mut inner = core.borrow_mut();
        let all = &mut inner.presentation.chrome.left_open;
        all.retain(|left| left.strong_count() > 0);
        all.push(Rc::downgrade(&left));
        let not_taken = move || {
            if let Some(flyout) = left.take() {
                close(flyout);
            }
        };
        // Behind what the new controls ask for as they are built.
        let weak = self.core.clone();
        let last = move || {
            if let Some(core) = weak.upgrade() {
                core.borrow_mut()
                    .presentation
                    .defer(window, Box::new(not_taken));
            }
        };
        inner.presentation.defer(window, Box::new(last));
        Ok(())
    }

    /// Give the focus of a modal overlay, just closed, back at the end of
    /// the batch: if it `held` it, to what had it before, and in any case to
    /// what the app asked for behind it.
    pub(crate) fn give_focus_back(&self, held: bool) {
        if let (Some(returns), Some(core)) = (&self.returns, self.core.upgrade()) {
            super::modal_focus::closed(&core, returns, held);
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open.and_then(|open| open.try_get()).unwrap_or(false)
    }
}

/// The flyout left open for the control that has the widget `of` now
/// ([`OverlayMount::leave_open`]).
pub(crate) fn left_open<F: 'static>(of: WidgetId) -> Option<F> {
    let core = CURRENT_CORE.with(|slot| slot.borrow().clone())?;
    let core = core.upgrade()?;
    let left: Vec<Rc<LeftOpen>> = {
        let inner = core.try_borrow().ok()?;
        let all = inner.presentation.chrome.left_open.iter();
        all.filter_map(Weak::upgrade).collect()
    };
    let left = left.iter().filter(|left| left.of == of);
    left.filter_map(|left| left.take()).next()
}

/// Show `content` in the current window's overlay layer, in a host styled
/// `style`; a modal one with its focus. `None` outside a window's build or
/// events.
pub(crate) fn mount_overlay(
    style: Style,
    content: Content,
    modal: Option<ModalFocus>,
) -> Option<OverlayMount> {
    let window = CURRENT_WINDOW_ID.with(|slot| *slot.borrow())?;
    let rc = CURRENT_CORE.with(|slot| slot.borrow().clone())?.upgrade()?;
    sweep(&rc, window);
    let (layer, window_scope, opener, returns) = {
        let inner = rc.try_borrow().ok()?;
        let layer = *inner.presentation.chrome.overlay_layers.get(&window)?;
        let scope = match inner.windows.iter().find(|w| w.id == window && w.open) {
            Some(state) => state.scope,
            // An ops client's window (W6-A2).
            None => inner.composite.window_scope(window)?,
        };
        let returns = modal.as_ref().map(|_| ReturnTo::now(&inner, window));
        (layer, scope, inner.tree.focused, returns)
    };
    // A popover or modal overlay may take the focus: a cell grid handing
    // its focus on leaves it alone (W6-D).
    if let Ok(mut inner) = rc.try_borrow_mut() {
        inner.tree.focus_moves += 1;
    }
    let is_modal = modal.is_some();
    let content = Rc::new(RefCell::new(content));
    let shown = Rc::downgrade(&content);
    let (scope, (host, open)) = run_in_scope(window_scope, || {
        create_scope(|| {
            let open = signal(true);
            let host = insert_node(&rc, ElementKind::Column, &style, Vec::new(), layer, None);
            set_host(&rc, host, HostRole::Dyn);
            // Built once: reads while building do not rebuild it, so its
            // local state lives as long as the overlay, or until another
            // content takes over its widgets.
            spawn_dyn_effect(
                &rc,
                host,
                Rc::new(move || {
                    if open.get() {
                        let content = content.borrow().clone();
                        untrack(|| content())
                    } else {
                        Column::new().into()
                    }
                }),
            );
            (host, open)
        })
    });
    rc.borrow_mut()
        .presentation
        .chrome
        .overlays
        .push(OverlayRecord {
            window,
            host,
            scope,
            open,
            modal: modal.map(ModalState::new),
            returns: returns.clone(),
            anchor: None,
        });
    let mount = OverlayMount {
        core: Rc::downgrade(&rc),
        window: Some(window),
        content: shown,
        open: Some(open),
        host: Some(host),
        opener,
        returns,
    };
    if is_modal {
        mount.count(|surfaces| surfaces.opened += 1);
    }
    Some(mount)
}

/// Remove the (already empty) hosts of `window`'s closed overlays.
fn sweep(rc: &Rc<RefCell<CoreInner>>, window: WindowId) {
    let closed: Vec<OverlayRecord> = {
        let Ok(mut inner) = rc.try_borrow_mut() else {
            return;
        };
        let overlays = &mut inner.presentation.chrome.overlays;
        let (closed, open): (Vec<_>, Vec<_>) = std::mem::take(overlays)
            .into_iter()
            .partition(|r| r.window == window && !r.open.try_get().unwrap_or(false));
        *overlays = open;
        closed
    };
    for record in closed {
        dispose_scope(record.scope);
        let mut inner = rc.borrow_mut();
        super::mount::remove_node(&mut inner, record.host);
    }
    super::context::release_parked(rc);
}
