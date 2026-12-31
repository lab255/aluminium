//! Frames and scrolling: placing widgets from logical-point frames and
//! driving `Scroll` containers.

use std::rc::Rc;

use aluminium_core::protocol::{NativeGeometry, NativeParent, Rect, Size, WidgetId, WidgetKind};

use super::images::refresh_image;
use super::widgets::{fit_select_field, layout_radio_rows, update_divider_style};
use super::{Win32Content, COMBO_LIST_PT, SCROLL_LINE_PT};
use crate::logic::{to_pt, to_px};

use windows::Win32::Foundation::{HWND, WPARAM};
use windows::Win32::UI::Controls::{SetScrollInfo, UDM_SETBUDDY};
use windows::Win32::UI::WindowsAndMessaging::{
    BeginDeferWindowPos, DeferWindowPos, EndDeferWindowPos, ScrollWindowEx, SendMessageW,
    SetWindowPos, SB_VERT, SCROLLINFO, SIF_PAGE, SIF_POS, SIF_RANGE, SWP_NOACTIVATE, SWP_NOZORDER,
    SW_ERASE, SW_INVALIDATE, SW_SCROLLCHILDREN,
};

/// The core's questions about native widgets ([`NativeGeometry`]).
pub(super) struct Win32Geometry(pub(super) std::rc::Weak<Win32Content>);

impl NativeGeometry for Win32Geometry {
    /// A scroll view's offset: Win32 scrolls only vertically, by
    /// `ScrollData::offset_px` device pixels, converted at its window's DPI
    /// to logical points (`y` down, as the core's).
    fn scroll_offset(&self, scroll: WidgetId) -> Option<(f32, f32)> {
        let shared = self.0.upgrade()?;
        // A table's rows (W6-F), less its header.
        if let Some(offset) = super::table::geometry_offset(&shared, scroll) {
            return Some(offset);
        }
        let st = shared.state.try_borrow().ok()?;
        let w = st.content.widgets.get(&scroll.0)?;
        let offset_px = w.scroll.as_ref()?.offset_px;
        let dpi = st.shell.windows.get(&w.window.0).map_or(96, |d| d.dpi);
        Some((0.0, to_pt(offset_px, dpi)))
    }
}

/// Record a widget's frame (logical points). The native window moves when
/// the batch ends, in [`flush_frames`], together with every other frame the
/// batch changed.
pub(super) fn apply_frame(shared: &Rc<Win32Content>, id: WidgetId, frame: Rect) {
    let mut st = shared.state.borrow_mut();
    let Some(w) = st.content.widgets.get_mut(&id.0) else {
        debug_assert!(false, "SetFrame for unknown widget {id}");
        return;
    };
    w.frame = frame;
    w.framed = true;
    let parent = w.parent;
    super::order::touch(&mut st, parent);
    if !st.content.pending_frames.contains(&id) {
        st.content.pending_frames.push(id);
    }
}

/// One pending native move, in device pixels relative to the parent HWND's
/// client area.
struct Move {
    /// The window has been at `rect` already.
    still: bool,
    id: WidgetId,
    hwnd: HWND,
    parent: HWND,
    rect: (i32, i32, i32, i32),
    /// Where the window was, in its parent's pixels, if something else
    /// depends on it: it is a backdrop, or cuts what lies in it.
    was: Option<(i32, i32, i32, i32)>,
}

/// Where `hwnd` is in `parent`'s client pixels.
fn rect_in_parent(hwnd: HWND, parent: HWND) -> Option<(i32, i32, i32, i32)> {
    let mut r = windows::Win32::Foundation::RECT::default();
    // SAFETY: plain queries on live windows; the points are valid for
    // writes.
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut r).ok()?;
        let mut corners = [
            windows::Win32::Foundation::POINT {
                x: r.left,
                y: r.top,
            },
            windows::Win32::Foundation::POINT {
                x: r.right,
                y: r.bottom,
            },
        ];
        windows::Win32::Graphics::Gdi::MapWindowPoints(None, Some(parent), &mut corners);
        Some((
            corners[0].x,
            corners[0].y,
            corners[1].x - corners[0].x,
            corners[1].y - corners[0].y,
        ))
    }
}

