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

use super::native::Native;
use super::{props, Shared};
use aluminium_core::protocol::WidgetId;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The characters of a value a spin button has room for at its narrowest,
/// whatever its range, and at most: a longer one scrolls in its field, as in
/// any entry (a range without ends would ask for 300).
pub(crate) const LEAST_CHARS: i32 = 3;
const MOST_CHARS: i32 = 10;

/// The key the backend's [`Allocated`] is under, on a spin button.
const ALLOCATED: &str = "alu-number-allocated";

/// The object data key of a spin button's [`State::settles`].
const SETTLES: &str = "alu-number-settles";

/// Whether `widget` is a number field, or its text, that is taking what was
/// typed in it as its value (Enter, or the focus went): that was the user's
/// already, whatever has come over the field since.
pub(super) fn settles(widget: &gtk4::Widget) -> bool {
    let spin = widget.ancestor(gtk4::SpinButton::static_type());
    spin.is_some_and(|spin| {
        // SAFETY: `NumberField::new` only ever stores an `Rc<Cell<bool>>`
        // under the key.
        let settles = unsafe { spin.data::<Rc<Cell<bool>>>(SETTLES) };
        settles.is_some_and(|s| unsafe { s.as_ref() }.get())
    })
}

/// What hears a spin button's minimum width each time it is laid out.
type Allocated = Rc<dyn Fn(i32)>;

/// The canvas lays `spin` out, which needs `least` points of width now: the
/// theme, the app's stylesheet or the font may have changed that.
pub(super) fn allocated(spin: &gtk4::SpinButton, least: i32) {
    // SAFETY: `watch_width` only ever stores an `Allocated` under the key.
    let heard = unsafe {
        spin.data::<Allocated>(ALLOCATED)
            .map(|f| f.as_ref().clone())
    };
    if let Some(heard) = heard {
        heard(least);
    }
}

/// Tell the core how wide each number input a batch made or changed has to
/// be, as the control on screen says itself, and lay out again if that moved
/// anything.
pub(super) fn measure_changed(shared: &Rc<Shared>) {
    let changed = std::mem::take(&mut *shared.changed_numbers.borrow_mut());
    if changed.is_empty() || !shared.metrics.are_measured() {
        return;
    }
    let mut news = false;
    for id in changed {
        let field = match shared.state.borrow().widgets.get(&id).map(|e| &e.native) {
            Some(Native::Spin(field)) => field.clone(),
            _ => continue,
        };
        let (least, ..) = field.spin.measure(gtk4::Orientation::Horizontal, -1);
        if field.state.needs.replace(least) != least {
            shared.core.set_number_input_min_width(id, least as f32);
            news = true;
        }
    }
    if news {
        let batch = shared.core.flush();
        super::apply(shared, batch);
    }
}

