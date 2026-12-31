//! Which windows an input method composes in, and when a field has the text
//! it commits.
//!
//! Every window that can have the focus is decided here: a widget's by
//! [`widget_created`], any other by a call of [`keep_out`] where it is made
//! (`tests_input_contexts.rs` walks all the windows there are).
//!
//! Windows gives every window an input context but its own push buttons. In
//! a window of ours that is no text field (a drawn button, the top-level
//! window) a composition would begin all the same: its text went nowhere,
//! the end of one the user had left in a field could arrive there instead of
//! in the field, and the input method took Space, so it did not press the
//! button.

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::EM_SETIMESTATUS;
use windows::Win32::UI::Input::Ime::{
    ImmAssociateContextEx, ImmGetContext, ImmNotifyIME, ImmReleaseContext, CPS_CANCEL, HIMC,
    NI_COMPOSITIONSTR,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, EIMES_COMPLETECOMPSTRKILLFOCUS, EIMES_GETCOMPSTRATONCE, EMSIS_COMPOSITIONSTRING,
};

use aluminium_core::protocol::WidgetKind;

/// Whether an input method has business in a widget of `kind`: text is typed
/// into it, or it looks after that itself (a page, a cell grid). The native
/// `Select`'s closed list is searched by typing, in any script; a drawn one, a
/// list and a table take keys alone. A `LogView`'s `EDIT` is read only, and
/// Windows itself has no input method in a password's.
fn composes(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::TextInput
            | WidgetKind::TextArea
            | WidgetKind::NumberInput
            | WidgetKind::Select
            | WidgetKind::WebView
            | WidgetKind::CellGrid
    )
}

/// Widget window `hwnd` of `kind` was created.
pub(super) fn widget_created(kind: WidgetKind, hwnd: HWND) {
    if !composes(kind) {
        keep_out(hwnd);
    } else if matches!(
        kind,
        WidgetKind::TextInput | WidgetKind::TextArea | WidgetKind::NumberInput
    ) {
        settle_in_field(hwnd);
    }
}

/// No input method in `hwnd`: its keys are keys.
pub(super) fn keep_out(hwnd: HWND) {
    // SAFETY: a live window of this thread; no context and no flags take its
    // own away.
    unsafe {
        let _ = ImmAssociateContextEx(hwnd, HIMC::default(), 0);
    }
}

/// What an input method composes in `hwnd` is cancelled.
pub(super) fn cancel(hwnd: HWND) {
    // SAFETY: the window's own input context, released here.
    unsafe {
        let himc = ImmGetContext(hwnd);
        if !himc.0.is_null() {
            let _ = ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
            let _ = ImmReleaseContext(hwnd, himc);
        }
    }
}

/// A composition in the `EDIT` `hwnd` ends there, with its text.
///
/// The field puts a committed text in while the input method tells it. By
/// default it lets Windows post the text as `WM_CHAR`s, which come after the
/// composition's end, and after the report that the focus is gone when that
/// ended it: the app then heard the end without the text.
///
/// And it completes a composition when it loses the focus. By default some
/// input methods (Microsoft's for Chinese) end it afterwards, in the window
/// that has the focus by then: the text was gone, and the field never heard
/// the end.
pub(super) fn settle_in_field(hwnd: HWND) {
    // SAFETY: a plain setting of a live control of this thread.
    unsafe {
        SendMessageW(
            hwnd,
            EM_SETIMESTATUS,
            Some(WPARAM(EMSIS_COMPOSITIONSTRING as usize)),
            Some(LPARAM(
                (EIMES_GETCOMPSTRATONCE | EIMES_COMPLETECOMPSTRKILLFOCUS) as isize,
            )),
        );
    }
}
