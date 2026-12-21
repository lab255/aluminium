//! The drawn pickers, driven headless by real keys and pointer presses
//! (`WAVE6.md` §4.6).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use super::*;
use crate::app::{App, Window};
use crate::components::content::Field;
use crate::headless::{headless_capabilities, HeadlessUi};
use crate::metrics::{DateOrder, DefaultMetrics, HourCycle, PlatformMetrics};
use crate::protocol::{
    AccessibilityRole, Capabilities, Environment, Event, Key, Modifiers, Mutation, NativeParent,
    PointerButton, Rgba, SystemColor, TextMeasurer, TextStyle, WidgetId, WidgetKind, WindowId,
};
use crate::reactive::{signal, Signal};
use crate::theme::{Platform, Theme, ThemeScope};
use crate::view::{Button, Column, FocusHandle};

fn date(s: &str) -> Date {
    s.parse().unwrap()
}

fn time(s: &str) -> Time {
    s.parse().unwrap()
}

fn at(s: &str) -> DateTime {
    s.parse().unwrap()
}

/// The headless metrics with a platform, a clock and a system locale that
/// a test can change.
#[derive(Clone)]
struct System {
    platform: Platform,
    now: Rc<Cell<DateTime>>,
    locale: Rc<RefCell<CalendarLocale>>,
    body: f32,
    /// What a label adds to its text's width.
    label: f32,
}

impl Default for System {
    fn default() -> Self {
        System {
            platform: Platform::MacOS,
            now: Rc::new(Cell::new(at("2026-12-21T10:30:00"))),
            locale: Rc::default(),
            body: DefaultMetrics.body_font().size,
            label: 4.0,
        }
    }
}

impl PlatformMetrics for System {
    fn control_metrics(
        &self,
        kind: WidgetKind,
        size: ControlSize,
    ) -> crate::metrics::ControlMetrics {
        let mut metrics = DefaultMetrics.control_metrics(kind, size);
        if kind == WidgetKind::Label {
            metrics.chrome.width = self.label;
        }
        metrics
    }
    fn body_font(&self) -> TextStyle {
        TextStyle {
            size: self.body,
            ..DefaultMetrics.body_font()
        }
    }
    fn system_color(&self, color: SystemColor, appearance: crate::protocol::Appearance) -> Rgba {
        DefaultMetrics.system_color(color, appearance)
    }
    fn platform(&self) -> Platform {
        self.platform
    }
    fn local_now(&self) -> DateTime {
        self.now.get()
    }
    fn calendar_locale(&self) -> CalendarLocale {
        self.locale.borrow().clone()
    }
}

/// A window under test.
struct T {
    ui: HeadlessUi,
    window: WindowId,
}

impl T {
    fn new(view: impl Fn() -> View + 'static) -> T {
        T::on(System::default(), view)
    }

    fn on(system: System, view: impl Fn() -> View + 'static) -> T {
        T::with(system, headless_capabilities(), view)
    }

    fn with(system: System, caps: Capabilities, view: impl Fn() -> View + 'static) -> T {
        let core = crate::UiCore::new(App::new().window(Window::new("t", view)));
        core.set_metrics(system);
        core.set_capabilities(caps);
        let mut ui = HeadlessUi::from_core(core, caps);
        let batch = ui.core().init();
        ui.apply_mutations(batch);
        let window = *ui.windows.keys().next().expect("a window");
        T { ui, window }
    }

    fn id(&self, id: &str) -> WidgetId {
        self.ui
            .find_by_test_id(id)
            .unwrap_or_else(|| panic!("no {id:?} in\n{}", self.ui.a11y_tree()))
    }

    fn has(&self, id: &str) -> bool {
        self.ui.find_by_test_id(id).is_some()
    }

    /// The text drawn in the widget `id`.
    fn shows(&self, id: &str) -> String {
        let id = self.id(id);
        let children = self.ui.native_children(NativeParent::SurfaceContent(id));
        self.ui.widget(children[0]).text.clone()
    }

    /// The texts of the segments of picker `id`, in document order.
    fn field(&self, id: &str) -> String {
        let mut found: Vec<(f32, f32, String)> = Vec::new();
        for part in ["year", "month", "day", "hour", "minute", "second", "period"] {
            let part = format!("{id}.{part}");
            if self.has(&part) {
                let f = self.ui.absolute_frame(self.id(&part));
                found.push((f.y, f.x, self.shows(&part)));
            }
        }
        found.sort_by(|a, b| (a.0, a.1).partial_cmp(&(b.0, b.1)).unwrap());
        let texts: Vec<String> = found.into_iter().map(|f| f.2).collect();
        texts.join(" ")
    }

    fn press(&mut self, key: Key) {
        self.press_with(key, Modifiers::NONE);
    }

    /// Press a key as the user does: Tab moves the focus where nothing
    /// takes it.
    fn press_with(&mut self, key: Key, modifiers: Modifiers) {
        let before = self.ui.focused();
        self.ui.press_key(self.window, key, modifiers);
        if key == Key::Tab && self.ui.focused() == before && !self.ui.core().key_consumed() {
            self.ui
                .tab(self.window, !modifiers.contains(Modifiers::SHIFT));
        }
        self.settle();
    }

    fn type_keys(&mut self, text: &str) {
        for c in text.chars() {
            self.press(Key::Character(c));
        }
    }

    /// Let the main loop go round.
    fn settle(&mut self) {
        self.ui.run_until_idle(Duration::from_secs(1)).unwrap();
    }

    fn centre(&self, id: &str) -> (f32, f32) {
        let f = self.ui.absolute_frame(self.id(id));
        (f.x + f.width / 2.0, f.y + f.height / 2.0)
    }

    /// Click the middle of the widget `id`, wherever the pointer then is.
    fn click(&mut self, id: &str) {
        // The headless pointer presses surfaces; a native button is
        // clicked.
        let widget = self.id(id);
        if self.ui.widget(widget).kind == WidgetKind::Button {
            self.ui.focus(widget);
            self.ui.click_id(widget);
            return self.settle();
        }
        let (x, y) = self.centre(id);
        self.click_at(x, y);
    }

    fn click_at(&mut self, x: f32, y: f32) {
        self.ui
            .pointer_down(self.window, x, y, PointerButton::Primary);
        self.ui
            .pointer_up(self.window, x, y, PointerButton::Primary);
        self.settle();
    }

    fn focused(&self) -> String {
        self.ui
            .focused()
            .and_then(|id| self.ui.widget(id).a11y_identifier.clone())
            .unwrap_or_default()
    }

    fn help(&self, id: &str) -> String {
        self.ui
            .widget(self.id(id))
            .a11y_help
            .clone()
            .unwrap_or_default()
    }

    fn name(&self, id: &str) -> String {
        let w = self.ui.widget(self.id(id));
        w.accessible_name().unwrap_or_default().to_owned()
    }

    fn selected(&self, id: &str) -> bool {
        self.ui.widget(self.id(id)).chrome.a11y_selected
    }

    /// The first day the calendar of `id` shows, by position.
    fn days(&self) -> Vec<WidgetId> {
        let mut days: Vec<(WidgetId, (f32, f32))> = self
            .ui
            .widgets
            .iter()
            .filter(|(_, w)| w.a11y_role == Some(AccessibilityRole::Cell))
            .map(|(id, _)| {
                let f = self.ui.absolute_frame(*id);
                (*id, (f.y, f.x))
            })
            .collect();
        days.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
        days.into_iter().map(|d| d.0).collect()
    }

    fn day_ids(&self) -> Vec<String> {
        self.days()
            .into_iter()
            .map(|id| self.ui.widget(id).a11y_identifier.clone().unwrap())
            .collect()
    }

    fn open(&self) -> bool {
        self.ui
            .widgets
            .values()
            .any(|w| w.a11y_role == Some(AccessibilityRole::Calendar))
    }

    fn announced(&self) -> Vec<String> {
        self.ui
            .chrome
            .announcements
            .iter()
            .map(|a| a.1.clone())
            .collect()
    }
}

/// A picker of 15 December 2026 with test id `due`, and its signal.
fn due(build: impl Fn(DatePicker) -> DatePicker + 'static) -> (T, Signal<Date>) {
    due_on(System::default(), build)
}

fn due_on(system: System, build: impl Fn(DatePicker) -> DatePicker + 'static) -> (T, Signal<Date>) {
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let t = T::on(system, move || {
        let due = signal(date("2026-12-15"));
        s.set(Some(due));
        Column::new()
            .padding(20.0)
            .align(crate::style::Align::Start)
            .child(build(DatePicker::new(due).test_id("due")))
            .child(Button::new("After").test_id("after"))
            .into()
    });
    (t, slot.get().unwrap())
}

