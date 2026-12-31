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
//! core draws a calendar that needs one. Nor has it a date outside the
//! years 1 to 9999: it shows the nearest it has, and the app keeps its own
//! until the user chooses another ([`displayed`]).
//!
//! A `GtkCalendar` takes a date dropped on it, and says nothing. That is
//! turned off: the drawn calendar has no such thing either.
//!
//! It looks for today only as it changes its month, so it is made to at
//! midnight, and as it is shown again ([`Calendar::watch_today`]).
//!
//! # The colour well
//!
//! The button's dialog reports once, on Select. It is modal to the window,
//! and would stay open, and still set the colour, as the well is disabled
//! or hidden: it is closed then ([`Well::close_dialog`]). GTK closes it as
//! the well goes.
//!
//! The app may change the colour while the dialog is open. One the user has
//! not touched follows, so that Select in it changes nothing. From the first
//! colour they pick there the choice is theirs until it closes, and wins on
//! Select ([`Well::watch_dialog`]). Picking the very colour it shows for the
//! app's is no choice yet. Whether it offers an alpha follows the app in
//! either case.

use super::native::Native;
use super::{dispatch, Shared, WidgetEntry};
use aluminium_core::protocol::{Date, DateTime, Event, Prop, Rgba, Time, WidgetId};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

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
    /// Runs at midnight, while the calendar is on screen.
    midnight: RefCell<Option<glib::SourceId>>,
}

/// How long until today is looked for again, at most: the timer stands
/// still while the computer sleeps, and the user may set the clock.
const LOOK_AGAIN: Duration = Duration::from_secs(600);

