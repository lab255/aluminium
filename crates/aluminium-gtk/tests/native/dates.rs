//! The user's locale (`locale.rs`) and the drawn date picker that follows
//! it. Clicks and keys on the picker are the `date-*` conformance
//! scenarios'.
//!
//! The locales are glibc's own, compiled for the test with `localedef`, so
//! the machine needs its sources (Ubuntu's `locales` package) and not the
//! locales.

use crate::harness::{self, Case};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::metrics::{CalendarLocale, DateOrder, HourCycle, Weekday};
use aluminium_core::prelude::*;
use aluminium_core::protocol::Date;
use aluminium_core::{DatePicker, DatePickerStyle, WidgetId, WidgetKind, WindowId};
use aluminium_gtk::GtkTestDriver;
use std::ffi::{c_char, c_int, CStr, CString};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

#[path = "../../../../tests/native/adjustable.rs"]
mod adjustable;
#[path = "../../../../tests/native/own_name.rs"]
mod own_name;
#[path = "../../../../tests/native/pressable.rs"]
mod pressable;

#[path = "../../../../tests/native/color_picker.rs"]
mod color_picker;

pub const CASES: &[Case] = &[
    (
        "an_assistive_client_adjusts_a_surface_and_a_dates_segments",
        an_assistive_client_adjusts_a_surface_and_a_dates_segments,
    ),
    (
        "an_assistive_client_sets_a_colour",
        an_assistive_client_sets_a_colour,
    ),
    (
        "a_hex_code_is_pasted_into_the_colour_field",
        a_hex_code_is_pasted_into_the_colour_field,
    ),
    (
        "an_ops_clients_pressable_surface_is_named_by_the_text_it_shows",
        an_ops_clients_pressable_surface_is_named_by_the_text_it_shows,
    ),
    (
        "a_control_has_its_own_name_back_when_the_app_stops_naming_it",
        a_control_has_its_own_name_back_when_the_app_stops_naming_it,
    ),
    (
        "a_cleared_identifier_leaves_the_widget_name_of_a_new_widget",
        a_cleared_identifier_leaves_the_widget_name_of_a_new_widget,
    ),
    (
        "a_cleared_identifier_is_no_css_id",
        a_cleared_identifier_is_no_css_id,
    ),
    ("a_locale_is_what_glibc_says", a_locale_is_what_glibc_says),
    ("the_time_is_the_users", the_time_is_the_users),
    (
        "the_calendar_follows_a_changed_locale",
        the_calendar_follows_a_changed_locale,
    ),
    (
        "a_typed_day_is_clamped_when_the_focus_leaves",
        a_typed_day_is_clamped_when_the_focus_leaves,
    ),
    (
        "the_field_is_written_as_the_locale_writes",
        the_field_is_written_as_the_locale_writes,
    ),
    (
        "an_unavailable_day_is_disabled_and_reachable",
        an_unavailable_day_is_disabled_and_reachable,
    ),
    (
        "only_a_day_keeps_the_keyboard_while_disabled",
        only_a_day_keeps_the_keyboard_while_disabled,
    ),
];

const SETTLE: Duration = Duration::from_millis(300);
const LC_TIME: c_int = 2;

extern "C" {
    fn setlocale(category: c_int, locale: *const c_char) -> *mut c_char;
}

/// The process's `LC_TIME`, changed as an app that calls `setlocale` does,
/// and put back when dropped.
struct Locales {
    was: CString,
    path: PathBuf,
}