fn starts(build: impl Fn(DateTimePicker) -> DateTimePicker + 'static) -> (T, Signal<DateTime>) {
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let t = T::new(move || {
        let v = signal(at("2026-12-15T09:30:20"));
        s.set(Some(v));
        Column::new()
            .padding(20.0)
            .align(crate::style::Align::Start)
            .child(build(DateTimePicker::new(v).test_id("due")))
            .child(Button::new("After").test_id("after"))
            .into()
    });
    (t, slot.get().unwrap())
}

fn clock(build: impl Fn(TimePicker) -> TimePicker + 'static) -> (T, Signal<Time>) {
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let t = T::new(move || {
        let v = signal(time("09:30:20"));
        s.set(Some(v));
        Column::new()
            .padding(20.0)
            .align(crate::style::Align::Start)
            .child(build(TimePicker::new(v).test_id("at")))
            .child(Button::new("After").test_id("after"))
            .into()
    });
    (t, slot.get().unwrap())
}

fn us() -> CalendarLocale {
    let mut l = CalendarLocale::new("en-US");
    l.first_weekday = Weekday::Sunday;
    l.date_order = DateOrder::MonthDayYear;
    l.date_separator = '/';
    l.hour_cycle = HourCycle::H12;
    l.names.long_date = "MMMM d, y".into();
    l
}

fn german() -> CalendarLocale {
    let mut l = CalendarLocale::new("de");
    l.date_order = DateOrder::DayMonthYear;
    l.date_separator = '.';
    l.names.months[11] = "Dezember".into();
    l.names.standalone_months[11] = "Dezember".into();
    l.names.short_weekdays = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"].map(str::to_owned);
    l.names.long_date = "d. MMMM y".into();
    l
}

// ---- the field's keys ----------------------------------------------------------

#[test]
fn digits_fill_a_segment_and_go_on_to_the_next() {
    let (mut t, due) = due(|p| p.locale(german()));
    assert_eq!(t.field("due"), "15 12 2026");
    t.click("due.day");
    assert_eq!(t.focused(), "due.day");
    // 4 could be followed by nothing that is a day.
    t.type_keys("4");
    assert_eq!(t.focused(), "due.month");
    assert_eq!(due.get(), date("2026-12-04"));
    t.type_keys("02");
    assert_eq!(t.focused(), "due.year");
    assert_eq!(due.get(), date("2026-02-04"));
    t.type_keys("202");
    assert_eq!(due.get(), date("2026-02-04"), "half a year is no year");
    t.type_keys("7");
    assert_eq!(due.get(), date("2027-02-04"));
    assert_eq!(t.focused(), "due.year", "the last segment keeps the focus");
}

#[test]
fn a_digit_that_could_have_another_waits_for_it() {
    let (mut t, due) = due(|p| p.locale(german()));
    t.click("due.day");
    t.type_keys("1");
    assert_eq!(t.focused(), "due.day");
    assert_eq!(due.get(), date("2026-12-01"));
    t.type_keys("9");
    assert_eq!(t.focused(), "due.month");
    assert_eq!(due.get(), date("2026-12-19"));
}

#[test]
fn a_separator_ends_a_number() {
    let (mut t, due) = due(|p| p.locale(german()));
    t.click("due.day");
    t.type_keys("1.2.");
    assert_eq!(t.focused(), "due.year");
    assert_eq!(due.get(), date("2026-02-01"));
    // With nothing typed it is not the picker's key.
    t.ui.press_key(t.window, Key::Character('.'), Modifiers::NONE);
    assert!(!t.ui.core().key_consumed());
}

#[test]
fn arrows_step_a_segment_and_wrap_within_it() {
    let (mut t, due) = due(|p| p.locale(german()));
    t.click("due.month");
    t.press(Key::ArrowUp);
    assert_eq!(
        due.get(),
        date("2026-01-15"),
        "December wraps, the year stays"
    );
    t.press(Key::ArrowDown);
    t.press(Key::ArrowDown);
    assert_eq!(due.get(), date("2026-11-15"));
    t.click("due.day");
    for _ in 0..15 {
        t.press(Key::ArrowDown);
    }
    assert_eq!(due.get(), date("2026-11-30"), "to the month's last day");
}

#[test]
fn left_right_and_tab_move_between_segments() {
    let (mut t, _) = due(|p| p.locale(german()));
    t.click("due.day");
    t.press(Key::ArrowLeft);
    assert_eq!(t.focused(), "due.day");
    t.press(Key::ArrowRight);
    assert_eq!(t.focused(), "due.month");
    t.press(Key::ArrowLeft);
    assert_eq!(t.focused(), "due.day");
    t.press(Key::Tab);
    t.press(Key::Tab);
    assert_eq!(t.focused(), "due.year");
    t.press_with(Key::Tab, Modifiers::SHIFT);
    assert_eq!(t.focused(), "due.month");
    t.press(Key::Tab);
    // Out of the segments: the button, then out of the picker.
    t.press(Key::Tab);
    assert_eq!(t.focused(), "due.open");
    t.press(Key::Tab);
    assert_eq!(t.focused(), "after");
    t.press_with(Key::Tab, Modifiers::SHIFT);
    t.press_with(Key::Tab, Modifiers::SHIFT);
    assert_eq!(t.focused(), "due.year");
}

#[test]
fn backspace_and_delete_empty_a_segment_which_leaving_restores() {
    for key in [Key::Backspace, Key::Delete] {
        let (mut t, due) = due(|p| p.locale(german()));
        t.click("due.month");
        t.press(key);
        assert_eq!(t.field("due"), "15 –– 2026");
        assert_eq!(due.get(), date("2026-12-15"), "no date, no change");
        // Moving within the picker leaves it empty.
        t.press(Key::ArrowRight);
        assert_eq!(t.field("due"), "15 –– 2026");
        t.ui.focus(t.id("after"));
        t.settle();
        assert_eq!(t.field("due"), "15 12 2026");
        assert_eq!(due.get(), date("2026-12-15"));
    }
}

#[test]
fn return_reaches_the_default_button_with_the_value_set() {
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        let system = System {
            platform,
            ..System::default()
        };
        let mut t = T::on(system, move || {
            let due = signal(date("2026-12-15"));
            let log = log.clone();
            Column::new()
                .child(
                    DatePicker::new(due)
                        .locale(german())
                        .until(date("2026-12-20"))
                        .test_id("due"),
                )
                .child(
                    Button::new("Save")
                        .role(crate::protocol::ButtonRole::Default)
                        .on_click(move || log.borrow_mut().push(due.get())),
                )
                .into()
        });
        t.click("due.day");
        t.type_keys("29");
        t.press(Key::Enter);
        assert_eq!(*seen.borrow(), [date("2026-12-20")], "{platform:?}");
    }
}

#[test]
fn the_calendars_keys_open_it_and_only_they() {
    for (platform, key, modifiers, opens) in [
        (Platform::MacOS, Key::ArrowDown, Modifiers::ALT, true),
        (Platform::Windows, Key::ArrowDown, Modifiers::ALT, true),
        (Platform::Linux, Key::ArrowDown, Modifiers::ALT, true),
        (Platform::Windows, Key::F(4), Modifiers::NONE, true),
        (Platform::MacOS, Key::F(4), Modifiers::NONE, false),
        (Platform::Linux, Key::F(4), Modifiers::NONE, false),
        (Platform::Windows, Key::F(4), Modifiers::ALT, false),
    ] {
        let system = System {
            platform,
            ..System::default()
        };
        for from in ["due.month", "due.open"] {
            let (mut t, _) = due_on(system.clone(), |p| p);
            t.ui.focus(t.id(from));
            t.press_with(key, modifiers);
            assert_eq!(t.open(), opens, "{key:?} {modifiers:?} on {platform:?}");
            if opens {
                assert_eq!(t.focused(), "due.2026-12-15");
                t.press(Key::Escape);
                assert!(!t.open());
                assert_eq!(t.focused(), from, "the focus goes back where it was");
            }
        }
    }
}

#[test]
fn space_on_the_button_opens_the_calendar() {
    let (mut t, _) = due(|p| p);
    t.ui.focus(t.id("due.open"));
    t.press(Key::Space);
    assert!(t.open());
}

