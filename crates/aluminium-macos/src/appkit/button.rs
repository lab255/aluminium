//! Buttons and toggles: `Button`, `Checkbox`, `Switch`.

use aluminium_core::protocol::Prop;

use objc2::runtime::{AnyObject, Sel};
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSButton, NSControlStateValueOff, NSControlStateValueOn, NSSwitch, NSTextAlignment, NSView,
};
use objc2_foundation::{ns_string, NSPoint, NSRect, NSString};

use super::widget::{NativeWidget, WidgetEntry};

pub(super) fn create_button(
    mtm: MainThreadMarker,
    target: &AnyObject,
    action: Option<Sel>,
) -> NativeWidget {
    // SAFETY: `aluAction:` is defined on `AluDelegate` (the target), taking
    // a single object argument.
    let button = unsafe {
        NSButton::buttonWithTitle_target_action(ns_string!(""), Some(target), action, mtm)
    };
    button.setAlignment(NSTextAlignment::Center);
    NativeWidget::Button(button)
}

pub(super) fn create_checkbox(
    mtm: MainThreadMarker,
    target: &AnyObject,
    action: Option<Sel>,
) -> NativeWidget {
    // SAFETY: same selector contract as for buttons.
    let button = unsafe {
        NSButton::checkboxWithTitle_target_action(ns_string!(""), Some(target), action, mtm)
    };
    NativeWidget::Checkbox(button)
}

pub(super) fn create_switch(
    mtm: MainThreadMarker,
    target: &AnyObject,
    action: Option<Sel>,
) -> NativeWidget {
    let switch = NSSwitch::new(mtm);
    // SAFETY: same selector contract as for buttons.
    unsafe {
        switch.setTarget(Some(target));
        switch.setAction(action);
    }
    NativeWidget::Switch(switch)
}

/// Apply a button-family prop: `Text` (button and checkbox titles) and
/// `Checked` (checkbox and switch). Other props do not apply.
pub(super) fn apply_prop(entry: &mut WidgetEntry, prop: Prop) {
    match prop {
        Prop::Text(text) => match &entry.widget {
            NativeWidget::Button(button) | NativeWidget::Checkbox(button) => {
                button.setTitle(&NSString::from_str(&text));
            }
            _ => {}
        },
        Prop::Checked(checked) => {
            let state = if checked {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            };
            match &entry.widget {
                // AppKit does not fire the action for programmatic setState,
                // so neither of these can echo a `Toggled` event.
                NativeWidget::Checkbox(button) => button.setState(state),
                NativeWidget::Switch(switch) => switch.setState(state),
                _ => {}
            }
        }
        _ => {}
    }
}

/// A frame-sized control that must not stretch (NSSwitch): the control's
/// natural fitting size, centered in `frame` on integer offsets. A frame
/// smaller than the fitting size overhangs symmetrically rather than
/// squashing the control.
pub(super) fn centered_natural(view: &NSView, frame: NSRect) -> NSRect {
    let fit = view.fittingSize();
    NSRect::new(
        NSPoint::new(
            frame.origin.x + ((frame.size.width - fit.width) / 2.0).round(),
            frame.origin.y + ((frame.size.height - fit.height) / 2.0).round(),
        ),
        fit,
    )
}
