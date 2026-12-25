//! When the focus visual shows: while the keyboard is used, as WinUI's
//! does, not after a click.
//!
//! Windows keeps this per window (`UISF_HIDEFOCUS`), and everything drawn
//! here asks for it (`procs::focus_cues_shown`). The dialog manager only
//! ever turns it on, and only for the keys it moves the focus with itself;
//! [`follow`] turns it off at a press of the pointer, and on for the keys
//! the backend or the core moves the focus with.

use windows::Win32::Foundation::WPARAM;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VIRTUAL_KEY, VK_DOWN, VK_F6, VK_LEFT, VK_RIGHT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, SendMessageW, GA_ROOT, MSG, WM_CHANGEUISTATE, WM_KEYDOWN,
};

use super::focus::is_pointer_press;
use super::procs::focus_cues_shown;

const UIS_SET: usize = 1;
const UIS_CLEAR: usize = 2;
const UISF_HIDEFOCUS: usize = 0x1;

/// Show or hide the focus visual of the window `msg` is for, if it is a
/// press of the pointer or a key that moves the focus.
pub(super) fn follow(msg: &MSG) {
    let shown = if is_pointer_press(msg.message) {
        false
    } else if msg.message == WM_KEYDOWN && moves_focus(VIRTUAL_KEY(msg.wParam.0 as u16)) {
        true
    } else {
        return;
    };
    if msg.hwnd.0.is_null() || focus_cues_shown(msg.hwnd) == shown {
        return;
    }
    let action = if shown { UIS_CLEAR } else { UIS_SET };
    // SAFETY: plain messages to live windows of this thread; the default
    // procedure records the state and tells every window inside
    // (`WM_UPDATEUISTATE`), which repaint.
    unsafe {
        SendMessageW(
            GetAncestor(msg.hwnd, GA_ROOT),
            WM_CHANGEUISTATE,
            Some(WPARAM(action | (UISF_HIDEFOCUS << 16))),
            None,
        );
    }
}

/// Tab, the arrows and F6 (between the command bar and the content).
fn moves_focus(key: VIRTUAL_KEY) -> bool {
    [VK_TAB, VK_LEFT, VK_UP, VK_RIGHT, VK_DOWN, VK_F6].contains(&key)
}