#[test]
fn letters_choose_the_half_of_the_day() {
    let (mut t, value) = clock(|p| p.locale(us()));
    assert_eq!(t.field("at"), "09 30 AM");
    t.click("at.period");
    t.type_keys("p");
    assert_eq!(value.get(), time("21:30:20"));
    assert_eq!(t.field("at"), "09 30 PM");
    t.press(Key::ArrowUp);
    assert_eq!(value.get(), time("09:30:20"));
    // Arabic's own letters.
    let mut arabic = us();
    arabic.names.day_periods = ["ص".into(), "م".into()];
    let (mut t, value) = clock(move |p| p.locale(arabic.clone()));
    t.click("at.period");
    t.type_keys("م");
    assert_eq!(value.get(), time("21:30:20"));
}

#[test]
fn native_digits_are_taken_and_latin_ones_shown() {
    let (mut t, due) = due(|p| p.locale(german()));
    t.click("due.day");
    t.type_keys("١٩");
    assert_eq!(due.get(), date("2026-12-19"));
    assert_eq!(t.field("due"), "19 12 2026");
}

#[test]
fn a_shortcut_is_not_typing() {
    let (mut t, due) = due(|p| p);
    t.click("due.day");
    t.press_with(Key::Character('3'), Modifiers::PRIMARY);
    assert!(!t.ui.core().key_consumed());
    assert_eq!(due.get(), date("2026-12-15"));
}

// ---- defaults and overrides (§4.2) ----------------------------------------------

#[test]
fn a_date_is_a_field_that_opens_a_calendar_unless_asked_for_one_in_the_page() {
    for style in [DatePickerStyle::Automatic, DatePickerStyle::Field] {
        let (t, _) = due(move |p| p.style(style));
        assert!(t.has("due.day") && !t.open(), "{style:?}");
    }
    let (t, _) = due(|p| p.style(DatePickerStyle::Calendar));
    assert!(t.open() && !t.has("due.day") && !t.has("due.open"));
    // With a time, the calendar is above a field for it.
    let (t, _) = starts(|p| p.style(DatePickerStyle::Calendar));
    assert_eq!(t.field("due"), "09 30");
    let (calendar, hour) = (t.id("due.calendar"), t.id("due.hour"));
    let bottom = {
        let f = t.ui.absolute_frame(calendar);
        f.y + f.height
    };
    assert!(t.ui.absolute_frame(hour).y >= bottom);
    // A time is a field, with nothing to open.
    let (t, _) = clock(|p| p);
    assert!(t.has("at.hour") && !t.has("at.open"));
}

#[test]
fn seconds_are_shown_only_when_asked_for_and_kept_either_way() {
    let (mut t, value) = clock(|p| p);
    assert_eq!(t.field("at"), "09 30");
    t.click("at.minute");
    t.press(Key::ArrowUp);
    assert_eq!(value.get(), time("09:31:20"));
    let (mut t, value) = clock(|p| p.seconds(true));
    assert_eq!(t.field("at"), "09 30 20");
    t.click("at.second");
    t.type_keys("45");
    assert_eq!(value.get(), time("09:30:45"));
}

#[test]
fn a_typed_value_outside_the_range_is_clamped_on_leaving() {
    let range = date("2026-12-10")..=date("2026-12-20");
    let ranged = move |p: DatePicker| p.locale(german()).range(range.clone());
    let (mut t, due) = due(ranged.clone());
    t.click("due.day");
    t.type_keys("29");
    assert_eq!(t.field("due"), "29 12 2026", "shown while it is typed");
    assert_eq!(due.get(), date("2026-12-15"), "and not written");
    t.ui.focus(t.id("after"));
    t.settle();
    assert_eq!(due.get(), date("2026-12-20"));
    assert_eq!(t.field("due"), "20 12 2026");
    // Stepped past the first day.
    let (mut t, due) = self::due(ranged);
    t.click("due.day");
    for _ in 0..8 {
        t.press(Key::ArrowDown);
    }
    t.press(Key::Enter);
    assert_eq!(due.get(), date("2026-12-10"));
    // Without a range, any year from 1 to 9999.
    let (mut t, due) = self::due(|p| p.locale(german()));
    t.click("due.year");
    t.type_keys("9999");
    assert_eq!(due.get(), date("9999-12-15"));
    t.type_keys("0001");
    assert_eq!(due.get(), date("0001-12-15"));
}

#[test]
fn from_and_until_limit_one_end() {
    let (mut t, value) = clock(|p| p.from(time("09:00:00")));
    t.click("at.hour");
    t.type_keys("03");
    t.press(Key::Enter);
    assert_eq!(value.get(), time("09:00:00"));
    t.click("at.hour");
    t.type_keys("23");
    assert_eq!(value.get(), time("23:00:00"));
    let (mut t, value) = clock(|p| p.until(time("10:00:00")));
    t.click("at.hour");
    t.type_keys("23");
    t.press(Key::Enter);
    assert_eq!(value.get(), time("10:00:00"));
}

#[test]
fn a_value_the_app_sets_outside_the_range_is_shown_as_it_is() {
    let (mut t, due) = due(|p| p.locale(german()).until(date("2026-12-20")));
    due.set(date("2030-01-02"));
    t.settle();
    assert_eq!(t.field("due"), "02 01 2030");
    // Passing through the field changes nothing.
    t.click("due.day");
    t.press(Key::Enter);
    t.ui.focus(t.id("after"));
    t.settle();
    assert_eq!(due.get(), date("2030-01-02"));
    // Nor does a year no picker can type.
    due.set(Date::new(12026, 5, 1).unwrap());
    t.settle();
    assert_eq!(t.field("due"), "01 05 12026");
}

#[test]
fn an_unavailable_day_cannot_be_chosen() {
    let weekend = || DisabledDays::Weekdays(vec![Weekday::Saturday, Weekday::Sunday]);
    // Typed: 19 December 2026 is a Saturday.
    let (mut t, due) = due(move |p| p.locale(german()).disabled_days(weekend()));
    t.click("due.day");
    t.type_keys("19");
    t.press(Key::Enter);
    assert_eq!(due.get(), date("2026-12-15"));
    assert_eq!(t.field("due"), "15 12 2026");
    // Clicked, and by key.
    t.click("due.open");
    assert_eq!(t.help("due.2026-12-19"), "Nicht verfügbar");
    t.click("due.2026-12-19");
    assert!(t.open());
    assert_eq!(due.get(), date("2026-12-15"));
    for _ in 0..4 {
        t.press(Key::ArrowRight);
    }
    assert_eq!(
        t.focused(),
        "due.2026-12-19",
        "the keyboard may pass over it"
    );
    t.press(Key::Enter);
    t.press(Key::Space);
    assert!(t.open());
    assert_eq!(due.get(), date("2026-12-15"));
    // Single days, and with none unavailable any day will do.
    let (mut t, due) = self::due(|p| {
        p.locale(german())
            .disabled_days(DisabledDays::Dates(vec![date("2026-12-24")]))
    });
    t.click("due.day");
    t.type_keys("24");
    t.press(Key::Enter);
    assert_eq!(due.get(), date("2026-12-15"));
    t.click("due.day");
    t.type_keys("19");
    assert_eq!(due.get(), date("2026-12-19"));
}

#[test]
fn a_disabled_day_with_another_reason_stays_disabled() {
    let days = DisabledDays::AnyOf(vec![
        DisabledDays::Weekdays(vec![Weekday::Sunday]),
        DisabledDays::Dates(vec![date("2026-12-25")]),
    ]);
    assert!(days.contains(date("2026-12-20")));
    assert!(days.contains(date("2026-12-25")));
    assert!(!days.contains(date("2026-12-24")));
}

#[test]
fn the_system_locale_orders_the_field_unless_the_app_gives_one() {
    let system = System::default();
    *system.locale.borrow_mut() = us();
    let (t, _) = due_on(system.clone(), |p| p);
    assert_eq!(t.field("due"), "12 15 2026");
    let (t, _) = due_on(system, |p| p.locale(german()));
    assert_eq!(t.field("due"), "15 12 2026");
    let (t, _) = due(|p| p);
    assert_eq!(t.field("due"), "2026 12 15");
}

#[test]
fn weeks_start_on_the_locales_day_unless_the_app_says_another() {
    for (first, corner) in [
        (Weekday::Monday, "due.2026-11-30"),
        (Weekday::Sunday, "due.2026-11-29"),
        (Weekday::Saturday, "due.2026-11-28"),
    ] {
        let locale = CalendarLocale {
            first_weekday: first,
            ..CalendarLocale::default()
        };
        let system = System::default();
        *system.locale.borrow_mut() = locale;
        let (t, _) = due_on(system.clone(), |p| p.style(DatePickerStyle::Calendar));
        assert_eq!(t.day_ids()[0], corner);
        // The app's word is last.
        let (t, _) = due_on(system, |p| {
            p.style(DatePickerStyle::Calendar)
                .first_weekday(Weekday::Wednesday)
        });
        assert_eq!(t.day_ids()[0], "due.2026-11-25");
    }
}

