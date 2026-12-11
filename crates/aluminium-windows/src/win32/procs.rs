//! Window procedures for the registered classes and the notification
//! routing they share.

use std::ffi::c_void;
use std::rc::Rc;

use aluminium_core::protocol::{Event, Rgba, WidgetId, WidgetKind, WindowId};

use super::dispatch::dispatch_event;
use super::frames::{apply_frame, scroll_to, snapshot_scroll};
use super::state::Shared;
use super::util::{
    colorref, hiword_l, hiword_w, key, loword_l, loword_w, signed_x, signed_y, to_pt, to_px,
    wheel_delta,
};
use super::widgets::{apply_font, commit_number_edit, get_window_text, spin_number};
use super::{SLIDER_TICKS, TBM_GETPOS, WHEEL_LINES};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, FrameRect, GetStockObject,
    GetSysColorBrush, SetBkMode, SetTextColor, COLOR_BTNFACE, HDC, NULL_BRUSH, PAINTSTRUCT,
    TRANSPARENT,
};
use windows::Win32::UI::Controls::{BST_CHECKED, BST_UNCHECKED, NMHDR, NMUPDOWN, UDN_DELTAPOS};
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetAncestor, GetClientRect, GetScrollInfo, GetWindowLongPtrW, GetWindowRect,
    SendMessageW, SetWindowLongPtrW, SetWindowPos, WindowFromPoint, BM_GETCHECK, BM_SETCHECK,
    BN_CLICKED, CBN_SELCHANGE, CB_GETCURSEL, CREATESTRUCTW, EN_CHANGE, EN_KILLFOCUS, GA_ROOT,
    GWLP_USERDATA, MINMAXINFO, SB_BOTTOM, SB_LINEDOWN, SB_LINEUP, SB_PAGEDOWN, SB_PAGEUP,
    SB_THUMBPOSITION, SB_THUMBTRACK, SB_TOP, SB_VERT, SCROLLBAR_COMMAND, SCROLLINFO, SIF_TRACKPOS,
    SIZE_MINIMIZED, SWP_NOACTIVATE, SWP_NOZORDER, WHEEL_DELTA, WINDOW_EX_STYLE, WM_CLOSE,
    WM_COMMAND, WM_CTLCOLORSTATIC, WM_DPICHANGED, WM_GETMINMAXINFO, WM_HSCROLL, WM_MOUSEWHEEL,
    WM_NCCREATE, WM_NCDESTROY, WM_NOTIFY, WM_PAINT, WM_SIZE, WM_TIMER, WM_VSCROLL,
    WS_OVERLAPPEDWINDOW,
};

// ---------------------------------------------------------------------------
// Window procedures
// ---------------------------------------------------------------------------

/// Recover the shared state stashed in a window's GWLP_USERDATA as an owned
/// `Rc` (strong count bumped), so it stays valid even if handling this very
/// message destroys the window.
pub(super) unsafe fn shared_from(hwnd: HWND) -> Option<Rc<Shared>> {
    // SAFETY: caller guarantees hwnd belongs to one of our classes; the slot
    // holds either null or a live `Rc<Shared>` raw pointer.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Shared;
    if ptr.is_null() {
        return None;
    }
    // SAFETY: ptr came from Rc::into_raw and its strong count is > 0 (the
    // window itself holds one reference until WM_NCDESTROY).
    unsafe {
        Rc::increment_strong_count(ptr);
        Some(Rc::from_raw(ptr))
    }
}

/// Stash/release the `Rc<Shared>` carried in `CREATESTRUCTW.lpCreateParams`
/// on WM_NCCREATE / WM_NCDESTROY. Shared by both registered classes; the
/// caller forwards the message to `DefWindowProcW` afterwards either way.
pub(super) unsafe fn handle_lifecycle(hwnd: HWND, msg: u32, lparam: LPARAM) {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const CREATESTRUCTW;
        if !cs.is_null() {
            // SAFETY: for WM_NCCREATE, lparam points at this window's
            // CREATESTRUCTW; lpCreateParams is the raw Rc<Shared> that
            // create_window/create_widget passed to CreateWindowExW.
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
            }
        }
    } else if msg == WM_NCDESTROY {
        // SAFETY: take back the pointer stored at WM_NCCREATE (if any).
        let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *const Shared;
        if !ptr.is_null() {
            // SAFETY: ptr came from Rc::into_raw; this releases the
            // window's strong reference.
            unsafe { drop(Rc::from_raw(ptr)) };
        }
    }
}

