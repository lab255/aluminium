//! `AccessibilitySelected` on a native control: a button or a field that
//! stands for a chosen row.
//!
//! A native control's accessible object is the system's, so `selected` can
//! only be annotated (`IAccPropServices`), and an annotated state replaces
//! the whole live one: whether the control has the focus, is disabled or is
//! checked. The annotation is therefore the live state with the selected
//! bits added, made again after every message that can change it.

use std::rc::Rc;

use super::comctl::comctl32;
use super::procs::guarded;
use super::state::Shared;

use windows::core::Interface;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{CreateStdAccessibleObject, IAccessible, PROPID_ACC_STATE};
use windows::Win32::UI::Controls::EM_SETREADONLY;
use windows::Win32::UI::WindowsAndMessaging::{
    BM_CLICK, BM_SETCHECK, BM_SETSTATE, CHILDID_SELF, OBJID_CLIENT, WM_ENABLE, WM_KEYDOWN,
    WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_NCDESTROY, WM_SETFOCUS, WM_SHOWWINDOW,
};

/// `STATE_SYSTEM_SELECTED` and `STATE_SYSTEM_SELECTABLE`.
const SELECTED: i32 = 0x2 | 0x20_0000;
/// `STATE_SYSTEM_UNAVAILABLE`, and `STATE_SYSTEM_FOCUSABLE`, which the
/// system's object keeps beside it.
const UNAVAILABLE: i32 = 0x1;
const FOCUSABLE: i32 = 0x10_0000;

/// Annotate native control `hwnd` as selected from now on (`on`), or let its
/// state be the system's again.
pub(super) fn watch(shared: &Rc<Shared>, hwnd: HWND, on: bool) {
    let comctl = comctl32();
    let watched = comctl.has_window_subclass(hwnd, Some(state_proc), 0);
    if on {
        if !watched {
            let raw = Rc::into_raw(shared.clone());
            // SAFETY: a live window of this thread and a 'static procedure;
            // `raw` stays valid until the subclass is taken off.
            unsafe {
                if !comctl.set_window_subclass(hwnd, Some(state_proc), 0, raw as usize) {
                    drop(Rc::from_raw(raw));
                }
            }
        }
        annotate(shared, hwnd);
    } else if watched {
        // SAFETY: installed above, with a reference of its own to `shared`,
        // which the caller holds too.
        unsafe {
            comctl.remove_window_subclass(hwnd, Some(state_proc), 0);
            Rc::decrement_strong_count(Rc::as_ptr(shared));
        }
        super::a11y::clear_property(shared, hwnd, PROPID_ACC_STATE);
    }
}

/// Annotate `hwnd` with its live state and the selected bits.
fn annotate(shared: &Shared, hwnd: HWND) {
    let mut raw = std::ptr::null_mut();
    // SAFETY: `raw` receives a reference that is taken over at once; the
    // system's object reads the window and not its annotations.
    let live = unsafe {
        CreateStdAccessibleObject(hwnd, OBJID_CLIENT.0, &IAccessible::IID, &mut raw)
            .map(|()| IAccessible::from_raw(raw))
            .and_then(|object| object.get_accState(&VARIANT::from(CHILDID_SELF as i32)))
    };
    let mut live = live.ok().and_then(|s| i32::try_from(&s).ok()).unwrap_or(0);
    if live & UNAVAILABLE != 0 {
        live &= !FOCUSABLE;
    }
    let state = VARIANT::from(live | SELECTED);
    super::a11y::set_property(shared, hwnd, PROPID_ACC_STATE, state);
}

/// After these the control's state may be another.
fn may_change_state(msg: u32) -> bool {
    matches!(
        msg,
        WM_SETFOCUS
            | WM_KILLFOCUS
            | WM_ENABLE
            | WM_SHOWWINDOW
            | WM_KEYDOWN
            | WM_KEYUP
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | BM_CLICK
            | BM_SETCHECK
            | BM_SETSTATE
            | EM_SETREADONLY
    )
}

unsafe extern "system" fn state_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uidsubclass: usize,
    dwrefdata: usize,
) -> LRESULT {
    let ptr = dwrefdata as *const Shared;
    let shared = (msg == WM_NCDESTROY || may_change_state(msg)).then(|| {
        // SAFETY: `dwrefdata` is the reference `watch` gave, live until the
        // subclass is taken off; a second one is held over this message.
        unsafe {
            Rc::increment_strong_count(ptr);
            Rc::from_raw(ptr)
        }
    });
    guarded(shared.as_deref(), || {
        if msg == WM_NCDESTROY {
            // SAFETY: as in `watch`; `shared` holds another reference.
            unsafe {
                comctl32().remove_window_subclass(hwnd, Some(state_proc), 0);
                Rc::decrement_strong_count(ptr);
            }
        }
        // SAFETY: standard forwarding along the subclass chain.
        let result = unsafe { comctl32().def_subclass_proc(hwnd, msg, wparam, lparam) };
        // The message may have taken the subclass off, or the window away.
        if let Some(shared) = shared.as_deref().filter(|_| {
            msg != WM_NCDESTROY && comctl32().has_window_subclass(hwnd, Some(state_proc), 0)
        }) {
            annotate(shared, hwnd);
        }
        result
    })
}