#[test]
fn every_change_is_written_unless_at_the_end_only() {
    let changes = Rc::new(RefCell::new(Vec::new()));
    let log = changes.clone();
    let (mut t, due) = due(move |p| {
        let log = log.clone();
        p.locale(german())
            .on_change(move |d| log.borrow_mut().push(d.unwrap()))
    });
    t.click("due.day");
    t.press(Key::ArrowUp);
    t.press(Key::ArrowUp);
    assert_eq!(due.get(), date("2026-12-17"));
    assert_eq!(*changes.borrow(), [date("2026-12-16"), date("2026-12-17")]);

    changes.borrow_mut().clear();
    let log = changes.clone();
    let (mut t, due) = self::due(move |p| {
        let log = log.clone();
        p.locale(german())
            .commit(DateCommit::OnEnd)
            .on_change(move |d| log.borrow_mut().push(d.unwrap()))
    });
    t.click("due.day");
    t.press(Key::ArrowUp);
    t.press(Key::ArrowUp);
    // Within the picker the editing goes on.
    t.press(Key::ArrowRight);
    t.press(Key::ArrowDown);
    t.ui.focus(t.id("due.open"));
    t.settle();
    assert_eq!(due.get(), date("2026-12-15"));
    assert_eq!(t.field("due"), "17 11 2026");
    t.ui.focus(t.id("after"));
    t.settle();
    assert_eq!(due.get(), date("2026-11-17"));
    assert_eq!(*changes.borrow(), [date("2026-11-17")]);
    // And Return.
    t.click("due.day");
    t.press(Key::ArrowUp);
    assert_eq!(due.get(), date("2026-11-17"));
    t.press(Key::Enter);
    assert_eq!(due.get(), date("2026-11-18"));
}

#[test]
fn choosing_a_day_at_the_end_commits_as_the_calendar_closes() {
    let (mut t, due) = due(|p| p.commit(DateCommit::OnEnd));
    t.click("due.open");
    t.press(Key::ArrowRight);
    t.press(Key::ArrowRight);
    assert_eq!(due.get(), date("2026-12-15"));
    t.press(Key::Enter);
    assert!(!t.open());
    assert_eq!(due.get(), date("2026-12-17"));
    assert_eq!(t.focused(), "due.open", "the focus is back in the field");
    // A calendar that stays open commits when it is closed.
    let (mut t, due) = self::due(|p| p.commit(DateCommit::OnEnd).closes_on_choice(false));
    t.click("due.open");
    t.click("due.2026-12-09");
    assert!(t.open());
    assert_eq!(due.get(), date("2026-12-15"));
    t.press(Key::Escape);
    assert_eq!(due.get(), date("2026-12-09"));
}

#[test]
fn choosing_a_day_closes_the_calendar_unless_there_is_a_time() {
    let (mut t, due) = due(|p| p);
    t.click("due.open");
    t.click("due.2026-12-09");
    assert!(!t.open());
    assert_eq!(due.get(), date("2026-12-09"));
    assert_eq!(t.focused(), "due.open");
    let (mut t, _) = self::due(|p| p.closes_on_choice(false));
    t.click("due.open");
    t.click("due.2026-12-09");
    assert!(t.open());

    let (mut t, value) = starts(|p| p);
    t.click("due.open");
    t.click("due.2026-12-09");
    assert!(t.open());
    assert_eq!(value.get(), at("2026-12-09T09:30:20"), "the time stays");
    let (mut t, _) = starts(|p| p.closes_on_choice(true));
    t.click("due.open");
    t.click("due.2026-12-09");
    assert!(!t.open());
}

#[test]
fn choosing_the_first_or_last_day_keeps_the_time_within_the_limits() {
    let (mut t, value) = starts(|p| p.range(at("2026-12-09T12:00")..=at("2026-12-20T08:00")));
    t.click("due.open");
    t.click("due.2026-12-09");
    assert_eq!(value.get(), at("2026-12-09T12:00:00"));
    t.click("due.2026-12-20");
    assert_eq!(value.get(), at("2026-12-20T08:00:00"));
    t.click("due.2026-12-21");
    assert_eq!(value.get(), at("2026-12-20T08:00:00"));
}

#[test]
fn an_optional_picker_is_a_button_while_it_is_empty() {
    let (mut t, value) = optional(|p| p);
    assert_eq!(t.name("due.empty"), "No date");
    assert!(!t.has("due.day") && !t.has("due.clear"));
    t.click("due.empty");
    assert_eq!(value.get(), Some(date("2026-12-21")), "today");
    assert_eq!(t.focused(), "due.year", "the first segment");
    // The keyboard goes on from there.
    t.press(Key::ArrowUp);
    assert_eq!(value.get(), Some(date("2027-12-21")));
    assert_eq!(t.name("due.clear"), "Clear date");
    t.click("due.clear");
    assert_eq!(value.get(), None);
    assert_eq!(t.focused(), "due.empty");
    t.press(Key::Space);
    assert_eq!(value.get(), Some(date("2026-12-21")));
    // A picker that is not optional has nothing to clear.
    let (t, _) = due(|p| p);
    assert!(!t.has("due.clear") && !t.has("due.empty"));
}

fn optional(build: impl Fn(DatePicker) -> DatePicker + 'static) -> (T, Signal<Option<Date>>) {
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let t = T::new(move || {
        let v = signal(None);
        s.set(Some(v));
        Column::new()
            .align(crate::style::Align::Start)
            .child(build(DatePicker::optional(v).test_id("due")))
            .into()
    });
    (t, slot.get().unwrap())
}

#[test]
fn an_empty_pickers_title_and_first_value_follow_its_options() {
    let changes = Rc::new(RefCell::new(Vec::new()));
    let log = changes.clone();
    let (mut t, value) = optional(move |p| {
        let log = log.clone();
        p.empty_label("Not set")
            .from(date("2027-03-06"))
            .disabled_days(DisabledDays::Weekdays(vec![
                Weekday::Saturday,
                Weekday::Sunday,
            ]))
            .on_change(move |d| log.borrow_mut().push(d))
    });
    assert_eq!(t.name("due.empty"), "Not set");
    t.click("due.empty");
    // Clamped to 6 March 2027, a Saturday: the Monday after.
    assert_eq!(value.get(), Some(date("2027-03-08")));
    t.click("due.clear");
    assert_eq!(*changes.borrow(), [Some(date("2027-03-08")), None]);
    // In the page too.
    let (mut t, value) = optional(|p| p.style(DatePickerStyle::Calendar));
    assert!(!t.open());
    t.click("due.empty");
    assert!(t.open());
    assert_eq!(t.focused(), "due.2026-12-21");
    t.click("due.clear");
    assert_eq!(value.get(), None);
    assert_eq!(t.focused(), "due.empty");
}

#[test]
fn week_numbers_are_shown_only_when_asked_for() {
    let weeks = |t: &T| -> Vec<String> {
        let mut names: Vec<String> =
            t.ui.widgets
                .values()
                .filter_map(|w| w.a11y_label.clone())
                .filter(|n| n.starts_with("Week "))
                .collect();
        names.sort();
        names
    };
    let (t, _) = due(|p| p.style(DatePickerStyle::Calendar));
    assert!(weeks(&t).is_empty());
    let (t, _) = due(|p| p.style(DatePickerStyle::Calendar).week_numbers(true));
    assert_eq!(
        weeks(&t),
        ["Week 1", "Week 49", "Week 50", "Week 51", "Week 52", "Week 53"]
    );
}

#[test]
fn today_is_outlined() {
    let (t, _) = due(|p| p.style(DatePickerStyle::Calendar));
    let today = t.ui.widget(t.id("due.2026-12-21"));
    let other = t.ui.widget(t.id("due.2026-12-22"));
    assert!(today.border_width > 0.0);
    assert_eq!(other.border_width, 0.0);
    assert_eq!(t.help("due.2026-12-21"), "Today");
    assert_eq!(t.help("due.2026-12-22"), "");
}

// ---- the calendar's keys ---------------------------------------------------------