/// Window procedure for top-level Aluminium windows.
pub(super) unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE || msg == WM_NCDESTROY {
        // SAFETY: hwnd belongs to our class (this proc is only registered
        // for it).
        unsafe { handle_lifecycle(hwnd, msg, lparam) };
        // SAFETY: standard forwarding.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    // SAFETY: hwnd belongs to our class.
    let Some(shared) = (unsafe { shared_from(hwnd) }) else {
        // SAFETY: standard forwarding.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    match handle_top_level(&shared, hwnd, msg, wparam, lparam) {
        Some(result) => result,
        // SAFETY: standard forwarding.
        None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Window procedure for `Scroll` container windows.
pub(super) unsafe extern "system" fn scroll_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE || msg == WM_NCDESTROY {
        // SAFETY: hwnd belongs to our class.
        unsafe { handle_lifecycle(hwnd, msg, lparam) };
        // SAFETY: standard forwarding.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    // SAFETY: hwnd belongs to our class.
    let Some(shared) = (unsafe { shared_from(hwnd) }) else {
        // SAFETY: standard forwarding.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    match handle_scroll_message(&shared, hwnd, msg, wparam, lparam) {
        Some(result) => result,
        // SAFETY: standard forwarding.
        None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Window procedure for `RadioGroup` container windows.
pub(super) unsafe extern "system" fn group_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE || msg == WM_NCDESTROY {
        // SAFETY: hwnd belongs to our class.
        unsafe { handle_lifecycle(hwnd, msg, lparam) };
        // SAFETY: standard forwarding.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    // SAFETY: hwnd belongs to our class.
    let Some(shared) = (unsafe { shared_from(hwnd) }) else {
        // SAFETY: standard forwarding.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    match handle_group_message(&shared, hwnd, msg, wparam, lparam) {
        Some(result) => result,
        // SAFETY: standard forwarding.
        None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Layerless GDI fallback for Surface: solid fill plus a simple inset border.
pub(super) unsafe extern "system" fn surface_proc(
    hwnd: HWND,
    msg: u32,
    _wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE || msg == WM_NCDESTROY {
        unsafe { handle_lifecycle(hwnd, msg, lparam) };
        return unsafe { DefWindowProcW(hwnd, msg, _wparam, lparam) };
    }
    let Some(shared) = (unsafe { shared_from(hwnd) }) else {
        return unsafe { DefWindowProcW(hwnd, msg, _wparam, lparam) };
    };
    if msg == WM_CTLCOLORSTATIC {
        let hdc = HDC(_wparam.0 as *mut c_void);
        unsafe {
            SetBkMode(hdc, TRANSPARENT);
        }
        let brush = unsafe { GetStockObject(NULL_BRUSH) };
        return LRESULT(brush.0 as isize);
    }
    if msg != WM_PAINT {
        return unsafe { DefWindowProcW(hwnd, msg, _wparam, lparam) };
    }
    let visual = {
        let st = shared.state.borrow();
        st.widget_ids
            .get(&key(hwnd))
            .and_then(|id| st.widgets.get(&id.0))
            .map(|w| (w.background, w.border_color, w.border_width))
    };
    let mut paint = PAINTSTRUCT::default();
    let hdc = unsafe { BeginPaint(hwnd, &mut paint) };
    let mut rect = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rect) };
    let (background, border, width) = visual.unwrap_or((None, None, 0.0));
    let bg = unsafe { CreateSolidBrush(colorref(background.unwrap_or(Rgba::rgb(240, 240, 240)))) };
    unsafe {
        FillRect(hdc, &rect, bg);
        let _ = DeleteObject(bg.into());
    }
    if width > 0.0 {
        let brush =
            unsafe { CreateSolidBrush(colorref(border.unwrap_or(Rgba::rgb(128, 128, 128)))) };
        for _ in 0..width.round().max(1.0) as i32 {
            unsafe {
                FrameRect(hdc, &rect, brush);
            }
            rect.left += 1;
            rect.top += 1;
            rect.right -= 1;
            rect.bottom -= 1;
        }
        unsafe {
            let _ = DeleteObject(brush.into());
        }
    }
    let _ = unsafe { EndPaint(hwnd, &paint) };
    LRESULT(0)
}

/// Radio-group container messages: row clicks and row text colors. Rows are
/// internal to the group (never in `widget_ids`), so nothing here goes
/// through `control_message`.
pub(super) fn handle_group_message(
    shared: &Rc<Shared>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        WM_COMMAND => {
            if lparam.0 == 0 || hiword_w(wparam) != BN_CLICKED {
                return Some(LRESULT(0));
            }
            let control = HWND(lparam.0 as *mut c_void);
            let (id, index, buttons) = {
                let mut st = shared.state.borrow_mut();
                let id = st.widget_ids.get(&key(hwnd)).copied()?;
                let r = st.widgets.get_mut(&id.0)?.radio.as_mut()?;
                let index = r.buttons.iter().position(|b| *b == control)?;
                r.selected = index;
                (id, index, r.buttons.clone())
            };
            // Owner-managed selection: reflect the pick explicitly, then
            // report it. BM_SETCHECK raises no BN_CLICKED, so no echo.
            // SAFETY: rows are live.
            unsafe {
                for (i, button) in buttons.iter().enumerate() {
                    let check = if i == index {
                        BST_CHECKED
                    } else {
                        BST_UNCHECKED
                    };
                    SendMessageW(*button, BM_SETCHECK, Some(WPARAM(check.0 as usize)), None);
                }
            }
            dispatch_event(shared, Event::SelectionChanged { id, index });
            Some(LRESULT(0))
        }
        WM_CTLCOLORSTATIC => {
            // Radio rows draw their label over the container's button-face
            // background.
            let hdc = HDC(wparam.0 as *mut c_void);
            // SAFETY: hdc is the row's paint DC for this message; the
            // returned system brush is owned by the OS (never deleted).
            unsafe {
                SetBkMode(hdc, TRANSPARENT);
                Some(LRESULT(GetSysColorBrush(COLOR_BTNFACE).0 as isize))
            }
        }
        _ => None,
    }
}

/// Top-level window messages. `None` falls through to `DefWindowProcW`.
pub(super) fn handle_top_level(
    shared: &Rc<Shared>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        WM_CLOSE => {
            let id = shared.state.borrow().window_ids.get(&key(hwnd)).copied()?;
            // The core decides whether the window actually closes; do NOT
            // let DefWindowProcW destroy it.
            dispatch_event(shared, Event::WindowCloseRequested { window: id });
            Some(LRESULT(0))
        }
        WM_SIZE => {
            if wparam.0 as u32 == SIZE_MINIMIZED {
                return Some(LRESULT(0));
            }
            let (id, dpi) = {
                let st = shared.state.borrow();
                let id = st.window_ids.get(&key(hwnd)).copied()?;
                (id, st.windows.get(&id.0).map(|w| w.dpi).unwrap_or(96))
            };
            dispatch_event(
                shared,
                Event::WindowResized {
                    window: id,
                    width: to_pt(loword_l(lparam), dpi),
                    height: to_pt(hiword_l(lparam), dpi),
                },
            );
            Some(LRESULT(0))
        }
        WM_GETMINMAXINFO => on_minmax(shared, hwnd, lparam),
        WM_DPICHANGED => on_dpi_changed(shared, hwnd, wparam, lparam),
        WM_MOUSEWHEEL => on_top_level_wheel(shared, wparam, lparam),
        WM_TIMER => {
            let id = wparam.0 as u64;
            if shared.state.borrow().timers.contains_key(&id) {
                dispatch_event(shared, Event::Tick { id });
            }
            Some(LRESULT(0))
        }
        _ => control_message(shared, msg, wparam, lparam),
    }
}

/// Scroll-container messages. `None` falls through to `DefWindowProcW`
/// (which also bubbles unhandled WM_MOUSEWHEEL up the parent chain).
pub(super) fn handle_scroll_message(
    shared: &Rc<Shared>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        // lParam == 0 means "from this window's own scroll bar" (a scroll
        // control would pass its HWND).
        WM_VSCROLL if lparam.0 == 0 => {
            let id = shared.state.borrow().widget_ids.get(&key(hwnd)).copied()?;
            let (offset, line, viewport, max_off) = snapshot_scroll(shared, id)?;
            let code = SCROLLBAR_COMMAND(loword_w(wparam) as i32);
            let target = if code == SB_LINEUP {
                offset - line
            } else if code == SB_LINEDOWN {
                offset + line
            } else if code == SB_PAGEUP {
                offset - viewport
            } else if code == SB_PAGEDOWN {
                offset + viewport
            } else if code == SB_TOP {
                0
            } else if code == SB_BOTTOM {
                max_off
            } else if code == SB_THUMBTRACK || code == SB_THUMBPOSITION {
                let mut si = SCROLLINFO {
                    cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
                    fMask: SIF_TRACKPOS,
                    ..Default::default()
                };
                // SAFETY: si is valid; hwnd is live. SIF_TRACKPOS gives the
                // full 32-bit drag position (the wParam word is 16-bit).
                if unsafe { GetScrollInfo(hwnd, SB_VERT, &mut si) }.is_err() {
                    return Some(LRESULT(0));
                }
                si.nTrackPos
            } else {
                return Some(LRESULT(0)); // SB_ENDSCROLL etc.
            };
            scroll_to(shared, id, target);
            Some(LRESULT(0))
        }
        // WM_MOUSEWHEEL deliberately falls through: focus-routed wheel
        // messages must bubble to the top-level window, where
        // `on_top_level_wheel` does the full under-cursor, innermost-first
        // routing. Handling it here would scroll a container the cursor is
        // not over.
        _ => control_message(shared, msg, wparam, lparam),
    }
}

/// Notifications from child controls; shared by the top-level and scroll
/// procs since controls notify their *immediate* parent.
pub(super) fn control_message(
    shared: &Rc<Shared>,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        WM_COMMAND => {
            if lparam.0 == 0 {
                return None; // menu/accelerator; we install neither
            }
            let control = HWND(lparam.0 as *mut c_void);
            let (id, kind) = {
                let st = shared.state.borrow();
                let id = st.widget_ids.get(&key(control)).copied()?;
                (id, st.widgets.get(&id.0)?.kind)
            };
            let code = hiword_w(wparam);
            match kind {
                WidgetKind::Button if code == BN_CLICKED => {
                    dispatch_event(shared, Event::Clicked { id });
                }
                WidgetKind::Checkbox | WidgetKind::Switch if code == BN_CLICKED => {
                    // BS_AUTOCHECKBOX already flipped the state; report it.
                    // (A Switch is the same control minus the label.)
                    // SAFETY: control is live.
                    let checked = unsafe { SendMessageW(control, BM_GETCHECK, None, None) }.0
                        == BST_CHECKED.0 as isize;
                    dispatch_event(shared, Event::Toggled { id, value: checked });
                }
                WidgetKind::NumberInput if code == EN_KILLFOCUS => {
                    // Focus loss commits the typed value (Enter commits via
                    // the `number_edit_proc` subclass).
                    commit_number_edit(shared, id);
                }
                // The suppress guard skips programmatic echoes
                // (SetWindowTextW during batch application fires EN_CHANGE
                // synchronously).
                WidgetKind::TextInput | WidgetKind::TextArea
                    if code == EN_CHANGE && shared.suppress.get() == 0 =>
                {
                    let mut text = get_window_text(control);
                    if kind == WidgetKind::TextArea {
                        // Multi-line EDITs store CRLF; the protocol
                        // carries LF.
                        text = text.replace("\r\n", "\n");
                    }
                    dispatch_event(shared, Event::TextChanged { id, text });
                }
                WidgetKind::Select if code == CBN_SELCHANGE => {
                    // Only real user picks land here: CB_SETCURSEL (all
                    // programmatic selection paths) raises no CBN_SELCHANGE.
                    // SAFETY: control is a live combobox.
                    let index = unsafe { SendMessageW(control, CB_GETCURSEL, None, None) }.0;
                    if index >= 0 {
                        let index = index as usize;
                        dispatch_event(shared, Event::SelectionChanged { id, index });
                    }
                }
                _ => {}
            }
            Some(LRESULT(0))
        }
        WM_NOTIFY => {
            let hdr = lparam.0 as *const NMHDR;
            if hdr.is_null() {
                return None;
            }
            // SAFETY: for WM_NOTIFY, lparam points at a live NMHDR for the
            // duration of the message.
            let (from, code) = unsafe { ((*hdr).hwndFrom, (*hdr).code) };
            if code != UDN_DELTAPOS {
                return None;
            }
            let id = {
                let st = shared.state.borrow();
                let id = st.widget_ids.get(&key(from)).copied()?;
                match st.widgets.get(&id.0) {
                    Some(w) if w.kind == WidgetKind::NumberInput => id,
                    _ => return None,
                }
            };
            // SAFETY: the code was checked above, so this NMHDR heads an
            // NMUPDOWN.
            let delta = unsafe { (*(lparam.0 as *const NMUPDOWN)).iDelta };
            spin_number(shared, id, delta);
            // Nonzero vetoes the position change: the control's parked
            // position never moves — the value lives in `WidgetData.value`.
            Some(LRESULT(1))
        }
        WM_HSCROLL => {
            if lparam.0 == 0 {
                return None; // not from a control
            }
            let control = HWND(lparam.0 as *mut c_void);
            let (id, min, max) = {
                let st = shared.state.borrow();
                let id = st.widget_ids.get(&key(control)).copied()?;
                let w = st.widgets.get(&id.0)?;
                if w.kind != WidgetKind::Slider {
                    return None;
                }
                (id, w.min, w.max)
            };
            // SAFETY: control is a live trackbar.
            let tick = unsafe { SendMessageW(control, TBM_GETPOS, None, None) }.0 as f64;
            let value = if max > min {
                min + (tick / SLIDER_TICKS) * (max - min)
            } else {
                min
            };
            // The stored value must track the drag: a later Range re-send
            // recomputes the tick from it, and the SetProp(Value) echo only
            // arrives when the app binds the value signal back.
            if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                w.value = value;
            }
            dispatch_event(shared, Event::ValueChanged { id, value });
            Some(LRESULT(0))
        }
        WM_CTLCOLORSTATIC => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let control = HWND(lparam.0 as *mut c_void);
            let color = {
                let st = shared.state.borrow();
                let id = st.widget_ids.get(&key(control)).copied()?;
                st.widgets.get(&id.0)?.color
            };
            // SAFETY: hdc is the control's paint DC for this message; the
            // returned system brush is owned by the OS (never deleted).
            unsafe {
                SetBkMode(hdc, TRANSPARENT);
                if let Some(c) = color {
                    SetTextColor(hdc, colorref(c));
                }
                Some(LRESULT(GetSysColorBrush(COLOR_BTNFACE).0 as isize))
            }
        }
        _ => None,
    }
}