/// Measure `id` again at the end of the batch.
pub(super) fn changed(shared: &Shared, id: WidgetId) {
    let mut changed = shared.changed_numbers.borrow_mut();
    if !changed.contains(&id) {
        changed.push(id);
    }
}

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
    /// See [`settles`].
    settles: Rc<Cell<bool>>,
    /// The minimum width the core was last told.
    needs: Cell<i32>,
    /// The font its text is drawn in.
    font: RefCell<Option<gtk4::pango::AttrList>>,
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
            settles: Rc::default(),
            needs: Cell::new(-1),
            font: RefCell::default(),
        });
        // SAFETY: `settles` reads this type under the key.
        unsafe { spin.set_data(SETTLES, state.settles.clone()) };
        let field = NumberField { spin, state };
        let on_change: Rc<dyn Fn(f64)> = Rc::new(on_change);

        // Typing: Enter, focus-out or `update()` asks for the typed value.
        let typed = field.clone();
        let notify = on_change.clone();
        field.spin.connect_input(move |spin| {
            typed.settle();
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

    /// Measure the control again when a layout finds that it needs another
    /// width: `id` is its widget.
    pub(super) fn watch_width(&self, shared: &Rc<Shared>, id: WidgetId) {
        let weak = Rc::downgrade(shared);
        let state = Rc::downgrade(&self.state);
        let heard: Allocated = Rc::new(move |least| {
            let known = state.upgrade().is_none_or(|s| s.needs.get() == least);
            let Some(shared) = weak.upgrade().filter(|_| !known) else {
                return;
            };
            changed(&shared, id);
            // Not in the middle of GTK's layout.
            let weak = weak.clone();
            gtk4::glib::idle_add_local_full(gtk4::glib::Priority::HIGH, move || {
                if let Some(shared) = weak.upgrade() {
                    measure_changed(&shared);
                }
                gtk4::glib::ControlFlow::Break
            });
        });
        // SAFETY: `allocated` reads an `Allocated` under the key.
        unsafe { self.spin.set_data(ALLOCATED, heard) };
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

    pub(crate) fn set_font(&self, font: &gtk4::pango::AttrList) {
        self.state.font.replace(Some(font.clone()));
        self.fit();
    }

    /// Make room for the longest value. GTK counts it in digits of the
    /// stylesheet's font and does not see the one its text has: a larger one
    /// is so many more of them.
    fn fit(&self) {
        let state = &self.state;
        let digits = props::step_digits(state.step.get());
        let chars = room(state.min.get(), state.max.get(), digits);
        let width = |font: Option<&gtk4::pango::AttrList>| {
            let digits = "0".repeat(chars as usize);
            let layout = self.spin.create_pango_layout(Some(&digits));
            layout.set_attributes(font);
            layout.size().0.max(1)
        };
        let (own, usual) = (width(state.font.borrow().as_ref()), width(None));
        let more = (f64::from(own) / f64::from(usual)).max(1.0);
        let chars = (f64::from(chars) * more - 0.01).ceil();
        self.spin.set_width_chars(chars as i32);
    }

    /// GTK takes what is typed in the field as its value, or shows the value
    /// again, all in this turn of the loop ([`settles`]).
    fn settle(&self) {
        if !self.state.settles.replace(true) {
            let settles = self.state.settles.clone();
            gtk4::glib::idle_add_local_full(gtk4::glib::Priority::HIGH, move || {
                settles.set(false);
                gtk4::glib::ControlFlow::Break
            });
        }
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
        self.fit();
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

/// The characters the longest value of a range needs, with the decimals of
/// its step, from [`LEAST_CHARS`] to [`MOST_CHARS`].
fn room(min: f64, max: f64, digits: u32) -> i32 {
    let whole =
        |v: f64| props::format_number(v.trunc()).len() as i32 + i32::from(v < 0.0 && v > -1.0);
    let decimals = if digits > 0 { digits as i32 + 1 } else { 0 };
    let longest = whole(min).max(whole(max)).saturating_add(decimals);
    longest.clamp(LEAST_CHARS, MOST_CHARS)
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
    fn a_field_has_room_for_its_longest_value() {
        assert_eq!(room(0.0, 9.0, 0), 3, "never less than three");
        assert_eq!(room(0.0, 1_000_000.0, 0), 7);
        assert_eq!(room(-1000.0, 10.0, 0), 5, "the sign counts");
        assert_eq!(room(0.0, 100.0, 2), 6, "99.75");
        assert_eq!(room(-0.5, 0.5, 1), 4, "-0.5");
        assert_eq!(room(f64::MIN, f64::MAX, 0), 10);
        assert_eq!(room(0.0, f64::INFINITY, 0), 3);
    }

    #[test]
    fn clamping_matches_the_reference() {
        assert_eq!(clamp(12.0, 0.0, 10.0), 10.0);
        assert_eq!(clamp(-1.0, 0.0, 10.0), 0.0);
        assert_eq!(clamp(0.25, 0.25, 0.75), 0.25);
        assert_eq!(clamp(5.0, 3.0, 3.0), 3.0);
    }
}
