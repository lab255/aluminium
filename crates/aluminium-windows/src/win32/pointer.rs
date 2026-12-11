//! Pointer interaction on `Surface`s: `Clicked` for `Clickable(true)` and
//! `HoverChanged` for `Hoverable(true)`, plus focus for `Focusable(true)`.
//!
//! * **Click.** The left button going down on the surface itself (not on a
//!   control inside it) captures the mouse; releasing it inside the surface
//!   reports `Clicked`, as a push button does. Releasing outside, or losing
//!   the capture, cancels. A focusable surface also takes focus on the
//!   press.
//! * **Hover.** The pointer entering the surface reports `hovered: true`,
//!   and leaving its bounds `hovered: false`. Moving onto a control inside
//!   the surface is still inside: Windows sends the surface `WM_MOUSELEAVE`
//!   then, so the surface polls the cursor position on a short timer until
//!   the pointer really leaves its rectangle. A surface that becomes hidden
//!   or loses `Hoverable` while hovered reports `false`, so a hover never
//!   outlives what the app can see (the contract does not specify this
//!   case).

use std::rc::Rc;

use aluminium_core::protocol::{Event, WidgetId};

use super::dispatch::dispatch_event;
use super::focus::can_take_focus;
use super::state::Shared;
use super::util::{key, signed_x, signed_y};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetCursorPos, GetWindowRect, IsWindowVisible, KillTimer, SetTimer,
    WM_CAPTURECHANGED, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_TIMER,
};

/// Timer id (per surface window) of the hover-leave poll.
const HOVER_POLL_TIMER: usize = 0xA1A1;
/// Hover-leave poll interval, milliseconds.
const HOVER_POLL_MS: u32 = 50;

/// Handle a pointer message on Surface `hwnd`; `None` lets the surface's
/// other handling (and then the default procedure) have it.
pub(super) fn surface_message(
    shared: &Rc<Shared>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    let id = shared.state.borrow().widget_ids.get(&key(hwnd)).copied()?;
    match msg {
        WM_LBUTTONDOWN => {
            let (clickable, focusable) = {
                let st = shared.state.borrow();
                let w = st.widgets.get(&id.0)?;
                (w.clickable, w.focusable && can_take_focus(&st, id))
            };
            if focusable {
                // SAFETY: hwnd is a live window of this thread.
                unsafe {
                    let _ = SetFocus(Some(hwnd));
                }
            }
            if !clickable {
                return None;
            }
            if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                w.pressed = true;
            }
            // SAFETY: hwnd is live; the capture is released on button-up.
            unsafe {
                SetCapture(hwnd);
            }
            Some(LRESULT(0))
        }
        WM_LBUTTONUP => {
            let pressed = take_pressed(shared, id);
            // SAFETY: plain capture queries on this thread.
            unsafe {
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
            }
            if !pressed {
                return None;
            }
            let point = POINT {
                x: signed_x(lparam),
                y: signed_y(lparam),
            };
            let mut rect = RECT::default();
            // SAFETY: rect is valid for writes.
            let inside = unsafe { GetClientRect(hwnd, &mut rect) }.is_ok()
                && point.x >= rect.left
                && point.x < rect.right
                && point.y >= rect.top
                && point.y < rect.bottom;
            let clickable = shared
                .state
                .borrow()
                .widgets
                .get(&id.0)
                .is_some_and(|w| w.clickable);
            if inside && clickable {
                dispatch_event(shared, Event::Clicked { id });
            }
            Some(LRESULT(0))
        }
        WM_CAPTURECHANGED => {
            take_pressed(shared, id);
            None
        }
        WM_MOUSEMOVE => {
            let start = {
                let mut st = shared.state.borrow_mut();
                let w = st.widgets.get_mut(&id.0)?;
                let start = w.hoverable && !w.hovered && !w.hidden;
                if start {
                    w.hovered = true;
                }
                start
            };
            if start {
                track_leave(hwnd);
                dispatch_event(shared, Event::HoverChanged { id, hovered: true });
            }
            None
        }
        WM_MOUSELEAVE => {
            if is_hovered(shared, id) {
                if cursor_inside(hwnd) {
                    // Onto a control inside the surface: poll until the
                    // pointer leaves the surface's rectangle.
                    // SAFETY: hwnd is live; the timer dies with it.
                    unsafe {
                        SetTimer(Some(hwnd), HOVER_POLL_TIMER, HOVER_POLL_MS, None);
                    }
                } else {
                    end_hover(shared, id, hwnd);
                }
            }
            Some(LRESULT(0))
        }
        WM_TIMER if wparam.0 == HOVER_POLL_TIMER => {
            if !is_hovered(shared, id) {
                stop_poll(hwnd);
            } else if !cursor_inside(hwnd) {
                end_hover(shared, id, hwnd);
            } else if cursor_on_self(hwnd) {
                // Back on the surface itself: WM_MOUSELEAVE tracks it again.
                stop_poll(hwnd);
                track_leave(hwnd);
            }
            Some(LRESULT(0))
        }
        _ => None,
    }
}

