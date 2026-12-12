//! Numeric controls: `Slider`, `ProgressBar`, `NumberInput`.

use std::rc::Rc;

use aluminium_core::protocol::{Prop, WidgetId};

use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{sel, MainThreadMarker};
use objc2_app_kit::{
    NSAccessibility, NSProgressIndicator, NSProgressIndicatorStyle, NSSlider, NSStepper,
    NSTextField, NSView,
};
use objc2_foundation::{ns_string, NSNumber, NSPoint, NSRect, NSSize, NSString};

use super::app::Shared;
use super::delegate::AluDelegate;
use super::widget::{NativeWidget, WidgetEntry};
use super::window::FlippedView;

/// Gap between a number input's field and its stepper, in points.
const NUMBER_STEPPER_GAP: f64 = 4.0;

pub(super) fn create_slider(
    mtm: MainThreadMarker,
    target: &AnyObject,
    action: Option<Sel>,
) -> NativeWidget {
    // SAFETY: `aluAction:` is defined on `AluDelegate` (the target), taking
    // a single object argument.
    let slider = unsafe {
        NSSlider::sliderWithValue_minValue_maxValue_target_action(
            0.0,
            0.0,
            1.0,
            Some(target),
            action,
            mtm,
        )
    };
    // Contract: `ValueChanged` streams continuously during drag.
    slider.setContinuous(true);
    NativeWidget::Slider(slider)
}

pub(super) fn create_progress_bar(mtm: MainThreadMarker) -> NativeWidget {
    let bar = NSProgressIndicator::new(mtm);
    bar.setStyle(NSProgressIndicatorStyle::Bar);
    bar.setIndeterminate(false);
    // A determinate bar (and an indeterminate one that is not
    // yet animating) must still be drawn.
    bar.setDisplayedWhenStopped(true);
    NativeWidget::ProgressBar(bar)
}

pub(super) fn create_number_input(
    mtm: MainThreadMarker,
    delegate: &AluDelegate,
    target: &AnyObject,
) -> NativeWidget {
    // The canonical AppKit pairing: an editable text field plus
    // an `NSStepper`, kept in sync through the committed value.
    let container = FlippedView::new(mtm);
    let field = NSTextField::textFieldWithString(ns_string!("0"), mtm);
    // Commits arrive through `controlTextDidEndEditing:` (Enter
    // and focus loss both end editing), so the field needs the
    // delegate but no target/action of its own.
    // SAFETY: `AluDelegate` conforms to `NSTextFieldDelegate`.
    unsafe { field.setDelegate(Some(ProtocolObject::from_ref(delegate))) };
    // As for `TextInput`: end-of-editing must not fire an action. The
    // cell scrolls so a long value follows the caret.
    if let Some(cell) = field.cell() {
        cell.setSendsActionOnEndEditing(false);
        cell.setScrollable(true);
    }
    let stepper = NSStepper::new(mtm);
    // A spin box saturates at the range bounds; it never wraps.
    stepper.setValueWraps(false);
    stepper.setAutorepeat(true);
    stepper.setIncrement(1.0);
    // SAFETY: `aluStep:` is defined on `AluDelegate` (the
    // target), taking a single object argument.
    unsafe {
        stepper.setTarget(Some(target));
        stepper.setAction(Some(sel!(aluStep:)));
    }
    container.addSubview(&field);
    container.addSubview(&stepper);
    NativeWidget::NumberInput {
        container,
        field,
        stepper,
        value: 0.0,
    }
}

