//! Buttons and toggles: `Button`, `Checkbox`, `Switch`.

use aluminium_core::protocol::{ButtonRole, ButtonStyle, Prop};

use objc2::runtime::{AnyObject, Sel};
use objc2::{msg_send, sel, ClassType, MainThreadMarker};
use objc2_app_kit::{
    NSBezelStyle, NSButton, NSColor, NSControlStateValueOff, NSControlStateValueOn, NSSwitch,
    NSTextAlignment, NSView,
};
use objc2_foundation::{ns_string, NSPoint, NSRect, NSString};

use super::widget::{NativeWidget, WidgetEntry};

pub(super) fn create_button(
    mtm: MainThreadMarker,
    target: &AnyObject,
    action: Option<Sel>,
) -> NativeWidget {
    let button = super::keyboard::AluButton::new_push(mtm, target, action);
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

/// Show a button's `ButtonRole`. The default button gets the key
/// equivalent Return, which is how AppKit draws its emphasis; the cancel
/// button gets Escape. Neither key reaches the button through AppKit
/// (`AluButton` declines key equivalents): the window's dispatch clicks it.
/// A destructive button uses `hasDestructiveAction` (macOS 11 and later;
/// on earlier systems it looks like any other button).
pub(super) fn apply_role(entry: &WidgetEntry) {
    let NativeWidget::Button(button) = &entry.widget else {
        return;
    };
    let role = entry.button_role;
    let equivalent = match role {
        ButtonRole::Default => "\r",
        ButtonRole::Cancel => "\u{1b}",
        _ => "",
    };
    button.setKeyEquivalent(&NSString::from_str(equivalent));
    // `hasDestructiveAction` is macOS 11+; this crate supports earlier
    // systems, so ask before sending it.
    if super::availability::responds(&**button, sel!(setHasDestructiveAction:)) {
        let destructive = role == ButtonRole::Destructive;
        // SAFETY: the selector exists (checked above) and takes a BOOL.
        let _: () = unsafe { msg_send![&**button, setHasDestructiveAction: destructive] };
    }
}

/// Show a button's `ButtonStyle`:
///
/// * `Bordered`: the standard push button.
/// * `Prominent`: a push button filled with the accent colour
///   (`bezelColor`), as a primary action is drawn.
/// * `Plain`: borderless.
/// * `Link`: borderless, its title in the link colour (`contentTintColor`,
///   macOS 10.14 and later; plain on earlier systems).
pub(super) fn apply_style(entry: &WidgetEntry, style: ButtonStyle) {
    let NativeWidget::Button(button) = &entry.widget else {
        return;
    };
    let (bordered, bezel, tint) = match style {
        ButtonStyle::Bordered => (true, None, None),
        ButtonStyle::Prominent => (true, Some(accent_color()), None),
        ButtonStyle::Plain => (false, None, None),
        ButtonStyle::Link => (false, None, Some(NSColor::linkColor())),
        other => {
            aluminium_core::unhandled!("appkit", "ButtonStyle", &other);
            return;
        }
    };
    button.setBordered(bordered);
    if bordered {
        button.setBezelStyle(NSBezelStyle::Push);
    }
    button.setBezelColor(bezel.as_deref());
    if super::availability::responds(&**button, sel!(setContentTintColor:)) {
        button.setContentTintColor(tint.as_deref());
    }
}

/// The user's accent colour: `controlAccentColor` (macOS 10.14 and
/// later), else the selected-control colour earlier systems tint with.
fn accent_color() -> objc2::rc::Retained<NSColor> {
    if NSColor::class().responds_to(sel!(controlAccentColor)) {
        NSColor::controlAccentColor()
    } else {
        NSColor::selectedControlColor()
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
