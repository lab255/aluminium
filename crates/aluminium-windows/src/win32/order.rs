//! Native sibling order: `Create { before }` and `Mutation::Reorder`.
//!
//! The contract requires native sibling order to equal document order,
//! because keyboard focus order and the accessibility tree follow it. On
//! Win32 both follow the **z-order** of a parent's children, top to bottom:
//! the dialog manager (`IsDialogMessageW`, `GetNextDlgTabItem`) walks
//! `GW_HWNDNEXT` from the topmost child, and UI Automation lists an HWND's
//! children in the same order. So the first widget in document order is
//! the topmost child, and each later sibling sits below the one before it.
//!
//! That puts earlier siblings *above* later ones, the reverse of the
//! contract's painting note ("later siblings above earlier ones"). Tab
//! order and the accessibility tree are what the order is for, and the
//! core's layouts never overlap siblings, so nothing paints differently.
//!
//! The exception is a backdrop (`Prop::Backdrop`): a surface that lies
//! behind the later siblings overlapping it, such as a form section's
//! background behind its rows. Above them it would paint over them, so a
//! backdrop always sits at the bottom of its siblings' z-order, and no
//! other sibling is ever placed below a backdrop. A backdrop is neither a
//! tab stop nor in the UI Automation tree (it is AT-hidden), so moving it
//! changes neither order.
//!
//! A `NumberInput` is two sibling windows, the `EDIT` and its up-down. The
//! up-down always sits directly below its `EDIT`, so the pair moves as one
//! and other widgets never land between them.

use std::rc::Rc;

use aluminium_core::protocol::{NativeParent, WidgetId};

use super::state::{Shared, State};
use super::util::key;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindow, SetWindowPos, GW_CHILD, GW_HWNDLAST, GW_HWNDNEXT, GW_HWNDPREV, HWND_BOTTOM,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE,
};

/// Place widget `id` immediately before its sibling `before` in z-order
/// (document order), or last when `before` is `None` or unknown. A
/// `before` that is not a sibling (a contract violation) appends.
///
/// A backdrop goes to the bottom instead, and a widget placed last (or
/// before a backdrop) goes directly above its siblings' backdrops.
pub(super) fn place(shared: &Rc<Shared>, id: WidgetId, before: Option<WidgetId>) {
    let (hwnd, satellite, anchor, backdrop, backdrops) = {
        let st = shared.state.borrow();
        let Some(w) = st.widgets.get(&id.0) else {
            debug_assert!(false, "place: unknown widget {id}");
            return;
        };
        let anchor = before.and_then(|b| {
            let sibling = st.widgets.get(&b.0)?;
            (sibling.parent == w.parent && b != id).then_some((sibling.hwnd, sibling.backdrop))
        });
        debug_assert!(
            before.is_none() || anchor.is_some(),
            "{id}: `before` {before:?} is not a sibling"
        );
        // The siblings' backdrops, from the per-parent index: placing a
        // widget costs its parent's backdrop count, not the widget count.
        let backdrops: Vec<HWND> = st
            .backdrops
            .get(&w.parent)
            .into_iter()
            .flatten()
            .filter(|other| **other != id.0)
            .filter_map(|other| st.widgets.get(other).map(|s| s.hwnd))
            .collect();
        (
            w.hwnd,
            w.number.as_ref().map(|n| n.updown),
            anchor,
            w.backdrop,
            backdrops,
        )
    };
    if backdrop {
        set_z(hwnd, HWND_BOTTOM);
        return;
    }
    // A sibling never goes below a backdrop: "last" is directly above them.
    let anchor = match anchor {
        Some((_, true)) | None => above_backdrops(hwnd, satellite, &backdrops),
        Some((anchor, false)) => Some(anchor),
    };
    // Already directly before `anchor` (or last), with the pair together.
    let joined = satellite.is_none_or(|s| next(hwnd) == Some(s));
    if joined && next(satellite.unwrap_or(hwnd)) == anchor {
        return;
    }
    let after = match anchor {
        Some(anchor) => {
            // The window above the anchor, not counting the pair itself.
            let mut above = previous(anchor);
            while let Some(p) = above.filter(|p| *p == hwnd || Some(*p) == satellite) {
                above = previous(p);
            }
            // None: the anchor is the first child, so go to the top
            // (`HWND(0)` is `HWND_TOP`).
            above.unwrap_or_default()
        }
        None => HWND_BOTTOM,
    };
    set_z(hwnd, after);
    if let Some(updown) = satellite {
        set_z(updown, hwnd);
    }
}

