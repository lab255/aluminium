//! `DatePicker` as a calendar in the page (`GtkCalendar`) and `ColorWell`
//! (`GtkColorDialogButton`), wave 6 (W6-K3).
//!
//! # The calendar
//!
//! GTK keeps one date, the month shown with the day chosen in it, and
//! moves it as the user browses: going from 31 January to the next month
//! makes it 28 February, with `next-month` and no `day-selected`. Clicking
//! the day of that number then changes nothing, and GTK says nothing. So
//! its signals cannot tell a choice from a look around. A choice is what a
//! press on a day, or Space, leaves behind ([`Calendar::connect`]); while
//! the user is only browsing, no day is drawn as chosen.
//!
//! GTK has no limits, no unavailable days and no other first weekday: the
//! core draws a calendar that needs one.
//!
//! # The colour well
//!
//! The button's dialog reports once, on Select. It is modal to the window,
//! and would stay open, and still set the colour, as the well is disabled
//! or hidden: it is closed then ([`Well::close_dialog`]). GTK closes it as
//! the well goes.

use super::native::Native;
use super::{dispatch, Shared, WidgetEntry};
use aluminium_core::protocol::{Date, DateTime, Event, Prop, Rgba, WidgetId};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

/// On a calendar whose month the user is only looking at (see the module
/// docs and `css::BASE_RULES`).
const BROWSED_CLASS: &str = "alu-browsed";

#[derive(Clone)]
pub(crate) struct Calendar(Rc<CalendarState>);

struct CalendarState {
    id: WidgetId,
    view: gtk4::Calendar,
    /// The value the core knows: the app's, or the user's as reported.
    shown: Cell<DateTime>,
}

impl Calendar {
    pub(super) fn new(shared: &Rc<Shared>, id: WidgetId) -> Self {
        let calendar = Calendar(Rc::new(CalendarState {
            id,
            // GTK's own role is "generic", which has no name.
            view: glib::Object::builder()
                .property("accessible-role", gtk4::AccessibleRole::Group)
                .build(),
            shown: Cell::new(DateTime::UNIX_EPOCH),
        }));
        calendar.connect(shared);
        calendar
    }

    pub(crate) fn view(&self) -> &gtk4::Calendar {
        &self.0.view
    }

    fn connect(&self, shared: &Rc<Shared>) {
        let view = &self.0.view;
        // Look once GTK has handled the event, before the next one.
        let chosen = {
            let (shared, state) = (Rc::downgrade(shared), Rc::downgrade(&self.0));
            move || {
                let (shared, state) = (shared.clone(), state.clone());
                glib::idle_add_local_full(glib::Priority::HIGH, move || {
                    if let (Some(shared), Some(state)) = (shared.upgrade(), state.upgrade()) {
                        Calendar(state).report(&shared);
                    }
                    glib::ControlFlow::Break
                });
            }
        };
        let press = gtk4::GestureClick::new();
        press.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let choose = chosen.clone();
        press.connect_pressed(move |press, _, x, y| {
            let on = press
                .widget()
                .and_then(|view| view.pick(x, y, gtk4::PickFlags::DEFAULT));
            if on.is_some_and(|on| on.has_css_class("day-number")) {
                choose();
            }
        });
        view.add_controller(press);
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        keys.connect_key_pressed(move |keys, key, _, _| {
            // Not a chevron's Space.
            let on_days = keys.widget().is_some_and(|view| view.has_focus());
            if on_days && matches!(key, gdk::Key::space | gdk::Key::KP_Space) {
                chosen();
            }
            glib::Propagation::Proceed
        });
        view.add_controller(keys);
        for browse in ["next-month", "prev-month", "next-year", "prev-year"] {
            let state = Rc::downgrade(&self.0);
            view.connect_local(browse, false, move |_| {
                if let Some(state) = state.upgrade() {
                    Calendar(state).mark_browsed();
                }
                None
            });
        }
    }

    fn date(&self) -> Option<Date> {
        let date = self.0.view.date();
        Date::new(
            date.year(),
            u8::try_from(date.month()).ok()?,
            u8::try_from(date.day_of_month()).ok()?,
        )
        .ok()
    }

