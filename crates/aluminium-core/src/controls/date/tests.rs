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
use crate::view::{Button, Column, FocusHandle, Text};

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
    /// How often the locale was read.
    reads: Rc<Cell<u32>>,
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
            reads: Rc::default(),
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
        self.reads.set(self.reads.get() + 1);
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

    /// Every text in the picker `id`, in reading order.
    fn reads(&self, id: &str) -> String {
        let group = self.ui.absolute_frame(self.id(id));
        let labels = self.ui.widgets.iter();
        let mut found: Vec<(f32, String)> = labels
            .filter(|(_, w)| w.kind == WidgetKind::Label)
            .map(|(id, w)| (self.ui.absolute_frame(*id), w.text.clone()))
            .filter(|(f, _)| f.y >= group.y && f.y < group.y + group.height)
            .map(|(f, text)| (f.x, text))
            .collect();
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        let texts: Vec<String> = found.into_iter().map(|f| f.1).collect();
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

    /// The value the group `id` says it has.
    fn value(&self, id: &str) -> String {
        self.ui.widget(self.id(id)).text.clone()
    }

    fn enabled(&self, id: &str) -> bool {
        self.ui.widget(self.id(id)).enabled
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
    // To assistive technology it is disabled, and its neighbour is not.
    assert!(!t.enabled("due.2026-12-19"));
    assert!(t.enabled("due.2026-12-18"));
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

/// With no day it can take within a year of today, an empty picker opens
/// its calendar with nothing chosen: the user finds one there.
#[test]
fn an_empty_picker_with_no_day_near_opens_its_calendar() {
    let far = "2027-12-23";
    let blocked = || {
        let today = date("2026-12-21");
        let days = (0..=366).filter_map(|n| today.add_days(n));
        DisabledDays::Dates(days.collect())
    };
    for (style, commit) in [
        (DatePickerStyle::Field, DateCommit::OnChange),
        (DatePickerStyle::Field, DateCommit::OnEnd),
        (DatePickerStyle::Calendar, DateCommit::OnChange),
        (DatePickerStyle::Calendar, DateCommit::OnEnd),
    ] {
        let told = Rc::new(Cell::new(0));
        let tell = told.clone();
        let (mut t, due) = optional(move |p| {
            let tell = tell.clone();
            p.style(style)
                .commit(commit)
                .from(date("2026-12-21"))
                .disabled_days(blocked())
                .on_change(move |_| tell.set(tell.get() + 1))
        });
        let case = format!("{style:?}, {commit:?}");
        t.click("due.empty");
        assert!(t.open(), "{case}");
        assert_eq!(due.get(), None);
        assert_eq!(t.focused(), "due.2026-12-21", "{case}");
        assert!(!t.selected("due.2026-12-21"), "nothing is chosen");
        // Escape leaves it as it was, on the button.
        t.press(Key::Escape);
        assert!(!t.open());
        assert_eq!(due.get(), None, "{case}");
        assert_eq!(t.focused(), "due.empty", "{case}");
        assert_eq!(told.get(), 0);
        t.click("due.empty");
        t.press_with(Key::PageDown, Modifiers::SHIFT);
        t.click("due.2027-12-22");
        assert_eq!(due.get(), None, "{case}");
        t.click(&format!("due.{far}"));
        assert_eq!(due.get(), Some(date(far)), "{case}");
        assert_eq!(told.get(), 1, "{case}");
        assert!(!t.has("due.empty"));
        let first = match style {
            DatePickerStyle::Calendar => format!("due.{far}"),
            _ => "due.year".to_owned(),
        };
        assert_eq!(t.focused(), first, "{case}");
        t.click_at(2.0, 2.0);
        assert_eq!(told.get(), 1, "{case}");
    }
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

/// What the user can no longer see or use takes no choice, whatever around
/// the picker was hidden, disabled or removed.
#[test]
fn a_calendar_closes_with_whatever_holds_its_picker() {
    use crate::components::content::{Form, Section};
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Off {
        Hidden,
        Disabled,
        Removed,
    }
    for off in [Off::Hidden, Off::Disabled, Off::Removed] {
        for commit in [DateCommit::OnChange, DateCommit::OnEnd] {
            let slot = Rc::new(Cell::new(None));
            let s = slot.clone();
            let mut t = T::new(move || {
                let due = signal(date("2026-12-15"));
                let on = signal(true);
                s.set(Some((due, on)));
                let picker = move || {
                    DatePicker::new(due)
                        .commit(commit)
                        .closes_on_choice(false)
                        .test_id("due")
                };
                let held: View = match off {
                    Off::Hidden => Column::new()
                        .hidden(move || !on.get())
                        .child(Column::new().child(picker()))
                        .into(),
                    Off::Disabled => Form::new()
                        .section(Section::new("").enabled(on).row(Field::new("Due", picker)))
                        .into(),
                    Off::Removed => crate::view::show(
                        move || on.get(),
                        move || Column::new().child(picker()).into(),
                    ),
                };
                Column::new()
                    .padding(20.0)
                    .child(Button::new("Before").test_id("before"))
                    .child(held)
                    .into()
            });
            let (due, on): (Signal<Date>, Signal<bool>) = slot.get().unwrap();
            t.ui.resize(t.window, 600.0, 600.0);
            t.click("due.day");
            t.type_keys("17");
            t.click("due.open");
            t.press(Key::ArrowRight);
            if commit == DateCommit::OnEnd {
                // Chosen, and not written yet.
                t.press(Key::Enter);
            }
            let kept = due.get();
            let (x, y) = t.centre("due.2026-12-22");
            on.set(false);
            t.settle();
            assert!(!t.open(), "{off:?}, {commit:?}");
            t.click_at(x, y);
            assert_eq!(due.get(), kept, "{off:?}, {commit:?}");
            assert!(t.ui.focused().is_none_or(|id| !t.ui.is_hidden(id)));
            on.set(true);
            t.settle();
            t.click("before");
            assert_eq!(due.get(), kept, "{off:?}, {commit:?}");
            assert_eq!(t.value("due"), CalendarLocale::default().long_date(kept));
        }
    }
}

/// The app answers the value that opening the calendar settles by taking
/// the picker away in one of three ways: what the opening queued finds
/// nothing, and does nothing.
#[test]
fn an_app_can_take_the_picker_away_as_its_calendar_opens() {
    for way in 0..3 {
        let mut t = T::new(move || {
            let due = signal(date("2026-12-15"));
            let on = signal(true);
            let picker = move || -> View {
                let p = DatePicker::new(due)
                    .until(date("2026-12-16"))
                    .on_change(move |at| {
                        if at == Some(date("2026-12-16")) {
                            on.set(false);
                        }
                    })
                    .test_id("due");
                match way {
                    0 => p.enabled(on).into(),
                    1 => p.hidden(move || !on.get()).into(),
                    _ => p.into(),
                }
            };
            Column::new()
                .padding(20.0)
                .child(Text::dynamic(move || due.get().to_string()))
                .child(crate::view::show(move || way < 2 || on.get(), picker))
                .into()
        });
        t.click("due.day");
        t.type_keys("18");
        t.press_with(Key::ArrowDown, Modifiers::ALT);
        assert!(!t.open(), "{way}");
        assert!(t.ui.texts().contains(&"2026-12-16".to_owned()), "{way}");
    }
}

/// A value the user chose while it was allowed, and that is not by the time
/// it would be written, is dropped: the app keeps the one it has, and none
/// near it is chosen for the user.
#[test]
fn a_choice_that_is_no_longer_allowed_is_dropped() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Forbid {
        /// The last day is before it.
        Until,
        /// It is unavailable.
        Day,
    }
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum End {
        Escape,
        Outside,
        Return,
        TabAway,
    }
    for forbid in [Forbid::Until, Forbid::Day] {
        for chosen in [false, true] {
            for end in [End::Escape, End::Outside, End::Return, End::TabAway] {
                let slot = Rc::new(Cell::new(None));
                let s = slot.clone();
                let told = Rc::new(Cell::new(0));
                let tell = told.clone();
                let (mut t, due) = due(move |p| {
                    let late = signal(false);
                    s.set(Some(late));
                    let tell = tell.clone();
                    p.commit(DateCommit::OnEnd)
                        .closes_on_choice(false)
                        .on_change(move |_| tell.set(tell.get() + 1))
                        .until(move || match late.get() && forbid == Forbid::Until {
                            true => date("2026-12-16"),
                            false => date("2026-12-31"),
                        })
                        .disabled_days(move || match late.get() && forbid == Forbid::Day {
                            true => DisabledDays::Dates(vec![date("2026-12-18")]),
                            false => DisabledDays::default(),
                        })
                });
                let late: Signal<bool> = slot.get().unwrap();
                let popup = matches!(end, End::Escape | End::Outside);
                t.click("due.day");
                if chosen && popup {
                    t.click("due.open");
                    t.click("due.2026-12-18");
                } else {
                    t.type_keys("18");
                    if popup {
                        t.press_with(Key::ArrowDown, Modifiers::ALT);
                    }
                }
                assert_eq!(t.open(), popup);
                late.set(true);
                t.settle();
                match end {
                    End::Escape => t.press(Key::Escape),
                    End::Outside => t.click_at(2.0, 2.0),
                    End::Return => t.press(Key::Enter),
                    End::TabAway => t.click("after"),
                }
                let case = format!("{forbid:?}, chosen {chosen}, {end:?}");
                assert!(!t.open(), "{case}");
                assert_eq!(due.get(), date("2026-12-15"), "{case}");
                assert_eq!(t.field("due"), "2026 12 15", "{case}");
                assert_eq!(told.get(), 0, "{case}");
            }
        }
    }
}

/// The focus goes back to the part it came from by what it is, not by the
/// widget: another locale builds the segments again.
#[test]
fn the_focus_returns_to_its_part_in_another_locale() {
    let system = System::default();
    *system.locale.borrow_mut() = us();
    let change = |t: &mut T, to: CalendarLocale| {
        *system.locale.borrow_mut() = to;
        t.ui.deliver(Event::EnvironmentChanged(Environment::default()));
        t.settle();
    };
    let (mut t, due) = due_on(system.clone(), |p| p);
    t.click("due.month");
    t.press_with(Key::ArrowDown, Modifiers::ALT);
    change(&mut t, german());
    t.press(Key::Escape);
    assert_eq!(t.focused(), "due.month");
    t.press(Key::ArrowDown);
    assert_eq!(due.get(), date("2026-11-15"));
    // The button is built again too.
    t.click("due.open");
    change(&mut t, us());
    t.press(Key::Escape);
    assert_eq!(t.focused(), "due.open");
    // A part the new locale does not have: the first it does.
    let v = Rc::new(Cell::new(None));
    let s = v.clone();
    let mut t = T::on(system.clone(), move || {
        let at = signal(at("2026-12-15T21:30:00"));
        s.set(Some(at));
        DateTimePicker::new(at).test_id("due").into()
    });
    t.click("due.period");
    t.press_with(Key::ArrowDown, Modifiers::ALT);
    change(&mut t, german());
    t.press(Key::Escape);
    assert_eq!(t.focused(), "due.day");
}

/// Any date the type holds can be shown, stepped and left for one there is.
#[test]
fn an_app_can_set_the_first_and_last_dates_there_are() {
    for (year, nearest, day) in [
        (i32::MAX, "9999", "9999-12-31"),
        (i32::MIN, "0001", "0001-01-01"),
    ] {
        for (key, part) in [
            (Key::ArrowUp, "due.year"),
            (Key::ArrowDown, "due.year"),
            (Key::ArrowUp, "due.day"),
        ] {
            let (mut t, due) = due(|p| p);
            due.set(Date::new(year, 1, 1).unwrap());
            t.settle();
            t.click(part);
            t.press(key);
            if part == "due.year" {
                assert_eq!(t.shows("due.year"), nearest);
                assert_eq!(due.get().to_string(), format!("{nearest}-01-01"));
            }
        }
        // In the calendar any key goes to the nearest day it has.
        for key in [Key::ArrowLeft, Key::ArrowRight, Key::PageUp, Key::PageDown] {
            let (mut t, due) = due(|p| p.week_numbers(true));
            due.set(Date::new(year, 1, 1).unwrap());
            t.settle();
            t.click("due.open");
            t.press(key);
            assert_eq!(t.focused(), format!("due.{day}"));
            t.press(Key::Enter);
            assert_eq!(due.get(), date(day));
        }
    }
}

/// A user's own format, whichever way it puts the parts: what is typed in
/// the order shown is the date shown.
#[test]
fn typing_follows_the_systems_whole_pattern() {
    for (pattern, typed, texts) in [
        ("yyyy/dd/MM", "20260603", "2026 / 06 / 03"),
        ("dd-yyyy-MM", "06202603", "06 - 2026 - 03"),
        ("MM.yyyy.dd", "03202606", "03 . 2026 . 06"),
        ("y年M月d日", "20260306", "2026 年 03 月 06 日"),
    ] {
        let system = System::default();
        let locale = CalendarLocale::default().with_short_date(pattern);
        *system.locale.borrow_mut() = locale;
        let (mut t, due) = due_on(system, |p| p);
        let first = match pattern.as_bytes()[0] {
            b'y' => "due.year",
            b'd' => "due.day",
            _ => "due.month",
        };
        t.click(first);
        t.type_keys(typed);
        t.press(Key::Enter);
        assert_eq!(due.get(), date("2026-03-06"), "{pattern}");
        assert_eq!(t.reads("due"), texts, "{pattern}");
    }
    for (pattern, typed, texts) in [
        ("a h.mm", "p0215", "PM 02 . 15"),
        ("h:mm a", "0215p", "02 : 15 PM"),
        ("HH 'h' mm", "1415", "14 h 15"),
    ] {
        let system = System::default();
        *system.locale.borrow_mut() = CalendarLocale::default().with_time(pattern);
        let slot = Rc::new(Cell::new(None));
        let s = slot.clone();
        let mut t = T::on(system, move || {
            let v = signal(time("09:30:00"));
            s.set(Some(v));
            TimePicker::new(v).test_id("at").into()
        });
        t.click(if typed.starts_with('p') {
            "at.period"
        } else {
            "at.hour"
        });
        for c in typed.chars() {
            t.press(Key::Character(c));
            if c == 'p' {
                t.press(Key::ArrowRight);
            }
        }
        t.press(Key::Enter);
        let v: Signal<Time> = slot.get().unwrap();
        assert_eq!(v.get(), time("14:15:00"), "{pattern}");
        assert_eq!(t.reads("at"), texts, "{pattern}");
    }
}

/// A pattern whose quote never ends cannot be read: the locale's own
/// order stands, never a guess at the user's. Two quotes in quotes are
/// one, written as it is.
#[test]
fn a_pattern_with_an_open_quote_leaves_the_locales_own() {
    let system = System::default();
    *system.locale.borrow_mut() = CalendarLocale::default()
        .with_short_date("dd.MM.yyyy")
        .with_short_date("MM/dd/yyyy'broken");
    let (mut t, due) = due_on(system, |p| p);
    t.click("due.day");
    t.type_keys("06032026");
    t.press(Key::Enter);
    assert_eq!(due.get(), date("2026-03-06"));
    assert_eq!(t.reads("due"), "06 . 03 . 2026");

    let system = System::default();
    *system.locale.borrow_mut() = CalendarLocale::default()
        .with_time("HH:mm")
        .with_time("HH 'o''clock' mm");
    let mut t = T::on(system, move || {
        TimePicker::new(signal(time("14:15:00")))
            .test_id("at")
            .into()
    });
    assert_eq!(t.reads("at"), "14 o'clock 15");
    t.settle();
}

/// Today moves on at midnight, in an open calendar too.
#[test]
fn today_is_the_day_it_is_now() {
    let system = System::default();
    let now = system.now.clone();
    let (mut t, due) = due_on(system, |p| p);
    due.set(date("2026-12-21"));
    t.settle();
    t.click("due.open");
    assert_eq!(t.help("due.2026-12-21"), "Today");
    now.set(at("2026-12-22T00:00:01"));
    t.press(Key::ArrowRight);
    assert_eq!(t.help("due.2026-12-22"), "Today");
    assert_eq!(t.help("due.2026-12-21"), "");
    now.set(at("2026-12-23T00:00:01"));
    t.ui.hover(t.id("due.2026-12-26"), true);
    t.settle();
    assert_eq!(
        t.help("due.2026-12-23"),
        "Today",
        "and as the pointer moves"
    );
}

/// An open calendar left alone moves Today at midnight by the core's
/// clock, with no key or pointer; its timer goes with it.
#[test]
fn today_moves_at_midnight_in_an_idle_calendar() {
    let system = System::default();
    let now = system.now.clone();
    let (mut t, due) = due_on(system, |p| p);
    due.set(date("2026-12-21"));
    t.settle();
    t.click("due.open");
    assert_eq!(t.help("due.2026-12-21"), "Today");
    // The midnight timer is background work: the app is idle at once, and
    // waiting for idle does not run the clock to it.
    assert!(t.ui.has_timers());
    assert!(!t.ui.has_foreground_timers());
    assert_eq!(
        t.ui.run_until_idle(Duration::from_secs(2 * 24 * 3600)),
        Ok(Duration::ZERO)
    );
    // 10:30 to midnight, on the core's timers.
    let due_in = t.ui.next_timer_due().expect("a timer for midnight");
    assert_eq!(due_in, 13 * 3600 * 1000 + 30 * 60 * 1000);
    now.set(at("2026-12-22T00:00:00"));
    t.ui.advance_timers(due_in);
    t.ui.flush();
    assert_eq!(t.help("due.2026-12-22"), "Today");
    assert_eq!(t.help("due.2026-12-21"), "");
    // The next is a day on.
    assert_eq!(t.ui.next_timer_due(), Some(24 * 3600 * 1000));
    t.press(Key::Escape);
    t.settle();
    assert!(
        t.ui.next_timer_due().is_none_or(|ms| ms < 60_000),
        "no timer for midnight once it is closed"
    );
}

/// The clock set, or the time zone changed, while a calendar is open: Today
/// is the new day at once and the next midnight another; the date chosen is
/// the same.
#[test]
fn today_follows_a_clock_that_was_set() {
    let system = System::default();
    let now = system.now.clone();
    let (mut t, due) = due_on(system, |p| p);
    due.set(date("2026-12-21"));
    t.settle();
    t.click("due.open");
    assert_eq!(t.help("due.2026-12-21"), "Today");
    now.set(at("2026-12-22T01:00:00"));
    t.ui.deliver(Event::EnvironmentChanged(Environment::default()));
    t.settle();
    assert_eq!(t.help("due.2026-12-22"), "Today");
    assert_eq!(t.help("due.2026-12-21"), "");
    assert_eq!(due.get(), date("2026-12-21"));
    assert_eq!(t.ui.next_timer_due(), Some(23 * 3600 * 1000));
}

/// While the user asks for more contrast, a day that cannot be chosen is
/// struck out: its colour is not all that says so.
#[test]
fn an_unavailable_day_is_struck_out_in_high_contrast() {
    let (mut t, _) = due(|p| p.until(date("2026-12-20")));
    t.click("due.open");
    let struck = |t: &T, id: &str| {
        let day = t.id(id);
        let inside = t.ui.native_children(NativeParent::SurfaceContent(day));
        let line = inside
            .iter()
            .find(|c| t.ui.widget(**c).kind == WidgetKind::Surface);
        line.filter(|c| !t.ui.is_hidden(**c)).copied()
    };
    assert_eq!(struck(&t, "due.2026-12-21"), None);
    let days = t.days();
    t.ui.set_environment(Environment {
        increase_contrast: true,
        ..Environment::default()
    });
    t.settle();
    assert_eq!(t.days(), days, "the same widgets");
    assert_eq!(struck(&t, "due.2026-12-20"), None);
    let line = struck(&t, "due.2026-12-21").expect("a line");
    let (day, number) = (t.id("due.2026-12-21"), {
        let day = t.id("due.2026-12-21");
        t.ui.native_children(NativeParent::SurfaceContent(day))[0]
    });
    let (f, d) = (t.ui.absolute_frame(line), t.ui.absolute_frame(day));
    let middle = |f: crate::protocol::Rect| (f.x + f.width / 2.0, f.y + f.height / 2.0);
    let ((x, y), (dx, dy)) = (middle(f), middle(d));
    assert!(
        (x - dx).abs() <= 1.0 && (y - dy).abs() <= 1.0,
        "{f:?} in {d:?}"
    );
    assert!(f.width >= d.width / 3.0 && f.height >= 1.0);
    assert_eq!(
        t.ui.widget(line).background,
        t.ui.widget(number).text_color,
        "in the number's own colour"
    );
    // Another month, and back to less.
    t.press(Key::PageUp);
    assert_eq!(struck(&t, "due.2026-11-21"), None);
    t.ui.set_environment(Environment::default());
    t.settle();
    t.press(Key::PageDown);
    assert_eq!(struck(&t, "due.2026-12-21"), None);
}

/// The locale is read while a picker that follows it is mounted, and not
/// otherwise.
#[test]
fn the_locale_is_read_only_for_a_mounted_picker() {
    let system = System::default();
    let reads = system.reads.clone();
    let report = |t: &mut T| {
        t.ui.deliver(Event::EnvironmentChanged(Environment::default()));
        t.settle();
    };
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let mut t = T::on(system.clone(), move || {
        let shown = signal(false);
        s.set(Some(shown));
        let due = signal(date("2026-12-15"));
        Column::new()
            .child(DatePicker::new(due).locale(us()).test_id("own"))
            .child(crate::view::show(
                move || shown.get(),
                move || DatePicker::new(due).test_id("due").into(),
            ))
            .into()
    });
    let shown: Signal<bool> = slot.get().unwrap();
    report(&mut t);
    assert_eq!(reads.get(), 0);
    shown.set(true);
    t.settle();
    assert_eq!(reads.get(), 1);
    report(&mut t);
    assert_eq!(reads.get(), 2);
    shown.set(false);
    t.settle();
    report(&mut t);
    assert_eq!(reads.get(), 2);
    // Read again when one is mounted again.
    *system.locale.borrow_mut() = german();
    shown.set(true);
    t.settle();
    assert_eq!(t.field("due"), "15 12 2026");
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
    assert_eq!(t.help("due"), "When it is needed");
    assert_eq!(t.value("due"), "15 December 2026");
    let tree = t.ui.a11y_tree();
    for line in [
        r#"group "Due" id="due" value="15 December 2026" help="When it is needed""#,
        r#"spin-button "Year" id="due.year" value=2026"#,
        r#"spin-button "Month" id="due.month" value=12 value-text="December""#,
        r#"spin-button "Day" id="due.day" value=15"#,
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

/// The backends of Windows and GNOME ring the focused day themselves: the
/// day's own border is the one it has without the focus. A click on the day
/// that is chosen already changes nothing there. A theme's border for the
/// focused day is drawn on every platform.
#[test]
fn a_day_has_a_focus_ring_of_its_own_only_where_the_backend_draws_none() {
    use crate::theme::{ColorToken, StateStyle};
    for platform in [Platform::Windows, Platform::Linux, Platform::MacOS] {
        for authored in [false, true] {
            let what = format!("{platform:?}, a border of the theme's: {authored}");
            let system = System {
                platform,
                ..System::default()
            };
            let mut t = T::on(system, move || -> View {
                ThemeScope::modify_with(
                    move |t| {
                        if authored {
                            let day = &mut t.components.calendar_day;
                            day.focused = StateStyle::default()
                                .border(ColorToken::Label, crate::theme::Length::Points(5.0));
                        }
                    },
                    || -> View {
                        DatePicker::new(signal(date("2026-12-15")))
                            .style(DatePickerStyle::Calendar)
                            .test_id("due")
                            .into()
                    },
                )
                .into()
            });
            let border = |t: &T, day: &str| {
                let w = t.ui.widget(t.id(day));
                (w.border_width, w.border_color.filter(|c| c.a > 0))
            };
            let chosen = border(&t, "due.2026-12-15");
            let plain = border(&t, "due.2026-12-16");
            t.click("due.2026-12-15");
            assert_eq!(t.focused(), "due.2026-12-15", "{what}");
            let clicked = border(&t, "due.2026-12-15");
            t.press(Key::ArrowRight);
            assert_eq!(t.focused(), "due.2026-12-16", "{what}");
            assert_eq!(border(&t, "due.2026-12-15"), chosen, "{what}: left");
            let moved = border(&t, "due.2026-12-16");
            if authored {
                assert_eq!((clicked.0, moved.0), (5.0, 5.0), "{what}");
                assert_eq!(clicked.1, moved.1, "{what}");
            } else if platform == Platform::MacOS {
                assert_ne!((clicked, moved), (chosen, plain), "{what}");
                assert_ne!(clicked, chosen, "{what}");
                assert_eq!(moved.0, 3.0, "{what}");
            } else {
                assert_eq!((clicked, moved), (chosen, plain), "{what}");
            }
        }
    }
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
    // The outline, and the two lines of the ring Win32 draws over it.
    let theme = Theme::for_platform(Platform::Windows);
    let ring = crate::theme::FocusRingBands::within(&theme.metrics).depth();
    assert!(ring > t.ui.widget(cell).border_width);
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

/// A calendar higher than its window stays inside it: the keyboard's day,
/// and each part the focus goes to, is scrolled into view, and a press
/// scrolls nothing under the pointer.
#[test]
fn a_calendar_too_high_for_the_window_scrolls() {
    for (width, height) in [(500.0, 320.0), (320.0, 320.0)] {
        let size = format!("{width} x {height}");
        let mut t = T::on(large(), || {
            let v = signal(date("2026-12-31"));
            Column::new()
                .padding(10.0)
                .child(DatePicker::new(v).test_id("due"))
                .into()
        });
        t.ui.resize(t.window, width, height);
        t.settle();
        t.click("due.open");
        assert!(t.open());
        let mut scrolls = t.ui.widgets.iter();
        let scroll = scrolls.find(|(_, w)| w.kind == WidgetKind::Scroll);
        let scroll = *scroll.expect("the flyout's scroll view").0;
        let view = t.ui.absolute_frame(scroll);
        assert!(
            view.x >= 0.0
                && view.x + view.width <= width
                && view.y >= 0.0
                && view.y + view.height <= height,
            "{size}: {view:?}"
        );
        let shows = |t: &T, id: &str| {
            let f = t.ui.absolute_frame(t.id(id));
            f.y >= view.y - 0.1 && f.y + f.height <= view.y + view.height + 0.1
        };
        assert!(shows(&t, "due.2026-12-31"), "{size}: the cursor's day");
        assert!(!shows(&t, "due.next"), "{size}: there is more");
        t.press(Key::Tab);
        assert!(shows(&t, "due.previous"), "{size}");
        t.press_with(Key::Tab, Modifiers::SHIFT);
        assert!(shows(&t, "due.2026-12-31"), "{size}");
        for _ in 0..4 {
            t.press(Key::ArrowUp);
        }
        assert!(shows(&t, "due.2026-12-03"), "{size}");

        // A day partly out of view, pressed where it shows.
        t.press(Key::Tab);
        let cut = t.ui.absolute_frame(t.id("due.2026-12-03"));
        let at = t.ui.scroll_offset(scroll).1 + (cut.y - view.y) + cut.height / 2.0;
        t.ui.scroll_to(scroll, 0.0, at);
        let before = t.ui.scroll_offset(scroll);
        let day = t.id("due.2026-12-03");
        let f = t.ui.absolute_frame(day);
        assert!(f.y < view.y && f.y + f.height > view.y, "{size}: {f:?}");
        let (x, y) = (f.x + f.width / 2.0, f.y + f.height - 2.0);
        t.ui.pointer_down(t.window, x, y, PointerButton::Primary);
        t.ui.focus(day);
        t.settle();
        assert_eq!(t.ui.scroll_offset(scroll), before, "{size}");
        t.ui.pointer_up(t.window, x, y, PointerButton::Primary);
        t.settle();
        assert!(!t.open(), "{size}: the day under the pointer is chosen");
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
    assert_eq!(t.help("due"), "Too late");
    assert_eq!(t.value("due"), "15 December 2026");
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

/// Picker fields in one form, in two side by side and in a dialog: every
/// part's place is the one a window opened at that width gives it, and is
/// in the window, whichever widths came before.
#[test]
fn a_picker_in_a_form_is_the_same_however_the_window_got_its_width_on_macos() {
    form_sweep(Platform::MacOS);
}

#[test]
fn a_picker_in_a_form_is_the_same_however_the_window_got_its_width_on_windows() {
    form_sweep(Platform::Windows);
}

#[test]
fn a_picker_in_a_form_is_the_same_however_the_window_got_its_width_on_linux() {
    form_sweep(Platform::Linux);
}

fn form_sweep(platform: Platform) {
    use crate::components::content::{Form, Section};
    use crate::components::shell::{AlertAction, Dialog};
    use crate::theme::FormStyle;
    use crate::view::Row;
    const PARTS: [&str; 10] = [
        "", ".year", ".month", ".day", ".hour", ".minute", ".second", ".period", ".clear", ".open",
    ];
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Case {
        One(FormStyle),
        Two(FormStyle, FormStyle),
        Dialog(FormStyle),
    }
    fn form(style: FormStyle, id: &'static str) -> Form {
        let v = signal(at("2026-09-30T22:45:00"));
        let field = Field::new("Starts", move || {
            DateTimePicker::new(v).seconds(true).test_id(id)
        });
        Form::new()
            .style(style)
            .section(Section::new("When").row(field))
    }
    fn grows(form: Form) -> Column {
        Column::new()
            .align(crate::style::Align::Stretch)
            .grow()
            .child(form)
    }
    use FormStyle::{Columns, Grouped, Stacked};
    let cases = [
        Case::One(Grouped),
        Case::One(Columns),
        Case::One(Stacked),
        Case::Two(Columns, Stacked),
        Case::Two(Grouped, Columns),
        Case::Two(Stacked, Grouped),
        Case::Dialog(Grouped),
        Case::Dialog(Columns),
        Case::Dialog(Stacked),
    ];
    let mut bad = Vec::new();
    for large_text in [false, true] {
        let system = System {
            platform,
            label: if platform == Platform::Windows {
                2.0
            } else {
                4.0
            },
            ..if large_text {
                large()
            } else {
                System::default()
            }
        };
        *system.locale.borrow_mut() = us();
        for case in cases {
            let mount = |width: f32| {
                let mut t = T::on(system.clone(), move || {
                    let row = match case {
                        Case::One(style) => Row::new().child(grows(form(style, "a"))),
                        Case::Two(a, b) => Row::new()
                            .child(grows(form(a, "a")))
                            .child(grows(form(b, "b"))),
                        Case::Dialog(style) => {
                            Dialog::new("New", move || form(style, "a"))
                                .action(AlertAction::default("OK"))
                                .show();
                            Row::new()
                        }
                    };
                    Column::new()
                        .align(crate::style::Align::Stretch)
                        .child(row)
                        .into()
                });
                t.ui.resize(t.window, width, 700.0);
                t
            };
            let ids: &[&str] = match case {
                Case::Two(..) => &["a", "b"],
                _ => &["a"],
            };
            let frames = |t: &T| -> Vec<(String, crate::protocol::Rect)> {
                let ids = ids.iter().flat_map(|id| PARTS.map(|p| format!("{id}{p}")));
                ids.filter(|id| t.has(id))
                    .map(|id| {
                        let frame = t.ui.absolute_frame(t.id(&id));
                        (id, frame)
                    })
                    .collect()
            };
            let least = match case {
                Case::Two(..) => 640,
                _ => 320,
            };
            let down: Vec<i32> = (0..)
                .map(|i| 1300 - 70 * i)
                .take_while(|w| *w > least)
                .collect();
            let mut swept = mount(1300.0);
            let widths = down
                .iter()
                .chain([&least])
                .chain(down.iter().rev())
                .chain([&least]);
            for width in widths {
                let w = *width as f32;
                swept.ui.resize(swept.window, w, 700.0);
                let (now, fresh) = (frames(&swept), frames(&mount(w)));
                let at = format!("{platform:?} large={large_text} {case:?} {width}");
                if now != fresh {
                    let first = now.iter().zip(&fresh).find(|(a, b)| a != b);
                    bad.push(format!("HISTORY {at}: {first:?}"));
                }
                if let Some(out) = fresh
                    .iter()
                    .find(|(_, f)| f.x < -0.5 || f.x + f.width > w + 0.5)
                {
                    bad.push(format!("OUTSIDE {at}: {out:?}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}:\n{}", bad.len(), bad.join("\n"));
}

/// A form knows a picker by its own mark: another control drawn on a
/// surface is no entry to stretch, and keeps its own width in every
/// presenter.
#[test]
fn only_a_picker_is_a_pickers_field_to_a_form() {
    use crate::components::content::Form;
    use crate::controls::Segmented;
    use crate::theme::FormStyle;
    let width = |form: bool, style: FormStyle| {
        let mut t = T::new(move || {
            // Declared as a control drawn on a surface, as a drawn
            // control dispatched at mount would be.
            let segmented = || View {
                place: None,
                node: crate::view::ViewNode::Scoped(crate::view::ScopedView {
                    told: None,
                    shape: crate::view::ViewShape::Unknown,
                    scope: None,
                    control: Some((
                        crate::view::ScopedControl::Kind(crate::view::ElementKind::Surface),
                        crate::view::GivenWidth::App(crate::style::Dim::Auto),
                    )),
                    build: Box::new(|| Segmented::new(["List", "Grid"]).test_id("mode").into()),
                    inline: None,
                }),
            };
            let view: View = match form {
                true => Form::new()
                    .style(style)
                    .field(Field::new("Mode", segmented))
                    .into(),
                false => crate::view::Row::new().child(segmented()).into(),
            };
            Column::new()
                .align(crate::style::Align::Stretch)
                .child(view)
                .into()
        });
        t.ui.resize(t.window, 900.0, 600.0);
        t.ui.absolute_frame(t.id("mode")).width
    };
    let own = width(false, FormStyle::Grouped);
    for style in [FormStyle::Grouped, FormStyle::Columns, FormStyle::Stacked] {
        assert_eq!(width(true, style), own, "{style:?}");
    }
}

/// What each widget in a surface looks like: its border and its fill.
fn looks(t: &T) -> Vec<(WidgetId, Option<Rgba>, f32, Option<Rgba>)> {
    let widgets = t.ui.widgets.iter();
    let mut looks: Vec<_> = widgets
        .map(|(id, w)| (*id, w.border_color, w.border_width, w.background))
        .collect();
    looks.sort_by_key(|look| look.0);
    looks
}

/// A rebuild around a picker that keeps the focused widget keeps the ring
/// where it was, and the keyboard goes on from there.
#[test]
fn a_rebuild_keeps_the_ring_and_the_keyboards_place() {
    use crate::view::Dyn;
    use DatePickerStyle::{Calendar, Field};
    // (the style, what has the focus, a key, the date or the focus then)
    for (style, part, key, date_then, focus_then) in [
        (Field, "day", Key::ArrowUp, "2026-12-16", "day"),
        (Field, "month", Key::ArrowDown, "2026-11-15", "month"),
        (Field, "year", Key::ArrowUp, "2027-12-15", "year"),
        (Field, "open", Key::Tab, "2026-12-15", ""),
        (
            Calendar,
            "2026-12-15",
            Key::ArrowRight,
            "2026-12-15",
            "2026-12-16",
        ),
        // Not the chosen day: the keyboard had gone on.
        (
            Calendar,
            "2026-12-16",
            Key::ArrowRight,
            "2026-12-15",
            "2026-12-17",
        ),
    ] {
        let what = part;
        let tick = Rc::new(Cell::new(None));
        let (to, due) = (tick.clone(), Rc::new(Cell::new(None)));
        let set = due.clone();
        let mut t = T::new(move || {
            let (n, value) = (signal(0), signal(date("2026-12-15")));
            to.set(Some(n));
            set.set(Some(value));
            Dyn::new(move || {
                let _ = n.get();
                Column::new()
                    .child(DatePicker::new(value).style(style).test_id("due"))
                    .child(Button::new("After"))
                    .into()
            })
            .into()
        });
        let rest = looks(&t);
        if style == Calendar {
            t.ui.focus(t.id("due.2026-12-15"));
            t.settle();
            if part != "2026-12-15" {
                t.press(Key::ArrowRight);
            }
        } else {
            t.ui.focus(t.id(&format!("due.{part}")));
            t.settle();
        }
        let id = t.id(&format!("due.{part}"));
        assert_eq!(t.ui.focused(), Some(id), "{what}");
        let ring = looks(&t);
        assert_ne!(ring, rest, "{what}: the focus shows");
        tick.get().unwrap().update(|n| *n += 1);
        t.settle();
        assert_eq!(t.ui.focused(), Some(id), "{what}: the widget is kept");
        assert_eq!(t.id(&format!("due.{part}")), id, "{what}");
        assert_eq!(looks(&t), ring, "{what}: the ring stays");
        t.press(key);
        assert_eq!(due.get().unwrap().get(), date(date_then), "{what}");
        if focus_then.is_empty() {
            assert_eq!(looks(&t), rest, "{what}: the ring goes");
        } else {
            let to = t.id(&format!("due.{focus_then}"));
            assert_eq!(t.ui.focused(), Some(to), "{what}");
        }
    }
}

/// A picker, and signals for a rebuild around it, its value, its last
/// moment and whether it has seconds.
struct Rebuilt {
    t: T,
    n: Signal<u32>,
    value: Signal<DateTime>,
    max: Signal<DateTime>,
    seconds: Signal<bool>,
    told: Rc<RefCell<Vec<DateTime>>>,
}

impl Rebuilt {
    /// With `reads` the app's build reads the value: each change rebuilds.
    fn new(value: &str, style: DatePickerStyle, commit: DateCommit, reads: bool) -> Self {
        let slot = Rc::new(Cell::new(None));
        let told = Rc::new(RefCell::new(Vec::new()));
        let (to, log, first) = (slot.clone(), told.clone(), at(value));
        let mut t = T::new(move || {
            let (n, value) = (signal(0), signal(first));
            let (max, seconds) = (signal(at("9000-01-01T00:00:00")), signal(false));
            to.set(Some((n, value, max, seconds)));
            let log = log.clone();
            crate::view::Dyn::new(move || {
                let _ = n.get();
                if reads {
                    let _ = value.get();
                }
                let log = log.clone();
                let picker = DateTimePicker::new(value)
                    .style(style)
                    .commit(commit)
                    .until(max)
                    .seconds(seconds.get())
                    .on_change(move |at| log.borrow_mut().push(at))
                    .test_id("due");
                Column::new()
                    .child(picker)
                    .child(Button::new("After").test_id("after"))
                    .into()
            })
            .into()
        });
        t.settle();
        let (n, value, max, seconds) = slot.get().unwrap();
        Rebuilt {
            t,
            n,
            value,
            max,
            seconds,
            told,
        }
    }

    fn rebuild(&mut self) {
        self.n.update(|n| *n += 1);
        self.t.settle();
    }

    fn focus(&mut self, id: &str) {
        self.t.ui.focus(self.t.id(id));
        self.t.settle();
    }
}

/// What the user is typing goes on after a rebuild that keeps the part it is
/// typed in, whether the rebuild is the app's own or follows from the change,
/// and the app hears of it once.
#[test]
fn a_rebuild_keeps_what_the_user_was_typing() {
    const FIELD: DatePickerStyle = DatePickerStyle::Field;
    for commit in [DateCommit::OnChange, DateCommit::OnEnd] {
        let mut r = Rebuilt::new("2026-12-15T10:30:00", FIELD, commit, false);
        r.focus("due.year");
        r.t.type_keys("19");
        let typed = r.t.shows("due.year");
        r.rebuild();
        assert_eq!(r.t.focused(), "due.year");
        assert_eq!(r.t.shows("due.year"), typed);
        assert!(r.told.borrow().is_empty());
        r.t.type_keys("98");
        r.rebuild();
        assert_eq!(r.t.shows("due.year"), "1998");
        r.focus("after");
        let then = at("1998-12-15T10:30:00");
        assert_eq!(r.value.get(), then, "{commit:?}");
        assert_eq!(*r.told.borrow(), [then], "{commit:?}: once");
    }

    // A settled part, not written yet, and another being typed.
    let mut r = Rebuilt::new("2026-12-15T10:30:00", FIELD, DateCommit::OnEnd, false);
    r.focus("due.day");
    r.t.press(Key::ArrowUp);
    r.focus("due.year");
    r.rebuild();
    r.t.type_keys("1998");
    r.focus("after");
    assert_eq!(*r.told.borrow(), [at("1998-12-16T10:30:00")]);

    // `1` is a day already: the app is told, and builds again for it.
    let mut r = Rebuilt::new("2026-12-15T10:30:00", FIELD, DateCommit::OnChange, true);
    r.focus("due.day");
    r.t.type_keys("1");
    r.t.type_keys("2");
    assert_eq!(r.value.get(), at("2026-12-12T10:30:00"));
}

/// The app's own change in that rebuild wins, of the value, of the limits or
/// of what is shown, and what was typed goes without a word.
#[test]
fn an_apps_change_in_a_rebuild_drops_what_the_user_was_typing() {
    for what in ["value", "limits", "format"] {
        let field = DatePickerStyle::Field;
        let mut r = Rebuilt::new("2026-12-15T10:30:00", field, DateCommit::OnEnd, false);
        r.focus("due.year");
        r.t.type_keys("19");
        crate::reactive::batch(|| {
            match what {
                "value" => r.value.set(at("2027-12-15T10:30:00")),
                "limits" => r.max.set(at("2030-01-01T00:00:00")),
                _ => r.seconds.set(true),
            }
            r.n.update(|n| *n += 1);
        });
        r.t.settle();
        let now = r.value.get();
        assert_eq!(r.t.focused(), "due.year", "{what}");
        assert_eq!(r.t.shows("due.year"), now.date.year.to_string(), "{what}");
        r.focus("after");
        assert_eq!(r.value.get(), now, "{what}");
        assert!(r.told.borrow().is_empty(), "{what}");
    }
}

/// The calendar in the page with the focus on `from`, moved with `keys`.
fn browsed(from: &str, commit: DateCommit, keys: &[Key]) -> Rebuilt {
    let value = format!("{from}T10:30:00");
    let mut r = Rebuilt::new(&value, DatePickerStyle::Calendar, commit, false);
    r.focus(&format!("due.{from}"));
    for key in keys {
        r.t.press(*key);
    }
    r
}

/// Each day the calendar shows, and what it looks like.
fn days(t: &T) -> Vec<(Date, Option<Rgba>, f32, Option<Rgba>)> {
    let first = date("2026-01-01");
    let days = (0..500).filter_map(|n| first.add_days(n));
    days.filter(|day| t.has(&format!("due.{day}")))
        .map(|day| {
            let w = t.ui.widget(t.id(&format!("due.{day}")));
            (day, w.border_color, w.border_width, w.background)
        })
        .collect()
}

/// The keyboard's place in a calendar is a day, and not the cell that day
/// was in: a rebuild goes back to it, in its month, and commits nothing.
#[test]
fn a_rebuilt_calendar_goes_back_to_the_day_the_keyboard_was_on() {
    use Key::{ArrowLeft, ArrowRight, PageDown};
    for (from, keys, on) in [
        ("2026-12-15", &[ArrowLeft][..], "2026-12-14"),
        ("2026-11-15", &[PageDown], "2026-12-15"),
        ("2026-12-31", &[ArrowRight; 20], "2027-01-20"),
        ("2026-12-15", &[PageDown, PageDown], "2027-02-15"),
    ] {
        let mut r = browsed(from, DateCommit::OnChange, keys);
        let cell = format!("due.{on}");
        assert_eq!(r.t.focused(), cell);
        let (shown, said) = (days(&r.t), r.t.announced());
        for _ in 0..2 {
            r.rebuild();
            assert_eq!(r.t.focused(), cell);
            assert_eq!(days(&r.t), shown, "{on}: its month, and one ring");
            assert_eq!(r.t.announced(), said, "{on}: no news");
            assert!(r.told.borrow().is_empty(), "{on}");
        }
        r.t.press(Key::Space);
        let then = at(&format!("{on}T10:30:00"));
        assert_eq!(*r.told.borrow(), [then], "{on}: once");
        assert_eq!(r.value.get(), then);
    }
}

/// From another part of the picker the month shown stays as well.
#[test]
fn a_rebuild_keeps_the_month_shown_from_the_other_parts() {
    for part in ["next", "hour"] {
        let mut r = browsed("2026-12-31", DateCommit::OnChange, &[]);
        r.t.click("due.next");
        r.focus(&format!("due.{part}"));
        let shown = days(&r.t);
        r.rebuild();
        assert_eq!(r.t.focused(), format!("due.{part}"));
        assert_eq!(days(&r.t), shown, "{part}");
        assert!(r.told.borrow().is_empty(), "{part}");
    }
}

/// Where that day cannot be chosen any more, or the app has another value,
/// the keyboard goes to the chosen day.
#[test]
fn a_rebuilt_calendar_without_that_day_goes_to_the_chosen_one() {
    for (what, on) in [
        ("limits", "2026-12-31"),
        ("value", "2026-11-05"),
        ("wider limits", "2027-01-20"),
    ] {
        let mut r = browsed("2026-12-31", DateCommit::OnChange, &[Key::ArrowRight; 20]);
        crate::reactive::batch(|| {
            match what {
                "limits" => r.max.set(at("2026-12-31T23:00:00")),
                "value" => r.value.set(at("2026-11-05T10:30:00")),
                _ => r.max.set(at("2027-12-31T23:00:00")),
            }
            r.n.update(|n| *n += 1);
        });
        r.t.settle();
        let now = r.value.get();
        assert_eq!(r.t.focused(), format!("due.{on}"), "{what}");
        assert!(r.told.borrow().is_empty(), "{what}");
        r.focus("after");
        assert_eq!(r.value.get(), now, "{what}: nothing is committed");
        assert!(r.told.borrow().is_empty(), "{what}");
    }
}

/// A day chosen and not written yet is written once, as the user leaves.
#[test]
fn a_rebuild_keeps_the_day_chosen_in_the_calendar() {
    let mut r = browsed("2026-12-31", DateCommit::OnEnd, &[Key::ArrowRight; 20]);
    r.t.press(Key::Space);
    let shown = days(&r.t);
    r.rebuild();
    assert_eq!(days(&r.t), shown);
    assert!(r.told.borrow().is_empty());
    r.focus("after");
    assert_eq!(*r.told.borrow(), [at("2027-01-20T10:30:00")]);
}

/// A day the user went to under the limits there are stays, though it cannot
/// be chosen: only new limits take it away.
#[test]
fn a_rebuild_keeps_the_keyboard_on_a_day_that_cannot_be_chosen() {
    let mut r = browsed("2026-12-31", DateCommit::OnChange, &[]);
    r.max.set(at("2026-12-31T23:00:00"));
    r.t.settle();
    r.t.press(Key::ArrowRight);
    r.rebuild();
    assert_eq!(r.t.focused(), "due.2027-01-01");
    r.t.press(Key::Space);
    assert!(r.told.borrow().is_empty());
}

/// A rebuild that puts the picker of another date in the place, and so the
/// widgets, of one the user was editing: nothing of the edit goes on in it,
/// though the dates are the same, and so are the names.
#[test]
fn a_rebuild_with_a_picker_of_another_date_drops_what_the_user_was_doing() {
    for (what, style) in [
        ("typed", DatePickerStyle::Field),
        ("unsent", DatePickerStyle::Field),
        ("browsed", DatePickerStyle::Calendar),
    ] {
        let slot = Rc::new(Cell::new(None));
        let told = Rc::new(Cell::new(0));
        let (to, count) = (slot.clone(), told.clone());
        let mut t = T::new(move || {
            let day = date("2026-12-15");
            let (start, end, second) = (signal(day), signal(day), signal(false));
            to.set(Some((start, end, second)));
            let count = count.clone();
            crate::view::Dyn::new(move || {
                let count = count.clone();
                let picker = DatePicker::new(if second.get() { end } else { start })
                    .style(style)
                    .commit(DateCommit::OnEnd)
                    .on_change(move |_| count.set(count.get() + 1))
                    .a11y_label("Date")
                    .test_id("due");
                Column::new()
                    .child(picker)
                    .child(Button::new("After").test_id("after"))
                    .into()
            })
            .into()
        });
        t.settle();
        let (start, end, second) = slot.get().unwrap();
        let day = start.get();
        let on = match what {
            "typed" => "due.year",
            "unsent" => "due.day",
            _ => "due.2026-12-15",
        };
        let widget = t.id(on);
        t.ui.focus(widget);
        t.settle();
        match what {
            "typed" => t.type_keys("19"),
            "unsent" => t.press(Key::ArrowUp),
            _ => t.press(Key::PageDown),
        }
        second.set(true);
        t.settle();
        assert_eq!(t.focused(), on, "{what}");
        assert_eq!(t.id(on), widget, "{what}: the same widget");
        if what != "browsed" {
            assert_eq!(
                (t.shows("due.year"), t.shows("due.day")),
                ("2026".into(), "15".into())
            );
        }
        t.ui.focus(t.id("after"));
        t.settle();
        assert_eq!((start.get(), end.get()), (day, day), "{what}");
        assert_eq!(told.get(), 0, "{what}");
    }
}

/// The focus stays at its place in the field: where a rebuild puts the parts
/// in another order it is on another part, and what was typed goes.
#[test]
fn a_rebuild_with_the_parts_in_another_order_drops_what_was_typed() {
    for commit in [DateCommit::OnChange, DateCommit::OnEnd] {
        let slot = Rc::new(Cell::new(None));
        let to = slot.clone();
        let mut t = T::new(move || {
            let (value, order) = (signal(date("2026-12-15")), signal(DateOrder::MonthDayYear));
            to.set(Some((value, order)));
            crate::view::Dyn::new(move || {
                let mut locale = us();
                locale.date_order = order.get();
                Column::new()
                    .child(
                        DatePicker::new(value)
                            .locale(locale)
                            .commit(commit)
                            .test_id("due"),
                    )
                    .child(Button::new("After").test_id("after"))
                    .into()
            })
            .into()
        });
        t.settle();
        let (value, order) = slot.get().unwrap();
        t.ui.focus(t.id("due.year"));
        t.type_keys("19");
        order.set(DateOrder::YearMonthDay);
        t.settle();
        assert_eq!(t.focused(), "due.day", "{commit:?}");
        assert_eq!(t.shows("due.year"), "2026", "{commit:?}");
        t.ui.focus(t.id("after"));
        t.settle();
        assert_eq!(value.get(), date("2026-12-15"), "{commit:?}");
    }
}

/// The same where the picker reads the order itself, and hears of the new one
/// in the batch that takes it away.
#[test]
fn an_order_the_old_picker_heard_of_too_drops_what_was_typed() {
    let slot = Rc::new(Cell::new(None));
    let to = slot.clone();
    let mut t = T::new(move || {
        let (value, order) = (signal(date("2026-12-15")), signal(DateOrder::MonthDayYear));
        let n = signal(0);
        to.set(Some((value, order, n)));
        let locale = crate::reactive::memo(move || {
            let mut locale = us();
            locale.date_order = order.get();
            locale
        });
        crate::view::Dyn::new(move || {
            let _ = n.get();
            Column::new()
                .child(
                    DatePicker::new(value)
                        .locale(move || locale.get())
                        .test_id("due"),
                )
                .child(Button::new("After").test_id("after"))
                .into()
        })
        .into()
    });
    t.settle();
    let (value, order, n) = slot.get().unwrap();
    t.ui.focus(t.id("due.year"));
    t.type_keys("19");
    crate::reactive::batch(|| {
        order.set(DateOrder::YearMonthDay);
        n.set(1);
    });
    t.settle();
    t.ui.focus(t.id("after"));
    t.settle();
    assert_eq!(value.get(), date("2026-12-15"));
}

// ---- an open calendar and what is around it ------------------------------------

/// Let `change` have its effect, and check that it neither made nor removed a
/// widget and did not ask for the focus.
fn in_place(t: &mut T, change: impl FnOnce()) {
    change();
    let batch = t.ui.core().flush();
    let moves = batch.iter().filter(|m| {
        matches!(
            m,
            Mutation::Create { .. } | Mutation::Destroy { .. } | Mutation::Focus { .. }
        )
    });
    let moves: Vec<_> = moves.collect();
    assert!(moves.is_empty(), "{moves:?}");
    t.ui.apply_mutations(batch);
    t.settle();
}

/// An ancestor's rebuild leaves the calendar open: its widgets, the day the
/// keyboard is on and the month shown stay, and a choice counts once.
#[test]
fn a_rebuild_leaves_the_calendar_open() {
    const FIELD: DatePickerStyle = DatePickerStyle::Field;
    for commit in [DateCommit::OnChange, DateCommit::OnEnd] {
        for on in ["day", "next"] {
            let mut r = Rebuilt::new("2026-12-15T10:30:00", FIELD, commit, false);
            r.t.click("due.open");
            r.t.press(Key::ArrowRight);
            r.t.press(Key::PageDown);
            if on == "next" {
                r.t.click("due.next");
                r.focus("due.next");
            }
            let (focused, shown) = (r.t.ui.focused(), days(&r.t));
            let (said, looks_before) = (r.t.announced(), looks(&r.t));
            assert!(focused.is_some());
            for _ in 0..3 {
                in_place(&mut r.t, || r.n.update(|n| *n += 1));
                assert_eq!(r.t.ui.focused(), focused, "{on}");
                assert_eq!(days(&r.t), shown, "{on}");
                assert_eq!(looks(&r.t), looks_before, "{on}");
                assert_eq!(r.t.announced(), said, "{on}: no news");
            }
            assert!(r.told.borrow().is_empty());
            let then = match on {
                "next" => {
                    r.t.click("due.2027-02-16");
                    at("2027-02-16T10:30:00")
                }
                _ => {
                    r.t.press(Key::Space);
                    at("2027-01-16T10:30:00")
                }
            };
            r.rebuild();
            assert!(r.t.open(), "it has a time too");
            r.t.press(Key::Escape);
            assert!(!r.t.open());
            assert_eq!(r.t.focused(), "due.open", "{on}: back where it was");
            assert_eq!(*r.told.borrow(), [then], "{on} {commit:?}: once");
            assert_eq!(r.value.get(), then);
            r.t.click("due.open");
            assert!(r.t.open(), "and it opens again");
        }
    }
}

/// The rebuild follows from the choice itself, or comes twice in a batch.
#[test]
fn a_choice_that_rebuilds_the_picker_closes_the_calendar_as_any_other() {
    let slot = Rc::new(Cell::new(None));
    let to = slot.clone();
    let mut t = T::new(move || {
        let (value, n) = (signal(date("2026-12-15")), signal(0));
        to.set(Some(n));
        crate::view::Dyn::new(move || {
            let (_, _) = (value.get(), n.get());
            crate::view::Dyn::new(move || {
                let _ = n.get();
                Column::new()
                    .align(crate::style::Align::Start)
                    .child(DatePicker::new(value).test_id("due"))
                    .into()
            })
            .into()
        })
        .into()
    });
    let n = slot.get().unwrap();
    t.click("due.open");
    in_place(&mut t, || n.set(1));
    in_place(&mut t, || {
        crate::reactive::batch(|| {
            n.set(2);
            n.set(3);
        });
    });
    assert_eq!(t.focused(), "due.2026-12-15");
    t.click("due.2026-12-17");
    assert!(!t.open());
    assert_eq!(t.value("due"), "17 December 2026");
}

/// What the app changes in that rebuild stands, and the calendar shows it.
#[test]
fn an_open_calendar_shows_what_the_app_changed_in_a_rebuild() {
    let field = DatePickerStyle::Field;
    let mut r = Rebuilt::new("2026-12-15T10:30:00", field, DateCommit::OnEnd, false);
    r.t.click("due.open");
    r.t.press(Key::ArrowRight);
    crate::reactive::batch(|| {
        r.value.set(at("2027-03-02T10:30:00"));
        r.n.update(|n| *n += 1);
    });
    r.t.settle();
    assert!(r.t.open());
    assert_eq!(r.t.focused(), "due.2027-03-02");
    assert!(r.t.selected("due.2027-03-02"));
    r.t.press(Key::Escape);
    assert_eq!(r.value.get(), at("2027-03-02T10:30:00"));
    assert!(r.told.borrow().is_empty());
}

/// It closes, with no word to the app, where the rebuild leaves no picker of
/// the same date there that could go on with it.
#[test]
fn an_open_calendar_closes_where_no_picker_goes_on_with_it() {
    for what in ["another", "disabled", "hidden", "page", "gone", "time"] {
        let slot = Rc::new(Cell::new(None));
        let to = slot.clone();
        let told = Rc::new(Cell::new(0));
        let log = told.clone();
        let mut t = T::new(move || {
            let start = signal(at("2026-12-15T10:30:00"));
            let end = signal(at("2026-12-15T10:30:00"));
            let on = signal(false);
            to.set(Some((start, end, on)));
            let log = log.clone();
            crate::view::Dyn::new(move || {
                let on = on.get();
                let now = |this| on && what == this;
                if now("gone") {
                    return Button::new("After").test_id("after").into();
                }
                let log = log.clone();
                let mut column = Column::new();
                if now("time") {
                    let time = signal(time("10:30:00"));
                    column = column.child(TimePicker::new(time).test_id("due"));
                } else {
                    let style = match now("page") {
                        true => DatePickerStyle::Calendar,
                        false => DatePickerStyle::Field,
                    };
                    let picker = DateTimePicker::new(if now("another") { end } else { start })
                        .style(style)
                        .enabled(!now("disabled"))
                        .hidden(now("hidden"))
                        .on_change(move |_| log.set(log.get() + 1))
                        .test_id("due");
                    column = column.child(picker);
                }
                column.child(Button::new("After").test_id("after")).into()
            })
            .into()
        });
        t.settle();
        let (start, end, on) = slot.get().unwrap();
        t.click("due.open");
        t.press(Key::ArrowRight);
        assert!(t.open());
        on.set(true);
        t.settle();
        match what {
            // The days of the one in the page.
            "page" => assert_eq!(t.days().len(), 42),
            _ => assert!(!t.open(), "{what}"),
        }
        t.ui.focus(t.id("after"));
        t.settle();
        let day = at("2026-12-15T10:30:00");
        assert_eq!((start.get(), end.get()), (day, day), "{what}");
        assert_eq!(told.get(), 0, "{what}");
    }
}

/// The window's own closing takes the calendar with it.
#[test]
fn a_window_that_closes_takes_an_open_calendar_along() {
    let (mut t, _) = due(|p| p);
    t.click("due.open");
    t.ui.request_close(t.window);
    t.settle();
    assert!(t.ui.widgets.is_empty());
}
