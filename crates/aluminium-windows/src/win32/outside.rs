//! The state that assistive technology, or another program, sets in a native
//! control by a message for which the control tells nobody (`BM_SETCHECK`,
//! `CB_SETCURSEL`, `CB_SELECTSTRING`, `TBM_SETPOS`): the app hears of it as of
//! the same change made with the keyboard or the mouse, once. [`set`] sends the
//! parent the notification that the control sends for the user, if the message
//! changed something. Some clients send it too, which then changes nothing.
//!
//! The backend's own writes come under `Kit::suppress`, and a control's to
//! itself while it handles the user's input ([`Input`]). A text is
//! `outside_text.rs`'s.

use std::cell::Cell;
use std::rc::Rc;

use aluminium_core::protocol::{WidgetId, WidgetKind};

use super::content::Win32Content;
use super::set_aside::may_change;
use super::util::key;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Controls::{BST_CHECKED, TBM_SETPOS};
use windows::Win32::UI::WindowsAndMessaging::{
    GetParent, SendMessageW, BM_CLICK, BM_GETCHECK, BM_SETCHECK, BN_CLICKED, CBN_SELCHANGE, CB_ERR,
    CB_GETCURSEL, CB_SELECTSTRING, CB_SETCURSEL, CB_SHOWDROPDOWN, WM_CAPTURECHANGED, WM_COMMAND,
    WM_HSCROLL, WM_KEYFIRST, WM_KEYLAST, WM_MOUSEFIRST, WM_MOUSELAST,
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
    shared: &Rc<Win32Content>,
    id: WidgetId,
    hwnd: HWND,
    (msg, wparam, lparam): (u32, WPARAM, LPARAM),
    forward: impl Fn() -> LRESULT,
) -> LRESULT {
    if shared.kit.suppress.get() > 0 || AT_INPUT.get() == key(hwnd) {
        return forward();
    }
    let kind = {
        let state = shared.state.try_borrow();
        state
            .map(|st| st.content.widgets.get(&id.0).map(|w| w.kind))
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
