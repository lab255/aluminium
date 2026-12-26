//! Where a focused list's focus visual goes. A list takes the focus as one
//! control and its rows never do, so the visual says which row the keyboard
//! moves from, as WinUI's does: it is round the selected row when that is
//! the only one and all of it can be seen (`theme::focused_row`).
//!
//! Otherwise it is round the list, so that the focus always shows: with no
//! row selected, with several (nothing says which of them the keyboard
//! moves from), and with the row scrolled or cut off, where its own visual
//! would be cut too. The scroll view of a list that scrolls covers the list,
//! so it leaves the visual's strip to it (`order::apply_region`), and
//! its scroll bar stays inside.
//!
//! When it shows at all is `cues.rs`'s.

use std::rc::Rc;

use aluminium_core::protocol::{AccessibilityRole, NativeParent, Rect, WidgetId, WidgetKind};
use aluminium_core::theme::{focused_row, FocusRow};

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{InvalidateRect, MapWindowPoints};
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClientRect, GetWindowRect, IsWindowVisible, GA_PARENT, GA_ROOT,
};

use super::appearance::Palette;
use super::draw::Ring;
use super::state::{Shared, State, WidgetData};
use super::util::key;
use crate::logic::to_px;

/// Left, top, width and height.
pub(super) type Px = (i32, i32, i32, i32);

/// The focused list, while the focus shows, and where.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct ListFocus {
    list: WidgetId,
    at: At,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum At {
    /// Round `row`, but for `clear` pixels at its trailing edge, which a
    /// scroll bar lies over.
    Row { row: WidgetId, clear: i32 },
    /// Round the list, `width` pixels wide; `under` is the scroll view that
    /// fills it, and the list's rectangle in its pixels.
    List {
        width: i32,
        under: Option<(WidgetId, (i32, i32, i32, i32))>,
    },
}

/// The list and the row its focus visual is round, and what that keeps
/// clear at the row's trailing edge.
pub(super) fn row(shared: &Shared) -> Option<(WidgetId, WidgetId, i32)> {
    let ListFocus { list, at } = shared.list_focus.get()?;
    match at {
        At::Row { row, clear } => Some((list, row, clear)),
        At::List { .. } => None,
    }
}

/// The strips of widget `id`'s window, left, top, width and height, that the
/// focus visual of the list under it needs, or its table's.
pub(super) fn strips_over(shared: &Shared, id: WidgetId) -> Vec<Px> {
    match shared.list_focus.get().map(|f| f.at) {
        Some(At::List {
            width,
            under: Some((scroll, (x, y, w, h))),
        }) if scroll == id => strips((x, y, w, h), width),
        _ => shared
            .host_strips
            .borrow()
            .get(&id.0)
            .cloned()
            .unwrap_or_default(),
    }
}

/// The strips `width` wide inside the edges of a rectangle.
pub(super) fn strips((x, y, w, h): Px, width: i32) -> Vec<Px> {
    vec![
        (x, y, w, width),
        (x, y + h - width, w, width),
        (x, y, width, h),
        (x + w - width, y, width, h),
    ]
}

/// Leave `strips` of table `id`'s body, in its pixels, to the ring of its
/// focused row, instead of what they were: the cells hosted there give them
/// up.
pub(super) fn set_host_strips(shared: &Shared, id: WidgetId, strips: Vec<Px>) {
    let hosts: Vec<(u64, HWND)> = {
        let Ok(st) = shared.state.try_borrow() else {
            return;
        };
        let hosted =
            |w: &WidgetData| matches!(w.parent, NativeParent::TableCell(k) if k.table == id);
        let hosts = st.widgets.iter().filter(|(_, w)| hosted(w));
        hosts.map(|(host, w)| (*host, w.hwnd)).collect()
    };
    leave_strips(shared, hosts, &strips);
}

