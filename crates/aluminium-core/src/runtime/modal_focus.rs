//! The keyboard focus of a modal overlay (a dialog), which is a state and
//! not a choice made once as it opens (POL-2). `docs/BACKEND_CONTRACT.md`,
//! "Focus in a dialog", has the rules; [`UiCore::settle_focus`] applies
//! them at the end of every batch.

use super::context::{release_parked, CurrentCoreGuard, CURRENT_CORE};
use super::focus::{collect_focusable, FocusHandle};
use super::overlay::OverlayRecord;
use super::tree::NodeId;
use super::{CoreInner, UiCore};
use crate::protocol::{Mutation, WidgetId, WindowId};
use crate::reactive::Signal;
use crate::tree::store::FocusTarget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Chooses from a dialog's focusable, enabled and shown widgets, in
/// document order and without its panel.
type Pick = Rc<dyn Fn(&[WidgetId]) -> Option<WidgetId>>;

/// How a modal overlay chooses what in it has the focus.
pub(crate) struct ModalFocus {
    pub pick: Pick,
    /// What takes the focus when `pick` finds nothing.
    pub panel: Option<ModalPanel>,
    /// The panel has the focus until the app or the user moves it (macOS).
    pub on_panel: bool,
}

/// A dialog's panel: focusable only while it has to be, so that it is no
/// Tab stop beside its controls.
pub(crate) struct ModalPanel {
    pub handle: FocusHandle,
    /// Its `Prop::Focusable`, once built.
    pub focusable: Rc<Cell<Option<Signal<bool>>>>,
}

/// A shown modal overlay's focus, in its [`OverlayRecord`].
pub(crate) struct ModalState {
    focus: ModalFocus,
    /// It has chosen once.
    opened: Cell<bool>,
    /// What it asked for that the backend has not reported yet.
    asked: Cell<Option<WidgetId>>,
    /// The focus was last seen in an overlay shown over it.
    over: Cell<bool>,
}

impl ModalState {
    pub fn new(focus: ModalFocus) -> Self {
        ModalState {
            focus,
            opened: Cell::new(false),
            asked: Cell::new(None),
            over: Cell::new(false),
        }
    }
}

/// Where the focus goes when a modal overlay closes: to what had it, else
/// to the nearest that can take it.
pub(crate) struct ReturnTo {
    window: WindowId,
    /// What could take the focus when it opened, in document order.
    order: Vec<WidgetId>,
    /// The place in `order` of what had it.
    at: usize,
    /// What the app asked for since, behind the overlay: that comes first,
    /// whether or not the overlay ever had the focus.
    asked: Cell<Option<FocusTarget>>,
    /// The modal overlay it was opened from, and where that one returns
    /// the focus to: for when both are closed at once.
    outer: Option<(NodeId, Rc<ReturnTo>)>,
}

/// A modal overlay that closed in this batch.
pub(crate) struct Returning {
    to: Rc<ReturnTo>,
    /// It had the focus, or nothing did.
    held: bool,
}

impl ReturnTo {
    /// For a modal overlay about to be shown in `window`. With the focus on
    /// nothing there, it returns only to what the app asks for.
    pub fn now(inner: &CoreInner, window: WindowId) -> Rc<ReturnTo> {
        // Shown by what closed another in this batch: in its place.
        let returning = &inner.presentation.chrome.returning;
        if let Some(r) = returning.iter().rev().find(|r| r.to.window == window) {
            return r.to.clone();
        }
        let modal = topmost(inner, window);
        let (mut order, mut at) = (Vec::new(), 0);
        let opener = inner.tree.focused;
        let opener = opener.filter(|id| inner.window_of_widget(*id) == Some(window));
        if let Some(opener) = opener {
            inside(inner, window, modal, &mut order);
            at = order.iter().position(|w| *w == opener).unwrap_or_else(|| {
                // Focusable to the backend only (a web view's page).
                order.insert(0, opener);
                0
            });
        }
        let outer = modal.and_then(|m| Some((m.host, m.returns.clone()?)));
        Rc::new(ReturnTo {
            window,
            order,
            at,
            asked: Cell::new(None),
            outer,
        })
    }