impl Locales {
    fn new() -> Locales {
        let path = std::env::temp_dir().join(format!("aluminium-locales-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        for name in ["de_DE", "en_US", "ar_EG", "ru_RU", "ko_KR"] {
            let out = Command::new("localedef")
                .args(["-i", name, "-f", "UTF-8"])
                .arg(path.join(format!("{name}.UTF-8")))
                .output()
                .expect("localedef runs");
            // It exits with 1 for warnings: what counts is the locale.
            assert!(
                path.join(format!("{name}.UTF-8/LC_TIME")).exists(),
                "no {name}: install the `locales` package\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        std::env::set_var("LOCPATH", &path);
        // SAFETY: a query; the answer is copied before another call.
        let was = unsafe { CStr::from_ptr(setlocale(LC_TIME, std::ptr::null())) }.to_owned();
        Locales { was, path }
    }

    fn set(&self, name: &str) {
        let name = CString::new(format!("{name}.UTF-8")).unwrap();
        // SAFETY: a valid name; nothing holds a string of the old locale.
        let set = unsafe { setlocale(LC_TIME, name.as_ptr()) };
        assert!(!set.is_null(), "{name:?} was not taken");
    }
}

impl Drop for Locales {
    fn drop(&mut self) {
        std::env::remove_var("LOCPATH");
        // SAFETY: the name the C library gave.
        unsafe { setlocale(LC_TIME, self.was.as_ptr()) };
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn day(text: &str) -> Date {
    text.parse().unwrap()
}

fn a_locale_is_what_glibc_says() {
    let locales = Locales::new();
    for (name, first, order, separator, cycle, long, month) in [
        (
            "de_DE",
            Weekday::Monday,
            DateOrder::DayMonthYear,
            '.',
            HourCycle::H24,
            "5. Dezember 2026",
            "Dezember 2026",
        ),
        (
            "en_US",
            Weekday::Sunday,
            DateOrder::MonthDayYear,
            '/',
            HourCycle::H12,
            "December 5, 2026",
            "December 2026",
        ),
        (
            "ar_EG",
            Weekday::Saturday,
            DateOrder::DayMonthYear,
            '/',
            HourCycle::H12,
            "5 ديسمبر 2026",
            "ديسمبر 2026",
        ),
        // The month beside a day and on its own are two words.
        (
            "ru_RU",
            Weekday::Monday,
            DateOrder::DayMonthYear,
            '.',
            HourCycle::H24,
            "5 декабря 2026",
            "Декабрь 2026",
        ),
    ] {
        locales.set(name);
        let (l, _) = GtkTestDriver::calendar();
        assert_eq!(l.language, name.replace('_', "-"));
        assert_eq!(l.first_weekday, first, "{name}");
        assert_eq!(l.date_order, order, "{name}");
        assert_eq!(l.date_separator, separator, "{name}");
        assert_eq!(l.hour_cycle, cycle, "{name}");
        let date = day("2026-12-05");
        assert_eq!(l.long_date(date), long, "{name}");
        assert_eq!(l.month_and_year(date), month, "{name}");
    }
    // No locale set is the core's own.
    // SAFETY: a valid name.
    unsafe { setlocale(LC_TIME, c"C".as_ptr()) };
    assert_eq!(GtkTestDriver::calendar().0, CalendarLocale::default());
}

fn the_time_is_the_users() {
    let (_, now) = GtkTestDriver::calendar();
    let now = now.expect("a time");
    let system = gtk4::glib::DateTime::now_local().unwrap();
    let minutes = |d: i32, h: i32, m: i32| (d * 24 + h) * 60 + m;
    let ours = minutes(
        now.date.day.into(),
        now.time.hour.into(),
        now.time.minute.into(),
    );
    let theirs = minutes(system.day_of_month(), system.hour(), system.minute());
    assert!((0..=1).contains(&(theirs - ours)), "{now}");
}

fn has(driver: &GtkTestDriver, text: &str) -> bool {
    driver
        .widgets()
        .into_iter()
        .any(|(id, _)| driver.snapshot(id).and_then(|s| s.text).as_deref() == Some(text))
}

fn the_calendar_follows_a_changed_locale() {
    let locales = Locales::new();
    locales.set("en_US");
    let app = App::new().window(
        Window::new("Dates", || {
            let date = signal(day("2026-03-05"));
            Column::new()
                .padding(12.0)
                .gap(8.0)
                .child(DatePicker::new(date))
                // The drawn one: GTK writes its own when it is made.
                .child(
                    DatePicker::new(date)
                        .style(DatePickerStyle::Calendar)
                        .control_style(ControlStyle::Themed),
                )
                .into()
        })
        .size(420.0, 480.0),
    );
    let mut driver = GtkTestDriver::new(app).expect("a driver");
    driver.pump(SETTLE);
    assert!(has(&driver, "March 2026"));

    // The locale is read again with a report of the environment.
    let mut environment = Environment::default();
    for (name, month) in [
        ("de_DE", "März 2026"),
        ("ar_EG", "مارس 2026"),
        ("en_US", "March 2026"),
    ] {
        locales.set(name);
        environment.reduce_motion = !environment.reduce_motion;
        driver.simulate_environment(Some(environment)).unwrap();
        driver.pump(SETTLE);
        assert!(has(&driver, month), "{name}");
    }
    driver.simulate_environment(None).unwrap();
}

/// A typed day past the last one stays while the focus is in the field and
/// is put back when it leaves, in the order this platform reports a move of
/// the focus.
fn a_typed_day_is_clamped_when_the_focus_leaves() {
    let mut driver = GtkTestDriver::new(
        App::new().window(
            Window::new("Days", move || {
                let due = signal(day("2024-10-16"));
                let handle = FocusHandle::new();
                let to = handle.clone();
                let german = CalendarLocale::default().with_short_date("dd.MM.yyyy");
                Column::new()
                    .padding(20.0)
                    .gap(8.0)
                    .child(Button::new("Date").on_click(move || to.focus()))
                    .child(
                        DatePicker::new(due)
                            .range(day("2024-10-07")..=day("2024-10-25"))
                            .locale(german)
                            .focus_handle(&handle),
                    )
                    .child(TextInput::new().placeholder("Elsewhere"))
                    .child(Text::dynamic(move || format!("due {}", due.get())))
                    .into()
            })
            .size(420.0, 420.0),
        ),
    )
    .expect("a driver");
    let find = |driver: &GtkTestDriver, kind: WidgetKind| {
        driver
            .widgets()
            .into_iter()
            .map(|(id, _)| id)
            .find(|id| driver.snapshot(*id).is_some_and(|s| s.kind == kind))
            .unwrap()
    };
    let window = WindowId(1);
    driver.pump(SETTLE);
    // The button puts the focus in the date's first segment, the day.
    let button = find(&driver, WidgetKind::Button);
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
    for digit in ['3', '0'] {
        driver.key_press(window, Key::Character(digit), Modifiers::NONE);
    }
    driver.run_for(Duration::from_millis(100));
    // The day is full, so the focus is on the month now, still in the field.
    assert!(has(&driver, "30"));
    assert!(has(&driver, "due 2024-10-16"), "not while in the field");
    let input = find(&driver, WidgetKind::TextInput);
    driver.perform(input, NativeAction::Focus);
    driver.run_for(Duration::from_millis(100));
    assert!(has(&driver, "due 2024-10-25"));
}

/// The locale's whole pattern, its words too: in Korean the year comes
/// first, and each part of a time has its unit after it.
fn the_field_is_written_as_the_locale_writes() {
    let locales = Locales::new();
    locales.set("ko_KR");
    let (l, _) = GtkTestDriver::calendar();
    assert_eq!(l.date_order, DateOrder::YearMonthDay);
    let time = "21:05:07".parse().unwrap();
    let plain = |s: String| s.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(plain(l.short_time(time, false)), "21시 05분");
    assert_eq!(plain(l.short_time(time, true)), "21시 05분 07초");
    // SAFETY: a valid name.
    unsafe { setlocale(LC_TIME, c"C".as_ptr()) };
}

/// A day that cannot be chosen is disabled to assistive technology and
/// still reached with the arrows; the field's group has the whole date as
/// its value.
fn an_unavailable_day_is_disabled_and_reachable() {
    let mut driver = GtkTestDriver::new(
        App::new().window(
            Window::new("Days", move || {
                let date = signal(day("2026-03-05"));
                let locale = CalendarLocale::default();
                Column::new()
                    .padding(20.0)
                    .gap(12.0)
                    .child(
                        DatePicker::new(date)
                            .until(day("2026-03-06"))
                            .locale(locale.clone()),
                    )
                    .child(
                        DatePicker::new(date)
                            .until(day("2026-03-06"))
                            .style(DatePickerStyle::Calendar)
                            .locale(locale),
                    )
                    .into()
            })
            .size(420.0, 480.0),
        ),
    )
    .expect("a driver");
    driver.pump(SETTLE);
    let tree = driver.a11y_tree().expect("AT-SPI tree");
    let line = |name: &str| {
        tree.lines()
            .find(|l| l.contains(&format!("{name:?}")))
            .unwrap_or_else(|| panic!("no {name:?} in\n{tree}"))
            .to_owned()
    };
    assert!(line("7 March 2026").contains(" disabled"), "{tree}");
    assert!(!line("6 March 2026").contains(" disabled"), "{tree}");
    assert!(
        tree.lines()
            .any(|l| l.trim_start().starts_with("group") && l.contains("value=\"5 March 2026\"")),
        "{tree}"
    );
    let named = |driver: &GtkTestDriver, name: &str| {
        driver
            .widgets()
            .into_iter()
            .map(|(id, _)| id)
            .find(|id| {
                driver
                    .snapshot(*id)
                    .is_some_and(|s| s.a11y_label.as_deref() == Some(name))
            })
            .unwrap_or_else(|| panic!("no {name:?}"))
    };
    let six = named(&driver, "6 March 2026");
    driver.perform(six, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(six), "the 6th has the focus");
    driver.key_press(WindowId(1), Key::ArrowRight, Modifiers::NONE);
    driver.pump(SETTLE);
    let seven = named(&driver, "7 March 2026");
    let name = driver
        .focused()
        .and_then(|id| driver.snapshot(id)?.a11y_label);
    assert_eq!(
        name.as_deref(),
        Some("7 March 2026"),
        "the arrow reaches it"
    );
    assert_eq!(driver.focused(), Some(seven));
}

/// A clickable surface, focusable as every clickable one is, stays
/// insensitive and takes no focus while disabled: only a calendar's day
/// keeps the keyboard then (`an_unavailable_day_is_disabled_and_reachable`).
fn only_a_day_keeps_the_keyboard_while_disabled() {
    use aluminium_core::protocol::{Mutation, Prop};
    use gtk4::prelude::WidgetExt as _;
    let mut driver = GtkTestDriver::new(
        App::new().window(
            Window::new("Disabled", move || {
                Column::new()
                    .padding(20.0)
                    .child(
                        Surface::new()
                            .min_width(80.0)
                            .min_height(40.0)
                            .on_click(|| {})
                            .a11y_label("Inner"),
                    )
                    .into()
            })
            .size(240.0, 160.0),
        ),
    )
    .expect("a driver");
    driver.pump(SETTLE);
    let inner = driver
        .widgets()
        .into_iter()
        .map(|(id, _)| id)
        .find(|id| {
            driver
                .snapshot(*id)
                .is_some_and(|s| s.a11y_label.as_deref() == Some("Inner"))
        })
        .expect("the surface");
    let widget = driver.native_widget(inner).expect("native");
    assert!(widget.is_focusable(), "a clickable surface is focusable");
    driver.apply_mutations(vec![Mutation::SetProp {
        id: inner,
        prop: Prop::Enabled(false),
    }]);
    driver.pump(SETTLE);
    assert!(!widget.is_sensitive(), "it is insensitive");
    assert!(!widget.grab_focus(), "it takes no focus");
}

/// A client on the accessibility bus.
struct Client(GtkTestDriver);

impl own_name::Named for Client {
    fn find(&self, test_id: &str) -> Option<WidgetId> {
        use gtk4::prelude::WidgetExt as _;
        // The control may be inside the widget: a switch's, a text area's.
        fn named(widget: &gtk4::Widget, name: &str) -> bool {
            let mut inside =
                std::iter::successors(widget.first_child(), gtk4::Widget::next_sibling);
            widget.widget_name() == name || inside.any(|child| named(&child, name))
        }
        let ids = self.0.widgets().into_iter().map(|(id, _)| id);
        // A container comes before its content: the last is the control.
        let holds = |id: &WidgetId| {
            let widget = self.0.native_widget(*id);
            widget.is_some_and(|widget| named(&widget, test_id))
        };
        ids.rev().find(holds)
    }

    fn name(&self, id: WidgetId, _: &str) -> String {
        let read = self.0.table_atspi(id, 0, &|_| true).expect("AT-SPI");
        read[0].name.clone()
    }

    fn apply(&mut self, mutations: Vec<aluminium_core::protocol::Mutation>) {
        self.0.apply_mutations(mutations);
        self.0.pump(SETTLE);
    }
}

/// An `AccessibilityLabel` cleared in place leaves the name GTK gives the
/// control: a drop-down's is its displayed item, by a relation the label
/// takes away.
fn a_control_has_its_own_name_back_when_the_app_stops_naming_it() {
    if !harness::accessibility_bus_available() {
        return;
    }
    let mut driver = GtkTestDriver::new(own_name::app()).expect("a driver");
    driver.pump(SETTLE);
    own_name::run(&mut Client(driver));
}

/// An ops client's `Surface` that can be pressed is called by the text it
/// shows, whatever kind of text that is, and follows it.
fn an_ops_clients_pressable_surface_is_named_by_the_text_it_shows() {
    if !harness::accessibility_bus_available() {
        return;
    }
    let driver = GtkTestDriver::new(pressable::app()).expect("a driver");
    pressable::run(&mut Client(driver), |client, ops| {
        client.0.core().apply_ops(&ops).expect("the ops");
        let batch = client.0.core().flush();
        own_name::Named::apply(client, batch);
    });
}

/// GTK names a widget after its type until it has a name of its own, and
/// again when an `AccessibilityIdentifier` is cleared.
fn a_cleared_identifier_leaves_the_widget_name_of_a_new_widget() {
    use aluminium_core::protocol::{Mutation, Prop};
    use gtk4::prelude::WidgetExt as _;
    let app = App::new().window(Window::new("Names", || {
        Column::new()
            .child(Text::new("Text"))
            .child(Button::new("Button"))
            .child(TextInput::new())
            .child(Checkbox::new("Checkbox"))
            .child(Switch::new())
            .child(Select::new(["A", "B"]))
            .child(Slider::new(0.0, 1.0))
            .child(Surface::new().child(Text::new("Inside")))
            .into()
    }));
    let mut driver = GtkTestDriver::new(app).expect("a driver");
    driver.pump(SETTLE);
    // With what is in it: a switch's name is on the control in its box.
    fn read(widget: &gtk4::Widget) -> Vec<String> {
        let inside = std::iter::successors(widget.first_child(), gtk4::Widget::next_sibling);
        let inside = inside.flat_map(|child| read(&child));
        [widget.widget_name().to_string()]
            .into_iter()
            .chain(inside)
            .collect()
    }
    let names = |driver: &GtkTestDriver| -> Vec<(WidgetId, Vec<String>)> {
        let widgets = driver.widgets().into_iter();
        widgets
            .filter_map(|(id, _)| Some((id, read(&driver.native_widget(id)?))))
            .collect()
    };
    let fresh = names(&driver);
    assert!(fresh.len() >= 8, "{fresh:?}");
    for identifier in ["mine", ""] {
        let set = |(id, _): &(WidgetId, Vec<String>)| Mutation::SetProp {
            id: *id,
            prop: Prop::AccessibilityIdentifier(identifier.into()),
        };
        driver.apply_mutations(fresh.iter().map(set).collect());
        driver.pump(SETTLE);
        if !identifier.is_empty() {
            for (id, names) in names(&driver) {
                assert!(
                    names.iter().any(|name| name == identifier),
                    "{id:?}: {names:?}"
                );
            }
        }
    }
    assert_eq!(names(&driver), fresh);
}

/// A cleared identifier is no CSS id either: a rule for `#GtkButton` leaves
/// a button that had one as it leaves a new one, and an identifier still
/// answers to its own.
fn a_cleared_identifier_is_no_css_id() {
    use aluminium_core::protocol::{Mutation, Prop};
    use gtk4::prelude::WidgetExt as _;
    struct Rules(gtk4::gdk::Display, gtk4::CssProvider);
    impl Drop for Rules {
        fn drop(&mut self) {
            gtk4::style_context_remove_provider_for_display(&self.0, &self.1);
        }
    }
    let app = App::new().window(Window::new("Rules", || {
        Column::new()
            .child(Button::new("fresh"))
            .child(Button::new("cleared"))
            .child(Button::new("named"))
            .into()
    }));
    let mut driver = GtkTestDriver::new(app).expect("a driver");
    let display = gtk4::gdk::Display::default().expect("a display");
    let css = gtk4::CssProvider::new();
    css.load_from_string(
        "button { color: rgb(0, 0, 255); transition: none; }
         #GtkButton { color: rgb(255, 0, 0); }
         #mine { color: rgb(0, 255, 0); }",
    );
    let priority = gtk4::STYLE_PROVIDER_PRIORITY_USER + 1;
    gtk4::style_context_add_provider_for_display(&display, &css, priority);
    let _rules = Rules(display, css);
    driver.pump(SETTLE);
    let buttons = driver.widgets().into_iter();
    let buttons: Vec<WidgetId> = buttons
        .filter(|(_, kind)| *kind == WidgetKind::Button)
        .map(|(id, _)| id)
        .collect();
    let [fresh, cleared, named] = buttons[..] else {
        panic!("{buttons:?}");
    };
    let identify = |id, identifier: &str| Mutation::SetProp {
        id,
        prop: Prop::AccessibilityIdentifier(identifier.into()),
    };
    let colour = |driver: &GtkTestDriver, id| {
        let colour = driver.native_widget(id).expect("a widget").color();
        [colour.red(), colour.green(), colour.blue()]
    };
    driver.apply_mutations(vec![identify(cleared, "mine"), identify(named, "mine")]);
    driver.pump(SETTLE);
    assert_eq!(
        colour(&driver, cleared),
        [0.0, 1.0, 0.0],
        "while it has one"
    );
    driver.apply_mutations(vec![identify(cleared, "")]);
    driver.pump(SETTLE);
    assert_eq!(colour(&driver, fresh), [0.0, 0.0, 1.0], "fresh");
    assert_eq!(colour(&driver, cleared), [0.0, 0.0, 1.0], "cleared");
    assert_eq!(colour(&driver, named), [0.0, 1.0, 0.0], "named");
}

impl adjustable::Assistive for Client {
    fn find(&self, test_id: &str) -> Option<WidgetId> {
        use gtk4::prelude::WidgetExt as _;
        let ids = self.0.widgets().into_iter().map(|(id, _)| id);
        ids.into_iter().find(|&id| {
            let widget = self.0.native_widget(id);
            widget.is_some_and(|widget| widget.widget_name() == test_id)
        })
    }

    fn read(&self, id: WidgetId) -> adjustable::Reading {
        let (value, min, max, words) = self.0.a11y_value(id).expect("a value");
        adjustable::Reading {
            value,
            min,
            max,
            words,
        }
    }

    fn set(&mut self, id: WidgetId, value: f64) -> bool {
        self.0.adjust_accessibility(id, value).is_ok()
    }

    /// AT-SPI has no step: a client sets the value one step away.
    fn step(&mut self, id: WidgetId, up: bool, by: f64) -> bool {
        let value = self.read(id).value;
        self.set(id, value + if up { by } else { -by })
    }

    /// AT-SPI does not say.
    fn settable(&self, _id: WidgetId) -> Option<bool> {
        None
    }

    fn shows(&mut self, text: &str) -> bool {
        self.0.pump(SETTLE);
        self.0
            .widgets()
            .into_iter()
            .any(|(id, _)| self.0.snapshot(id).and_then(|s| s.text).as_deref() == Some(text))
    }
}

/// `AccessibilityRange` over AT-SPI's Value: the value, its limits and
/// words, and setting it.
fn an_assistive_client_adjusts_a_surface_and_a_dates_segments() {
    let mut driver = GtkTestDriver::new(adjustable::app()).expect("a driver");
    driver.pump(SETTLE);
    adjustable::run(&mut Client(driver));
}

/// The hex field is a text field, so the platform pastes into it: a real
/// Ctrl+V, from the harness's own display's clipboard (nobody's).
fn a_hex_code_is_pasted_into_the_colour_field() {
    use adjustable::Assistive as _;
    use gtk4::prelude::DisplayExt;
    if !crate::harness::private_display() {
        println!("    (not the harness's own display: its clipboard is left alone)");
        return;
    }
    let display = gtk4::gdk::Display::default().expect("a display");
    display.clipboard().set_text(" #11aaff\n");
    let mut client = Client(GtkTestDriver::new(color_picker::app()).expect("a driver"));
    client.0.pump(SETTLE);
    let hex = client.find("accent.hex").expect("the hex field");
    client.0.perform(hex, NativeAction::Focus);
    client.0.pump(SETTLE);
    let window = WindowId(1);
    client
        .0
        .key_press(window, Key::Character('a'), Modifiers::CONTROL);
    client
        .0
        .key_press(window, Key::Character('v'), Modifiers::CONTROL);
    client.0.pump(SETTLE);
    let text = client.0.snapshot(hex).and_then(|s| s.text);
    assert!(
        text.as_deref().is_some_and(|t| t.contains("#11aaff")),
        "{text:?}"
    );
    assert!(client.shows("color 336699FF"), "not before Return");
    client.0.key_press(window, Key::Enter, Modifiers::NONE);
    client.0.pump(SETTLE);
    assert!(client.shows("color 11AAFFFF"), "applied");
    let text = client.0.snapshot(hex).and_then(|s| s.text);
    assert_eq!(text.as_deref(), Some("#11AAFFFF"));
}

/// The drawn colour picker's numbers over AT-SPI's Value.
fn an_assistive_client_sets_a_colour() {
    let mut driver = GtkTestDriver::new(color_picker::app()).expect("a driver");
    driver.pump(SETTLE);
    color_picker::run(&mut Client(driver), |client| {
        client.0.a11y_tree().expect("the tree")
    });
}