fn until_midnight(now: Time) -> Duration {
    let past = 3600 * u64::from(now.hour) + 60 * u64::from(now.minute) + u64::from(now.second);
    Duration::from_secs(24 * 3600 - past).min(LOOK_AGAIN)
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
            midnight: RefCell::default(),
        }));
        calendar.connect(shared);
        calendar.refuse_drops();
        calendar.watch_today();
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
                let there = shared.upgrade().zip(state.upgrade());
                let input = there.map(|(s, state)| s.held.input(state.view.upcast_ref()));
                glib::idle_add_local_full(glib::Priority::HIGH, move || {
                    if let (Some(shared), Some(state)) = (shared.upgrade(), state.upgrade()) {
                        let calendar = Calendar(state);
                        // What lost the focus to it may have had a dialog
                        // come, and go.
                        match input.as_ref().is_some_and(|input| input.is_over()) {
                            true => calendar.show(calendar.shown()),
                            false => calendar.report(&shared),
                        }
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

    /// Take GTK's own drop target away (see the module docs).
    fn refuse_drops(&self) {
        let controllers = self.0.view.observe_controllers();
        let drops: Vec<gtk4::EventController> = controllers
            .iter::<glib::Object>()
            .flatten()
            .filter_map(|it| it.downcast::<gtk4::EventController>().ok())
            .filter(|it| it.is::<gtk4::DropTarget>() || it.is::<gtk4::DropTargetAsync>())
            .collect();
        for drop in drops {
            self.0.view.remove_controller(&drop);
        }
    }

    /// Mark another day as today, once it is.
    fn watch_today(&self) {
        let state = Rc::downgrade(&self.0);
        self.0.view.connect_map(move |_| {
            if let Some(state) = state.upgrade() {
                Calendar(state).look_for_today();
            }
        });
        let state = Rc::downgrade(&self.0);
        self.0.view.connect_unmap(move |_| {
            if let Some(timer) = state.upgrade().and_then(|state| state.midnight.take()) {
                timer.remove();
            }
        });
    }

    /// Have GTK look for today again, and at the next midnight.
    fn look_for_today(&self) {
        let view = &self.0.view;
        // It does as it goes to another month, which is not seen.
        let date = view.date();
        if let Ok(other) = date.add_months(if date.year() < 9999 { 1 } else { -1 }) {
            view.select_day(&other);
            view.select_day(&date);
        }
        let state = Rc::downgrade(&self.0);
        let wait = super::locale::now().map_or(LOOK_AGAIN, |now| until_midnight(now.time));
        let timer = glib::timeout_add_local_once(wait, move || {
            if let Some(state) = state.upgrade() {
                state.midnight.take();
                Calendar(state).look_for_today();
            }
        });
        if let Some(before) = self.0.midnight.replace(Some(timer)) {
            before.remove();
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
        let Some(date) = self.date().filter(|date| *date != displayed(shown.date)) else {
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
        match self.date() == Some(displayed(self.shown().date)) {
            true => view.remove_css_class(BROWSED_CLASS),
            false => view.add_css_class(BROWSED_CLASS),
        }
    }

    /// The app's value, or a refused choice's undoing. It moves to its
    /// month.
    fn show(&self, value: DateTime) {
        self.0.shown.set(value);
        let date = displayed(value.date);
        if self.date() != Some(date) {
            if let Some(date) = glib_date(date) {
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

/// What a calendar shows for `date`: the nearest that GLib has.
fn displayed(date: Date) -> Date {
    let nearest = match date.year {
        ..1 => Date::new(1, 1, 1),
        10_000.. => Date::new(9999, 12, 31),
        _ => return date,
    };
    nearest.unwrap_or(date)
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
    /// The button's colour, or its dialog's, is being set from here: no
    /// choice of the user's.
    writing: Cell<bool>,
    /// The user picked a colour in the dialog that is open.
    touched: Cell<bool>,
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
            writing: Cell::new(false),
            touched: Cell::new(false),
        }));
        let (weak, state) = (Rc::downgrade(shared), Rc::downgrade(&well.0));
        well.0.root.connect_rgba_notify(move |_| {
            if let (Some(shared), Some(state)) = (weak.upgrade(), state.upgrade()) {
                Well(state).report(&shared);
            }
        });
        // After GTK's own handler, which opens the dialog.
        let (state, weak) = (Rc::downgrade(&well.0), Rc::downgrade(shared));
        well.button().connect_local("clicked", true, move |_| {
            if let Some(well) = state.upgrade().map(Well) {
                let shared = weak.upgrade();
                if shared.is_some_and(|s| super::refuse::widget_refused(&s, id)) {
                    well.close_dialog();
                }
                well.watch_dialog();
            }
            None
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

    /// The colour the button has.
    fn color(&self) -> Rgba {
        self.as_offered(rgba8(self.0.root.rgba()))
    }

    /// `color` as the dialog offers it: opaque unless it has an alpha.
    fn as_offered(&self, color: Rgba) -> Rgba {
        match self.0.dialog.is_with_alpha() {
            true => color,
            false => Rgba { a: 255, ..color },
        }
    }

    fn report(&self, shared: &Rc<Shared>) {
        if self.0.writing.get() {
            return;
        }
        let color = self.color();
        if self.as_offered(self.0.shown.get()) != color {
            self.0.shown.set(color);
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

    /// The app's colour, or a refused choice's undoing. A dialog that the
    /// user has not touched goes along (see the module docs).
    fn show(&self, color: Rgba) {
        self.0.shown.set(color);
        if rgba8(self.0.root.rgba()) != color {
            self.0.writing.set(true);
            self.0.root.set_rgba(&super::props::gdk_rgba(color));
            self.0.writing.set(false);
        }
        if let Some(dialog) = self.dialog() {
            self.update_dialog(&dialog);
        }
    }

    fn set_alpha(&self, alpha: bool) {
        self.0.dialog.set_with_alpha(alpha);
        if let Some(dialog) = self.dialog() {
            self.0.writing.set(true);
            dialog.set_property("use-alpha", alpha);
            self.0.writing.set(false);
            self.update_dialog(&dialog);
        }
    }

    /// Have an open dialog show the app's colour, unless the user picked
    /// one in it.
    fn update_dialog(&self, dialog: &gtk4::Window) {
        let color = self.as_offered(self.0.shown.get());
        if !self.0.touched.get() && self.color_in(dialog) != color {
            self.0.writing.set(true);
            dialog.set_property("rgba", super::props::gdk_rgba(color));
            self.0.writing.set(false);
        }
    }

    /// The colour an open dialog has.
    fn color_in(&self, dialog: &gtk4::Window) -> Rgba {
        self.as_offered(rgba8(dialog.property("rgba")))
    }

    /// The dialog opened: look for the user's first choice in it.
    fn watch_dialog(&self) {
        self.0.touched.set(false);
        let Some(dialog) = self.dialog() else { return };
        let state = Rc::downgrade(&self.0);
        dialog.connect_notify_local(Some("rgba"), move |dialog, _| {
            let Some(well) = state.upgrade().map(Well) else {
                return;
            };
            let shown = well.as_offered(well.0.shown.get());
            if !well.0.writing.get() && well.color_in(dialog) != shown {
                well.0.touched.set(true);
            }
        });
    }

    /// Choose `color` as Select in the dialog does, for the test driver.
    pub(super) fn choose(&self, color: Rgba) {
        self.0.root.set_rgba(&super::props::gdk_rgba(color));
    }

    /// The dialog the button opened, while it is open. GTK keeps the button
    /// itself insensitive as long.
    fn dialog(&self) -> Option<gtk4::Window> {
        if self.button().property::<bool>("sensitive") {
            return None;
        }
        let window = self.0.root.root().and_downcast::<gtk4::Window>()?;
        gtk4::Window::list_toplevels().into_iter().find_map(|top| {
            let top = top.downcast::<gtk4::Window>().ok()?;
            let ours = top.type_().name() == "GtkColorChooserDialog"
                && top.transient_for().as_ref() == Some(&window);
            ours.then_some(top)
        })
    }

    /// Close the dialog, without a choice.
    fn close_dialog(&self) {
        let Some(dialog) = self.dialog() else { return };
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

fn rgba8(color: gdk::RGBA) -> Rgba {
    let part = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgba {
        r: part(color.red()),
        g: part(color.green()),
        b: part(color.blue()),
        a: part(color.alpha()),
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
        (Native::ColorWell(well), Prop::WellAlpha(alpha)) => well.set_alpha(*alpha),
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
    super::pointer::set_sensitive(&native.root(), enabled);
    // GTK marks only the widget it is set on: not the button in a well, and
    // a calendar has no role that `a11y::sync_disabled` looks for.
    let disabled = || gtk4::accessible::State::Disabled(!enabled);
    native.root().update_state(&[disabled()]);
    if let Native::ColorWell(well) = native {
        well.button().update_state(&[disabled()]);
    }
    true
}
