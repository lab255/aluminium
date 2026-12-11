//! Subclasses on single-line `EDIT` controls (Enter handling).
//!
//! `TextInput` and `SecureInput` report Enter as `Submitted`; a
//! `NumberInput`'s EDIT commits its typed value on Enter. Multi-line
//! `TextArea`s keep the stock procedure so Enter inserts a newline.
//!
//! The message loop runs every message through `IsDialogMessageW`, which
//! would otherwise turn Enter into a default-button command for the window
//! and never deliver it to the EDIT. Answering `WM_GETDLGCODE` with
//! `DLGC_WANTMESSAGE` for Enter keeps it; Tab and the other navigation keys
//! still go to the dialog manager.

use std::rc::Rc;

use aluminium_core::protocol::{Event, WidgetId};

use super::comctl::comctl32;
use super::dispatch::dispatch_event;
use super::procs::{guarded, panicked};
use super::state::Shared;
use super::widgets::commit_number_edit;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_RETURN;
use windows::Win32::UI::Shell::SUBCLASSPROC;
use windows::Win32::UI::WindowsAndMessaging::{
    DLGC_WANTMESSAGE, MSG, WM_CHAR, WM_GETDLGCODE, WM_KEYDOWN, WM_NCDESTROY,
};

/// Whether a `WM_GETDLGCODE` query is about the Enter key: `lparam` points
/// at the message being considered (null for a plain capability query).
fn queries_enter(lparam: LPARAM) -> bool {
    let msg = lparam.0 as *const MSG;
    if msg.is_null() {
        return false;
    }
    // SAFETY: for WM_GETDLGCODE, a non-null lParam points at a live MSG.
    let msg = unsafe { &*msg };
    (msg.message == WM_KEYDOWN && msg.wParam.0 as u16 == VK_RETURN.0)
        || (msg.message == WM_CHAR && msg.wParam.0 == '\r' as usize)
}

/// Shared body of the EDIT subclasses: `on_enter` runs for Enter. Runs
/// inside [`guarded`]; a panic is charged to the control's session.
///
/// # Safety
/// Must be called from a comctl32 subclass procedure installed with
/// `dwrefdata` = a raw `Rc<Shared>` (released here on `WM_NCDESTROY`).
#[allow(clippy::too_many_arguments)]
unsafe fn edit_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    this: SUBCLASSPROC,
    uidsubclass: usize,
    dwrefdata: usize,
    on_enter: fn(&Rc<Shared>, WidgetId),
) -> LRESULT {
    let comctl = comctl32();
    if msg == WM_NCDESTROY {
        // No session to charge a panic to: this releases our reference.
        return guarded(None, || {
            // SAFETY: uninstall ourselves and release the Rc taken at
            // install time, then let the chain see WM_NCDESTROY.
            unsafe {
                comctl.remove_window_subclass(hwnd, this, uidsubclass);
                if dwrefdata != 0 {
                    drop(Rc::from_raw(dwrefdata as *const Shared));
                }
                comctl.def_subclass_proc(hwnd, msg, wparam, lparam)
            }
        });
    }
    let shared = (dwrefdata != 0).then(|| {
        let ptr = dwrefdata as *const Shared;
        // SAFETY: dwrefdata came from Rc::into_raw at subclass install time
        // and is released only on WM_NCDESTROY above; bump the count so the
        // Rc survives anything this message does (the window may be
        // destroyed meanwhile).
        unsafe {
            Rc::increment_strong_count(ptr);
            Rc::from_raw(ptr)
        }
    });
    guarded(shared.as_deref(), || {
        if shared.as_deref().is_some_and(panicked) {
            // SAFETY: standard forwarding along the subclass chain.
            return unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
        }
        match msg {
            WM_GETDLGCODE => {
                // SAFETY: standard forwarding along the subclass chain.
                let code = unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
                if queries_enter(lparam) {
                    LRESULT(code.0 | DLGC_WANTMESSAGE as isize)
                } else {
                    code
                }
            }
            WM_KEYDOWN if wparam.0 as u16 == VK_RETURN.0 => {
                if let Some(shared) = &shared {
                    on_enter(shared, WidgetId(uidsubclass as u64));
                }
                LRESULT(0)
            }
            // Swallow the matching WM_CHAR so the edit doesn't beep on Enter.
            WM_CHAR if wparam.0 == '\r' as usize => LRESULT(0),
            // SAFETY: standard forwarding along the subclass chain.
            _ => unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) },
        }
    })
}

fn submit(shared: &Rc<Shared>, id: WidgetId) {
    dispatch_event(shared, Event::Submitted { id });
}

/// Subclass on `TextInput` and `SecureInput` EDITs: Enter emits
/// `Submitted`. `uidsubclass` is the widget id; `dwrefdata` is a raw
/// `Rc<Shared>` released on WM_NCDESTROY.
pub(super) unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uidsubclass: usize,
    dwrefdata: usize,
) -> LRESULT {
    // SAFETY: installed by create_widget with the documented refdata.
    unsafe {
        edit_subclass(
            hwnd,
            msg,
            wparam,
            lparam,
            Some(edit_proc),
            uidsubclass,
            dwrefdata,
            submit,
        )
    }
}

/// Subclass on a NumberInput's EDIT half: Enter commits the typed value
/// (focus loss commits via EN_KILLFOCUS in `control_message`). Same
/// `uidsubclass`/`dwrefdata` protocol as [`edit_proc`].
pub(super) unsafe extern "system" fn number_edit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uidsubclass: usize,
    dwrefdata: usize,
) -> LRESULT {
    // SAFETY: installed by create_widget with the documented refdata.
    unsafe {
        edit_subclass(
            hwnd,
            msg,
            wparam,
            lparam,
            Some(number_edit_proc),
            uidsubclass,
            dwrefdata,
            commit_number_edit,
        )
    }
}
