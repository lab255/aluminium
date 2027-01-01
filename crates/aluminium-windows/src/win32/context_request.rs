//! What the user asks a context menu for (`WM_CONTEXTMENU`): the widget under
//! the pointer, or the one with the focus. The menu itself is `menus.rs`.

use std::rc::Rc;

use aluminium_core::protocol::{Event, WidgetId, WidgetKind};

use super::state::ContentState;
use super::util::{signed_x, signed_y};
use super::widget_focus::focus_owner;
use super::Win32Content;
use crate::logic::to_pt;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    ChildWindowFromPointEx, GetParent, GetWindowRect, CWP_SKIPINVISIBLE,
};
/// The widget at screen point `point`, at or under `from`: the deepest
/// visible child window that is a widget.
fn widget_at(st: &ContentState, from: HWND, point: POINT) -> Option<WidgetId> {
    let mut hwnd = from;
    loop {
        let mut local = point;
        // SAFETY: plain coordinate conversion and query on live windows.
        let child = unsafe {
            let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut local);
            ChildWindowFromPointEx(hwnd, local, CWP_SKIPINVISIBLE)
        };
        if child.0.is_null() || child == hwnd {
            break;
        }
        hwnd = child;
    }
    focus_owner(st, hwnd)
}

/// The nearest widget at or above `id` with `ContextMenu(true)`.
fn context_target(st: &ContentState, mut id: Option<WidgetId>) -> Option<WidgetId> {
    while let Some(current) = id {
        let w = st.widgets.get(&current.0)?;
        if w.context_menu {
            return Some(current);
        }
        // SAFETY: plain window-manager query.
        let parent = unsafe { GetParent(w.hwnd) }.unwrap_or_default();
        id = focus_owner(st, parent);
    }
    None
}

/// Whether `id` is a number field the app gave a menu: its EDIT, which has
/// the message first, would show its own.
pub(super) fn in_number(shared: &Win32Content, id: WidgetId) -> bool {
    shared.try_state().is_ok_and(|st| {
        let w = st.widgets.get(&id.0);
        w.is_some_and(|w| w.kind == WidgetKind::NumberInput && w.context_menu)
    })
}

/// `WM_CONTEXTMENU` reaching a container (`wparam` is the window the user
/// asked on). Reports `ContextMenuRequested` for the widget it belongs to
/// and consumes the message; `None` lets it go on to the parent.
pub(super) fn on_context_request(
    shared: &Rc<Win32Content>,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    let from = HWND(wparam.0 as *mut std::ffi::c_void);
    let keyboard = lparam.0 as i32 == -1 || (signed_x(lparam) == -1 && signed_y(lparam) == -1);
    let (id, point, dpi, window) = {
        let st = shared.try_state().ok()?;
        let target = if keyboard {
            // SAFETY: plain query.
            context_target(&st, focus_owner(&st, unsafe { GetFocus() }))
        } else {
            let point = POINT {
                x: signed_x(lparam),
                y: signed_y(lparam),
            };
            context_target(&st, widget_at(&st, from, point))
        }?;
        let w = st.widgets.get(&target.0)?;
        let dpi = st.shell.dpi(w.window);
        let mut rect = RECT::default();
        // SAFETY: plain query on a live window.
        unsafe { GetWindowRect(w.hwnd, &mut rect) }.ok()?;
        let point = if keyboard {
            POINT {
                x: (rect.right - rect.left) / 2,
                y: (rect.bottom - rect.top) / 2,
            }
        } else {
            POINT {
                x: signed_x(lparam) - rect.left,
                y: signed_y(lparam) - rect.top,
            }
        };
        (target, point, dpi, w.window)
    };
    // Behind an alert (or any modal) the app hears nothing: its menu's
    // builder does not run, however the menu was asked for (the pointer,
    // Shift+F10, the Menu key, a message posted straight to the widget).
    if shared.shell.blocked(window) {
        return Some(LRESULT(0));
    }
    let event = Event::ContextMenuRequested {
        id,
        x: to_pt(point.x, dpi),
        y: to_pt(point.y, dpi),
    };
    shared.shell.menu_asked_now(event, keyboard);
    Some(LRESULT(0))
}