/// Move every widget whose frame changed since the last flush. Siblings
/// move in one `BeginDeferWindowPos`/`EndDeferWindowPos` pass per parent
/// window, so a relayout repaints once instead of once per control, and
/// then each moved widget gets its kind-specific follow-up (scroll metrics,
/// image re-render, radio rows, divider orientation, up-down buddy).
pub(super) fn flush_frames(shared: &Rc<Win32Content>) {
    let ids = std::mem::take(&mut shared.state.borrow_mut().content.pending_frames);
    if ids.is_empty() {
        return;
    }
    let moves: Vec<Move> = {
        let st = shared.state.borrow();
        ids.iter()
            .filter_map(|&id| {
                let w = st.content.widgets.get(&id.0)?;
                let dpi = st
                    .shell
                    .windows
                    .get(&w.window.0)
                    .map(|d| d.dpi)
                    .unwrap_or(96);
                // Frames inside a scroll are relative to the (unscrolled)
                // content origin; subtract the parent's current offset. A
                // window's content starts below its command bar.
                let mut x_px = 0;
                let (parent, scroll_offset_px) = match w.parent {
                    NativeParent::Window(win) => (
                        st.shell.windows.get(&win.0)?.hwnd,
                        -super::command_bar::content_top_px(&st, win),
                    ),
                    NativeParent::SurfaceContent(s) => (st.content.widgets.get(&s.0)?.hwnd, 0),
                    NativeParent::ScrollContent(s) => {
                        let p = st.content.widgets.get(&s.0)?;
                        (p.hwnd, p.scroll.as_ref().map_or(0, |sc| sc.offset_px))
                    }
                    // A hosted cell: relative to its cell's place in the
                    // table's body, outside the body's clip while its row
                    // is out of view (`table::host_origin`).
                    NativeParent::TableCell(cell) => {
                        let (body, x, y) = super::table::host_origin(shared, cell, dpi)?;
                        x_px = x;
                        (body, -y)
                    }
                    other => {
                        aluminium_core::unhandled!("win32", "NativeParent", &other);
                        return None;
                    }
                };
                // A combobox's window height is its dropped-down extent;
                // the closed field is fitted to the frame afterwards
                // (`fit_select_field`).
                // A transaction shows the frame on its way (`transactions.rs`).
                let frame = w.presented.unwrap_or(w.frame);
                let height = if w.kind == WidgetKind::Select {
                    frame.height + COMBO_LIST_PT
                } else {
                    frame.height
                };
                let (y, height) =
                    inside_field_chrome(&st, w, to_px(frame.y, dpi), to_px(height, dpi), dpi);
                let rect = (
                    to_px(frame.x, dpi) + x_px,
                    y - scroll_offset_px,
                    to_px(frame.width, dpi),
                    height,
                );
                let was = rect_in_parent(w.hwnd, parent);
                Some(Move {
                    id,
                    hwnd: w.hwnd,
                    still: was == Some(rect),
                    was: was.filter(|_| w.backdrop || super::behind::has_outline(w)),
                    parent,
                    rect,
                })
            })
            .collect()
    };

    let mut parents: Vec<HWND> = Vec::new();
    for m in &moves {
        if !parents.contains(&m.parent) {
            parents.push(m.parent);
        }
    }
    for parent in parents {
        let group: Vec<&Move> = moves.iter().filter(|m| m.parent == parent).collect();
        defer_moves(&group);
    }
    for m in &moves {
        after_move(shared, m);
        if m.still {
            continue;
        }
        let resized = m
            .was
            .is_some_and(|was| (was.2, was.3) != (m.rect.2, m.rect.3));
        super::clipping::moved(shared, m.id, resized);
    }
    super::clipping::cut_editors(shared);
}

