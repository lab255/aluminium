//! `WM_SETTEXT` to an `EDIT` that is not the backend's own (UI Automation's
//! `SetValue`): the app hears of it as of the same text typed, once. An `EDIT`
//! with several lines sends no `EN_CHANGE` for it, one with a single line does
//! and then has nothing to undo. So [`write`] replaces the text as typing
//! does. An open composition is over with that: the new text is the whole
//! text, and the one report has it.

use super::kit::Kit;
use super::text::get_window_text;
use super::util::wide;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::{EM_GETLIMITTEXT, EM_REPLACESEL, EM_SETLIMITTEXT, EM_SETSEL};
use windows::Win32::UI::WindowsAndMessaging::{GetParent, SendMessageW, EN_CHANGE, WM_COMMAND};

fn send(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
    // SAFETY: a plain message to a live control of this thread; what it
    // points at outlives the call.
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wparam)), Some(LPARAM(lparam))) }.0
}

/// The text a `WM_SETTEXT` brings, as the `EDIT` `hwnd` holds it.
///
/// # Safety
/// `lparam` must be the message's own.
unsafe fn text_of(lparam: LPARAM, lines: bool) -> String {
    let text = PCWSTR(lparam.0 as *const u16);
    if text.is_null() {
        return String::new();
    }
    // SAFETY: a NUL-terminated string that outlives the message.
    let text = String::from_utf16_lossy(unsafe { text.as_wide() });
    match lines {
        true => text.replace("\r\n", "\n").replace('\n', "\r\n"),
        false => text,
    }
}

/// `WM_SETTEXT` to the `EDIT` `hwnd`, which is not the backend's own: its
/// text is replaced as typing would, so it tells of that and can undo it.
/// `lines`: it has several. `composing`: an input method is, whose text goes;
/// the field tells nothing then, and the caller does. Returns whether the text
/// changed.
///
/// # Safety
/// `lparam` must be the message's own.
pub(super) unsafe fn write(
    kit: &Kit,
    hwnd: HWND,
    lparam: LPARAM,
    lines: bool,
    composing: bool,
) -> bool {
    // SAFETY: the caller's word.
    let text = unsafe { text_of(lparam, lines) };
    // One with several lines would tell twice: of none, then of the new text.
    let hold = u32::from(composing || lines);
    kit.suppress.set(kit.suppress.get() + hold);
    if composing {
        super::input_method::cancel(hwnd);
    }
    let changes = get_window_text(hwnd) != text;
    if changes {
        let text = wide(&text);
        if text.len() as isize > send(hwnd, EM_GETLIMITTEXT, 0, 0) {
            // `WM_SETTEXT` knows no limit.
            send(hwnd, EM_SETLIMITTEXT, text.len(), 0);
        }
        send(hwnd, EM_SETSEL, 0, -1);
        send(hwnd, EM_REPLACESEL, 1, text.as_ptr() as isize);
    }
    kit.suppress.set(kit.suppress.get() - hold);
    // SAFETY: a plain query of a live window.
    if let (true, true, false, Ok(parent)) = (changes, lines, composing, unsafe { GetParent(hwnd) })
    {
        send(
            parent,
            WM_COMMAND,
            (EN_CHANGE as usize) << 16,
            hwnd.0 as isize,
        );
    }
    changes
}