#[test]
fn the_calendars_keys_move_by_day_week_month_and_year() {
    let (mut t, due) = due(|p| p);
    t.click("due.open");
    for (key, modifiers, to) in [
        (Key::ArrowRight, Modifiers::NONE, "2026-12-16"),
        (Key::ArrowDown, Modifiers::NONE, "2026-12-23"),
        (Key::ArrowLeft, Modifiers::NONE, "2026-12-22"),
        (Key::ArrowUp, Modifiers::NONE, "2026-12-15"),
        (Key::Home, Modifiers::NONE, "2026-12-14"),
        (Key::End, Modifiers::NONE, "2026-12-20"),
        (Key::PageDown, Modifiers::NONE, "2027-01-20"),
        (Key::PageUp, Modifiers::NONE, "2026-12-20"),
        (Key::PageDown, Modifiers::SHIFT, "2027-12-20"),
        (Key::PageUp, Modifiers::SHIFT, "2026-12-20"),
        // Out of the month and back in.
        (Key::ArrowDown, Modifiers::NONE, "2026-12-27"),
        (Key::ArrowDown, Modifiers::NONE, "2027-01-03"),
        (Key::ArrowUp, Modifiers::NONE, "2026-12-27"),
    ] {
        t.press_with(key, modifiers);
        assert_eq!(t.focused(), format!("due.{to}"), "{key:?}");
    }
    assert_eq!(due.get(), date("2026-12-15"), "moving chooses nothing");
    t.press(Key::Escape);
    assert!(!t.open());
    assert_eq!(due.get(), date("2026-12-15"));
    // Opened again, it is at the value.
    t.press(Key::Space);
    assert_eq!(t.focused(), "due.2026-12-15");
}

#[test]
fn return_and_space_choose_the_day_on_every_platform() {
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        for key in [Key::Enter, Key::Space] {
            let system = System {
                platform,
                ..System::default()
            };
            let saved = Rc::new(Cell::new(0));
            let (count, slot) = (saved.clone(), Rc::new(Cell::new(None)));
            let s = slot.clone();
            let mut t = T::on(system, move || {
                let due = signal(date("2026-12-15"));
                s.set(Some(due));
                let count = count.clone();
                Column::new()
                    .child(DatePicker::new(due).test_id("due"))
                    .child(
                        Button::new("Save")
                            .role(crate::protocol::ButtonRole::Default)
                            .on_click(move || count.set(count.get() + 1)),
                    )
                    .into()
            });
            let due: Signal<Date> = slot.get().unwrap();
            t.click("due.open");
            t.press(Key::ArrowRight);
            t.press(key);
            assert_eq!(due.get(), date("2026-12-16"), "{key:?} on {platform:?}");
            assert!(!t.open());
            assert_eq!(saved.get(), 0, "one key has one owner");
        }
    }
}

#[test]
fn the_calendar_is_one_tab_stop_then_its_chevrons() {
    let (mut t, due) = due(|p| p);
    t.click("due.open");
    t.press(Key::Tab);
    assert_eq!(t.focused(), "due.previous");
    t.press(Key::Tab);
    assert_eq!(t.focused(), "due.next");
    t.press(Key::Space);
    assert_eq!(t.name("due.calendar"), "January 2027");
    assert_eq!(t.focused(), "due.next");
    t.press_with(Key::Tab, Modifiers::SHIFT);
    t.press(Key::Space);
    t.press(Key::Space);
    assert_eq!(t.name("due.calendar"), "November 2026");
    // Back to the days: the cursor has gone with the month.
    t.press_with(Key::Tab, Modifiers::SHIFT);
    assert_eq!(t.focused(), "due.2026-11-15");
    t.press(Key::Enter);
    assert_eq!(due.get(), date("2026-11-15"));
}

#[test]
fn the_calendar_stops_at_the_first_and_last_year() {
    let (mut t, due) = due(|p| p);
    due.set(date("9999-12-31"));
    t.settle();
    t.click("due.open");
    for key in [Key::ArrowRight, Key::ArrowDown, Key::PageDown] {
        t.press(key);
        assert_eq!(t.focused(), "due.9999-12-31", "{key:?}");
    }
    t.click("due.next");
    assert_eq!(t.name("due.calendar"), "December 9999");
    t.press(Key::Escape);
    due.set(date("0001-01-01"));
    t.settle();
    t.click("due.open");
    for key in [Key::ArrowLeft, Key::ArrowUp, Key::PageUp] {
        t.press(key);
        assert_eq!(t.focused(), "due.0001-01-01", "{key:?}");
    }
}

// ---- the pointer -----------------------------------------------------------------

#[test]
fn a_click_leaves_the_focus_where_the_keyboard_goes_on() {
    let (mut t, due) = due(|p| p.style(DatePickerStyle::Calendar));
    t.click("due.2026-12-09");
    assert_eq!(due.get(), date("2026-12-09"));
    assert_eq!(t.focused(), "due.2026-12-09");
    t.press(Key::ArrowRight);
    t.press(Key::Enter);
    assert_eq!(due.get(), date("2026-12-10"));
    // A day of the month after goes there, and the focus with it.
    t.click("due.2027-01-02");
    assert_eq!(t.name("due.calendar"), "January 2027");
    assert_eq!(t.focused(), "due.2027-01-02");
    // A click on the field's own surface is a click on its first segment.
    let (mut t, _) = self::due(|p| p.locale(german()));
    let f = t.ui.absolute_frame(t.id("due"));
    t.click_at(f.x + 2.0, f.y + f.height / 2.0);
    assert_eq!(t.focused(), "due.day");
}

#[test]
fn a_release_elsewhere_chooses_nothing() {
    let (mut t, due) = due(|p| p.style(DatePickerStyle::Calendar));
    let (a, b) = (t.centre("due.2026-12-09"), t.centre("due.2026-12-10"));
    t.ui.pointer_down(t.window, a.0, a.1, PointerButton::Primary);
    t.ui.pointer_up(t.window, b.0, b.1, PointerButton::Primary);
    t.settle();
    assert_eq!(due.get(), date("2026-12-15"));
    // And leaves nothing behind that spoils the next key.
    t.ui.focus(t.id("due.2026-12-15"));
    t.press(Key::ArrowLeft);
    t.press(Key::Space);
    assert_eq!(due.get(), date("2026-12-14"));
    // A secondary press is not a choice.
    t.ui.pointer_down(t.window, a.0, a.1, PointerButton::Secondary);
    t.ui.pointer_up(t.window, a.0, a.1, PointerButton::Secondary);
    t.settle();
    assert_eq!(due.get(), date("2026-12-14"));
}

#[test]
fn a_click_is_of_the_day_pressed_not_of_the_one_there_since() {
    let (mut t, due) = due(|p| p.style(DatePickerStyle::Calendar));
    let (x, y) = t.centre("due.2026-12-09");
    t.ui.pointer_down(t.window, x, y, PointerButton::Primary);
    // The app shows another month under the pointer.
    due.set(date("2026-06-15"));
    t.ui.flush();
    t.ui.pointer_up(t.window, x, y, PointerButton::Primary);
    t.settle();
    assert_eq!(due.get(), date("2026-06-15"));
}

// ---- changes while it is open ------------------------------------------------------

#[test]
fn the_apps_new_value_shows_at_once_and_moves_an_open_calendar() {
    let (mut t, due) = due(|p| p.locale(german()).commit(DateCommit::OnEnd));
    t.click("due.day");
    t.type_keys("19");
    due.set(date("2026-03-05"));
    t.settle();
    assert_eq!(t.field("due"), "05 03 2026", "the edit is replaced");
    t.click("due.open");
    t.press(Key::ArrowRight);
    due.set(date("2027-02-14"));
    t.settle();
    assert!(t.open());
    assert_eq!(t.name("due.calendar"), "February 2027");
    assert!(t.selected("due.2027-02-14"));
    assert_eq!(t.focused(), "due.2027-02-14");
    t.press(Key::Escape);
    assert_eq!(due.get(), date("2027-02-14"));
}

#[test]
fn new_limits_redraw_the_days_and_leave_the_focus() {
    let until = Rc::new(Cell::new(None));
    let slot = until.clone();
    let (mut t, due) = due(move |p| {
        let last = signal(date("2026-12-31"));
        slot.set(Some(last));
        p.until(last)
    });
    let until: Signal<Date> = until.get().unwrap();
    t.click("due.open");
    for _ in 0..3 {
        t.press(Key::ArrowRight);
    }
    assert_eq!(t.help("due.2026-12-18"), "");
    until.set(date("2026-12-17"));
    t.settle();
    assert!(t.open());
    assert_eq!(t.focused(), "due.2026-12-18");
    assert_eq!(t.help("due.2026-12-18"), "Unavailable");
    t.press(Key::Enter);
    assert!(t.open());
    assert_eq!(due.get(), date("2026-12-15"));
    t.press(Key::ArrowLeft);
    t.press(Key::Enter);
    assert_eq!(due.get(), date("2026-12-17"));
}