/// The same for the ring that surface `id` has round its parts
/// (`theme::ring_frame`), which it draws and they cover: a check box starts
/// at the edge of its frame.
pub(super) fn set_part_strips(shared: &Shared, id: WidgetId, strips: Vec<Px>) {
    let parts: Vec<(u64, HWND)> = {
        let Ok(st) = shared.state.try_borrow() else {
            return;
        };
        let inside = st.top_order.get(&NativeParent::SurfaceContent(id));
        let parts = inside.into_iter().flatten();
        parts
            .filter_map(|part| Some((part.0, st.widgets.get(&part.0)?.hwnd)))
            .collect()
    };
    leave_strips(shared, parts, &strips);
}

/// What the ring of surface `id` goes round, if that is not all of it
/// (`theme::rings_its_parts`): the frames, in its pixels, of what shows in
/// it.
pub(super) fn ringed_parts(st: &State, id: WidgetId) -> Option<Vec<Rect>> {
    let paints = |w: &WidgetData| {
        w.background.is_some_and(|c| c.a > 0) || super::behind::border(w, 96).is_some()
    };
    let w = st.widgets.get(&id.0)?;
    if paints(w) || !aluminium_core::theme::rings_its_parts(w.a11y.role) {
        return None;
    }
    let mut parts = Vec::new();
    let mut inside = vec![(id, (0, 0))];
    while let Some((at, (dx, dy))) = inside.pop() {
        let children = st.top_order.get(&NativeParent::SurfaceContent(at));
        for child in children.into_iter().flatten() {
            let Some(w) = st.widgets.get(&child.0).filter(|w| !w.hidden) else {
                continue;
            };
            let (x, y, width, height) = super::behind::rect_px(st, w);
            let (x, y) = (x + dx, y + dy);
            if w.kind == WidgetKind::Surface && !paints(w) {
                inside.push((*child, (x, y)));
            } else {
                parts.push(Rect::new(x as f32, y as f32, width as f32, height as f32));
            }
        }
    }
    Some(parts)
}

/// Widget `id` moved: the ring that the focused surface it is in has round
/// its parts goes elsewhere.
pub(super) fn part_moved(shared: &Shared, id: WidgetId) {
    let st = shared.state.borrow();
    // SAFETY: a plain query.
    let focus = unsafe { GetFocus() };
    let Some(on) = st.widget_ids.get(&key(focus)).copied() else {
        return;
    };
    let within = |parent: Option<NativeParent>| match parent {
        Some(NativeParent::SurfaceContent(p)) => Some(p),
        _ => None,
    };
    let mut at = Some(id);
    while let Some(inside) = at {
        at = within(st.widgets.get(&inside.0).map(|w| w.parent));
        if at == Some(on) && ringed_parts(&st, on).is_some() {
            // SAFETY: a live window of this thread.
            let _ = unsafe { InvalidateRect(Some(focus), None, false) };
            return;
        }
    }
}

/// Have each of `windows` leave out what of `strips`, in its parent's pixels,
/// it covers, instead of what it left out before.
fn leave_strips(shared: &Shared, windows: Vec<(u64, HWND)>, strips: &[Px]) {
    let hosts: Vec<(WidgetId, HWND, Vec<Px>)> = {
        windows
            .into_iter()
            .map(|(host, hwnd)| {
                let mut at = RECT::default();
                // SAFETY: plain queries on live windows of this thread.
                let body = unsafe { GetAncestor(hwnd, GA_PARENT) };
                if let Some(r) = client_in(hwnd, Some(body)) {
                    at = r;
                }
                let over = strips.iter().filter(|(x, y, sw, sh)| {
                    *x < at.right && at.left < x + sw && *y < at.bottom && at.top < y + sh
                });
                let own = over.map(|(x, y, sw, sh)| (x - at.left, y - at.top, *sw, *sh));
                (WidgetId(host), hwnd, own.collect())
            })
            .collect()
    };
    for (host, hwnd, strips) in hosts {
        let same = {
            let mut all = shared.host_strips.borrow_mut();
            let was = if strips.is_empty() {
                all.remove(&host.0)
            } else {
                all.insert(host.0, strips.clone())
            };
            was.unwrap_or_default() == strips
        };
        if !same {
            super::order::apply_region(shared, host, hwnd);
        }
    }
}