/// An editor's rows (`y`, `height`, pixels in its parent) kept inside its
/// field chrome's border and bottom stroke: the chrome draws them, and the
/// editor's window would cover them (WS-5 R5-W3: Fluent's chrome has no
/// vertical padding, so the editor is as tall as the field). Anything
/// else is unchanged.
fn inside_field_chrome(
    st: &super::state::State,
    w: &super::state::WidgetData,
    y: i32,
    height: i32,
    dpi: u32,
) -> (i32, i32) {
    let NativeParent::SurfaceContent(s) = w.parent else {
        return (y, height);
    };
    let Some(chrome) = st.content.widgets.get(&s.0).filter(|c| c.field_chrome) else {
        return (y, height);
    };
    let Some((_, border)) = super::behind::border(chrome, dpi) else {
        return (y, height);
    };
    let top = border.round() as i32;
    // Room for the focused 2-point stroke.
    let bottom = top.max((2.0 * dpi as f32 / 96.0).round() as i32);
    let field = to_px(chrome.frame.height, dpi);
    let from = y.max(top);
    let to = (y + height).min(field - bottom);
    if to <= from {
        return (y, height);
    }
    (from, to - from)
}

/// Move one parent's children in a single deferred pass, falling back to
/// individual `SetWindowPos` calls if the pass cannot be built.
fn defer_moves(group: &[&Move]) {
    let flags = SWP_NOZORDER | SWP_NOACTIVATE;
    // SAFETY: every HWND is a live child of the same parent, owned by this
    // backend; a failed DeferWindowPos frees the structure, after which the
    // remaining moves are applied one by one.
    unsafe {
        if let Ok(mut hdwp) = BeginDeferWindowPos(group.len() as i32) {
            let mut done = 0;
            for m in group {
                let (x, y, w, h) = m.rect;
                match DeferWindowPos(hdwp, m.hwnd, None, x, y, w, h, flags) {
                    Ok(next) => {
                        hdwp = next;
                        done += 1;
                    }
                    Err(_) => break,
                }
            }
            if done == group.len() && EndDeferWindowPos(hdwp).is_ok() {
                return;
            }
        }
        for m in group {
            let (x, y, w, h) = m.rect;
            let _ = SetWindowPos(m.hwnd, None, x, y, w, h, flags);
        }
    }
}

/// Kind-specific work after a widget's native window moved.
fn after_move(shared: &Rc<Win32Content>, m: &Move) {
    let (id, hwnd, was) = (m.id, m.hwnd, m.was);
    super::draw::shadow_changed(&shared.state.borrow(), id.0);
    {
        let mut st = shared.state.borrow_mut();
        super::behind::changed(&mut st, Some(id));
    }
    let Some(kind) = shared
        .state
        .borrow()
        .content
        .widgets
        .get(&id.0)
        .map(|w| w.kind)
    else {
        return;
    };
    match kind {
        // It paints what is behind it, which is another part now. Windows
        // would move the old picture along. One that stayed is as it was: a
        // table places the views in its cells after every message, their
        // painting too, which must not ask for the next.
        WidgetKind::Surface | WidgetKind::Shape if m.still => {}
        WidgetKind::Surface | WidgetKind::Shape => {
            // SAFETY: hwnd is a live window of this thread.
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false);
            }
            super::behind::repaint_over(&shared.state.borrow(), id, was);
        }
        WidgetKind::Scroll => update_scroll_metrics(shared, id),
        // Re-render only when the frame's pixel size actually changed (a
        // pure move keeps the bitmap).
        WidgetKind::Image => refresh_image(shared, id, false),
        WidgetKind::RadioGroup => layout_radio_rows(shared, id),
        WidgetKind::Divider => update_divider_style(shared, id),
        WidgetKind::Select => fit_select_field(shared, id),
        WidgetKind::Label => {
            // A label that paints itself lays its lines out to its width.
            let repaint = shared
                .state
                .borrow()
                .content
                .widgets
                .get(&id.0)
                .is_some_and(super::label_paint::paints_itself);
            if repaint {
                // SAFETY: hwnd is a live label of this thread.
                unsafe {
                    let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, true);
                }
            }
        }
        WidgetKind::NumberInput => {
            // Re-attach the buddy: UDM_SETBUDDY re-tiles the up-down into
            // the (just moved) EDIT's right edge; moving the EDIT alone
            // leaves the up-down behind.
            let updown = shared
                .state
                .borrow()
                .content
                .widgets
                .get(&id.0)
                .and_then(|w| w.number.as_ref().map(|n| n.updown));
            if let Some(updown) = updown {
                // SAFETY: both HWNDs are live; raises no notifications.
                unsafe {
                    SendMessageW(updown, UDM_SETBUDDY, Some(WPARAM(hwnd.0 as usize)), None);
                }
            }
        }
        _ => {}
    }
}