#[test]
fn disabling_or_hiding_closes_the_calendar_without_a_choice() {
    for hide in [false, true] {
        for commit in [DateCommit::OnChange, DateCommit::OnEnd] {
            let slot = Rc::new(Cell::new(None));
            let s = slot.clone();
            let (mut t, due) = due(move |p| {
                let off = signal(false);
                s.set(Some(off));
                let p = p.commit(commit).closes_on_choice(false);
                match hide {
                    true => p.hidden(off),
                    false => p.enabled(move || !off.get()),
                }
            });
            let off: Signal<bool> = slot.get().unwrap();
            t.click("due.open");
            t.press(Key::ArrowRight);
            if commit == DateCommit::OnEnd {
                // Chosen, and not written yet.
                t.press(Key::Enter);
            }
            off.set(true);
            t.settle();
            assert!(!t.open(), "hide {hide}, {commit:?}");
            assert_eq!(due.get(), date("2026-12-15"));
            off.set(false);
            t.settle();
            assert_eq!(t.field("due"), "2026 12 15");
        }
    }
}

#[test]
fn a_calendar_goes_with_its_picker() {
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let mut t = T::new(move || {
        let shown = signal(true);
        s.set(Some(shown));
        let due = signal(date("2026-12-15"));
        crate::view::show(
            move || shown.get(),
            move || DatePicker::new(due).test_id("due").into(),
        )
    });
    t.click("due.open");
    slot.get().unwrap().set(false);
    t.settle();
    assert!(!t.open());
    assert!(!t.has("due"));
}

#[test]
fn a_new_system_locale_changes_the_texts_in_place() {
    let system = System::default();
    let (mut t, due) = due_on(system.clone(), |p| p);
    t.click("due.month");
    t.press(Key::Backspace);
    let month = t.id("due.month");
    *system.locale.borrow_mut() = german();
    t.ui.deliver(Event::EnvironmentChanged(Environment::default()));
    t.settle();
    assert_eq!(t.field("due"), "15 –– 2026");
    assert_eq!(t.name("due.month"), "Monat");
    assert_eq!(t.focused(), "due.month", "the segment keeps the focus");
    let _ = month;
    t.type_keys("11");
    assert_eq!(due.get(), date("2026-11-15"));
    // An open calendar too.
    let days = {
        t.click("due.open");
        t.days()
    };
    *system.locale.borrow_mut() = us();
    t.ui.deliver(Event::EnvironmentChanged(Environment::default()));
    t.settle();
    assert_eq!(t.name("due.calendar"), "November 2026");
    assert_eq!(t.day_ids()[0], "due.2026-11-01", "from Sunday");
    assert_eq!(t.days(), days, "the same widgets");
    assert_eq!(t.focused(), "due.2026-11-15");
    // The app's own locale does not follow the system's.
    let (mut t, _) = due_on(system.clone(), |p| p.locale(us()));
    *system.locale.borrow_mut() = german();
    t.ui.deliver(Event::EnvironmentChanged(Environment::default()));
    t.settle();
    assert_eq!(t.field("due"), "12 15 2026");
}

#[test]
fn every_locale_order_and_both_clocks() {
    for (order, text) in [
        (DateOrder::YearMonthDay, "2026 12 15"),
        (DateOrder::DayMonthYear, "15 12 2026"),
        (DateOrder::MonthDayYear, "12 15 2026"),
    ] {
        for (clock, time) in [(HourCycle::H24, "14 05"), (HourCycle::H12, "02 05 PM")] {
            let locale = CalendarLocale {
                date_order: order,
                hour_cycle: clock,
                ..CalendarLocale::default()
            };
            let (mut t, value) = starts(move |p| p.locale(locale.clone()));
            value.set(at("2026-12-15T14:05:00"));
            t.settle();
            assert_eq!(t.field("due"), format!("{text} {time}"));
        }
    }
}

#[test]
fn twelve_hour_time_types_noon_and_midnight() {
    let (mut t, value) = clock(|p| p.locale(us()));
    t.click("at.hour");
    t.type_keys("12");
    assert_eq!(t.focused(), "at.minute");
    assert_eq!(value.get(), time("00:30:20"));
    t.click("at.period");
    t.type_keys("p");
    assert_eq!(value.get(), time("12:30:20"));
}

// ---- disabled ----------------------------------------------------------------------

#[test]
fn a_disabled_picker_takes_no_input() {
    let (mut t, due) = due(|p| p.enabled(false));
    let day = t.id("due.day");
    t.click("due.day");
    t.click("due.open");
    t.ui.focus(day);
    assert_eq!(t.ui.focused(), None);
    assert!(!t.open());
    // A press the backend delivers all the same.
    t.ui.deliver(Event::KeyDown {
        id: day,
        key: Key::ArrowUp,
        modifiers: Modifiers::NONE,
    });
    t.ui.deliver(Event::Clicked {
        id: t.id("due.open"),
    });
    t.settle();
    assert!(!t.open());
    assert_eq!(due.get(), date("2026-12-15"));
    let (mut t, due) = self::due(|p| p.enabled(false).style(DatePickerStyle::Calendar));
    t.click("due.2026-12-09");
    t.click("due.next");
    assert_eq!(due.get(), date("2026-12-15"));
    assert_eq!(t.name("due.calendar"), "December 2026");
}

// ---- accessibility -----------------------------------------------------------------

#[test]
fn a_field_names_the_picker_and_says_its_value() {
    let t = T::new(|| {
        let due = signal(date("2026-12-15"));
        Field::new("Due", move || DatePicker::new(due).test_id("due"))
            .help("When it is needed")
            .into()
    });
    assert_eq!(t.name("due"), "Due");
    assert_eq!(t.help("due"), "15 December 2026. When it is needed");
    let tree = t.ui.a11y_tree();
    for line in [
        r#"group "Due" id="due" help="15 December 2026. When it is needed""#,
        r#"spin-button "Year" id="due.year" value=2026 help="2026""#,
        r#"spin-button "Month" id="due.month" value=12 help="December""#,
        r#"spin-button "Day" id="due.day" value=15 help="15""#,
        r#"button "Open calendar" id="due.open""#,
    ] {
        assert!(tree.contains(line), "no {line} in\n{tree}");
    }
    assert!(t.ui.unlabeled_interactive().is_empty(), "{tree}");
}

#[test]
fn assistive_technology_reads_and_sets_a_segment() {
    let mut caps = headless_capabilities();
    caps.accessibility_range = true;
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let mut t = T::with(System::default(), caps, move || {
        let due = signal(date("2026-01-31"));
        s.set(Some(due));
        DatePicker::new(due).test_id("due").into()
    });
    let due: Signal<Date> = slot.get().unwrap();
    let range = |t: &T, id: &str| t.ui.widget(t.id(id)).wave6.range.clone().unwrap();
    let month = range(&t, "due.month");
    assert_eq!((month.value, month.min, month.max), (1.0, 1.0, 12.0));
    assert_eq!(month.text, "January");
    assert_eq!(range(&t, "due.day").max, 31.0);
    t.ui.adjust_accessibility(t.id("due.month"), 2.0);
    t.settle();
    assert_eq!(due.get(), date("2026-02-28"));
    assert_eq!(range(&t, "due.day").max, 28.0);
}

/// Where a surface cannot be adjusted by assistive technology, a segment
/// still says its number, as a themed number field does, and its words.
#[test]
fn a_segment_says_its_value_without_adjustable_surfaces() {
    let mut caps = headless_capabilities();
    caps.accessibility_range = false;
    let due = Rc::new(Cell::new(None::<Signal<Date>>));
    let slot = due.clone();
    let mut t = T::with(System::default(), caps, move || {
        let due = signal(date("2026-10-31"));
        slot.set(Some(due));
        DatePicker::new(due).test_id("due").into()
    });
    let line = |t: &T, id: &str| {
        let tree = t.ui.a11y_tree();
        let id = format!("id={id:?}");
        tree.lines()
            .find(|l| l.contains(&id))
            .unwrap()
            .trim()
            .to_owned()
    };
    assert_eq!(
        line(&t, "due.month"),
        "spin-button \"Month\" id=\"due.month\" value=10 help=\"October\""
    );
    due.get().unwrap().set(date("2026-02-28"));
    t.settle();
    assert!(line(&t, "due.month").contains("value=2 help=\"February\""));
}