    /// The value the core knows.
    pub(super) fn shown(&self) -> DateTime {
        self.0.shown.get()
    }

    /// The user chose the date it has: report it, once.
    fn report(&self, shared: &Rc<Shared>) {
        let shown = self.shown();
        let Some(date) = self.date().filter(|date| *date != shown.date) else {
            return;
        };
        let value = DateTime::new(date, shown.time);
        self.0.shown.set(value);
        self.mark_browsed();
        dispatch(
            shared,
            Event::DateChanged {
                id: self.0.id,
                value,
            },
        );
    }

    fn mark_browsed(&self) {
        let view = &self.0.view;
        match self.date() == Some(self.shown().date) {
            true => view.remove_css_class(BROWSED_CLASS),
            false => view.add_css_class(BROWSED_CLASS),
        }
    }

    /// The app's value, or a refused choice's undoing. It moves to its
    /// month.
    fn show(&self, value: DateTime) {
        self.0.shown.set(value);
        if self.date() != Some(value.date) {
            if let Some(date) = glib_date(value.date) {
                self.0.view.select_day(&date);
            }
        }
        self.mark_browsed();
    }

    /// Choose `value`'s day as the user does, for the test driver.
    pub(super) fn choose(&self, shared: &Rc<Shared>, value: DateTime) {
        if let Some(date) = glib_date(value.date) {
            self.0.view.select_day(&date);
        }
        self.report(shared);
    }
}

/// `None` outside the years 1 to 9999, which GLib has no date for.
fn glib_date(date: Date) -> Option<glib::DateTime> {
    let (month, day) = (i32::from(date.month), i32::from(date.day));
    glib::DateTime::from_utc(date.year, month, day, 0, 0, 0.0).ok()
}

/// The size a calendar needs for any month, in the user's language.
pub(super) fn calendar_size() -> (f32, f32) {
    let view = gtk4::Calendar::new();
    // In a window, for the theme to apply.
    let window = gtk4::Window::new();
    window.set_child(Some(&view));
    let mut size = (0, 0);
    for month in 1..=12 {
        if let Ok(date) = glib::DateTime::from_utc(2028, month, 28, 0, 0, 0.0) {
            view.select_day(&date);
        }
        size.0 = size
            .0
            .max(view.measure(gtk4::Orientation::Horizontal, -1).1);
        size.1 = size.1.max(view.measure(gtk4::Orientation::Vertical, -1).1);
    }
    window.destroy();
    (size.0 as f32, size.1 as f32)
}

#[derive(Clone)]
pub(crate) struct Well(Rc<WellState>);

struct WellState {
    id: WidgetId,
    root: gtk4::ColorDialogButton,
    dialog: gtk4::ColorDialog,
    /// The colour the core knows: the app's, or the user's as reported.
    shown: Cell<Rgba>,
}

impl Well {
    pub(super) fn new(shared: &Rc<Shared>, id: WidgetId) -> Self {
        let dialog = gtk4::ColorDialog::new();
        dialog.set_with_alpha(false);
        let black = Rgba::rgb(0, 0, 0);
        let root = gtk4::ColorDialogButton::new(Some(dialog.clone()));
        root.set_rgba(&super::props::gdk_rgba(black));
        let well = Well(Rc::new(WellState {
            id,
            root,
            dialog,
            shown: Cell::new(black),
        }));
        let (weak, state) = (Rc::downgrade(shared), Rc::downgrade(&well.0));
        well.0.root.connect_rgba_notify(move |_| {
            if let (Some(shared), Some(state)) = (weak.upgrade(), state.upgrade()) {
                Well(state).report(&shared);
            }
        });
        // Hidden, itself or anything around it.
        let state = Rc::downgrade(&well.0);
        well.0.root.connect_unmap(move |_| {
            if let Some(state) = state.upgrade() {
                Well(state).close_dialog();
            }
        });
        well
    }

    pub(crate) fn root(&self) -> &gtk4::ColorDialogButton {
        &self.0.root
    }