pub(super) fn apply_scroll_content(
    shared: &Rc<Win32Content>,
    id: WidgetId,
    width: f32,
    height: f32,
) {
    {
        let mut st = shared.state.borrow_mut();
        let Some(sc) = st
            .content
            .widgets
            .get_mut(&id.0)
            .and_then(|w| w.scroll.as_mut())
        else {
            debug_assert!(false, "SetScrollContentSize for non-scroll widget {id}");
            return;
        };
        sc.content = Size::new(width, height);
    }
    update_scroll_metrics(shared, id);
}

// ---------------------------------------------------------------------------
// Scrolling
// ---------------------------------------------------------------------------

/// (offset px, line px, viewport px, max offset px) for a scroll widget.
pub(super) fn snapshot_scroll(
    shared: &Rc<Win32Content>,
    id: WidgetId,
) -> Option<(i32, i32, i32, i32)> {
    let st = shared.state.borrow();
    let w = st.content.widgets.get(&id.0)?;
    let sc = w.scroll.as_ref()?;
    let dpi = st
        .shell
        .windows
        .get(&w.window.0)
        .map(|d| d.dpi)
        .unwrap_or(96);
    let viewport = to_px(w.frame.height, dpi);
    let content = to_px(sc.content.height, dpi);
    Some((
        sc.offset_px,
        to_px(SCROLL_LINE_PT, dpi),
        viewport,
        (content - viewport).max(0),
    ))
}

/// Publish a scroll widget's range/page/pos to its overlay scroll bar and re-clamp
/// the offset when the content or viewport shrank.
pub(super) fn update_scroll_metrics(shared: &Rc<Win32Content>, id: WidgetId) {
    let Some((offset, _line, viewport, max_off)) = snapshot_scroll(shared, id) else {
        return;
    };
    if let Some(hwnd) = classic_bar(shared, id) {
        let content = viewport + max_off; // == content_px when it overflows
        let si = SCROLLINFO {
            cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
            nMin: 0,
            nMax: content.max(1) - 1,
            nPage: viewport.max(0) as u32,
            nPos: offset,
            nTrackPos: 0,
        };
        // SAFETY: si is valid; the bar hides itself when the page covers
        // the range. Raises no core-visible events.
        unsafe {
            SetScrollInfo(hwnd, SB_VERT, &si, true);
        }
    }
    // The drawn overlay bar (`overlay_scroll.rs`) shows the new range
    // (nothing for a classic bar).
    super::overlay_scroll::update(shared, id);
    if offset > max_off {
        scroll_to(shared, id, max_off);
    }
}

