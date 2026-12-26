//! `NumberInput` as a `GtkSpinButton` whose value is held exactly here.
//!
//! The contract, the same on every platform: a valid typed value commits
//! exactly (clamped to the range, never moved onto the step grid); the
//! field shows exactly the committed value; only arrow, key and wheel steps
//! move by the step.
//!
//! GtkSpinButton gets in the way twice. It treats values closer than 1e-10
//! as equal, so it drops a step of 1e-10 or less; and it steps by adding the
//! increment in binary floating point (0.2 + 0.1 is 0.30000000000000004).
//! So the exact value lives in [`NumberField`], and GTK's adjustment holds
//! it divided by a power-of-ten *unit* chosen so a step is at least 1 unit.
//! Changes this backend makes (typed commits, props) go through
//! [`NumberField::commit`]. A change GTK makes on its own (arrows, keys, the
//! wheel, a range clamp) is read back as a whole number of steps and
//! resolved with [`props::step_number`], which removes the noise.

use super::props;
use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

/// The digits of a value a spin button has room for at its narrowest. A
/// longer one scrolls in its field, as in any entry: GTK would ask for the
/// room its range's ends need, which the core, sizing every number input
/// alike, does not give, and the buttons would not fit.
pub(crate) const LEAST_CHARS: i32 = 3;

/// Steps at or above this keep the adjustment in plain units.
const SCALED_BELOW: f64 = 1e-4;

#[derive(Clone)]
pub(crate) struct NumberField {
    spin: gtk4::SpinButton,
    state: Rc<State>,
}

struct State {
    /// The exact value: what the field shows and the core last heard.
    value: Cell<f64>,
    min: Cell<f64>,
    max: Cell<f64>,
    step: Cell<f64>,
    /// The adjustment's unit: adjustment value = value / unit.
    unit: Cell<f64>,
    /// The adjustment's value after the last change, to measure a step.
    last_raw: Cell<f64>,
    /// True while this backend changes the adjustment itself.
    ours: Cell<bool>,
}

impl NumberField {
    /// `on_change` receives every change of the exact value, whatever its
    /// source (the caller's dispatch drops programmatic ones).
    pub(crate) fn new(on_change: impl Fn(f64) + 'static) -> Self {
        // Placeholder range and step; the contract sends `Range` (and the
        // builder always sends `Step`) at create time.
        let spin = gtk4::SpinButton::with_range(0.0, 1.0, 1.0);
        spin.set_update_policy(gtk4::SpinButtonUpdatePolicy::Always);
        spin.set_numeric(false);
        spin.set_width_chars(LEAST_CHARS);
        let state = Rc::new(State {
            value: Cell::new(0.0),
            min: Cell::new(0.0),
            max: Cell::new(1.0),
            step: Cell::new(1.0),
            unit: Cell::new(1.0),
            last_raw: Cell::new(0.0),
            ours: Cell::new(false),
        });
        let field = NumberField { spin, state };
        let on_change: Rc<dyn Fn(f64)> = Rc::new(on_change);

        // Typing: Enter, focus-out or `update()` asks for the typed value.
        let typed = field.clone();
        let notify = on_change.clone();
        field.spin.connect_input(move |spin| {
            let text = spin.text();
            let current = typed.value();
            if text != props::format_number(current) {
                // Unparseable text reverts (GTK then shows the value again).
                if let Some(value) = props::parse_number(&text) {
                    let value = clamp(value, typed.state.min.get(), typed.state.max.get());
                    if value != current {
                        typed.commit(value);
                        notify(value);
                    }
                }
            }
            // The adjustment already holds the result: GTK changes nothing.
            Some(Ok(spin.adjustment().value()))
        });

        let shown = field.clone();
        field.spin.connect_output(move |spin| {
            let text = props::format_number(shown.value());
            if spin.text() != text {
                spin.set_text(&text);
            }
            gtk4::glib::Propagation::Stop
        });

        // A change GTK made on its own: a step (arrows, keys, wheel, by any
        // number of increments) or a clamp to the range.
        let stepped = field.clone();
        field.spin.connect_value_changed(move |spin| {
            let state = &stepped.state;
            if state.ours.get() {
                return;
            }
            let adjustment = spin.adjustment();
            let raw = adjustment.value();
            let previous = state.last_raw.replace(raw);
            let (min, max) = (state.min.get(), state.max.get());
            let value = if raw >= adjustment.upper() {
                max
            } else if raw <= adjustment.lower() {
                min
            } else {
                let steps = (raw - previous) / (state.step.get() / state.unit.get());
                let steps = steps.round() as i32;
                if steps == 0 {
                    clamp(raw * state.unit.get(), min, max)
                } else {
                    props::step_number(state.value.get(), state.step.get(), steps, min, max)
                }
            };
            if value != state.value.replace(value) {
                // GTK formatted the display before this signal, from the
                // previous value.
                spin.set_text(&props::format_number(value));
                // GTK reports its adjustment's value to assistive
                // technology after this handler: announce once it has.
                let later = stepped.clone();
                gtk4::glib::idle_add_local_once(move || later.announce());
                on_change(value);
            }
        });
        field
    }