#[test]
fn the_calendars_days_are_named_in_full_and_a_month_is_announced() {
    let (mut t, _) = due(|p| p.a11y_label("Due").until(date("2026-12-21")));
    t.click("due.open");
    assert_eq!(
        t.ui.widget(t.id("due.calendar")).a11y_role,
        Some(AccessibilityRole::Calendar)
    );
    assert_eq!(t.days().len(), 42);
    assert_eq!(t.name("due.2026-12-15"), "15 December 2026");
    assert!(t.selected("due.2026-12-15") && !t.selected("due.2026-12-16"));
    assert_eq!(t.help("due.2026-12-22"), "Unavailable");
    assert_eq!(t.help("due.2026-12-21"), "Today");
    assert_eq!(t.name("due.previous"), "Previous month");
    assert_eq!(t.name("due.next"), "Next month");
    assert!(t.announced().is_empty());
    t.press(Key::PageDown);
    assert_eq!(t.announced(), ["January 2027"]);
    t.press(Key::ArrowRight);
    assert_eq!(t.announced(), ["January 2027"]);
    let unnamed = t.ui.unlabeled_interactive();
    // The popover's own panel takes the focus, and has no name to give.
    let unnamed: Vec<_> = unnamed
        .iter()
        .map(|id| t.ui.widget(*id))
        .filter(|w| w.a11y_role.is_some())
        .collect();
    assert!(unnamed.is_empty(), "{unnamed:#?}");
}

/// The chosen day is filled with the selection colour, which is the focus
/// ring's too: there the ring takes the text's colour, so it can be seen.
#[test]
fn the_focus_ring_shows_on_the_chosen_day() {
    let (mut t, _) = due(|p| p);
    t.click("due.open");
    let border = |t: &T, day: &str| {
        let w = t.ui.widget(t.id(day));
        (w.border_color, w.border_width, w.background)
    };
    let reads = |ring: Option<Rgba>, fill: Option<Rgba>| {
        crate::theme::kit::color_space::contrast_ratio(ring.unwrap(), fill.unwrap()) >= 3.0
    };
    let (ring, width, fill) = border(&t, "due.2026-12-15");
    assert!(width > 0.0);
    assert!(reads(ring, fill), "{ring:?} on the chosen day's {fill:?}");
    t.press(Key::ArrowRight);
    let (_, width, fill) = border(&t, "due.2026-12-16");
    assert!(width > 0.0);
    let chosen = border(&t, "due.2026-12-15");
    assert_ne!(fill, chosen.2, "focused, not chosen");
    assert_ne!(chosen.0, ring, "one day has a ring: this is the outline");
    assert!(chosen.1 > 0.0, "the chosen day keeps its outline");
}

/// The chosen day of a disabled calendar does not look live: its outline is
/// not the accent colour.
#[test]
fn a_disabled_calendars_chosen_day_is_outlined_in_grey() {
    let enabled = signal(true);
    let t = T::on(System::default(), move || {
        DatePicker::new(signal(date("2026-12-15")))
            .style(DatePickerStyle::Calendar)
            .enabled(move || enabled.get())
            .test_id("due")
            .into()
    });
    let mut t = t;
    let day = t.id("due.2026-12-15");
    let live = t.ui.widget(day).border_color;
    enabled.set(false);
    t.settle();
    let w = t.ui.widget(day);
    assert!(w.border_width > 0.0);
    assert_ne!(w.border_color, live);
}

/// A separator stands clear of both its neighbours, on Windows too, where a
/// label adds less to its text and draws it from the leading edge.
#[test]
fn a_separator_is_clear_of_the_parts_beside_it() {
    let width = |label: f32| {
        let t = T::on(
            System {
                label,
                ..System::default()
            },
            || TimePicker::new(signal(time("09:30:00"))).into(),
        );
        let colon = t.ui.widgets.iter().find(|(_, w)| w.text == ":").unwrap();
        (t.ui.absolute_frame(*colon.0).width, colon.1.align)
    };
    let (wide, natural) = width(4.0);
    let (narrow, centred) = width(2.0);
    assert_eq!(wide, narrow, "2pt on each side");
    assert_ne!(
        natural,
        crate::protocol::TextAlign::Center,
        "the label's own insets are even"
    );
    assert_eq!(centred, crate::protocol::TextAlign::Center);
}

/// The chosen day's outline is whole on Windows, where a label is a window
/// that covers what is under it: the number's stays inside.
#[test]
fn a_days_number_does_not_cover_its_outline() {
    let mut t = T::on(
        System {
            platform: Platform::Windows,
            ..System::default()
        },
        || {
            DatePicker::new(signal(date("2026-12-15")))
                .test_id("due")
                .into()
        },
    );
    t.click("due.open");
    let cell = t.id("due.2026-12-15");
    let day = t.ui.absolute_frame(cell);
    let outline = Theme::for_platform(Platform::Windows)
        .metrics
        .get(crate::theme::MetricToken::FocusRingWidth);
    let ring = t.ui.widget(cell).border_width;
    assert!(ring > outline, "a two-tone ring is wider: {ring}");
    let number =
        t.ui.widgets
            .iter()
            .find(|(_, w)| w.parent == NativeParent::SurfaceContent(cell));
    let number = t.ui.absolute_frame(*number.unwrap().0);
    assert!(
        number.x >= day.x + ring
            && number.x + number.width <= day.x + day.width - ring
            && number.y >= day.y + ring
            && number.y + number.height <= day.y + day.height - ring,
        "{number:?} in {day:?}"
    );
}

// ---- cost ------------------------------------------------------------------------------

#[test]
fn opening_the_calendar_makes_at_most_110_widgets() {
    for weeks in [false, true] {
        let (mut t, _) = due(move |p| p.week_numbers(weeks));
        let before = t.ui.widgets.len();
        t.click("due.open");
        let made = t.ui.widgets.len() - before;
        assert!(made <= 110, "{made} widgets, with week numbers: {weeks}");
    }
}

/// The batch `key` causes when the core handles it.
fn batch_of(t: &mut T, key: Key) -> Vec<Mutation> {
    let id = t.ui.focused().unwrap();
    let batch = t.ui.core().handle_event(Event::KeyDown {
        id,
        key,
        modifiers: Modifiers::NONE,
    });
    t.ui.apply_mutations(batch.clone());
    t.settle();
    batch
}