    /// The button inside, which takes the focus and opens the dialog. Its
    /// accessible name and description are the outer widget's: GTK drops
    /// those set on it.
    pub(crate) fn button(&self) -> gtk4::Widget {
        let root = &self.0.root;
        root.first_child().unwrap_or_else(|| root.clone().upcast())
    }

    /// The colour the core knows.
    pub(super) fn shown(&self) -> Rgba {
        self.0.shown.get()
    }

    fn color(&self) -> Rgba {
        let color = self.0.root.rgba();
        let part = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Rgba {
            r: part(color.red()),
            g: part(color.green()),
            b: part(color.blue()),
            a: match self.0.dialog.is_with_alpha() {
                true => part(color.alpha()),
                false => 255,
            },
        }
    }

    fn report(&self, shared: &Rc<Shared>) {
        let color = self.color();
        if self.0.shown.replace(color) != color {
            let committed = true;
            dispatch(
                shared,
                Event::ColorChanged {
                    id: self.0.id,
                    color,
                    committed,
                },
            );
        }
    }

    /// The app's colour, or a refused choice's undoing.
    fn show(&self, color: Rgba) {
        self.0.shown.set(color);
        if self.color() != color {
            self.0.root.set_rgba(&super::props::gdk_rgba(color));
        }
    }

    /// Choose `color` as Select in the dialog does, for the test driver.
    pub(super) fn choose(&self, color: Rgba) {
        self.0.root.set_rgba(&super::props::gdk_rgba(color));
    }

    /// Close the dialog the button opened, without a choice. GTK keeps the
    /// button itself insensitive while there is one.
    fn close_dialog(&self) {
        let waiting = !self.button().property::<bool>("sensitive");
        let Some(window) = self.0.root.root().and_downcast::<gtk4::Window>() else {
            return;
        };
        if !waiting {
            return;
        }
        let dialog = gtk4::Window::list_toplevels().into_iter().find_map(|top| {
            let top = top.downcast::<gtk4::Window>().ok()?;
            let ours = top.type_().name() == "GtkColorChooserDialog"
                && top.transient_for().as_ref() == Some(&window);
            ours.then_some(top)
        });
        let Some(dialog) = dialog else { return };
        // Not from inside a batch, or GTK's own unmapping. A well that has
        // gone by then took its dialog along: GTK must not answer it twice.
        let (dialog, state) = (dialog.downgrade(), Rc::downgrade(&self.0));
        glib::idle_add_local_full(glib::Priority::HIGH, move || {
            if let (Some(dialog), Some(_)) = (dialog.upgrade(), state.upgrade()) {
                dialog.close();
            }
            glib::ControlFlow::Break
        });
    }
}

/// Apply a picker's own props; `false` for any other widget or prop.
pub(super) fn apply_prop(entry: &WidgetEntry, prop: &Prop) -> bool {
    match (&entry.native, prop) {
        (Native::Calendar(calendar), Prop::DateValue(value)) => calendar.show(*value),
        // The core draws what a `GtkCalendar` cannot show.
        (
            Native::Calendar(_),
            Prop::DateLimits { .. } | Prop::DateParts(_) | Prop::DateStyle(_),
        ) => {}
        (Native::ColorWell(well), Prop::WellColor(color)) => well.show(*color),
        (Native::ColorWell(well), Prop::WellAlpha(alpha)) => well.0.dialog.set_with_alpha(*alpha),
        // The dialog reports on Select only (`color_live` is off).
        (Native::ColorWell(_), Prop::WellUpdate(_)) => {}
        _ => return false,
    }
    true
}

/// `Enabled` on a picker; `false` for any other widget.
pub(super) fn set_enabled(native: &Native, enabled: bool) -> bool {
    match native {
        Native::Calendar(_) => {}
        Native::ColorWell(well) if !enabled => well.close_dialog(),
        Native::ColorWell(_) => {}
        _ => return false,
    }
    native.root().set_sensitive(enabled);
    // GTK marks only the widget it is set on: not the button in a well, and
    // a calendar has no role that `a11y::sync_disabled` looks for.
    let disabled = || gtk4::accessible::State::Disabled(!enabled);
    native.root().update_state(&[disabled()]);
    if let Native::ColorWell(well) = native {
        well.button().update_state(&[disabled()]);
    }
    true
}
