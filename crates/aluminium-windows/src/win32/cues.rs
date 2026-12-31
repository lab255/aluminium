//! When the focus visual shows: while the keyboard is used, as WinUI's
//! does, not after a click.
//!
//! Windows keeps this per window (`UISF_HIDEFOCUS`), and everything drawn
//! here asks for it (`procs::focus_cues_shown`). The dialog manager only
//! ever turns it on, and only for the keys it moves the focus with itself;
//! [`follow`] turns it off at a press of the pointer, and on for the keys
//! that move the focus or a selection wherever they are taken. The others
//! do so here and there: [`KeyPress`] turns it on for one that moved the
//! focus (Escape out of a search, F4 into a calendar), `keyboard.rs` for
//! one that a focused surface or a drop-down takes (a letter selects a
//! row). A table keeps its own state (`table/input.rs`).

use windows::Win32::Foundation::{HWND, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, VIRTUAL_KEY, VK_DOWN, VK_END, VK_F6, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RIGHT,
    VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, SendMessageW, GA_ROOT, MSG, WM_CHANGEUISTATE, WM_KEYDOWN, WM_KEYFIRST, WM_KEYLAST,
};

use super::procs::focus_cues_shown;
use super::widget_focus::is_pointer_press;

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
    set(msg.hwnd, shown);
}

/// Show the focus visual of `hwnd`'s window: a key was used there.
pub(super) fn show(hwnd: HWND) {
    set(hwnd, true);
}

/// Held while a key's message is delivered: when it goes and the focus has
/// moved, the focus visual shows where it is now.
pub(super) struct KeyPress {
    focus: HWND,
}

impl KeyPress {
    pub(super) fn enter(msg: &MSG) -> Option<Self> {
        (WM_KEYFIRST..=WM_KEYLAST)
            .contains(&msg.message)
            // SAFETY: a plain query.
            .then(|| KeyPress {
                focus: unsafe { GetFocus() },
            })
    }
}

impl Drop for KeyPress {
    fn drop(&mut self) {
        // SAFETY: a plain query.
        let focus = unsafe { GetFocus() };
        if focus != self.focus {
            show(focus);
        }
    }
}

fn set(hwnd: HWND, shown: bool) {
    if hwnd.0.is_null() || focus_cues_shown(hwnd) == shown {
        return;
    }
    let action = if shown { UIS_CLEAR } else { UIS_SET };
    // SAFETY: plain messages to live windows of this thread; the default
    // procedure records the state and tells every window inside
    // (`WM_UPDATEUISTATE`), which repaint.
    unsafe {
        SendMessageW(
            GetAncestor(hwnd, GA_ROOT),
            WM_CHANGEUISTATE,
            Some(WPARAM(action | (UISF_HIDEFOCUS << 16))),
            None,
        );
    }
}

/// Tab, F6 (between the command bar and the content), and the keys that
/// move in toolbars, lists, tabs, radio groups, drop-downs, sliders and
/// calendars.
fn moves_focus(key: VIRTUAL_KEY) -> bool {
    [
        VK_TAB, VK_LEFT, VK_UP, VK_RIGHT, VK_DOWN, VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_F6,
    ]
    .contains(&key)
}
