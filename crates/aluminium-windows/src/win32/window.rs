//! What any native window is asked, or told by a message of ours, whether it
//! is the shell's or a widget's. Nothing here knows a widget or a session.

use std::ffi::c_void;
use std::sync::OnceLock;

use aluminium_core::protocol::{Key, Modifiers};
use aluminium_core::AluError;

use super::kit::Kit;
use super::util::hiword_w;
use crate::logic::key_from_vk;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    GetLastError, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::UI::Accessibility::UiaReturnRawElementProvider;
use windows::Win32::UI::Controls::{
    BST_CHECKED, EM_LINESCROLL, EM_REPLACESEL, EM_SCROLL, EM_SETSEL, EM_UNDO, NMHDR, UDN_DELTAPOS,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetFocus, GetKeyState, IsWindowEnabled, MapVirtualKeyW, MAPVK_VK_TO_CHAR,
    VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetWindow, GetWindowLongW, IsChild, IsWindow, LoadCursorW, PostMessageW,
    RegisterClassW, RegisterWindowMessageW, SendMessageW, BM_GETCHECK, BM_SETCHECK, BN_CLICKED,
    BS_AUTOCHECKBOX, BS_TYPEMASK, CBN_SELCHANGE, GA_PARENT, GA_ROOT, GWL_STYLE, GW_CHILD,
    GW_HWNDNEXT, HTTRANSPARENT, IDC_ARROW, MSG, WM_CAPTURECHANGED, WM_CHAR, WM_CLEAR, WM_COMMAND,
    WM_CONTEXTMENU, WM_CTLCOLORMSGBOX, WM_CTLCOLORSTATIC, WM_CUT, WM_ERASEBKGND, WM_GETOBJECT,
    WM_HSCROLL, WM_KEYDOWN, WM_KEYFIRST, WM_KEYLAST, WM_KILLFOCUS, WM_MOUSEFIRST, WM_MOUSELAST,
    WM_MOUSEWHEEL, WM_NCHITTEST, WM_NOTIFY, WM_NULL, WM_PAINT, WM_PASTE, WM_PRINTCLIENT,
    WM_SETCURSOR, WM_SETFOCUS, WM_SETTEXT, WM_UNDO, WM_VSCROLL, WNDCLASSW, WS_CHILD, WS_VISIBLE,
};

/// Whether input may reach `hwnd`: it is enabled, and so is its window,
/// which an alert or a file dialog disables. Windows keeps only the pointer
/// and the keyboard from a disabled window. What an assistive app asks for
/// (MSAA's default action, say) arrives by message, so it is refused here.
pub(super) fn usable(hwnd: HWND) -> bool {
    // SAFETY: plain queries on a live window.
    unsafe {
        IsWindowEnabled(hwnd).as_bool() && IsWindowEnabled(GetAncestor(hwnd, GA_ROOT)).as_bool()
    }
}

/// Whether `child` is a live descendant of `window`.
pub(super) fn is_live_child(window: HWND, child: HWND) -> bool {
    // SAFETY: plain window-manager queries.
    !child.0.is_null()
        && unsafe { IsWindow(Some(child)) }.as_bool()
        && unsafe { IsChild(window, child) }.as_bool()
}

/// The child windows of `window` itself, topmost first.
pub(super) fn children(window: HWND) -> Vec<HWND> {
    // SAFETY: plain window-manager queries.
    let first = unsafe { GetWindow(window, GW_CHILD) }.ok();
    let next = |child: &HWND| unsafe { GetWindow(*child, GW_HWNDNEXT) }.ok();
    std::iter::successors(first, next).collect()
}

/// Whether `child`, a descendant of `window`, shows as far as the window
/// does: neither it nor what it is in is hidden. (`IsWindowVisible` also
/// says no while the window itself is hidden.)
pub(super) fn is_shown_in(window: HWND, child: HWND) -> bool {
    let mut at = child;
    while !at.0.is_null() && at != window {
        // SAFETY: plain window-manager queries.
        unsafe {
            if GetWindowLongW(at, GWL_STYLE) as u32 & WS_VISIBLE.0 == 0 {
                return false;
            }
            at = GetAncestor(at, GA_PARENT);
        }
    }
    true
}