/// How far in from the edges of scroll view `id`, `(w, h)` pixels, the focus
/// visual of the list under it reaches: nothing without one.
pub(super) fn ring_over(shared: &Shared, id: WidgetId, (w, h): (i32, i32)) -> RECT {
    match shared.list_focus.get().map(|f| f.at) {
        Some(At::List {
            width,
            under: Some((scroll, (x, y, lw, lh))),
        }) if scroll == id => RECT {
            left: (x + width).max(0),
            top: (y + width).max(0),
            right: (w - (x + lw - width)).max(0),
            bottom: (h - (y + lh - width)).max(0),
        },
        _ => RECT::default(),
    }
}

/// The selection, the focus, whether it shows, or what can be seen of a
/// list may have changed: move the focus visual to where it goes now.
pub(super) fn update(shared: &Rc<Shared>) {
    // SAFETY: a plain query.
    set(shared, unsafe { GetFocus() });
}

/// As [`update`], with the focus on `focus`: during `WM_SETFOCUS` and
/// `WM_KILLFOCUS`, whose windows it is passing between.
pub(super) fn set(shared: &Rc<Shared>, focus: HWND) {
    let list = focused_list(&shared.state.borrow(), focus);
    // The theme is read with nothing borrowed.
    let now = list.and_then(|(list, dpi)| {
        let palette = Palette::Light; // the ring's width has no colour
        let ring = Ring::of(shared, list, palette, dpi, palette.face());
        list_focus(
            &shared.state.borrow(),
            focus,
            list,
            ring.bands.depth() as i32,
        )
    });
    let was = shared.list_focus.replace(now);
    if was == now {
        return;
    }
    let window = |id: WidgetId| shared.state.borrow().widgets.get(&id.0).map(|w| w.hwnd);
    for ListFocus { list, at } in [was, now].into_iter().flatten() {
        let on = match at {
            At::Row { row, .. } => Some(row),
            At::List { under, .. } => {
                let scroll = under.map(|(scroll, _)| scroll);
                if let Some((id, hwnd)) = scroll.and_then(|id| Some((id, window(id)?))) {
                    super::order::apply_region(shared, id, hwnd);
                    super::overlay_scroll::update(shared, id);
                }
                None
            }
        };
        for hwnd in [Some(list), on].into_iter().flatten().filter_map(window) {
            // SAFETY: a live window of this thread.
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
    }
}

/// The list that has the focus and shows it, and its window's DPI.
fn focused_list(st: &State, focus: HWND) -> Option<(WidgetId, u32)> {
    let list = *st.widget_ids.get(&key(focus))?;
    let w = st.widgets.get(&list.0)?;
    let is_list = w.kind == WidgetKind::Surface
        && w.focusable
        && w.a11y.role == Some(AccessibilityRole::List);
    let shows = is_list && super::procs::focus_cues_shown(focus);
    shows.then(|| (list, st.windows.get(&w.window.0).map_or(96, |d| d.dpi)))
}

/// Where the focus visual of `list`, `width` pixels wide, goes.
fn list_focus(st: &State, focus: HWND, list: WidgetId, width: i32) -> Option<ListFocus> {
    let dpi = st.windows.get(&st.widgets.get(&list.0)?.window.0)?.dpi;
    // Only a selected row is looked at closely, and no further than two.
    let rows = rows(st, list).into_iter().map(|(id, w)| {
        let selected = w.a11y.selected;
        let clear = (selected && w.a11y.themed.enabled)
            .then(|| clear_of_bars(st, w.hwnd, dpi))
            .flatten();
        FocusRow {
            row: (id, clear.unwrap_or(0)),
            selected,
            enabled: w.a11y.themed.enabled,
            whole: clear.is_some(),
        }
    });
    let on_row = focused_row(rows).map(|(row, clear)| At::Row { row, clear });
    let at = on_row.unwrap_or_else(|| {
        let inside = st.top_order.get(&NativeParent::SurfaceContent(list));
        let under = inside.into_iter().flatten().find_map(|id| {
            let scroll = st.widgets.get(&id.0)?;
            let shown = scroll.kind == WidgetKind::Scroll && !scroll.hidden;
            shown.then_some((*id, client_in(focus, Some(scroll.hwnd))?))
        });
        At::List {
            width,
            under: under.map(|(id, r)| (id, (r.left, r.top, r.right - r.left, r.bottom - r.top))),
        }
    });
    Some(ListFocus { list, at })
}

/// The rows of `list`, in document order within what holds them.
fn rows(st: &State, list: WidgetId) -> Vec<(WidgetId, &WidgetData)> {
    let mut rows = Vec::new();
    let mut inside = vec![list];
    while let Some(id) = inside.pop() {
        let children = [
            NativeParent::SurfaceContent(id),
            NativeParent::ScrollContent(id),
        ];
        for child in children
            .iter()
            .filter_map(|p| st.top_order.get(p))
            .flatten()
        {
            let Some(w) = st.widgets.get(&child.0) else {
                continue;
            };
            match w.a11y.role {
                Some(AccessibilityRole::ListItem) => rows.push((*child, w)),
                // A list inside this one has a selection of its own.
                Some(AccessibilityRole::List) => {}
                _ => inside.push(*child),
            }
        }
    }
    rows
}

/// `None` if anything `hwnd` is inside cuts part of it off, else how much of
/// its trailing edge the scroll bars of the views it is in may cover.
fn clear_of_bars(st: &State, hwnd: HWND, dpi: u32) -> Option<i32> {
    let mut rect = RECT::default();
    // SAFETY: plain queries on live windows of this thread.
    let root = unsafe {
        if !IsWindowVisible(hwnd).as_bool() || GetWindowRect(hwnd, &mut rect).is_err() {
            return None;
        }
        GetAncestor(hwnd, GA_ROOT)
    };
    let mut clear = 0;
    let mut inside = hwnd;
    while inside != root {
        // SAFETY: a plain query.
        inside = unsafe { GetAncestor(inside, GA_PARENT) };
        let r = client_in(inside, None)?;
        if rect.left < r.left || rect.top < r.top || rect.right > r.right || rect.bottom > r.bottom
        {
            return None;
        }
        let widget = st.widget_ids.get(&key(inside));
        let overflows = widget
            .and_then(|id| st.widgets.get(&id.0))
            .is_some_and(|w| {
                let content = w.scroll.as_ref().map_or(0.0, |s| s.content.height);
                !w.classic_bars && to_px(content, dpi) > to_px(w.frame.height, dpi)
            });
        if overflows {
            clear = clear.max(rect.right - (r.right - super::overlay_scroll::room(dpi)));
        }
    }
    Some(clear)
}

/// `hwnd`'s client area in `other`'s pixels, or the screen's.
pub(super) fn client_in(hwnd: HWND, other: Option<HWND>) -> Option<RECT> {
    let mut r = RECT::default();
    // SAFETY: plain queries on live windows of this thread.
    unsafe { GetClientRect(hwnd, &mut r) }.ok()?;
    let mut corners = [
        POINT {
            x: r.left,
            y: r.top,
        },
        POINT {
            x: r.right,
            y: r.bottom,
        },
    ];
    // SAFETY: as above.
    unsafe { MapWindowPoints(Some(hwnd), other, &mut corners) };
    let [from, to] = corners;
    Some(RECT {
        left: from.x,
        top: from.y,
        right: to.x,
        bottom: to.y,
    })
}