/// Apply a range prop: `Value`, `Range`, `Indeterminate`, `Step`. Other
/// props do not apply.
pub(super) fn apply_prop(entry: &mut WidgetEntry, prop: Prop) {
    match prop {
        Prop::Value(value) => match &mut entry.widget {
            NativeWidget::Slider(slider) => {
                // Programmatic setDoubleValue does not fire the action.
                slider.setDoubleValue(value);
            }
            NativeWidget::ProgressBar(bar) => {
                // The indicator retains `doubleValue` while indeterminate
                // and shows it again when `Indeterminate(false)` lands, so
                // no shadow copy of the latest value is needed.
                bar.setDoubleValue(value);
            }
            NativeWidget::NumberInput {
                container,
                field,
                stepper,
                value: stored,
                ..
            } => {
                // Clamped to the range on application, silently, per the
                // contract (`headless.rs` is the reference).
                let clamped = value.clamp(stepper.minValue(), stepper.maxValue());
                *stored = clamped;
                stepper.setDoubleValue(clamped);
                reflect_number(container, clamped);
                let text = number_text(clamped);
                // Controlled-input rule, as for `TextInput`: rewriting an
                // equal value would reset the caret mid-edit.
                if field.stringValue().to_string() != text {
                    field.setStringValue(&NSString::from_str(&text));
                }
            }
            _ => {}
        },
        Prop::Range { min, max } => match &mut entry.widget {
            NativeWidget::Slider(slider) => {
                slider.setMinValue(min);
                slider.setMaxValue(max);
            }
            NativeWidget::ProgressBar(bar) => {
                bar.setMinValue(min);
                bar.setMaxValue(max);
            }
            NativeWidget::NumberInput {
                container,
                field,
                stepper,
                value: stored,
                ..
            } => {
                stepper.setMinValue(min);
                stepper.setMaxValue(max);
                // A newly applied range re-clamps the committed value —
                // silently, per the contract.
                let clamped = stored.clamp(min, max);
                *stored = clamped;
                stepper.setDoubleValue(clamped);
                reflect_number(container, clamped);
                let text = number_text(clamped);
                if field.stringValue().to_string() != text {
                    field.setStringValue(&NSString::from_str(&text));
                }
            }
            _ => {}
        },
        Prop::Indeterminate(on) => {
            if let NativeWidget::ProgressBar(bar) = &entry.widget {
                bar.setIndeterminate(on);
                // The marquee animation does not run by itself; drive it in
                // lockstep with the flag. Redundant start/stop calls are
                // no-ops in AppKit.
                // SAFETY: both take a nullable sender.
                unsafe {
                    if on {
                        bar.startAnimation(None);
                    } else {
                        bar.stopAnimation(None);
                    }
                }
            }
        }
        Prop::Step(step) => {
            if let NativeWidget::NumberInput { stepper, .. } = &entry.widget {
                // The stepper owns the increment; changing it never emits.
                stepper.setIncrement(step);
            }
        }
        _ => {}
    }
}

impl Shared {
    /// Record a committed `NumberInput` value and reflect it natively: the
    /// stepper tracks it (so the next arrow click steps from it) and the
    /// field displays its canonical form. Emits nothing itself — callers
    /// decide whether the commit warrants a `ValueChanged`.
    pub(super) fn set_committed_number(self: &Rc<Self>, id: WidgetId, value: f64) {
        let halves = {
            let mut st = self.state.borrow_mut();
            match st.widgets.get_mut(&id).map(|entry| &mut entry.widget) {
                Some(NativeWidget::NumberInput {
                    container,
                    field,
                    stepper,
                    value: stored,
                    ..
                }) => {
                    *stored = value;
                    Some((container.clone(), field.clone(), stepper.clone()))
                }
                _ => None,
            }
        };
        if let Some((container, field, stepper)) = halves {
            stepper.setDoubleValue(value);
            reflect_number(&container, value);
            field.setStringValue(&NSString::from_str(&number_text(value)));
        }
    }
}

/// Give a number input's accessibility element (its container, an
/// incrementor) the committed value.
fn reflect_number(container: &NSView, value: f64) {
    // SAFETY: the accessibility value is an object; an NSNumber is what
    // AppKit's own incrementors report.
    unsafe { container.setAccessibilityValue(Some(&NSNumber::new_f64(value))) };
}

/// A committed number as the field displays it: plain decimal without
/// trailing zeros (`5`, `2.5`), per the contract. Rust's `f64` `Display` is
/// shortest-round-trip and never uses exponent notation, which is exactly
/// that format.
pub(super) fn number_text(value: f64) -> String {
    format!("{value}")
}

/// Place a number input's halves: the stepper at its natural size on the
/// trailing edge; the field at its natural bezel height filling the
/// remaining width. Both are vertically centered on integer offsets — the
/// field's bezel does not stretch, so giving it the full frame height would
/// top-anchor the text and draw the bezel short of the frame.
pub(super) fn layout_number_halves(container: &NSView, field: &NSTextField, stepper: &NSStepper) {
    let bounds = container.bounds().size;
    stepper.sizeToFit();
    let stepper_size = stepper.frame().size;
    let field_width = (bounds.width - stepper_size.width - NUMBER_STEPPER_GAP).max(0.0);
    let field_height = field.fittingSize().height.min(bounds.height);
    field.setFrame(NSRect::new(
        NSPoint::new(0.0, ((bounds.height - field_height) / 2.0).round()),
        NSSize::new(field_width, field_height),
    ));
    stepper.setFrame(NSRect::new(
        NSPoint::new(
            field_width + NUMBER_STEPPER_GAP,
            ((bounds.height - stepper_size.height) / 2.0).round(),
        ),
        stepper_size,
    ));
}
