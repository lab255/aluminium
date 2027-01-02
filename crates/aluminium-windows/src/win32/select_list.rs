//! A finger in the open choices of a `Select`. They are a window of Windows' own, a
//! list box in a popup, which takes a finger for the mouse: a pull chooses nothing there,
//! but does not scroll either.

use std::cell::Cell;

use super::comctl::comctl32;
use super::pan::{in_popup, leaves_popup, Under};
use super::procs::guarded;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Controls::{GetComboBoxInfo, COMBOBOXINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, SendMessageW, LB_GETCOUNT, LB_GETITEMHEIGHT, LB_GETTOPINDEX, LB_SETTOPINDEX,
    SWP_HIDEWINDOW, SWP_SHOWWINDOW, WINDOWPOS, WM_GESTURE, WM_GESTURENOTIFY, WM_NCDESTROY,
    WM_WINDOWPOSCHANGED,
};

thread_local! {
    /// The pixels pulled since the last whole choice. One list is open at a time.
    static REST: Cell<i32> = const { Cell::new(0) };
}

/// The window with the choices of combo box `combo`.
pub(super) fn of(combo: HWND) -> Option<HWND> {
    let mut info = COMBOBOXINFO {
        cbSize: std::mem::size_of::<COMBOBOXINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: a sized place to write to.
    unsafe { GetComboBoxInfo(combo, &mut info) }.ok()?;
    Some(info.hwndList).filter(|list| !list.is_invalid())
}

/// Have the choices of the new combo box `combo` follow a finger.
pub(super) fn install(combo: HWND) {
    if let Some(list) = of(combo) {
        // SAFETY: the procedure is 'static and keeps nothing. Without it a finger is the
        // mouse there.
        unsafe { comctl32().set_window_subclass(list, Some(list_proc), 0, 0) };
    }
}

fn ask(list: HWND, msg: u32, wparam: i32) -> i32 {
    // SAFETY: a message with a plain number to a live list box.
    unsafe { SendMessageW(list, msg, Some(WPARAM(wparam as usize)), None) }.0 as i32
}

/// What is at `at`, in the list's own pixels.
fn under(list: HWND, at: POINT) -> Under {
    let mut r = RECT::default();
    // SAFETY: a plain query of a live window.
    let known = unsafe { GetClientRect(list, &mut r) }.is_ok();
    // Not the scroll bar.
    let scrolls = known && (r.left..r.right).contains(&at.x) && (r.top..r.bottom).contains(&at.y);
    let all = ask(list, LB_GETCOUNT, 0) * ask(list, LB_GETITEMHEIGHT, 0);
    Under {
        more: scrolls && all > r.bottom,
        scrolls,
    }
}

/// Go down by the whole choices in `by` pixels and those left from before: whether the
/// list went, if it was to.
fn scroll(list: HWND, by: i32) -> Option<bool> {
    let height = ask(list, LB_GETITEMHEIGHT, 0).max(1);
    let by = REST.get() + by;
    REST.set(by % height);
    if by / height == 0 {
        return None;
    }
    let top = ask(list, LB_GETTOPINDEX, 0);
    // Windows stops at the last one that leaves the list full.
    ask(list, LB_SETTOPINDEX, (top + by / height).max(0));
    Some(ask(list, LB_GETTOPINDEX, 0) != top)
}

fn on_gesture(list: HWND, msg: u32, lparam: LPARAM) -> Option<LRESULT> {
    if msg == WM_GESTURENOTIFY {
        REST.set(0);
    }
    in_popup(
        list,
        msg,
        lparam,
        |at| under(list, at),
        |by| scroll(list, by),
    )?;
    Some(LRESULT(0))
}

unsafe extern "system" fn list_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uidsubclass: usize,
    _dwrefdata: usize,
) -> LRESULT {
    let comctl = comctl32();
    // SAFETY: standard forwarding along the subclass chain.
    let forward = || unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
    match msg {
        WM_GESTURENOTIFY | WM_GESTURE => guarded(None, || {
            on_gesture(hwnd, msg, lparam).unwrap_or_else(forward)
        }),
        WM_WINDOWPOSCHANGED => {
            // SAFETY: what the message points at, for its length.
            let flags = unsafe { (lparam.0 as *const WINDOWPOS).as_ref() }.map(|at| at.flags);
            // A swing goes on in no list that was closed meanwhile.
            if flags.is_some_and(|flags| (flags & (SWP_SHOWWINDOW | SWP_HIDEWINDOW)).0 != 0) {
                leaves_popup(hwnd);
            }
            forward()
        }
        WM_NCDESTROY => {
            // SAFETY: our own subclass, which leaves with the window.
            unsafe { comctl.remove_window_subclass(hwnd, Some(list_proc), uidsubclass) };
            forward()
        }
        _ => forward(),
    }
}
