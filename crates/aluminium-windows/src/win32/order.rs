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
//! The other exception is content that overlaps: the overlay layer (a
//! popover's scrim and panel, a toast, an in-window dialog) comes after the
//! window's content in document order and lies over it, and inside a dialog
//! the panel lies over the scrim. The contract puts a later overlapping
//! sibling above (it is drawn on top and hit first). After each batch,
//! [`stack_overlaps`] lifts every sibling whose frame overlaps an earlier
//! one above everything earlier, later ones higher; siblings that overlap
//! nothing keep the document-order z-order. A lifted widget is first in Tab
//! and UI Automation order, which suits an overlay (it is what the user
//! acts on).
//!
//! A `NumberInput` is two sibling windows, the `EDIT` and its up-down. The
//! up-down always sits directly below its `EDIT`, so the pair moves as one
//! and other widgets never land between them.

use std::collections::HashSet;
use std::rc::Rc;

use aluminium_core::protocol::{NativeParent, Rect, WidgetId};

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
    record_order(&mut shared.state.borrow_mut(), id, before);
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

/// Keep a parent's document order (`State::top_order`) for widget `id`
/// placed before `before` (or last).
fn record_order(st: &mut State, id: WidgetId, before: Option<WidgetId>) {
    let Some(parent) = st.widgets.get(&id.0).map(|w| w.parent) else {
        return;
    };
    let order = st.top_order.entry(parent).or_default();
    if let Some(at) = order.iter().rposition(|o| *o == id) {
        order.remove(at);
    }
    let at = before
        .and_then(|b| order.iter().position(|o| *o == b))
        .unwrap_or(order.len());
    order.insert(at, id);
    st.restack.insert(parent);
}

/// A widget under `parent` changed geometry, visibility or order: its
/// siblings' overlaps are stacked again after the batch.
pub(super) fn touch(st: &mut State, parent: NativeParent) {
    st.restack.insert(parent);
}

/// Widget `id` under `parent` is being destroyed (its children are gone).
pub(super) fn forget(st: &mut State, parent: NativeParent, id: WidgetId) {
    if let Some(order) = st.top_order.get_mut(&parent) {
        if let Some(at) = order.iter().position(|o| *o == id) {
            order.remove(at);
        }
    }
    for own in [
        NativeParent::SurfaceContent(id),
        NativeParent::ScrollContent(id),
    ] {
        st.top_order.remove(&own);
        st.restack.remove(&own);
        st.shadowed.remove(&own);
    }
    st.restack.insert(parent);
    st.lifted.remove(&id.0);
}

/// Lift overlapping siblings above the earlier ones they overlap (see the
/// module docs). Called after a batch's frames are applied, for the parents
/// whose children changed (`touch`).
pub(super) fn stack_overlaps(shared: &Shared) {
    let parents: Vec<NativeParent> = {
        let mut st = shared.state.borrow_mut();
        let dirty = std::mem::take(&mut st.restack);
        dirty
            .into_iter()
            .filter(|p| parent_hwnd(&st, *p).is_some())
            .collect()
    };
    for parent in parents {
        stack_parent(shared, parent);
    }
}

/// By how much two frames must overlap, in points on both axes, to count:
/// neighbours whose edges meet may miss by a rounding error.
const OVERLAP: f32 = 0.5;

/// Which of `frames` (in document order, `None` when not shown) overlap an
/// earlier one.
fn overlapping(frames: &[Option<Rect>]) -> Vec<usize> {
    // Sweep down the page: only frames whose vertical spans meet are
    // compared, so a long list costs its sort.
    let mut order: Vec<(usize, Rect)> = frames
        .iter()
        .enumerate()
        .filter_map(|(i, f)| f.map(|f| (i, f)))
        .collect();
    order.sort_by(|a, b| a.1.y.total_cmp(&b.1.y));
    let mut active: Vec<(usize, Rect)> = Vec::new();
    let mut out = Vec::new();
    for (i, f) in order {
        active.retain(|(_, a)| a.y + a.height > f.y + OVERLAP);
        for (j, a) in &active {
            let tall = f.y + f.height > a.y + OVERLAP;
            if tall && a.x + a.width > f.x + OVERLAP && f.x + f.width > a.x + OVERLAP {
                out.push(i.max(*j));
            }
        }
        active.push((i, f));
    }
    out.sort_unstable();
    out.dedup();
    out
}

