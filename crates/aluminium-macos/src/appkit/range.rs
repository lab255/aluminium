//! Numeric controls: `Slider`, `ProgressBar`, `NumberInput`.

use std::cell::Cell;
use std::rc::Rc;

use aluminium_core::protocol::{
    clamp_to_range, next_step, number_range, snap_to_step, Prop, WidgetId,
};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSEvent, NSEventType, NSProgressIndicator,
    NSProgressIndicatorStyle, NSSlider, NSStepper, NSTextField, NSView,
};
use objc2_foundation::{ns_string, NSNumber, NSPoint, NSRect, NSSize, NSString};

use super::app::Shared;
use super::delegate::AluDelegate;
use super::widget::{NativeWidget, WidgetEntry};
use super::window::FlippedView;

/// Gap between a number input's field and its stepper, in points.
const NUMBER_STEPPER_GAP: f64 = 4.0;

pub(super) struct SliderIvars {
    /// `Prop::Step`; 0: every value.
    step: Cell<f64>,
    /// The value shown after the last change: what a step starts from.
    value: Cell<f64>,
}

define_class!(
    // SAFETY: NSSlider has no subclassing requirements beyond its
    // designated initializer; `AluSlider` has no `Drop` impl.
    #[unsafe(super = NSSlider)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumSlider"]
    #[ivars = SliderIvars]
    /// A slider that can keep to steps of its own. AppKit's only restrict
    /// its value together with drawing tick marks, which change how it
    /// looks, and its arrow keys move by a share of the range.
    pub(super) struct AluSlider;

    impl AluSlider {
        // A drag of a slider in a table's cell holds its row while the
        // pointer has it (`RowHeld`, `WAVE6.md` §2.1, "Hosted cells"):
        // `NSSlider` tracks the drag inside `mouseDown:`.
        // SAFETY: the signature matches `NSResponder`'s `mouseDown:`.
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let held = self.table_cell_holder();
            if let Some((shared, id)) = &held {
                shared.table_slider_held(*id, true);
            }
            // SAFETY: AppKit's own handling of the same event.
            let _: () = unsafe { msg_send![super(self), mouseDown: event] };
            if let Some((shared, id)) = held {
                shared.table_slider_held(id, false);
            }
        }

        // SAFETY: the signature matches `NSResponder`'s `keyDown:`.
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            use objc2_app_kit::NSEventModifierFlags as Flags;
            let held = event.modifierFlags()
                & (Flags::Shift | Flags::Control | Flags::Option | Flags::Command);
            let up = match event.keyCode() {
                123 | 125 => false, // left, down
                124 | 126 => true,  // right, up
                _ => return unsafe { msg_send![super(self), keyDown: event] },
            };
            if self.ivars().step.get() <= 0.0 || !held.is_empty() {
                // SAFETY: AppKit's own handling of the same event.
                return unsafe { msg_send![super(self), keyDown: event] };
            }
            self.step_by_one(up);
        }
    }
);

impl AluSlider {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(SliderIvars {
            step: Cell::new(0.0),
            value: Cell::new(0.0),
        });
        // SAFETY: the designated initializer, on an allocated instance
        // with ivars.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    /// The backend and this slider's widget, when its target is the
    /// backend's delegate.
    fn table_cell_holder(&self) -> Option<(Rc<Shared>, WidgetId)> {
        let target = self.target()?;
        let shared = target.downcast_ref::<AluDelegate>()?.shared()?;
        let id = {
            let st = shared.state.try_borrow().ok()?;
            let ptr = self as *const Self as *const AnyObject as usize;
            *st.widget_by_ptr.get(&ptr)?
        };
        Some((shared, id))
    }

    fn snap(&self, value: f64) -> f64 {
        snap_to_step(
            value,
            self.minValue(),
            self.maxValue(),
            self.ivars().step.get(),
        )
    }

    /// Move one step, as the user does.
    pub(super) fn step_by_one(&self, up: bool) {
        let value = next_step(
            self.ivars().value.get(),
            self.minValue(),
            self.maxValue(),
            self.ivars().step.get(),
            up,
        );
        self.setDoubleValue(value);
        // SAFETY: sending a control's own action to its own target is what
        // its own key handling does.
        unsafe { self.sendAction_to(self.action(), self.target().as_deref()) };
    }

    /// The app set the value: it is shown as it is.
    fn show(&self, value: f64) {
        // Programmatic setDoubleValue does not fire the action.
        self.setDoubleValue(value);
        self.ivars().value.set(self.doubleValue());
    }

    /// The user moved it: put it on a step, and return the value to
    /// report; `None` when it is on the step it was on.
    pub(super) fn settle(&self) -> Option<f64> {
        let (was, now) = (self.ivars().value.get(), self.doubleValue());
        let step = self.ivars().step.get();
        if step <= 0.0 {
            self.ivars().value.set(now);
            return Some(now);
        }
        let mut value = self.snap(now);
        if value == was && now != was && !under_pointer(self.mtm()) {
            // AppKit's own increment (a key, an assistive app), smaller
            // than half a step: it would never get anywhere.
            value = next_step(was, self.minValue(), self.maxValue(), step, now > was);
        }
        self.setDoubleValue(value);
        self.ivars().value.set(value);
        (value != was).then_some(value)
    }
}

/// Whether the event being handled is the pointer's.
fn under_pointer(mtm: MainThreadMarker) -> bool {
    let event = NSApplication::sharedApplication(mtm).currentEvent();
    event.is_some_and(|event| {
        matches!(
            event.r#type(),
            NSEventType::LeftMouseDown
                | NSEventType::LeftMouseDragged
                | NSEventType::LeftMouseUp
                | NSEventType::ScrollWheel
        )
    })
}

pub(super) fn create_slider(
    mtm: MainThreadMarker,
    target: &AnyObject,
    action: Option<Sel>,
) -> NativeWidget {
    let slider = AluSlider::new(mtm);
    slider.setVertical(false);
    slider.setMinValue(0.0);
    slider.setMaxValue(1.0);
    slider.setDoubleValue(0.0);
    // SAFETY: `aluAction:` is defined on `AluDelegate` (the target), taking
    // a single object argument.
    unsafe {
        slider.setTarget(Some(target));
        slider.setAction(action);
    }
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
                slider.show(value);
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
                // Not `f64::clamp`: a range a client sent empty or NaN
                // must not panic (the core's are never).
                let clamped = clamp_to_range(value, stepper.minValue(), stepper.maxValue());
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
                // AppKit clamps the value to the range.
                slider.ivars().value.set(slider.doubleValue());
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
                // Never an empty or NaN range: NSStepper reports NaN for a
                // NaN bound on some macOS versions.
                let (min, max) = number_range(min, max);
                stepper.setMinValue(min);
                stepper.setMaxValue(max);
                // A newly applied range re-clamps the committed value —
                // silently, per the contract.
                let clamped = clamp_to_range(*stored, min, max);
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
        Prop::Step(step) => match &entry.widget {
            // The stepper owns the increment; changing it never emits.
            NativeWidget::NumberInput { stepper, .. } => stepper.setIncrement(step),
            NativeWidget::Slider(slider) => slider.ivars().step.set(step),
            _ => {}
        },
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