/// Whether `hwnd`'s window shows keyboard focus cues (`WM_QUERYUISTATE`):
/// Fluent shows its focus visual for keyboard focus, not after a click.
pub(super) fn focus_cues_shown(hwnd: HWND) -> bool {
    const UISF_HIDEFOCUS: isize = 0x1;
    // SAFETY: a plain query on a live window of this thread.
    let state = unsafe {
        SendMessageW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::WM_QUERYUISTATE,
            None,
            None,
        )
    };
    state.0 & UISF_HIDEFOCUS == 0
}

/// Whether `message` is a pointer button going down (in the client or the
/// non-client area), the press that may move the focus.
pub(super) fn is_pointer_press(message: u32) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN, WM_NCLBUTTONDBLCLK,
        WM_NCLBUTTONDOWN, WM_NCMBUTTONDBLCLK, WM_NCMBUTTONDOWN, WM_NCRBUTTONDBLCLK,
        WM_NCRBUTTONDOWN, WM_NCXBUTTONDBLCLK, WM_NCXBUTTONDOWN, WM_POINTERDOWN, WM_RBUTTONDBLCLK,
        WM_RBUTTONDOWN, WM_XBUTTONDBLCLK, WM_XBUTTONDOWN,
    };
    matches!(
        message,
        WM_LBUTTONDOWN
            | WM_LBUTTONDBLCLK
            | WM_RBUTTONDOWN
            | WM_RBUTTONDBLCLK
            | WM_MBUTTONDOWN
            | WM_MBUTTONDBLCLK
            | WM_XBUTTONDOWN
            | WM_XBUTTONDBLCLK
            | WM_NCLBUTTONDOWN
            | WM_NCLBUTTONDBLCLK
            | WM_NCRBUTTONDOWN
            | WM_NCRBUTTONDBLCLK
            | WM_NCMBUTTONDOWN
            | WM_NCMBUTTONDBLCLK
            | WM_NCXBUTTONDOWN
            | WM_NCXBUTTONDBLCLK
            | WM_POINTERDOWN
    )
}