fn stack_parent(shared: &Shared, parent: NativeParent) {
    shared.state.borrow_mut().stack_passes += 1;
    let (z, doc, lifted) = {
        let st = shared.state.borrow();
        let Some(order) = st.top_order.get(&parent) else {
            return;
        };
        // The movable siblings (not backdrops, which stay at the bottom).
        let doc: Vec<WidgetId> = order
            .iter()
            .copied()
            .filter(|id| st.widgets.get(&id.0).is_some_and(|w| !w.backdrop))
            .collect();
        // Shown: not hidden itself (an ancestor may be, or a window not
        // shown yet in its creating batch).
        let shown = |id: &WidgetId| -> Option<Rect> {
            let w = st.widgets.get(&id.0)?;
            (!w.hidden && w.frame.width > 0.0 && w.frame.height > 0.0).then_some(w.frame)
        };
        let frames: Vec<Option<Rect>> = doc.iter().map(shown).collect();
        let lifted: HashSet<u64> = overlapping(&frames).into_iter().map(|i| doc[i].0).collect();
        if lifted.is_empty() && !doc.iter().any(|id| st.lifted.contains(&id.0)) {
            return; // in document order already (`place`)
        }
        // Current z-order, top to bottom.
        let z: Vec<WidgetId> = native_children(&st, parent)
            .into_iter()
            .filter(|id| st.widgets.get(&id.0).is_some_and(|w| !w.backdrop))
            .collect();
        (z, doc, lifted)
    };
    // Wanted z-order: lifted siblings last-in-document-order on top, then
    // the rest in document order.
    let wanted: Vec<WidgetId> = doc
        .iter()
        .rev()
        .filter(|id| lifted.contains(&id.0))
        .chain(doc.iter().filter(|id| !lifted.contains(&id.0)))
        .copied()
        .collect();
    {
        let mut st = shared.state.borrow_mut();
        for id in &doc {
            if lifted.contains(&id.0) {
                st.lifted.insert(id.0);
            } else {
                st.lifted.remove(&id.0);
            }
        }
    }
    if wanted == z {
        return;
    }
    let hwnds: Vec<(HWND, Option<HWND>)> = {
        let st = shared.state.borrow();
        wanted
            .iter()
            .filter_map(|id| st.widgets.get(&id.0))
            .map(|w| (w.hwnd, w.number.as_ref().map(|n| n.updown)))
            .collect()
    };
    // Top down: each window directly below the previous one placed.
    let mut after = HWND::default(); // HWND_TOP
    for (hwnd, satellite) in hwnds {
        set_z(hwnd, after);
        after = hwnd;
        if let Some(updown) = satellite {
            set_z(updown, hwnd);
            after = updown;
        }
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

/// Siblings listed in z-order (top first) put back in the recorded
/// document order (`State::top_order`).
fn in_document_order(st: &State, parent: NativeParent, z: Vec<WidgetId>) -> Vec<WidgetId> {
    let Some(order) = st.top_order.get(&parent) else {
        return z;
    };
    let present: HashSet<WidgetId> = z.iter().copied().collect();
    let recorded: HashSet<WidgetId> = order.iter().copied().collect();
    order
        .iter()
        .copied()
        .filter(|id| present.contains(id))
        .chain(z.into_iter().filter(|id| !recorded.contains(id)))
        .collect()
}

/// The widgets among `parent`'s child windows in document (core) order,
/// whatever `stack_overlaps` did to their z-order.
pub(super) fn document_children(st: &State, parent: NativeParent) -> Vec<WidgetId> {
    in_document_order(st, parent, native_children(st, parent))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Option<Rect> {
        Some(Rect {
            x,
            y,
            width: w,
            height: h,
        })
    }

    #[test]
    fn the_later_of_two_overlapping_frames_is_lifted() {
        let scrim = rect(0.0, 0.0, 400.0, 300.0);
        let panel = rect(100.0, 100.0, 200.0, 100.0);
        assert_eq!(overlapping(&[scrim, panel]), vec![1]);
        assert_eq!(overlapping(&[panel, scrim]), vec![1]);
        assert_eq!(overlapping(&[scrim, None, panel, panel]), vec![2, 3]);
        assert_eq!(
            overlapping(&[
                rect(0.0, 0.0, 50.0, 50.0),
                rect(60.0, 0.0, 50.0, 50.0),
                scrim
            ]),
            vec![2]
        );
    }

    #[test]
    fn neighbours_that_meet_within_rounding_do_not_overlap() {
        let rows: Vec<_> = (0..1000)
            .map(|i| rect(0.0, i as f32 * 33.333_332, 200.0, 33.333_34))
            .collect();
        assert_eq!(overlapping(&rows), Vec::<usize>::new());
        let columns = [
            rect(0.0, 0.0, 66.666_67, 20.0),
            rect(66.666_66, 0.0, 10.0, 20.0),
        ];
        assert_eq!(overlapping(&columns), Vec::<usize>::new());
    }
}
