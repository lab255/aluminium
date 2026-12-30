//! Which windows an input method composes in, and when a field has the text
//! it commits.
//!
//! Windows gives every window an input context but its own push buttons. In
//! a window of ours that is no text field (a drawn button, the top-level
//! window) a composition would begin all the same: its text went nowhere,
//! the end of one the user had left in a field could arrive there instead of
//! in the field, and the input method took Space, so it did not press the
//! button.

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::EM_SETIMESTATUS;
use windows::Win32::UI::Input::Ime::{ImmAssociateContextEx, HIMC};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, EIMES_GETCOMPSTRATONCE, EMSIS_COMPOSITIONSTRING,
};

use aluminium_core::protocol::WidgetKind;

/// Whether an input method has business in a widget of `kind`: text is typed
/// into it, or it looks after that itself (a page, a cell grid). A `Select`'s
/// closed list is searched by typing, in any script.
fn composes(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::TextInput
            | WidgetKind::SecureInput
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
        WidgetKind::TextInput
            | WidgetKind::SecureInput
            | WidgetKind::TextArea
            | WidgetKind::NumberInput
    ) {
        take_results_at_once(hwnd);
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

/// Have the `EDIT` `hwnd` put a committed text in while the input method
/// tells it. By default it lets Windows post the text as `WM_CHAR`s, which
/// come after the composition's end, and after the report that the focus is
/// gone when that ended it: the app then heard the end without the text.
pub(super) fn take_results_at_once(hwnd: HWND) {
    // SAFETY: a plain setting of a live control of this thread.
    unsafe {
        SendMessageW(
            hwnd,
            EM_SETIMESTATUS,
            Some(WPARAM(EMSIS_COMPOSITIONSTRING as usize)),
            Some(LPARAM(EIMES_GETCOMPSTRATONCE as isize)),
        );
    }
}