    /// What had the focus, or stands for it now.
    fn resolve(&self, inner: &CoreInner) -> Option<WidgetId> {
        let usable = |id: &WidgetId| {
            inner.window_of_widget(*id) == Some(self.window) && can_hold(inner, *id)
        };
        let (before, from) = self.order.split_at(self.at);
        // The opener, then outwards from it, what follows it first.
        let mut before = before.iter().rev();
        let mut from = from.iter();
        let nearest = from.next().filter(|id| usable(id));
        let nearest = nearest.or_else(|| loop {
            let (next, previous) = (from.next(), before.next());
            if next.is_none() && previous.is_none() {
                return None;
            }
            let mut pair = [next, previous].into_iter().flatten();
            if let Some(id) = pair.find(|id| usable(id)) {
                return Some(id);
            }
        });
        if let Some(id) = nearest {
            return Some(*id);
        }
        if let Some((host, to)) = &self.outer {
            if !shown(inner, *host) {
                return to.resolve(inner);
            }
        }
        if self.order.is_empty() {
            return None;
        }
        // All of it was built again: what is in the opener's place.
        let mut now = Vec::new();
        inside(inner, self.window, topmost(inner, self.window), &mut now);
        now.get(self.at.min(now.len().saturating_sub(1))).copied()
    }
}

/// The topmost open modal overlay of `window`.
fn topmost(inner: &CoreInner, window: WindowId) -> Option<&OverlayRecord> {
    let mut overlays = inner.presentation.chrome.overlays.iter().rev();
    overlays.find(|r| r.window == window && r.modal.is_some() && r.is_open())
}

fn shown(inner: &CoreInner, host: NodeId) -> bool {
    let mut overlays = inner.presentation.chrome.overlays.iter();
    overlays.any(|r| r.host == host && r.is_open())
}

/// What can take the focus in `modal`, or in all of `window`.
fn inside(
    inner: &CoreInner,
    window: WindowId,
    modal: Option<&OverlayRecord>,
    out: &mut Vec<WidgetId>,
) {
    let tree = &inner.tree;
    let key = match modal {
        Some(modal) => tree.key(modal.host).ok(),
        None => tree.window(window).map(|w| w.root),
    };
    if let Some(key) = key {
        collect_focusable(tree, key, out);
    }
}

/// Whether widget `id` is there, shown and enabled, so that the focus can
/// be on it. One a component made outside the tree (the editor in a
/// table's cell) counts as its place in the tree does.
fn can_hold(inner: &CoreInner, id: WidgetId) -> bool {
    inner.window_of_widget(id).is_some() && inner.tree.can_hold_focus(id) && inner.shows_widget(id)
}

/// Whether `target` can take the focus: see [`can_hold`]; a search field
/// while it is on the toolbar and enabled.
fn reachable(inner: &CoreInner, target: FocusTarget) -> bool {
    match target {
        FocusTarget::Widget(id) => can_hold(inner, id),
        FocusTarget::ToolbarItem { item, .. } => {
            inner.presentation.chrome.toolbar_item_enabled(item)
        }
    }
}

/// A search field asked for while disabled takes no focus, so it must not
/// stand for a window's last request ([`Tree::finish`](crate::tree::store));
/// neither may a widget that cannot have it, asked for after a field.
pub(super) fn drop_unreachable(inner: &mut CoreInner) {
    let toolbar = |t: &FocusTarget| matches!(t, FocusTarget::ToolbarItem { .. });
    if inner.tree.pending_focus.iter().any(toolbar) {
        let mut asked = std::mem::take(&mut inner.tree.pending_focus);
        asked.retain(|target| reachable(inner, *target));
        inner.tree.pending_focus = asked;
    }
}

/// Whether anything asked for in this batch can take the focus.
pub(super) fn asked(inner: &CoreInner) -> bool {
    let mut asked = inner.tree.pending_focus.iter();
    asked.any(|target| reachable(inner, *target))
}

/// Whether the focus is on something, or goes to something asked for.
fn taken(inner: &CoreInner) -> bool {
    asked(inner) || inner.tree.focused.is_some_and(|id| can_hold(inner, id))
}

