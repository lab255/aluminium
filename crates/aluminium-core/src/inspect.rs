//! Types for native backend test drivers.
//!
//! A backend that can be driven by the conformance suite implements
//! [`BackendTestDriver`]: it pumps its native event loop, reads a widget's
//! native state back as a [`WidgetSnapshot`], and performs a
//! [`NativeAction`] the way a user would, so the resulting events flow
//! through the backend's real event path. The suite runs the same scripted
//! scenario against the headless backend and compares snapshots.
//!
//! This module defines the types only. Implementations live in the backend
//! crates and the test kit.

use crate::protocol::{Rect, WidgetId, WidgetKind};
use std::time::Duration;

/// A widget's state as read back from the native toolkit.
///
/// Fields that don't apply to the widget's kind are `None` (or `false`). The
/// struct is `#[non_exhaustive]`: build one with [`WidgetSnapshot::new`] and
/// assign the fields that apply.
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub struct WidgetSnapshot {
    pub kind: WidgetKind,
    /// The native frame in logical points, relative to the widget's native
    /// parent (the same space as `SetFrame`).
    pub frame: Rect,
    /// Visible or edited text: a label's or button's text, an input's value.
    pub text: Option<String>,
    pub enabled: bool,
    /// Checkbox and switch state.
    pub checked: Option<bool>,
    /// Slider, progress bar and number input value.
    pub value: Option<f64>,
    /// Select and radio group selection index.
    pub selected: Option<usize>,
    pub hidden: bool,
    pub focused: bool,
    /// The accessibility role the platform reports, in the platform's own
    /// vocabulary (for example `AXButton`).
    pub a11y_role: Option<String>,
    /// The accessibility label the platform reports.
    pub a11y_label: Option<String>,
}

impl WidgetSnapshot {
    /// A snapshot of an enabled, visible, unfocused widget with no
    /// kind-specific state.
    pub fn new(kind: WidgetKind, frame: Rect) -> Self {
        Self {
            kind,
            frame,
            text: None,
            enabled: true,
            checked: None,
            value: None,
            selected: None,
            hidden: false,
            focused: false,
            a11y_role: None,
            a11y_label: None,
        }
    }
}

/// A user action a test driver performs on a native widget. The backend
/// performs it through the native control (or the closest native
/// equivalent), so the events it causes take the same path as a real user's.
///
/// Every action targets a widget. Window-level actions are not covered yet:
/// there is no way to resize a window (to drive `WindowResized` and the
/// breakpoint and layout tests that depend on it) or to request a close.
/// WS-7 adds them, either as variants here or as a separate window-action
/// method on [`BackendTestDriver`].
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub enum NativeAction {
    /// Activate a button or clickable surface.
    Click,
    /// Replace an input's or text area's contents, as if typed.
    SetText(String),
    /// Press Enter in a text input.
    Submit,
    /// Flip a checkbox or switch.
    Toggle,
    /// Move a slider, or type and commit a number-input value.
    SetValue(f64),
    /// Click a number input's up (`true`) or down (`false`) arrow.
    Step(bool),
    /// Pick an option in a select or radio group.
    Select(usize),
    /// Move the pointer into (`true`) or out of (`false`) a hoverable
    /// surface.
    Hover(bool),
    /// Give the widget keyboard focus.
    Focus,
}

/// Drives a real backend for conformance tests.
pub trait BackendTestDriver {
    /// Run the native event loop until it is idle or `max` has elapsed.
    fn pump(&mut self, max: Duration);

    /// Read a widget's native state, or `None` if no native widget has this
    /// id.
    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot>;

    /// Perform a user action on a widget. Call [`BackendTestDriver::pump`]
    /// afterwards to let the resulting events and mutation batches settle.
    fn perform(&mut self, id: WidgetId, action: NativeAction);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_defaults_describe_a_plain_enabled_widget() {
        let snapshot = WidgetSnapshot::new(WidgetKind::Button, Rect::new(1.0, 2.0, 3.0, 4.0));
        assert!(snapshot.enabled && !snapshot.hidden && !snapshot.focused);
        assert_eq!(snapshot.text, None);
        assert_eq!(snapshot.checked, None);
    }

    #[test]
    fn driver_trait_is_object_safe() {
        fn _accepts(_: &mut dyn BackendTestDriver) {}
    }
}