/// The window a widget placed last should sit directly above: the topmost
/// of its siblings' backdrops (which stay at the bottom), or `None` (the
/// bottom) when it has none. `hwnd` and its `satellite` are not counted.
fn above_backdrops(hwnd: HWND, satellite: Option<HWND>, backdrops: &[HWND]) -> Option<HWND> {
    if backdrops.is_empty() {
        return None;
    }
    // From the bottom up, past the backdrops (and the widget itself).
    // SAFETY: plain window-manager query on a live window.
    let mut at = unsafe { GetWindow(hwnd, GW_HWNDLAST) }
        .ok()
        .filter(|h| !h.0.is_null());
    let mut topmost = None;
    while let Some(h) = at {
        if backdrops.contains(&h) {
            topmost = Some(h);
        } else if h != hwnd && Some(h) != satellite {
            break;
        }
        at = previous(h);
    }
    topmost
}

/// Set widget `id`'s `Backdrop` flag and keep the per-parent index
/// (`State::backdrops`) in step. Returns whether the flag changed.
pub(super) fn set_backdrop(st: &mut State, id: WidgetId, backdrop: bool) -> bool {
    let Some(w) = st.widgets.get_mut(&id.0) else {
        return false;
    };
    if std::mem::replace(&mut w.backdrop, backdrop) == backdrop {
        return false;
    }
    let parent = w.parent;
    if backdrop {
        st.backdrops.entry(parent).or_default().insert(id.0);
    } else {
        forget_backdrop(st, parent, id);
    }
    true
}

/// Drop widget `id` from `parent`'s backdrop index (it stopped being a
/// backdrop, or it is being destroyed).
pub(super) fn forget_backdrop(st: &mut State, parent: NativeParent, id: WidgetId) {
    if let Some(set) = st.backdrops.get_mut(&parent) {
        set.remove(&id.0);
        if set.is_empty() {
            st.backdrops.remove(&parent);
        }
    }
}

/// Restack widget `id` after its `Backdrop` prop changed: to the bottom as
/// a backdrop, else last among its siblings (directly above any backdrops).
pub(super) fn restack(shared: &Rc<Shared>, id: WidgetId) {
    place(shared, id, None);
}

/// The sibling directly above `hwnd` in z-order.
fn previous(hwnd: HWND) -> Option<HWND> {
    // SAFETY: plain window-manager query on a live window.
    unsafe { GetWindow(hwnd, GW_HWNDPREV) }
        .ok()
        .filter(|h| !h.0.is_null())
}

/// The sibling directly below `hwnd` in z-order.
fn next(hwnd: HWND) -> Option<HWND> {
    // SAFETY: plain window-manager query on a live window.
    unsafe { GetWindow(hwnd, GW_HWNDNEXT) }
        .ok()
        .filter(|h| !h.0.is_null())
}

/// Move `hwnd` directly below `after` in z-order (`HWND(0)` = top,
/// `HWND_BOTTOM` = bottom), touching nothing else.
fn set_z(hwnd: HWND, after: HWND) {
    // SAFETY: hwnd is a live child window; SWP_NOMOVE | SWP_NOSIZE keep
    // its frame, SWP_NOACTIVATE its activation.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
}

/// The native parent window of a protocol parent.
pub(super) fn parent_hwnd(st: &State, parent: NativeParent) -> Option<HWND> {
    match parent {
        NativeParent::Window(w) => st.windows.get(&w.0).map(|d| d.hwnd),
        NativeParent::ScrollContent(s) | NativeParent::SurfaceContent(s) => {
            st.widgets.get(&s.0).map(|d| d.hwnd)
        }
        _ => None,
    }
}

/// The widgets among `parent`'s child windows, in z-order (top first),
/// read from the window manager. Satellite windows (a NumberInput's
/// up-down) count once, with their widget; windows that are not widgets
/// (tooltips are not children) are skipped.
pub(super) fn native_children(st: &State, parent: NativeParent) -> Vec<WidgetId> {
    let Some(parent_hwnd) = parent_hwnd(st, parent) else {
        return Vec::new();
    };
    let mut out: Vec<WidgetId> = Vec::new();
    // SAFETY: plain window-manager queries on live windows.
    let mut child = unsafe { GetWindow(parent_hwnd, GW_CHILD) }.ok();
    while let Some(hwnd) = child.filter(|h| !h.0.is_null()) {
        if let Some(id) = st.widget_ids.get(&key(hwnd)) {
            let ours = st.widgets.get(&id.0).is_some_and(|w| w.parent == parent);
            if ours && out.last() != Some(id) {
                out.push(*id);
            }
        }
        // SAFETY: as above.
        child = unsafe { GetWindow(hwnd, GW_HWNDNEXT) }.ok();
    }
    out
}
