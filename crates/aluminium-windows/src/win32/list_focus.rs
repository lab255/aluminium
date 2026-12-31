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
//!
//! A row can still be given the native focus from outside: a UI Automation
//! client does so before it selects or presses one, unless it has set
//! `AutoSetFocus` off. As a row cannot have the focus it would be lost, so
//! the row hands it to its list ([`list_of`]), where a native list has it.

use std::rc::Rc;

use aluminium_core::protocol::{AccessibilityRole, NativeParent, Rgba, WidgetId, WidgetKind};
use aluminium_core::theme::{focused_row, FocusRow};

use super::draw::Ring;
use super::palette::{resolve, Palette};
use super::state::{State, WidgetData};
use super::util::key;
use super::Win32Content;
use crate::logic::{ring_px, to_px};

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{InvalidateRect, MapWindowPoints};
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClientRect, GetWindowRect, IsWindowVisible, GA_PARENT, GA_ROOT,
};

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
pub(super) fn row(shared: &Win32Content) -> Option<(WidgetId, WidgetId, i32)> {
    let ListFocus { list, at } = shared.list_focus.get()?;
    match at {
        At::Row { row, clear } => Some((list, row, clear)),
        At::List { .. } => None,
    }
}

/// The strips of widget `id`'s window, left, top, width and height, that the
/// focus visual of the list under it needs, or its table's.
pub(super) fn strips_over(shared: &Win32Content, id: WidgetId) -> Vec<Px> {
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
pub(super) fn set_host_strips(shared: &Win32Content, id: WidgetId, strips: Vec<Px>) {
    let hosts: Vec<(u64, HWND)> = {
        let Ok(st) = shared.state.try_borrow() else {
            return;
        };
        let hosted =
            |w: &WidgetData| matches!(w.parent, NativeParent::TableCell(k) if k.table == id);
        let hosts = st.content.widgets.iter().filter(|(_, w)| hosted(w));
        hosts.map(|(host, w)| (*host, w.hwnd)).collect()
    };
    leave_strips(shared, hosts, &strips);
}

/// Have each of `windows` leave out what of `strips`, in its parent's pixels,
/// it covers, instead of what it left out before.
fn leave_strips(shared: &Win32Content, windows: Vec<(u64, HWND)>, strips: &[Px]) {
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
pub(super) fn ring_over(shared: &Win32Content, id: WidgetId, (w, h): (i32, i32)) -> RECT {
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
pub(super) fn update(shared: &Rc<Win32Content>) {
    // SAFETY: a plain query.
    set(shared, unsafe { GetFocus() });
}

/// As [`update`], with the focus on `focus`: during `WM_SETFOCUS` and
/// `WM_KILLFOCUS`, whose windows it is passing between.
pub(super) fn set(shared: &Rc<Win32Content>, focus: HWND) {
    super::ring_window::update(shared, focus);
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
    let window = |id: WidgetId| {
        shared
            .state
            .borrow()
            .content
            .widgets
            .get(&id.0)
            .map(|w| w.hwnd)
    };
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
    let list = *st.content.widget_ids.get(&key(focus))?;
    let w = st.content.widgets.get(&list.0)?;
    let is_list = w.kind == WidgetKind::Surface
        && w.focusable
        && w.a11y.role == Some(AccessibilityRole::List);
    let shows = is_list && super::window::focus_cues_shown(focus);
    shows.then(|| {
        (
            list,
            st.shell.windows.get(&w.window.0).map_or(96, |d| d.dpi),
        )
    })
}

/// Where the focus visual of `list`, `width` pixels wide, goes.
fn list_focus(st: &State, focus: HWND, list: WidgetId, width: i32) -> Option<ListFocus> {
    let dpi = st
        .shell
        .windows
        .get(&st.content.widgets.get(&list.0)?.window.0)?
        .dpi;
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
        let inside = st
            .content
            .top_order
            .get(&NativeParent::SurfaceContent(list));
        let under = inside.into_iter().flatten().find_map(|id| {
            let scroll = st.content.widgets.get(&id.0)?;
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

/// The window of the list that has the focus for `hwnd`, one of its rows.
pub(super) fn list_of(shared: &Win32Content, hwnd: HWND) -> Option<HWND> {
    let st = shared.state.try_borrow().ok()?;
    let id = st.content.widget_ids.get(&key(hwnd))?;
    let row = st.content.widgets.get(&id.0)?;
    if row.focusable || row.a11y.role != Some(AccessibilityRole::ListItem) {
        return None;
    }
    let list = super::a11y::ancestors(&st, row.parent)
        .filter_map(|id| st.content.widgets.get(&id.0))
        .find(|w| w.a11y.role == Some(AccessibilityRole::List))?;
    list.focusable.then_some(list.hwnd)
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
            .filter_map(|p| st.content.top_order.get(p))
            .flatten()
        {
            let Some(w) = st.content.widgets.get(&child.0) else {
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
        let widget = st.content.widget_ids.get(&key(inside));
        let overflows = widget
            .and_then(|id| st.content.widgets.get(&id.0))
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

impl Ring {
    /// The ring of the theme widget `id` is under, on a fill of `on`.
    /// Fluent's own if the core has no theme for it.
    ///
    /// Not while the state is borrowed: a computed theme is the app's code.
    pub(super) fn of(
        shared: &Win32Content,
        id: WidgetId,
        palette: Palette,
        dpi: u32,
        on: Rgba,
    ) -> Self {
        let place = aluminium_core::theme::ThemePlace::Widget(id);
        let fluent = Ring::fluent(palette, dpi);
        let Some(theme) = shared.core.theme_at(place) else {
            // The core is busy: what the widget had, if it is the last one.
            let last = shared.last_ring.get();
            return last.filter(|(w, _)| *w == id).map_or(fluent, |(_, r)| r);
        };
        let bands = ring_px(&theme.theme().metrics, dpi as f32 / 96.0);
        let own = resolve(
            theme.resolve(aluminium_core::theme::ColorToken::FocusRing),
            palette,
        );
        // A contrast theme's colours are the system's. A keyline keeps the
        // ring readable on any fill; without one, its colour has to be.
        let outer = match palette {
            Palette::HighContrast => fluent.outer,
            _ if bands.keyline.is_some() => own,
            _ => crate::logic::readable_on(on, [own, fluent.outer, fluent.inner]),
        };
        let ring = Ring {
            bands,
            outer,
            inner: fluent.inner,
        };
        shared.last_ring.set(Some((id, ring)));
        ring
    }
}