    pub(crate) fn widget(&self) -> &gtk4::SpinButton {
        &self.spin
    }

    /// The exact value.
    pub(crate) fn value(&self) -> f64 {
        self.state.value.get()
    }

    /// Set the value (the `Value` prop): clamped, held exactly, shown.
    pub(crate) fn set_value(&self, value: f64) {
        self.commit(clamp(value, self.state.min.get(), self.state.max.get()));
    }

    pub(crate) fn set_range(&self, min: f64, max: f64) {
        self.state.min.set(min);
        self.state.max.set(max);
        let value = clamp(self.state.value.get(), min, max);
        self.state.value.set(value);
        self.reconfigure();
    }

    pub(crate) fn set_step(&self, step: f64) {
        let step = if step.is_finite() && step > 0.0 {
            step
        } else {
            1.0
        };
        self.state.step.set(step);
        self.state.unit.set(unit_for(step));
        // Digits only size the field: the display shows each value exactly.
        self.spin.set_digits(props::step_digits(step));
        self.reconfigure();
    }

    /// Hold `value` exactly and show it; the adjustment follows in units.
    fn commit(&self, value: f64) {
        let state = &self.state;
        state.value.set(value);
        state.ours.set(true);
        self.spin.adjustment().set_value(value / state.unit.get());
        state.ours.set(false);
        state.last_raw.set(self.spin.adjustment().value());
        let text = props::format_number(value);
        if self.spin.text() != text {
            self.spin.set_text(&text);
        }
        self.announce();
    }

    /// Commit what is typed in the field now, as Enter or focus-out would:
    /// a valid value exactly (clamped), anything else reverts.
    pub(crate) fn commit_typed(&self) {
        self.spin.update();
    }

    /// Tell assistive technology the value and range in the app's units.
    /// GTK reports the adjustment's, which are scaled by the unit.
    fn announce(&self) {
        use gtk4::accessible::Property;
        let state = &self.state;
        let text = props::format_number(state.value.get());
        self.spin.update_property(&[
            Property::ValueMin(state.min.get()),
            Property::ValueMax(state.max.get().max(state.min.get())),
            Property::ValueNow(state.value.get()),
            Property::ValueText(&text),
        ]);
    }

    /// Push range, step and value into the adjustment in the current unit.
    fn reconfigure(&self) {
        let state = &self.state;
        let unit = state.unit.get();
        let step = state.step.get() / unit;
        state.ours.set(true);
        self.spin.adjustment().configure(
            state.value.get() / unit,
            state.min.get() / unit,
            state.max.get().max(state.min.get()) / unit,
            step,
            step * 10.0,
            0.0,
        );
        // Arrow clicks and arrow keys move one step; Page keys ten.
        self.spin.set_climb_rate(step);
        state.ours.set(false);
        state.last_raw.set(self.spin.adjustment().value());
        let text = props::format_number(state.value.get());
        if self.spin.text() != text {
            self.spin.set_text(&text);
        }
        self.announce();
    }
}

/// The adjustment unit for `step`: 1, or for a step below 1e-4 the power of
/// ten at or below it, so one step is 1 to 10 units, far above GTK's 1e-10.
fn unit_for(step: f64) -> f64 {
    if step >= SCALED_BELOW {
        1.0
    } else {
        10f64.powi(step.log10().floor() as i32)
    }
}

/// Clamp as the reference backend does; a range with `max <= min` pins the
/// value to `min`.
fn clamp(value: f64, min: f64, max: f64) -> f64 {
    if max > min {
        value.max(min).min(max)
    } else {
        min
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fine_steps_get_a_unit_that_makes_them_whole() {
        assert_eq!(unit_for(1.0), 1.0);
        assert_eq!(unit_for(0.001), 1.0);
        assert_eq!(unit_for(0.000_000_1), 1e-7);
        assert_eq!(unit_for(0.000_000_000_1), 1e-10);
        assert_eq!(unit_for(0.000_000_25), 1e-7);
    }

    #[test]
    fn clamping_matches_the_reference() {
        assert_eq!(clamp(12.0, 0.0, 10.0), 10.0);
        assert_eq!(clamp(-1.0, 0.0, 10.0), 0.0);
        assert_eq!(clamp(0.25, 0.25, 0.75), 0.25);
        assert_eq!(clamp(5.0, 3.0, 3.0), 3.0);
    }
}
