//! Buttons and toggles: `Button`, `Checkbox`, `Switch`.

use std::cell::Cell;

use aluminium_core::protocol::{ButtonRole, ButtonStyle, Prop};

use objc2::runtime::{AnyObject, Sel};
use objc2::{msg_send, sel, ClassType, MainThreadMarker};
use objc2_app_kit::{
    NSBezelStyle, NSButton, NSColor, NSControlStateValueOff, NSControlStateValueOn, NSSwitch,
    NSTextAlignment, NSTintProminence, NSView,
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

/// A switch draws at its natural size inside the core's layout slot.
/// Keep the slot so a change of control size alone can centre it again.
pub(super) struct Switch {
    control: objc2::rc::Retained<NSSwitch>,
    pub(super) slot: Cell<Option<NSRect>>,
}

impl std::ops::Deref for Switch {
    type Target = NSSwitch;

    fn deref(&self) -> &NSSwitch {
        &self.control
    }
}

/// AppKit's fitting size still describes the previous control size
/// until the switch has laid out, even on a newly created switch.
pub(super) fn set_switch_size(switch: &NSSwitch, size: objc2_app_kit::NSControlSize) {
    switch.setControlSize(size);
    switch.layoutSubtreeIfNeeded();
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
    NativeWidget::Switch(Switch {
        control: switch,
        slot: Cell::new(None),
    })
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
/// on earlier systems it looks like any other button) and, from macOS 26,
/// a red tint ([`apply_style`]).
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
    apply_style(entry);
}

/// Show a button's `ButtonStyle` (`entry.button_style`):
///
/// * `Bordered`: the standard push button.
/// * `Prominent`: a push button filled with the accent colour
///   (`bezelColor`), as a primary action is drawn.
/// * `Plain`: borderless.
/// * `Link`: borderless, its title in the link colour (`contentTintColor`,
///   macOS 10.14 and later; plain on earlier systems).
///
/// From macOS 26 a `bezelColor` is a tint whose strength is the button's
/// `tintProminence`, which is set to match:
///
/// * `Prominent`: primary, the full fill with the text colour AppKit puts
///   on it.
/// * A destructive button is tinted red, as `hasDestructiveAction` alone
///   draws it like any other button outside an alert: secondary when
///   bordered (red text on a faint red, as `NSAlert` draws its own
///   destructive button), primary when `Prominent`.
/// * A disabled button has no tint, as AppKit draws its own disabled
///   default button. Tinted, its title all but vanishes into the fill.
///
/// In a window that is not key AppKit leaves every tint out by itself.
pub(super) fn apply_style(entry: &WidgetEntry) {
    let NativeWidget::Button(button) = &entry.widget else {
        return;
    };
    let style = entry.button_style;
    let prominence = super::availability::responds(&**button, sel!(setTintProminence:));
    let destructive = prominence && entry.button_role == ButtonRole::Destructive;
    let (bordered, bezel, tint) = match style {
        ButtonStyle::Bordered => {
            let red = (destructive && button.isEnabled()).then(NSColor::systemRedColor);
            (true, red, None)
        }
        ButtonStyle::Prominent if destructive => (true, Some(NSColor::systemRedColor()), None),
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
    if prominence {
        button.setTintProminence(match (style, bezel.is_some()) {
            (_, false) => NSTintProminence::Automatic,
            _ if !button.isEnabled() => NSTintProminence::None,
            (ButtonStyle::Prominent, _) => NSTintProminence::Primary,
            _ => NSTintProminence::Secondary,
        });
    }
    if super::availability::responds(&**button, sel!(setContentTintColor:)) {
        button.setContentTintColor(tint.as_deref());
    }
}

/// The user's accent colour: `controlAccentColor` (macOS 10.14 and
/// later), else the selected-control colour earlier systems tint with.
fn accent_color() -> objc2::rc::Retained<NSColor> {
    if super::availability::class_responds(NSColor::class(), sel!(controlAccentColor)) {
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
