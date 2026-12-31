//! What assistive technology, or another program, sets in a native control by
//! a message for which the control tells nobody: the app hears of it as of the
//! same change made with the keyboard or the mouse, once.
//!
//! * **Texts** (`WM_SETTEXT`, UI Automation's `SetValue`): an `EDIT` with
//!   several lines sends no `EN_CHANGE` for it, one with a single line does
//!   and then has nothing to undo. So [`write`] replaces the text as typing
//!   does. An open composition is over with that: the new text is the whole
//!   text, and the one report has it. A number is committed at once, as no
//!   focus need leave the field.
//! * **States** (`BM_SETCHECK`, `CB_SETCURSEL`, `CB_SELECTSTRING`,
//!   `TBM_SETPOS`): [`set`] sends the parent the notification that the control
//!   sends for the user, if the message changed something. Some clients send
//!   it too, which then changes nothing.
//!
//! The backend's own writes come under `Shared::suppress`, and a control's to
//! itself while it handles the user's input ([`Input`]).

use std::cell::Cell;
use std::rc::Rc;

use aluminium_core::protocol::{WidgetId, WidgetKind};

use super::set_aside::may_change;
use super::state::Shared;
use super::util::{key, wide};
use super::widgets::get_window_text;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Controls::{
    BST_CHECKED, EM_GETLIMITTEXT, EM_REPLACESEL, EM_SETLIMITTEXT, EM_SETMODIFY, EM_SETSEL,
    TBM_SETPOS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetParent, SendMessageW, BM_CLICK, BM_GETCHECK, BM_SETCHECK, BN_CLICKED, CBN_SELCHANGE, CB_ERR,
    CB_GETCURSEL, CB_SELECTSTRING, CB_SETCURSEL, CB_SHOWDROPDOWN, EN_CHANGE, WM_CAPTURECHANGED,
    WM_COMMAND, WM_HSCROLL, WM_KEYFIRST, WM_KEYLAST, WM_MOUSEFIRST, WM_MOUSELAST,
};

/// Whether `msg` may set the state of a native control, or opens a combo
/// box's list, which is not done behind a dialog either. (`TBM_SETPOS` is
/// another message to other controls: [`set`] looks.)
pub(super) fn sets(msg: u32, wparam: WPARAM) -> bool {
    matches!(
        msg,
        BM_SETCHECK | CB_SETCURSEL | CB_SELECTSTRING | TBM_SETPOS
    ) || (msg == CB_SHOWDROPDOWN && wparam.0 != 0)
}

thread_local! {
    /// The control that handles the user's input now.
    static AT_INPUT: Cell<isize> = const { Cell::new(0) };
}

/// Control `hwnd` handles an input message: what it sets in itself meanwhile
/// it also tells.
pub(super) struct Input(isize);

impl Input {
    pub(super) fn enter(hwnd: HWND, msg: u32) -> Option<Self> {
        let input = matches!(
            msg,
            WM_KEYFIRST..=WM_KEYLAST
                | WM_MOUSEFIRST..=WM_MOUSELAST
                | BM_CLICK
                | WM_COMMAND
                | WM_CAPTURECHANGED
        );
        input.then(|| Input(AT_INPUT.replace(key(hwnd))))
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        AT_INPUT.set(self.0);
    }
}

fn send(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
    // SAFETY: a plain message to a live control of this thread; what it
    // points at outlives the call.
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wparam)), Some(LPARAM(lparam))) }.0
}

/// `msg`, one that [`sets`], came to `hwnd`, a window of widget `id`'s;
/// `forward` has the control handle it.
pub(super) fn set(
    shared: &Rc<Shared>,
    id: WidgetId,
    hwnd: HWND,
    (msg, wparam, lparam): (u32, WPARAM, LPARAM),
    forward: impl Fn() -> LRESULT,
) -> LRESULT {
    if shared.suppress.get() > 0 || AT_INPUT.get() == key(hwnd) {
        return forward();
    }
    let kind = {
        let state = shared.state.try_borrow();
        state
            .map(|st| st.widgets.get(&id.0).map(|w| w.kind))
            .map_err(drop)
    };
    let (query, code) = match (kind, msg) {
        (Ok(Some(WidgetKind::Checkbox | WidgetKind::Switch | WidgetKind::RadioGroup)), _) => {
            (BM_GETCHECK, BN_CLICKED)
        }
        (Ok(Some(WidgetKind::Select)), _) => (CB_GETCURSEL, CBN_SELCHANGE),
        (Ok(Some(WidgetKind::Slider)), TBM_SETPOS) => (super::TBM_GETPOS, 0),
        // Not to be told which: only what tells and changes something else.
        (Err(_), BM_SETCHECK) => return LRESULT(0),
        (Err(_), CB_SETCURSEL | CB_SELECTSTRING | CB_SHOWDROPDOWN) => {
            return LRESULT(CB_ERR as isize)
        }
        _ => return forward(),
    };
    if !may_change(shared, hwnd) {
        return LRESULT(if query == CB_GETCURSEL {
            CB_ERR as isize
        } else {
            0
        });
    }
    let before = send(hwnd, query, 0, 0);
    let checked = BST_CHECKED.0 as usize;
    let result = match kind {
        // The group checks its rows itself, and one of them always is.
        Ok(Some(WidgetKind::RadioGroup)) if wparam.0 != checked || before == checked as isize => {
            return LRESULT(0);
        }
        Ok(Some(WidgetKind::RadioGroup)) => LRESULT(0),
        // On or off: there is no third state.
        Ok(Some(WidgetKind::Checkbox | WidgetKind::Switch)) if wparam.0 > checked => {
            return LRESULT(0);
        }
        _ => {
            let result = forward();
            if send(hwnd, query, 0, 0) == before {
                return result;
            }
            result
        }
    };
    // SAFETY: a plain query of a live window.
    let Ok(parent) = (unsafe { GetParent(hwnd) }) else {
        return result;
    };
    const TB_THUMBPOSITION: usize = 4;
    let from = hwnd.0 as isize;
    match msg {
        TBM_SETPOS => send(
            parent,
            WM_HSCROLL,
            TB_THUMBPOSITION | (lparam.0 as u16 as usize) << 16,
            from,
        ),
        _ => send(parent, WM_COMMAND, (code as usize) << 16, from),
    };
    result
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
    shared: &Shared,
    hwnd: HWND,
    lparam: LPARAM,
    lines: bool,
    composing: bool,
) -> bool {
    // SAFETY: the caller's word.
    let text = unsafe { text_of(lparam, lines) };
    // One with several lines would tell twice: of none, then of the new text.
    let hold = u32::from(composing || lines);
    shared.suppress.set(shared.suppress.get() + hold);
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
        // A number is committed only if it was modified.
        send(hwnd, EM_SETMODIFY, 1, 0);
    }
    shared.suppress.set(shared.suppress.get() - hold);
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