/// What `msg` comes to, sent from outside while the state is borrowed for a
/// change: whether a dialog is over `hwnd` cannot be told, so what the user
/// does, or a control says they did, is refused, and the control shows again
/// what it showed. `Some(None)`: the default procedure has it; `None`: it is
/// no such message.
pub(super) fn refuse_untold(
    kit: &Kit,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<Option<LRESULT>> {
    let done = Some(Some(LRESULT(0)));
    match msg {
        // SAFETY: a plain query.
        WM_NCHITTEST => Some(
            (unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32 & WS_CHILD.0 != 0)
                .then_some(LRESULT(HTTRANSPARENT as isize)),
        ),
        WM_MOUSEFIRST..=WM_MOUSELAST | WM_KEYFIRST..=WM_KEYLAST => done,
        WM_CONTEXTMENU | WM_SETCURSOR => done,
        // What is not drawn now is invalid still, and asked for again.
        WM_PAINT | WM_ERASEBKGND => done,
        WM_GETOBJECT | WM_PRINTCLIENT | WM_CTLCOLORMSGBOX..=WM_CTLCOLORSTATIC => Some(None),
        // Not refused: it is so. The core is told when it can be.
        WM_SETFOCUS | WM_KILLFOCUS | WM_CAPTURECHANGED => {
            later(hwnd, msg);
            Some(None)
        }
        WM_COMMAND | WM_HSCROLL | WM_VSCROLL if lparam.0 == 0 => done,
        WM_COMMAND | WM_HSCROLL => {
            let control = HWND(lparam.0 as *mut c_void);
            // SAFETY: plain messages to live windows of this thread, none of
            // which raises a notification.
            unsafe {
                let kind = GetWindowLongW(control, GWL_STYLE) as u32 & BS_TYPEMASK as u32;
                match (msg, hiword_w(wparam)) {
                    // Itself read at once: it flipped before it reported.
                    (WM_COMMAND, BN_CLICKED) if kind == BS_AUTOCHECKBOX as u32 => {
                        flip_back(kit, control)
                    }
                    (WM_COMMAND, CBN_SELCHANGE) | (WM_HSCROLL, _) => {
                        let control = WPARAM(lparam.0 as usize);
                        let _ = PostMessageW(Some(hwnd), put_back_message(), control, LPARAM(0));
                    }
                    _ => {}
                }
            }
            done
        }
        WM_NOTIFY if lparam.0 != 0 => {
            // SAFETY: for WM_NOTIFY, lparam points at a live NMHDR.
            let code = unsafe { (*(lparam.0 as *const NMHDR)).code };
            // Nonzero: the arrows' control does not move.
            Some((code == UDN_DELTAPOS).then_some(LRESULT(1)))
        }
        _ if [set_value_message(), invoke_message(), action_message()].contains(&msg) => done,
        _ => None,
    }
}

/// Check box `control` flipped itself before it reported a press that is
/// refused. As the app's own write: `outside.rs` would refuse it too.
///
/// # Safety
/// `control` must be a live check box of this thread.
pub(super) unsafe fn flip_back(kit: &Kit, control: HWND) {
    // SAFETY: a plain message.
    unsafe {
        let checked = SendMessageW(control, BM_GETCHECK, None, None).0 as usize;
        let other = usize::from(checked != BST_CHECKED.0 as usize);
        kit.set_silently(control, BM_SETCHECK, other, 0);
    }
}

/// The message that has a container put back what control `WPARAM` shows, when
/// its state can be read again ([`refuse_untold`]).
pub(super) fn put_back_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| {
        // SAFETY: a static NUL-terminated name.
        let id = unsafe { RegisterWindowMessageW(windows::core::w!("Aluminium.PutBack")) };
        if id == 0 {
            WM_NULL
        } else {
            id
        }
    })
}

/// The message for a window whose state was borrowed as it got message
/// `WPARAM`: to see to that now ([`later`]).
pub(super) fn later_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| {
        // SAFETY: a static NUL-terminated name.
        let id = unsafe { RegisterWindowMessageW(windows::core::w!("Aluminium.Later")) };
        if id == 0 {
            WM_NULL
        } else {
            id
        }
    })
}

/// `hwnd` was told by `msg` of the focus or the pointer while the state is
/// borrowed: it is told again when it can do something about it.
pub(super) fn later(hwnd: HWND, msg: u32) {
    // SAFETY: a message posted to a live window of this thread.
    let _ = unsafe { PostMessageW(Some(hwnd), later_message(), WPARAM(msg as usize), LPARAM(0)) };
}

/// Whether what `msg` told `hwnd` ([`later`]) is still so.
pub(super) fn still_so(hwnd: HWND, msg: u32) -> bool {
    // SAFETY: plain queries.
    let (focus, capture) = unsafe { (GetFocus(), GetCapture()) };
    match msg {
        WM_SETFOCUS => focus == hwnd,
        WM_KILLFOCUS => focus != hwnd,
        WM_CAPTURECHANGED => capture != hwnd,
        _ => false,
    }
}

/// The message a range provider posts to its slider's window to set its
/// value (`WPARAM`: the value's `f64` bits).
pub(super) fn set_value_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| {
        // SAFETY: a static NUL-terminated name.
        let id = unsafe { RegisterWindowMessageW(windows::core::w!("Aluminium.RangeSetValue")) };
        if id == 0 {
            WM_NULL
        } else {
            id
        }
    })
}