#[test]
fn moving_a_day_repaints_two_and_a_month_creates_nothing() {
    let (mut t, _) = due(|p| p);
    t.click("due.open");
    let batch = batch_of(&mut t, Key::ArrowRight);
    let touched: std::collections::BTreeSet<WidgetId> = batch
        .iter()
        .filter_map(|m| match m {
            Mutation::SetProp { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    let two = [t.id("due.2026-12-15"), t.id("due.2026-12-16")];
    assert_eq!(touched, two.into_iter().collect());
    for m in batch_of(&mut t, Key::PageDown) {
        assert!(
            matches!(
                m,
                Mutation::SetProp { .. } | Mutation::Focus { .. } | Mutation::Announce { .. }
            ),
            "{m:?}"
        );
    }
}

// ---- layout ------------------------------------------------------------------------------

/// The headless body font at 200%.
fn large() -> System {
    System {
        body: 2.0 * DefaultMetrics.body_font().size,
        ..System::default()
    }
}

#[test]
fn nothing_is_clipped_at_twice_the_text_size() {
    for width in [320.0, 700.0] {
        for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
            let system = System {
                platform,
                ..large()
            };
            *system.locale.borrow_mut() = us();
            let mut t = T::on(system, || {
                let v = signal(at("2026-09-30T22:45:00"));
                Column::new()
                    .padding(10.0)
                    .align(crate::style::Align::Stretch)
                    .child(
                        DateTimePicker::new(v)
                            .seconds(true)
                            .week_numbers(true)
                            .test_id("due"),
                    )
                    .into()
            });
            t.ui.resize(t.window, width, 700.0);
            for open in [false, true] {
                if open {
                    t.click("due.open");
                    assert!(t.open());
                }
                for (id, w) in &t.ui.widgets {
                    let f = t.ui.absolute_frame(*id);
                    if w.kind == WidgetKind::Label {
                        let style = TextStyle::new(w.font_size.unwrap_or(26.0));
                        let needs = crate::protocol::HeuristicMeasurer
                            .measure(&w.text, &style, None)
                            .width;
                        assert!(
                            f.width >= needs,
                            "{platform:?} at {width}: {:?} has {} of {needs}",
                            w.text,
                            f.width
                        );
                    }
                    assert!(
                        f.x >= -0.5 && f.x + f.width <= width + 0.5,
                        "{platform:?} at {width}: {f:?}"
                    );
                }
            }
        }
    }
}

/// A date field in a form row (#124) stays readable at 320 pt and 200%
/// text: every label whole, inside the window, and none over another.
#[test]
fn a_date_in_a_form_row_is_readable_when_narrow_and_large() {
    use crate::components::content::{Form, Section};
    use crate::theme::FormContext;
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        let system = System {
            platform,
            ..large()
        };
        *system.locale.borrow_mut() = us();
        let mount = |context: FormContext, width: f32| {
            let mut t = T::on(system.clone(), move || {
                let due = signal(date("2026-09-30"));
                let starts = signal(at("2026-09-30T22:45:00"));
                let form = Form::new().context(context).section(
                    Section::new("Task")
                        .row(Field::new("Due", move || {
                            DatePicker::new(due).test_id("due")
                        }))
                        .row(
                            Field::new("Starts", move || {
                                DateTimePicker::new(starts).test_id("starts")
                            })
                            .error("Choose a later time"),
                        ),
                );
                Column::new()
                    .padding(10.0)
                    .align(crate::style::Align::Stretch)
                    .child(form)
                    .into()
            });
            t.ui.resize(t.window, width, 700.0);
            t
        };
        let check = |t: &T, width: f32| {
            let labels: Vec<(String, crate::protocol::Rect)> =
                t.ui.widgets
                    .iter()
                    .filter(|(_, w)| w.kind == WidgetKind::Label && !w.hidden && !w.text.is_empty())
                    .map(|(id, w)| {
                        let f = t.ui.absolute_frame(*id);
                        let style = TextStyle::new(w.font_size.unwrap_or(26.0));
                        let fits = crate::protocol::HeuristicMeasurer
                            .measure(&w.text, &style, Some(f.width + 0.5))
                            .height
                            <= f.height + 0.5;
                        assert!(fits, "{platform:?} at {width}: {:?} in {f:?}", w.text);
                        assert!(
                            f.x >= -0.5 && f.x + f.width <= width + 0.5,
                            "{platform:?} at {width}: {:?} at {f:?}",
                            w.text
                        );
                        (w.text.clone(), f)
                    })
                    .collect();
            for (i, (a, f)) in labels.iter().enumerate() {
                for (b, g) in &labels[i + 1..] {
                    let over = f.x + f.width > g.x + 0.5
                        && g.x + g.width > f.x + 0.5
                        && f.y + f.height > g.y + 0.5
                        && g.y + g.height > f.y + 0.5;
                    assert!(
                        !over,
                        "{platform:?} at {width}: {a:?} {f:?} over {b:?} {g:?}"
                    );
                }
            }
        };
        let frames = |t: &T| {
            ["due", "due.year", "due.open", "starts", "starts.period"]
                .map(|id| t.ui.absolute_frame(t.id(id)))
        };
        for context in [FormContext::Page, FormContext::Dialog] {
            let mut swept = mount(context, 700.0);
            for width in [700.0, 520.0, 400.0, 320.0, 400.0, 700.0] {
                swept.ui.resize(swept.window, width, 700.0);
                check(&swept, width);
                assert_eq!(
                    frames(&swept),
                    frames(&mount(context, width)),
                    "{platform:?} {context:?} at {width}"
                );
            }
        }
    }
}

/// A form sized by its content asks for its picker's own width, as it does
/// for a text entry's (#125): the parts stay on one line in a dialog.
#[test]
fn a_dialog_is_wide_enough_for_its_picker() {
    use crate::components::content::Form;
    use crate::components::shell::{AlertAction, Dialog};
    use crate::theme::FormStyle;
    use crate::{Row, Text};
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        let system = System {
            platform,
            ..System::default()
        };
        *system.locale.borrow_mut() = us();
        let picker = || {
            let v = signal(at("2026-09-30T22:45:00"));
            DateTimePicker::new(v).seconds(true).test_id("due")
        };
        let mut alone = T::on(system.clone(), move || Row::new().child(picker()).into());
        alone.ui.resize(alone.window, 900.0, 600.0);
        let own = alone.ui.absolute_frame(alone.id("due"));
        for style in [FormStyle::Stacked, FormStyle::Columns] {
            let mut t = T::on(system.clone(), move || {
                Dialog::new("New", move || {
                    Form::new().style(style).field(Field::new("Due", picker))
                })
                .action(AlertAction::default("OK"))
                .show();
                Text::new("beneath").into()
            });
            t.ui.resize(t.window, 900.0, 600.0);
            let f = t.ui.absolute_frame(t.id("due"));
            assert!(
                f.width >= own.width - 1.0 && f.height <= own.height + 1.0,
                "{platform:?} {style:?}: {f:?}, alone {own:?}"
            );
        }
    }
}

#[test]
fn a_field_is_the_same_however_the_window_got_its_width() {
    let system = large();
    *system.locale.borrow_mut() = us();
    let mount = |width: f32| {
        let t = T::on(system.clone(), || {
            let v = signal(at("2026-09-30T22:45:00"));
            Column::new()
                .padding(10.0)
                .child(DateTimePicker::new(v).seconds(true).test_id("due"))
                .into()
        });
        let mut t = t;
        t.ui.resize(t.window, width, 700.0);
        t
    };
    let frames = |t: &T| {
        [
            "due",
            "due.month",
            "due.year",
            "due.hour",
            "due.period",
            "due.open",
        ]
        .map(|id| t.ui.absolute_frame(t.id(id)))
    };
    let mut swept = mount(700.0);
    let widths: Vec<f32> = (0..=20).map(|i| 700.0 - 20.0 * i as f32).collect();
    for width in widths.iter().chain(widths.iter().rev()) {
        swept.ui.resize(swept.window, *width, 700.0);
        assert_eq!(frames(&swept), frames(&mount(*width)), "at {width}");
    }
}

#[test]
fn a_calendar_is_the_same_size_in_every_month() {
    let (mut t, _) = due(|p| p.style(DatePickerStyle::Calendar));
    let size = |t: &T| t.ui.absolute_frame(t.id("due.calendar"));
    let first = size(&t);
    for _ in 0..12 {
        t.click("due.next");
        assert_eq!(size(&t), first);
    }
}

// ---- theming ---------------------------------------------------------------------------

#[test]
fn a_popped_up_calendar_has_the_pickers_theme() {
    let chosen = Rgba::new(200, 30, 90, 255);
    let mut t = T::new(move || {
        let due = signal(date("2026-12-15"));
        let mut theme = Theme::default();
        theme.colors.selected_background = chosen.into();
        ThemeScope::new(theme, DatePicker::new(due).test_id("due")).into()
    });
    t.click("due.open");
    assert_eq!(t.ui.widget(t.id("due.2026-12-15")).background, Some(chosen));
}

#[test]
fn a_field_in_error_paints_its_chrome() {
    const DANGER: Rgba = Rgba::new(200, 0, 0, 255);
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let mut t = T::new(move || {
        let due = signal(date("2026-12-15"));
        let wrong = signal(false);
        s.set(Some(wrong));
        let mut theme = Theme::default();
        theme.components.field_error.border = Some(DANGER.into());
        ThemeScope::new(
            theme,
            Field::new("Due", move || DatePicker::new(due).test_id("due"))
                .error_with(move || wrong.get().then(|| "Too late".to_owned())),
        )
        .into()
    });
    let border = |t: &T| t.ui.widget(t.id("due")).border_color;
    assert_ne!(border(&t), Some(DANGER));
    slot.get().unwrap().set(true);
    t.settle();
    assert_eq!(t.help("due"), "15 December 2026. Too late");
    assert_eq!(border(&t), Some(DANGER));
    // The focus ring goes over it.
    t.click("due.day");
    assert_ne!(border(&t), Some(DANGER));
}

#[test]
fn an_apps_focus_handle_reaches_the_first_segment_or_day() {
    for (style, first) in [
        (DatePickerStyle::Field, "due.year"),
        (DatePickerStyle::Calendar, "due.2026-12-15"),
    ] {
        let handle = FocusHandle::new();
        let h = handle.clone();
        let mut t = T::new(move || {
            let due = signal(date("2026-12-15"));
            let h2 = h.clone();
            Column::new()
                .child(
                    DatePicker::new(due)
                        .style(style)
                        .focus_handle(&h)
                        .test_id("due"),
                )
                .child(Button::new("Go").test_id("go").on_click(move || h2.focus()))
                .into()
        });
        t.ui.click("Go");
        t.settle();
        assert_eq!(t.focused(), first);
        // And autofocus.
        let t = T::new(move || {
            let due = signal(date("2026-12-15"));
            DatePicker::new(due)
                .style(style)
                .autofocus()
                .test_id("due")
                .into()
        });
        assert_eq!(t.focused(), first);
    }
}