/// Scroll a `Scroll` widget to `target_px` (clamped), moving its children
/// with `ScrollWindowEx` and updating the scroll bar position.
pub(super) fn scroll_to(shared: &Rc<Win32Content>, id: WidgetId, target_px: i32) {
    let Some((old, _line, _viewport, max_off)) = snapshot_scroll(shared, id) else {
        return;
    };
    let hwnd = {
        let st = shared.state.borrow();
        match st.content.widgets.get(&id.0) {
            Some(w) => w.hwnd,
            None => return,
        }
    };
    let new = target_px.clamp(0, max_off);
    if new == old {
        return;
    }
    // SAFETY: hwnd is live; SW_SCROLLCHILDREN moves the child controls
    // (all children of a scroll container belong to its content).
    unsafe {
        ScrollWindowEx(
            hwnd,
            0,
            old - new,
            None,
            None,
            None,
            None,
            SW_SCROLLCHILDREN | SW_INVALIDATE | SW_ERASE,
        );
    }
    {
        let mut st = shared.state.borrow_mut();
        if let Some(sc) = st
            .content
            .widgets
            .get_mut(&id.0)
            .and_then(|w| w.scroll.as_mut())
        {
            sc.offset_px = new;
        }
    }
    super::behind::changed(&mut shared.state.borrow_mut(), Some(id));
    super::clipping::scrolled(shared, id, old - new);
    super::clipping::cut_editors(shared);
    super::list_focus::update(shared);
    if let Some(hwnd) = classic_bar(shared, id) {
        let si = SCROLLINFO {
            cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
            fMask: SIF_POS,
            nPos: new,
            ..Default::default()
        };
        // SAFETY: si is valid.
        unsafe {
            SetScrollInfo(hwnd, SB_VERT, &si, true);
        }
    }
    if !shared.shell.is_telling() {
        // The wheel or the bar, with no batch: the row step, before anything
        // paints what scrolled into view. Inside a batch, the pump runs it
        // once that is applied.
        shared.shell.deliver_queued();
        super::behind::refresh(shared);
    }
    super::overlay_scroll::update(shared, id);
}

/// The window of scroll view `id` when it shows the classic bar
/// (`ScrollBars::Classic`).
fn classic_bar(shared: &Win32Content, id: WidgetId) -> Option<HWND> {
    let st = shared.state.borrow();
    st.content
        .widgets
        .get(&id.0)
        .filter(|w| w.classic_bars)
        .map(|w| w.hwnd)
}

/// `ScrollToVisible { id }`, applied after the batch: scroll every scroll
/// view containing widget `id`, innermost first, by the least distance
/// that brings its frame into view (vertically: Win32 scroll views scroll
/// on one axis). Nothing for a widget in no scroll view or already in view.
pub(super) fn scroll_to_visible(shared: &Rc<Win32Content>, id: WidgetId) {
    let Some((mut top, mut bottom, mut parent)) = ({
        let st = shared.state.borrow();
        st.content
            .widgets
            .get(&id.0)
            .map(|w| (w.frame.y, w.frame.y + w.frame.height, w.parent))
    }) else {
        return;
    };
    loop {
        match parent {
            NativeParent::ScrollContent(scroll) => {
                let Some((offset, _, viewport, _)) = snapshot_scroll(shared, scroll) else {
                    return;
                };
                let (dpi, frame, up) = {
                    let st = shared.state.borrow();
                    let Some(w) = st.content.widgets.get(&scroll.0) else {
                        return;
                    };
                    let dpi = st.shell.windows.get(&w.window.0).map_or(96, |d| d.dpi);
                    (dpi, w.frame, w.parent)
                };
                let (top_px, bottom_px) = (to_px(top, dpi), to_px(bottom, dpi));
                let target = crate::logic::reveal_offset(offset, viewport, top_px, bottom_px);
                if target != offset {
                    scroll_to(shared, scroll, target);
                }
                let shown = snapshot_scroll(shared, scroll).map_or(offset, |s| s.0);
                let shift = to_pt(shown, dpi);
                top = frame.y + top - shift;
                bottom = frame.y + bottom - shift;
                parent = up;
            }
            NativeParent::SurfaceContent(surface) => {
                let st = shared.state.borrow();
                let Some(w) = st.content.widgets.get(&surface.0) else {
                    return;
                };
                if w.field_chrome {
                    // An editor in a field's chrome: the whole field comes
                    // into view, its border and bottom stroke too, not only
                    // the editor's text box (R5-W1).
                    top = top.min(0.0);
                    bottom = bottom.max(w.frame.height);
                }
                top += w.frame.y;
                bottom += w.frame.y;
                parent = w.parent;
            }
            _ => return,
        }
    }
}
