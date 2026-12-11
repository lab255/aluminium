//! Frames and scrolling: placing widgets from logical-point frames and
//! driving `Scroll` containers.

use std::rc::Rc;

use aluminium_core::protocol::{NativeParent, Rect, Size, WidgetId, WidgetKind};

use super::images::refresh_image;
use super::state::Shared;
use super::util::to_px;
use super::widgets::{layout_radio_rows, update_divider_style};
use super::{COMBO_LIST_PT, SCROLL_LINE_PT};

use windows::Win32::Foundation::WPARAM;
use windows::Win32::UI::Controls::{SetScrollInfo, UDM_SETBUDDY};
use windows::Win32::UI::WindowsAndMessaging::{
    MoveWindow, ScrollWindowEx, SendMessageW, SB_VERT, SCROLLINFO, SIF_PAGE, SIF_POS, SIF_RANGE,
    SW_ERASE, SW_INVALIDATE, SW_SCROLLCHILDREN,
};

/// Position + size a widget (logical points -> pixels at its window's DPI).
pub(super) fn apply_frame(shared: &Rc<Shared>, id: WidgetId, frame: Rect) {
    let (hwnd, kind, dpi, scroll_offset_px) = {
        let mut st = shared.state.borrow_mut();
        let Some(w) = st.widgets.get_mut(&id.0) else {
            debug_assert!(false, "SetFrame for unknown widget {id}");
            return;
        };
        w.frame = frame;
        let (hwnd, kind, window, parent) = (w.hwnd, w.kind, w.window, w.parent);
        let dpi = st.windows.get(&window.0).map(|d| d.dpi).unwrap_or(96);
        // Frames inside a scroll are relative to the (unscrolled) content
        // origin; subtract the parent's current scroll offset.
        let scroll_offset_px = match parent {
            NativeParent::Window(_) => 0,
            NativeParent::SurfaceContent(_) => 0,
            NativeParent::ScrollContent(s) => st
                .widgets
                .get(&s.0)
                .and_then(|p| p.scroll.as_ref())
                .map(|sc| sc.offset_px)
                .unwrap_or(0),
            other => {
                aluminium_core::unhandled!("win32", "NativeParent", &other);
                0
            }
        };
        (hwnd, kind, dpi, scroll_offset_px)
    };
    // A combobox's window height must include room for the dropped-down
    // list; the closed control keeps its own font-derived height regardless
    // of what MoveWindow asks for.
    let height = if kind == WidgetKind::Select {
        frame.height + COMBO_LIST_PT
    } else {
        frame.height
    };
    // SAFETY: hwnd is live; repaint for crisp live-resize updates.
    unsafe {
        let _ = MoveWindow(
            hwnd,
            to_px(frame.x, dpi),
            to_px(frame.y, dpi) - scroll_offset_px,
            to_px(frame.width, dpi),
            to_px(height, dpi),
            true,
        );
    }
    if kind == WidgetKind::Scroll {
        update_scroll_metrics(shared, id);
    }
    if kind == WidgetKind::Image {
        // Re-render only when the frame's pixel size actually changed (a
        // pure move keeps the bitmap).
        refresh_image(shared, id, false);
    }
    if kind == WidgetKind::RadioGroup {
        layout_radio_rows(shared, id);
    }
    if kind == WidgetKind::Divider {
        update_divider_style(shared, id);
    }
    if kind == WidgetKind::NumberInput {
        // Re-attach the buddy: UDM_SETBUDDY re-tiles the up-down into the
        // (just moved) EDIT's right edge; a plain MoveWindow of the EDIT
        // leaves the up-down behind.
        let updown = shared
            .state
            .borrow()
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
}

pub(super) fn apply_scroll_content(shared: &Rc<Shared>, id: WidgetId, width: f32, height: f32) {
    {
        let mut st = shared.state.borrow_mut();
        let Some(sc) = st.widgets.get_mut(&id.0).and_then(|w| w.scroll.as_mut()) else {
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
pub(super) fn snapshot_scroll(shared: &Rc<Shared>, id: WidgetId) -> Option<(i32, i32, i32, i32)> {
    let st = shared.state.borrow();
    let w = st.widgets.get(&id.0)?;
    let sc = w.scroll.as_ref()?;
    let dpi = st.windows.get(&w.window.0).map(|d| d.dpi).unwrap_or(96);
    let viewport = to_px(w.frame.height, dpi);
    let content = to_px(sc.content.height, dpi);
    Some((
        sc.offset_px,
        to_px(SCROLL_LINE_PT, dpi),
        viewport,
        (content - viewport).max(0),
    ))
}

/// Publish a scroll widget's range/page/pos to its scroll bar and re-clamp
/// the offset when the content or viewport shrank.
pub(super) fn update_scroll_metrics(shared: &Rc<Shared>, id: WidgetId) {
    let Some((offset, _line, viewport, max_off)) = snapshot_scroll(shared, id) else {
        return;
    };
    let hwnd = {
        let st = shared.state.borrow();
        match st.widgets.get(&id.0) {
            Some(w) => w.hwnd,
            None => return,
        }
    };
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
    // SAFETY: si is valid; the bar hides itself when the page covers the
    // range. Raises no core-visible events.
    unsafe {
        SetScrollInfo(hwnd, SB_VERT, &si, true);
    }
    if offset > max_off {
        scroll_to(shared, id, max_off);
    }
}

/// Scroll a `Scroll` widget to `target_px` (clamped), moving its children
/// with `ScrollWindowEx` and updating the scroll bar position.
pub(super) fn scroll_to(shared: &Rc<Shared>, id: WidgetId, target_px: i32) {
    let Some((old, _line, _viewport, max_off)) = snapshot_scroll(shared, id) else {
        return;
    };
    let hwnd = {
        let st = shared.state.borrow();
        match st.widgets.get(&id.0) {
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
        if let Some(sc) = st.widgets.get_mut(&id.0).and_then(|w| w.scroll.as_mut()) {
            sc.offset_px = new;
        }
    }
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