fn window_of(inner: &CoreInner, target: FocusTarget) -> Option<WindowId> {
    match target {
        FocusTarget::Widget(id) => inner.window_of_widget(id),
        FocusTarget::ToolbarItem { window, .. } => Some(window),
    }
}

/// What [`UiCore::settle_focus`] is to do in one window.
struct Settled {
    focus: Option<WidgetId>,
    /// The panel's `Focusable`, where it changes.
    panel: Option<(Signal<bool>, bool)>,
}

/// Apply the rules to `window`, whose topmost modal overlay is open.
fn settle(inner: &mut CoreInner, window: WindowId) -> Option<Settled> {
    // What is hidden or disabled was not asked for. What is behind the
    // dialog gets the focus when that closes.
    let (asked, host) = {
        let record = topmost(inner, window)?;
        let host = record.host;
        let mut asked = None;
        let mut kept = inner.tree.pending_focus.clone();
        kept.retain(|&target| {
            if window_of(inner, target) != Some(window) {
                return true;
            }
            if !reachable(inner, target) {
                return false;
            }
            match target {
                FocusTarget::Widget(id) if place(inner, window, host, id) != Place::Behind => {
                    asked = Some(id);
                    true
                }
                _ => {
                    ask_behind(inner, window, target);
                    false
                }
            }
        });
        // A component's own request, for a widget it made outside the tree.
        for mutation in &inner.tree.mutations {
            if let Mutation::Focus { id } = mutation {
                let ours = inner.window_of_widget(*id) == Some(window)
                    && place(inner, window, host, *id) != Place::Behind;
                asked = asked.or(ours.then_some(*id));
            }
        }
        let host = record.host;
        inner.tree.pending_focus = kept;
        (asked, host)
    };
    let elsewhere = {
        let last = inner.tree.pending_focus.last();
        last.is_some_and(|target| window_of(inner, *target) != Some(window))
    };
    let record = topmost(inner, window)?;
    let modal = record.modal.as_ref()?;
    let opening = !modal.opened.replace(true);
    if elsewhere {
        return None;
    }
    let panel = modal.focus.panel.as_ref();
    let panel_id = panel.and_then(|p| p.handle.widget());
    let mut controls = Vec::new();
    inside(inner, window, Some(record), &mut controls);
    controls.retain(|id| Some(*id) != panel_id);
    let picked = (modal.focus.pick)(&controls);
    // With a panel, nothing to choose is no choice: a button that destroys
    // is left to the user.
    let rests =
        modal.focus.on_panel || controls.is_empty() || (panel.is_some() && picked.is_none());
    let panel_change = || {
        let signal = panel?.focusable.get()?;
        (signal.try_get()? != rests).then_some((signal, rests))
    };
    let keep = Some(Settled {
        focus: None,
        panel: None,
    });
    let stays = || {
        Some(Settled {
            focus: None,
            panel: panel_change(),
        })
    };
    if let Some(id) = asked {
        let over = place(inner, window, host, id) == Place::Over;
        modal.over.set(over);
        modal.asked.set((!over).then_some(id));
        return stays();
    }
    match inner.tree.focused {
        // The user is in another window: leave them there.
        Some(id) if inner.window_of_widget(id) != Some(window) => {
            if !opening {
                return keep;
            }
        }
        Some(id) => match place(inner, window, host, id) {
            Place::Over => {
                modal.over.set(true);
                return stays();
            }
            Place::Inside if can_hold(inner, id) && (rests || Some(id) != panel_id) => {
                modal.over.set(false);
                modal.asked.set(None);
                return stays();
            }
            _ => {}
        },
        None if opening => {}
        // The backend was asked, and has not said yet.
        None if modal.asked.get().is_some_and(|id| can_hold(inner, id)) => return keep,
        // The user left the window. The backend gives the focus back with
        // the window; asking now would bring the window to the front.
        None if inner.tree.focus_left => return keep,
        // What is over the dialog lost it, and sees to it.
        None if modal.over.get() && over(inner, window, host).next().is_some() => return keep,
        None => {}
    }
    let chosen = match rests {
        true => panel_id,
        false => picked.or_else(|| controls.first().copied()),
    };
    modal.over.set(false);
    modal.asked.set(chosen);
    Some(Settled {
        focus: chosen,
        panel: panel_change(),
    })
}