/// Enforce the window's minimum *content* size (plus frame) during resize.
pub(super) fn on_minmax(shared: &Rc<Shared>, hwnd: HWND, lparam: LPARAM) -> Option<LRESULT> {
    if lparam.0 == 0 {
        return None;
    }
    let (min_w, min_h, dpi) = {
        let st = shared.state.borrow();
        let id = st.window_ids.get(&key(hwnd)).copied()?;
        let w = st.windows.get(&id.0)?;
        (w.min_width, w.min_height, w.dpi)
    };
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: to_px(min_w, dpi),
        bottom: to_px(min_h, dpi),
    };
    // SAFETY: rect is valid.
    unsafe {
        let _ = AdjustWindowRectExForDpi(
            &mut rect,
            WS_OVERLAPPEDWINDOW,
            false,
            WINDOW_EX_STYLE(0),
            dpi,
        );
    }
    // SAFETY: for WM_GETMINMAXINFO, lparam points at a mutable MINMAXINFO.
    unsafe {
        let mmi = lparam.0 as *mut MINMAXINFO;
        (*mmi).ptMinTrackSize = POINT {
            x: rect.right - rect.left,
            y: rect.bottom - rect.top,
        };
    }
    Some(LRESULT(0))
}

/// The window moved to a monitor with a different DPI: adopt the suggested
/// rect, then re-convert every widget frame and font from logical points.
pub(super) fn on_dpi_changed(
    shared: &Rc<Shared>,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    let id = shared.state.borrow().window_ids.get(&key(hwnd)).copied()?;
    let new_dpi = loword_w(wparam).max(1);
    {
        let mut st = shared.state.borrow_mut();
        let old_dpi = st.windows.get(&id.0).map(|w| w.dpi).unwrap_or(96).max(1);
        if let Some(w) = st.windows.get_mut(&id.0) {
            w.dpi = new_dpi;
        }
        // Keep scroll positions stable across the DPI switch.
        for w in st.widgets.values_mut().filter(|w| w.window == id) {
            if let Some(sc) = w.scroll.as_mut() {
                sc.offset_px = (sc.offset_px as i64 * new_dpi as i64 / old_dpi as i64) as i32;
            }
        }
    }
    if lparam.0 != 0 {
        // SAFETY: for WM_DPICHANGED, lparam points at the suggested new
        // window rectangle.
        let rect = unsafe { *(lparam.0 as *const RECT) };
        // SAFETY: hwnd is live. The nested WM_SIZE dispatches WindowResized
        // at the new DPI (state already updated above).
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
    refresh_window_widgets(shared, id);
    Some(LRESULT(0))
}

/// Re-apply every widget frame + font of `window` at its current DPI.
pub(super) fn refresh_window_widgets(shared: &Rc<Shared>, window: WindowId) {
    let ids: Vec<u64> = {
        let st = shared.state.borrow();
        st.widgets
            .iter()
            .filter(|(_, w)| w.window == window)
            .map(|(id, _)| *id)
            .collect()
    };
    for raw_id in ids {
        let id = WidgetId(raw_id);
        let frame = {
            let st = shared.state.borrow();
            match st.widgets.get(&raw_id) {
                Some(w) => w.frame,
                None => continue,
            }
        };
        apply_frame(shared, id, frame); // also refreshes scroll metrics
        apply_font(shared, id);
    }
}

/// Wheel messages reach the focused window; when the cursor is over a scroll
/// container that doesn't have focus, route the scroll to it by hit-testing.
/// Only scrolls of the top-level window actually under the cursor are
/// candidates (an occluded window must not scroll invisibly), tried
/// innermost-first so a pinned inner scroll defers to its enclosing one.
pub(super) fn on_top_level_wheel(
    shared: &Rc<Shared>,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    // Cursor position in screen coordinates.
    let (px, py) = (signed_x(lparam), signed_y(lparam));
    // SAFETY: plain window-manager queries, no messages sent. WindowFromPoint
    // respects z-order (and skips hidden windows), so the resolved root is
    // the visible top-level window at the cursor; a null/foreign result
    // simply fails the id lookup below.
    let root = unsafe { GetAncestor(WindowFromPoint(POINT { x: px, y: py }), GA_ROOT) };
    let window = shared.state.borrow().window_ids.get(&key(root)).copied()?;
    let scrolls: Vec<(u64, HWND)> = {
        let st = shared.state.borrow();
        st.widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::Scroll && w.window == window)
            .map(|(id, w)| (*id, w.hwnd))
            .collect()
    };
    let mut hits: Vec<(u64, i64)> = Vec::new();
    for (raw_id, hwnd) in scrolls {
        let mut rect = RECT::default();
        // SAFETY: rect is valid; GetWindowRect only reads window-manager
        // state (no messages are sent).
        if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
            continue;
        }
        if px >= rect.left && px < rect.right && py >= rect.top && py < rect.bottom {
            let area = (rect.right - rect.left) as i64 * (rect.bottom - rect.top) as i64;
            hits.push((raw_id, area));
        }
    }
    // Innermost (smallest) first; nested scroll frames strictly contain each
    // other, so area orders them by depth.
    hits.sort_by_key(|&(_, area)| area);
    let delta = wheel_delta(wparam);
    for (raw_id, _) in hits {
        let id = WidgetId(raw_id);
        let Some((offset, line, _viewport, max_off)) = snapshot_scroll(shared, id) else {
            continue;
        };
        if max_off <= 0 {
            continue; // nothing to scroll here; try the enclosing scroll
        }
        scroll_to(
            shared,
            id,
            offset - delta * WHEEL_LINES * line / WHEEL_DELTA as i32,
        );
        return Some(LRESULT(0));
    }
    None
}
