//! Which widget the keyboard is on, and which could take it: the widget a
//! native window belongs to, the window that takes a widget's focus, and
//! presses of the pointer. When the focus is reported or moved is `focus.rs`.

use aluminium_core::protocol::{WidgetId, WidgetKind};

use super::state::{Shared, State, WidgetData};
use super::util::key;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, IsWindowEnabled};
use windows::Win32::UI::WindowsAndMessaging::{GetParent, IsWindowVisible};

/// While held, focus changes are reported as a pointer press's, which
/// does not reveal what it focused (R5-W1). Held across delivering the
/// press and the focus reports that follow it.
pub(super) struct PointerPress<'a> {
    shared: &'a Shared,
    previous: bool,
}

impl<'a> PointerPress<'a> {
    /// Hold it if `pressing`; otherwise leave the state as it is.
    pub(super) fn enter(shared: &'a Shared, pressing: bool) -> Self {
        let previous = shared.pointer_press.get();
        shared.pointer_press.set(previous || pressing);
        PointerPress { shared, previous }
    }
}

impl Drop for PointerPress<'_> {
    fn drop(&mut self) {
        self.shared.pointer_press.set(self.previous);
    }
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

/// Whether a widget of `kind` takes keyboard focus at all (when enabled
/// and visible). A surface does only with `Focusable(true)`.
pub(super) fn focusable_kind(kind: WidgetKind, focusable_surface: bool) -> bool {
    match kind {
        WidgetKind::Surface => focusable_surface,
        WidgetKind::Button
        | WidgetKind::TextInput
        | WidgetKind::SecureInput
        | WidgetKind::TextArea
        | WidgetKind::Checkbox
        | WidgetKind::Slider
        | WidgetKind::Select
        | WidgetKind::Switch
        | WidgetKind::RadioGroup
        | WidgetKind::NumberInput => true,
        // A web view's page and a log's text take focus too (`web_view.rs`,
        // `log_view.rs`): focus inside the page must never be taken back.
        WidgetKind::WebView | WidgetKind::LogView => true,
        // A drawn table takes focus as one control (`table/`), as does a
        // cell grid (`cell_grid/`).
        WidgetKind::Table | WidgetKind::CellGrid => true,
        _ => false,
    }
}

/// Whether widget `id` can hold focus right now: it exists, is a focusable
/// kind, and its window is enabled and visible (an ancestor's `Hidden`
/// counts: `IsWindowVisible` checks the whole parent chain).
pub(super) fn can_take_focus(st: &State, id: WidgetId) -> bool {
    let Some(w) = st.content.widgets.get(&id.0) else {
        return false;
    };
    // SAFETY: plain queries on a live window of this thread.
    focusable_kind(w.kind, w.focusable)
        && unsafe { IsWindowEnabled(w.hwnd) }.as_bool()
        && unsafe { IsWindowVisible(w.hwnd) }.as_bool()
}

/// The widget that owns native focus window `hwnd`: the nearest widget
/// window at or above it. `None` for a top-level window or anything that is
/// not this session's.
pub(super) fn focus_owner(st: &State, mut hwnd: HWND) -> Option<WidgetId> {
    while !hwnd.0.is_null() {
        if let Some(id) = st.content.widget_ids.get(&key(hwnd)) {
            return Some(*id);
        }
        if st.shell.window_ids.contains_key(&key(hwnd)) {
            return None;
        }
        // SAFETY: plain window-manager query.
        hwnd = unsafe { GetParent(hwnd) }.unwrap_or_default();
    }
    None
}

/// The window of widget `w` that takes the focus: of a radio group its
/// checked row (the dialog manager's tab stop for the group).
pub(super) fn focus_window(w: &WidgetData) -> HWND {
    let row = w.radio.as_ref().and_then(|r| r.buttons.get(r.selected));
    row.copied().unwrap_or(w.hwnd)
}

/// Whether a pointer button is held on widget `id` or on something it is
/// in, from the press until its release, its cancellation or the loss of
/// the capture: the capture says so, whichever message is being handled.
pub(super) fn pointer_holds(shared: &Shared, id: WidgetId) -> bool {
    let Some(hwnd) = shared
        .state
        .borrow()
        .content
        .widgets
        .get(&id.0)
        .map(|w| w.hwnd)
    else {
        return false;
    };
    // SAFETY: plain queries.
    let capture = Some(unsafe { GetCapture() }).filter(|held| !held.is_invalid());
    let around = std::iter::successors(Some(hwnd), |hwnd| unsafe { GetParent(*hwnd) }.ok());
    crate::logic::held_on(capture, around)
}