/// The app asked for `target`, which is behind the topmost modal overlay:
/// the undermost one it is behind returns the focus to it. A toolbar is
/// behind them all.
fn ask_behind(inner: &CoreInner, window: WindowId, target: FocusTarget) {
    let mut overlays = inner.presentation.chrome.overlays.iter();
    let covers = |r: &&OverlayRecord| {
        r.window == window
            && r.modal.is_some()
            && r.is_open()
            && match target {
                FocusTarget::Widget(id) => place(inner, window, r.host, id) == Place::Behind,
                FocusTarget::ToolbarItem { .. } => true,
            }
    };
    if let Some(to) = overlays.find(covers).and_then(|r| r.returns.as_ref()) {
        to.asked.set(Some(target));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// In the modal overlay.
    Inside,
    /// In an overlay shown over it.
    Over,
    Behind,
}

/// The open overlays of `window` shown over the one with `host`.
fn over(inner: &CoreInner, window: WindowId, host: NodeId) -> impl Iterator<Item = &OverlayRecord> {
    let overlays = inner.presentation.chrome.overlays.iter();
    let above = overlays.skip_while(move |r| r.host != host).skip(1);
    above.filter(move |r| r.window == window && r.is_open())
}

/// Whether widget `id` is behind a dialog, an alert or a file dialog, so that
/// the user can do nothing to it.
pub(super) fn is_behind(inner: &CoreInner, id: WidgetId) -> bool {
    let Some(window) = inner.window_of_widget(id) else {
        return false;
    };
    inner.presentation.alert_blocks(window)
        || inner.file_dialogs.values().any(|d| d.window == window)
        || topmost(inner, window)
            .is_some_and(|modal| place(inner, window, modal.host, id) == Place::Behind)
}

fn place(inner: &CoreInner, window: WindowId, host: NodeId, id: WidgetId) -> Place {
    if inner.widget_within(id, host) {
        Place::Inside
    } else if over(inner, window, host).any(|r| inner.widget_within(id, r.host)) {
        Place::Over
    } else {
        Place::Behind
    }
}

impl UiCore {
    /// Give the focus back that a closed dialog had, and see that each
    /// window with a dialog open has its focus in it, on something that can
    /// take it. Runs last in a batch: what the app did in it comes first.
    pub(super) fn settle_focus(&self) {
        let refocus = std::mem::take(&mut self.inner.borrow_mut().presentation.chrome.refocus);
        if !refocus.is_empty() {
            let _core = CurrentCoreGuard::enter(&self.inner);
            for refocus in &refocus {
                if !taken(&self.inner.borrow()) {
                    crate::reactive::batch(|| refocus());
                }
            }
            release_parked(&self.inner);
        }
        let settled: Vec<Settled> = {
            let mut inner = self.inner.borrow_mut();
            give_back(&mut inner);
            let mut windows: Vec<WindowId> = Vec::new();
            for record in &inner.presentation.chrome.overlays {
                if record.modal.is_some() && record.is_open() && !windows.contains(&record.window) {
                    windows.push(record.window);
                }
            }
            let settle = |window| settle(&mut inner, window);
            windows.into_iter().filter_map(settle).collect()
        };
        let changes: Vec<_> = settled.iter().filter_map(|s| s.panel).collect();
        if !changes.is_empty() {
            let _core = CurrentCoreGuard::enter(&self.inner);
            crate::reactive::batch(|| {
                for (focusable, to) in changes {
                    let _ = focusable.try_set(to);
                }
            });
            release_parked(&self.inner);
        }
        for id in settled.into_iter().filter_map(|s| s.focus) {
            if self.inner.borrow().tree.focused != Some(id) {
                super::focus::request_focus(&self.inner, id);
            }
        }
    }
}

/// Whether the focus is in the topmost modal overlay of its window.
pub(crate) fn focus_is_in_modal() -> bool {
    let in_modal = |core: Rc<RefCell<CoreInner>>| {
        let inner = core.try_borrow().ok()?;
        let focused = inner.tree.focused?;
        let modal = topmost(&inner, inner.window_of_widget(focused)?)?;
        Some(inner.widget_within(focused, modal.host))
    };
    let core = CURRENT_CORE.with(|slot| slot.borrow().clone());
    let core = core.and_then(|core| core.upgrade());
    core.and_then(in_modal).unwrap_or(false)
}

/// Ask for what the app wanted behind the dialogs closed in this batch, and
/// for the focus they had taken, unless something else was asked for since.
fn give_back(inner: &mut CoreInner) {
    let returning = std::mem::take(&mut inner.presentation.chrome.returning);
    let mut done: Vec<WindowId> = Vec::new();
    for Returning { to, .. } in returning.iter().rev() {
        if !done.contains(&to.window) {
            done.push(to.window);
            give_asked(inner, to.window, &returning);
        }
    }
    done.clear();
    // The last closed knows where those it was opened from return to.
    for Returning { to, .. } in returning.iter().rev().filter(|r| r.held) {
        let window = to.window;
        if done.contains(&window) {
            continue;
        }
        done.push(window);
        // A dialog shown since has the focus; it has `to` for later.
        let followed = topmost(inner, window)
            .and_then(|r| r.returns.as_ref())
            .is_some_and(|returns| Rc::ptr_eq(returns, to));
        if taken(inner) || followed {
            continue;
        }
        if let Some(id) = to.resolve(inner) {
            ask(inner, FocusTarget::Widget(id));
        }
    }
}

/// Ask for what the app wanted in `window` behind those of `closed`, whatever
/// has the focus there: what is behind a dialog can keep it for the core.
fn give_asked(inner: &mut CoreInner, window: WindowId, closed: &[Returning]) {
    let ours = closed.iter().rev().filter(|r| r.to.window == window);
    let wanted = ours.filter_map(|r| r.to.asked.get());
    // Not what was in one of them.
    let mut wanted = wanted.filter(|target| window_of(inner, *target) == Some(window));
    if topmost(inner, window).is_some() {
        // Another is open: it is for when that closes.
        if let Some(target) = wanted.next() {
            ask_behind(inner, window, target);
        }
        return;
    }
    let target = wanted.find(|target| reachable(inner, *target));
    // In a window the user left, it would bring that to the front.
    let left = match inner.tree.focused {
        Some(id) => inner.window_of_widget(id) != Some(window),
        None => inner.tree.focus_left,
    };
    if let Some(target) = target.filter(|_| !left && !asked(inner)) {
        ask(inner, target);
    }
}

/// Ask for the focus for `target`, unless it has it.
fn ask(inner: &mut CoreInner, target: FocusTarget) {
    match target {
        FocusTarget::Widget(id) if inner.tree.focused == Some(id) => {}
        // A component's own, as it would ask itself: the tree has no window
        // for it.
        FocusTarget::Widget(id) if !inner.tree.knows(id) => {
            inner.tree.mutations.push(Mutation::Focus { id });
        }
        target => inner.tree.ask_focus(target),
    }
}

/// See [`OverlayMount::or_else`](super::overlay::OverlayMount).
pub(super) fn or_else(core: &Rc<RefCell<CoreInner>>, refocus: Rc<dyn Fn()>) {
    if let Ok(mut inner) = core.try_borrow_mut() {
        inner.presentation.chrome.refocus.push(refocus);
    }
}

/// A modal overlay closed; it `held` the focus, or nothing did.
pub(super) fn closed(core: &Rc<RefCell<CoreInner>>, returns: &Rc<ReturnTo>, held: bool) {
    if let Ok(mut inner) = core.try_borrow_mut() {
        // In a window the user left, that would bring it to the front.
        let held = held && !inner.tree.focus_left;
        if held || returns.asked.get().is_some() {
            let to = returns.clone();
            inner
                .presentation
                .chrome
                .returning
                .push(Returning { to, held });
        }
    }
}