/// The private message UI Automation's `SelectionItem` posts to a surface;
/// `uia_actions.rs` says what its `WPARAM` is.
pub(super) fn action_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| {
        // SAFETY: a static NUL-terminated name.
        let id = unsafe { RegisterWindowMessageW(windows::core::w!("Aluminium.SurfaceAction")) };
        if id == 0 {
            WM_NULL
        } else {
            id
        }
    })
}

/// The private message a pressed surface posts to itself.
pub(super) fn invoke_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| {
        // SAFETY: a static NUL-terminated name.
        let id = unsafe { RegisterWindowMessageW(windows::core::w!("Aluminium.SurfaceInvoke")) };
        if id == 0 {
            WM_NULL
        } else {
            id
        }
    })
}

/// Release what UIA holds for `hwnd`'s provider; call as the window is
/// destroyed.
pub(super) fn disconnect(hwnd: HWND) {
    // SAFETY: the documented release, with no provider.
    unsafe {
        UiaReturnRawElementProvider(hwnd, WPARAM(0), LPARAM(0), None);
    }
}

/// Whether an `EDIT`'s text changes, or may, with `msg`.
pub(super) fn writes(msg: u32) -> bool {
    matches!(
        msg,
        WM_KEYDOWN
            | WM_SETTEXT
            | EM_REPLACESEL
            | WM_CHAR
            | WM_PASTE
            | WM_CUT
            | WM_CLEAR
            | WM_UNDO
            | EM_UNDO
    )
}

/// Whether an `EDIT` shows or selects something else with `msg`, though its
/// text stays.
pub(super) fn moves_view(msg: u32) -> bool {
    matches!(
        msg,
        EM_SETSEL | WM_MOUSEWHEEL | WM_VSCROLL | WM_HSCROLL | EM_SCROLL | EM_LINESCROLL
    )
}

/// The modifier keys held now, from the thread's key state (which is that
/// of the message being processed).
pub(super) fn modifiers_now() -> Modifiers {
    // SAFETY: plain queries of this thread's key state.
    let down = |vk: u16| unsafe { GetKeyState(i32::from(vk)) } < 0;
    let mut m = Modifiers::NONE;
    if down(VK_SHIFT.0) {
        m |= Modifiers::SHIFT;
    }
    if down(VK_CONTROL.0) {
        m |= Modifiers::CONTROL;
    }
    if down(VK_MENU.0) {
        m |= Modifiers::ALT;
    }
    if down(VK_LWIN.0) || down(VK_RWIN.0) {
        m |= Modifiers::META;
    }
    m
}

/// The protocol key of a key message.
pub(super) fn message_key(msg: &MSG) -> Option<Key> {
    let vk = msg.wParam.0 as u16;
    // SAFETY: pure keyboard-layout query.
    let mapped = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_CHAR) };
    // Bit 31 marks a dead key; its character is still the key's.
    let mapped = char::from_u32(mapped & 0x7FFF_FFFF).filter(|c| *c != '\0');
    key_from_vk(vk, mapped)
}

/// Register window class `name`; one that is there already is taken as it is.
/// None redraws on resize (no `CS_HREDRAW`/`CS_VREDRAW`): children are moved
/// explicitly and repaint themselves, so a full-window invalidation on every
/// live-resize tick would only add flicker.
pub(super) fn register_class(
    hinstance: HINSTANCE,
    name: PCWSTR,
    wndproc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    background: HBRUSH,
) -> Result<(), AluError> {
    // SAFETY: IDC_ARROW is a stock cursor resource id.
    let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }
        .map_err(|e| AluError::Backend(format!("LoadCursorW failed: {e}")))?;
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wndproc),
        hInstance: hinstance,
        hCursor: cursor,
        hbrBackground: background,
        lpszClassName: name,
        ..Default::default()
    };
    // SAFETY: wc is fully initialized and outlives the call.
    if unsafe { RegisterClassW(&wc) } == 0 {
        // SAFETY: reads the calling thread's last-error slot.
        if unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS {
            return Err(AluError::Backend(format!(
                "RegisterClassW failed: {}",
                windows::core::Error::from_thread()
            )));
        }
    }
    Ok(())
}
