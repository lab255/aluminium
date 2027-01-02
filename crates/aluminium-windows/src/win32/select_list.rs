//! A finger in the open choices of a `Select`. They are a window of Windows' own, a
//! list box in a popup, which takes a finger for the mouse: a pull chooses nothing there,
//! but does not scroll either.

use std::cell::Cell;

use super::comctl::comctl32;
use super::pan::{in_popup, leaves_popup, pulls_in_popup};
use super::procs::guarded;
use super::util::{signed_x, signed_y};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Controls::{GetComboBoxInfo, COMBOBOXINFO};
use windows::Win32::UI::Input::Touch::GESTURENOTIFYSTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetMessageExtraInfo, SendMessageW, LB_GETCOUNT, LB_GETITEMHEIGHT,
    LB_GETTOPINDEX, LB_SETTOPINDEX, SWP_HIDEWINDOW, SWP_SHOWWINDOW, WINDOWPOS, WM_GESTURE,
    WM_GESTURENOTIFY, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_NCDESTROY,
    WM_WINDOWPOSCHANGED,
};

thread_local! {
    /// The pixels pulled since the last whole choice. One list is open at a time.
    static REST: Cell<i32> = const { Cell::new(0) };
    /// The finger that is down ended a swing. Its tap is for that, not for the choice that
    /// was just there.
    static ENDED_SWING: Cell<bool> = const { Cell::new(false) };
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

/// Whether `at`, in the list's own pixels, is on the choices. Not on their scroll bar,
/// and an open list hears of the pointer everywhere.
fn on_choices(list: HWND, at: POINT) -> bool {
    let mut r = RECT::default();
    // SAFETY: a plain query of a live window.
    let known = unsafe { GetClientRect(list, &mut r) }.is_ok();
    known && (r.left..r.right).contains(&at.x) && (r.top..r.bottom).contains(&at.y)
}

/// Whether the finger that `lparam` tells of is on the choices, and there are more than
/// the list shows.
fn can_pull(list: HWND, lparam: LPARAM) -> bool {
    // SAFETY: what the message points at, for its length.
    let Some(told) = (unsafe { (lparam.0 as *const GESTURENOTIFYSTRUCT).as_ref() }) else {
        return false;
    };
    let mut at = POINT {
        x: told.ptsLocation.x.into(),
        y: told.ptsLocation.y.into(),
    };
    // SAFETY: a plain query of a live window.
    let known = unsafe { ScreenToClient(list, &mut at) }.as_bool();
    let mut r = RECT::default();
    // SAFETY: as above.
    let sized = unsafe { GetClientRect(list, &mut r) }.is_ok();
    let all = ask(list, LB_GETCOUNT, 0) * ask(list, LB_GETITEMHEIGHT, 0);
    known && sized && on_choices(list, at) && all > r.bottom
}

/// Go down by the whole choices in `by` pixels and those left from before.
fn scroll(list: HWND, by: i32) {
    let height = ask(list, LB_GETITEMHEIGHT, 0).max(1);
    let by = REST.get() + by;
    REST.set(by % height);
    if by / height != 0 {
        let top = ask(list, LB_GETTOPINDEX, 0) + by / height;
        // Windows stops at the last one that leaves the list full.
        ask(list, LB_SETTOPINDEX, top.max(0));
    }
}

/// Whether Windows made the mouse message that is being handled from a finger or a pen.
fn is_finger() -> bool {
    // SAFETY: a plain query.
    let extra = unsafe { GetMessageExtraInfo() }.0 as u32;
    extra & 0xFFFF_FF00 == 0xFF51_5700
}

fn on_gesture(list: HWND, msg: u32, lparam: LPARAM) -> Option<LRESULT> {
    if msg == WM_GESTURENOTIFY {
        REST.set(0);
        ENDED_SWING.set(pulls_in_popup(list));
    }
    let by = in_popup(list, msg, lparam, || can_pull(list, lparam))?;
    if pulls_in_popup(list) {
        ENDED_SWING.set(false);
    }
    scroll(list, by);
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
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP
            if ENDED_SWING.get()
                && is_finger()
                && on_choices(
                    hwnd,
                    POINT {
                        x: signed_x(lparam),
                        y: signed_y(lparam),
                    },
                ) =>
        {
            ENDED_SWING.set(msg != WM_LBUTTONUP);
            LRESULT(0)
        }
        WM_WINDOWPOSCHANGED => {
            // SAFETY: what the message points at, for its length.
            let flags = unsafe { (lparam.0 as *const WINDOWPOS).as_ref() }.map(|at| at.flags);
            // A swing goes on in no list that was closed meanwhile.
            if flags.is_some_and(|flags| (flags & (SWP_SHOWWINDOW | SWP_HIDEWINDOW)).0 != 0) {
                leaves_popup(hwnd);
                ENDED_SWING.set(false);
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
