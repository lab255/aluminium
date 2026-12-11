//! Subclasses on single-line `EDIT` controls (Enter handling).

use std::rc::Rc;

use aluminium_core::protocol::{Event, WidgetId};

use super::dispatch::dispatch_event;
use super::state::Shared;
use super::widgets::commit_number_edit;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_RETURN;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{WM_CHAR, WM_KEYDOWN, WM_NCDESTROY};

// ---------------------------------------------------------------------------
// EDIT subclass (Enter -> Submitted)
// ---------------------------------------------------------------------------

/// comctl32 subclass procedure installed on every single-line `EDIT`
/// (multi-line `TextArea`s keep the stock proc so Enter inserts a newline).
/// `uidsubclass` is the widget id; `dwrefdata` is a raw `Rc<Shared>`
/// released on WM_NCDESTROY.
pub(super) unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uidsubclass: usize,
    dwrefdata: usize,
) -> LRESULT {
    match msg {
        WM_KEYDOWN if wparam.0 as u16 == VK_RETURN.0 => {
            if dwrefdata != 0 {
                let ptr = dwrefdata as *const Shared;
                // SAFETY: dwrefdata came from Rc::into_raw at subclass
                // install time and is released only in WM_NCDESTROY below;
                // bump the count so the Rc survives anything dispatch does.
                let shared = unsafe {
                    Rc::increment_strong_count(ptr);
                    Rc::from_raw(ptr)
                };
                dispatch_event(
                    &shared,
                    Event::Submitted {
                        id: WidgetId(uidsubclass as u64),
                    },
                );
            }
            LRESULT(0)
        }
        // Swallow the matching WM_CHAR so the edit doesn't beep on Enter.
        WM_CHAR if wparam.0 == '\r' as usize => LRESULT(0),
        WM_NCDESTROY => {
            // SAFETY: uninstall ourselves and release the Rc taken at
            // install time, then let the chain see WM_NCDESTROY.
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(edit_proc), uidsubclass);
                if dwrefdata != 0 {
                    drop(Rc::from_raw(dwrefdata as *const Shared));
                }
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
        }
        // SAFETY: standard forwarding along the subclass chain.
        _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
    }
}

/// comctl32 subclass on a NumberInput's EDIT half: Enter commits the typed
/// value (focus loss commits via EN_KILLFOCUS in `control_message`).
/// `uidsubclass` is the widget id; `dwrefdata` is a raw `Rc<Shared>`
/// released on WM_NCDESTROY.
pub(super) unsafe extern "system" fn number_edit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uidsubclass: usize,
    dwrefdata: usize,
) -> LRESULT {
    match msg {
        WM_KEYDOWN if wparam.0 as u16 == VK_RETURN.0 => {
            if dwrefdata != 0 {
                let ptr = dwrefdata as *const Shared;
                // SAFETY: dwrefdata came from Rc::into_raw at subclass
                // install time and is released only in WM_NCDESTROY below;
                // bump the count so the Rc survives anything commit does.
                let shared = unsafe {
                    Rc::increment_strong_count(ptr);
                    Rc::from_raw(ptr)
                };
                commit_number_edit(&shared, WidgetId(uidsubclass as u64));
            }
            LRESULT(0)
        }
        // Swallow the matching WM_CHAR so the edit doesn't beep on Enter.
        WM_CHAR if wparam.0 == '\r' as usize => LRESULT(0),
        WM_NCDESTROY => {
            // SAFETY: uninstall ourselves and release the Rc taken at
            // install time, then let the chain see WM_NCDESTROY.
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(number_edit_proc), uidsubclass);
                if dwrefdata != 0 {
                    drop(Rc::from_raw(dwrefdata as *const Shared));
                }
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
        }
        // SAFETY: standard forwarding along the subclass chain.
        _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
    }
}