/// End a hover that no longer applies after a prop change: the surface was
/// hidden, or `Hoverable` turned off, while the pointer was over it.
pub(super) fn hover_prop_changed(shared: &Rc<Shared>, id: WidgetId) {
    let hwnd = {
        let st = shared.state.borrow();
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        if !w.hovered || (w.hoverable && !w.hidden) {
            return;
        }
        w.hwnd
    };
    end_hover(shared, id, hwnd);
}

fn take_pressed(shared: &Shared, id: WidgetId) -> bool {
    shared
        .state
        .borrow_mut()
        .widgets
        .get_mut(&id.0)
        .is_some_and(|w| std::mem::take(&mut w.pressed))
}

fn is_hovered(shared: &Shared, id: WidgetId) -> bool {
    shared
        .state
        .borrow()
        .widgets
        .get(&id.0)
        .is_some_and(|w| w.hovered)
}

fn end_hover(shared: &Rc<Shared>, id: WidgetId, hwnd: HWND) {
    stop_poll(hwnd);
    let was = shared
        .state
        .borrow_mut()
        .widgets
        .get_mut(&id.0)
        .is_some_and(|w| std::mem::take(&mut w.hovered));
    if was {
        dispatch_event(shared, Event::HoverChanged { id, hovered: false });
    }
}

fn track_leave(hwnd: HWND) {
    let mut tme = TRACKMOUSEEVENT {
        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    // SAFETY: tme is fully initialized; hwnd is live.
    unsafe {
        let _ = TrackMouseEvent(&mut tme);
    }
}

fn stop_poll(hwnd: HWND) {
    // SAFETY: killing an absent timer is harmless.
    unsafe {
        let _ = KillTimer(Some(hwnd), HOVER_POLL_TIMER);
    }
}

/// The cursor is within `hwnd`'s window rectangle and `hwnd` is visible.
fn cursor_inside(hwnd: HWND) -> bool {
    let mut point = POINT::default();
    let mut rect = RECT::default();
    // SAFETY: plain queries with valid out-pointers.
    let ok = unsafe {
        IsWindowVisible(hwnd).as_bool()
            && GetCursorPos(&mut point).is_ok()
            && GetWindowRect(hwnd, &mut rect).is_ok()
    };
    ok && point.x >= rect.left
        && point.x < rect.right
        && point.y >= rect.top
        && point.y < rect.bottom
}

/// The window under the cursor is `hwnd` itself (not a control inside it).
fn cursor_on_self(hwnd: HWND) -> bool {
    let mut point = POINT::default();
    // SAFETY: plain queries.
    unsafe {
        GetCursorPos(&mut point).is_ok()
            && windows::Win32::UI::WindowsAndMessaging::WindowFromPoint(point) == hwnd
    }
}
