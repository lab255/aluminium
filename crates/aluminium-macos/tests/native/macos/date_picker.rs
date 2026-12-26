//! The drawn date picker on AppKit: the system's locale, and real clicks and
//! keys on the calendar.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::metrics::{DateOrder, HourCycle, Weekday};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Date, PointerButton};
use aluminium_core::{DatePicker, DatePickerStyle, WidgetId, WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;
use objc2_app_kit::NSAccessibility;
use objc2_foundation::{NSCalendar, NSCalendarUnit, NSDate, NSLocale};

use std::time::Duration;

use super::common::{driver, find_text, make_key, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "date_picker::the_locale_is_the_systems",
        the_locale_is_the_systems,
    ),
    (
        "date_picker::the_calendar_follows_a_changed_system_locale",
        the_calendar_follows_a_changed_system_locale,
    ),
    (
        "date_picker::clicks_and_keys_choose_a_day_and_the_focus_returns",
        clicks_and_keys_choose_a_day_and_the_focus_returns,
    ),
    (
        "date_picker::a_click_on_the_fields_button_opens_the_calendar",
        a_click_on_the_fields_button_opens_the_calendar,
    ),
    (
        "date_picker::a_typed_day_is_clamped_when_the_focus_leaves",
        a_typed_day_is_clamped_when_the_focus_leaves,
    ),
    (
        "date_picker::the_field_is_in_the_regions_own_order",
        the_field_is_in_the_regions_own_order,
    ),
    (
        "date_picker::an_unavailable_day_is_disabled_and_reachable",
        an_unavailable_day_is_disabled_and_reachable,
    ),
];

fn day(text: &str) -> Date {
    text.parse().unwrap()
}

fn has_text(driver: &MacosTestDriver, text: &str) -> bool {
    driver
        .widget_ids()
        .into_iter()
        .any(|id| driver.snapshot(id).and_then(|s| s.text).as_deref() == Some(text))
}

/// The labels in the row of day names, in reading order.
fn headings(driver: &MacosTestDriver, names: &[&str]) -> Vec<String> {
    let mut found: Vec<(f64, String)> = driver
        .widget_ids()
        .into_iter()
        .filter_map(|id| {
            let text = driver.snapshot(id)?.text?;
            let view = driver.view(id)?;
            let x = view.convertRect_toView(view.bounds(), None).origin.x;
            names.contains(&text.as_str()).then_some((x, text))
        })
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, text)| text).collect()
}

fn the_locale_is_the_systems() {
    let mut driver = driver(App::new().window(Window::new("Locale", || Text::new("x").into())));
    let (locale, now) = driver.calendar();
    let system = NSLocale::currentLocale().localeIdentifier().to_string();
    let language = system.split('@').next().unwrap().replace('_', "-");
    assert_eq!(locale.language, language);
    let first = NSCalendar::currentCalendar().firstWeekday();
    assert_eq!(locale.first_weekday, Weekday::ALL[(first + 5) % 7]);

    // The wall clock, to the minute, as the user's calendar reads it.
    let calendar = NSCalendar::currentCalendar();
    let parts = calendar.components_fromDate(
        NSCalendarUnit::Day | NSCalendarUnit::Hour | NSCalendarUnit::Minute,
        &NSDate::now(),
    );
    let now = now.expect("a time");
    let minutes = |d: isize, h: isize, m: isize| (d * 24 + h) * 60 + m;
    let system = minutes(parts.day(), parts.hour(), parts.minute());
    let ours = minutes(
        now.date.day.into(),
        now.time.hour.into(),
        now.time.minute.into(),
    );
    assert!((0..=1).contains(&(system - ours)), "{now} / {system}");

    for (id, first, order, separator, cycle, long, month) in [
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
            "5 ديسمبر، 2026",
            "ديسمبر 2026",
        ),
        // The user's own calendar is not Gregorian here; the dates are.
        (
            "th_TH",
            Weekday::Sunday,
            DateOrder::DayMonthYear,
            '/',
            HourCycle::H24,
            "5 ธันวาคม 2026",
            "ธันวาคม 2026",
        ),
        (
            "ru_RU",
            Weekday::Monday,
            DateOrder::DayMonthYear,
            '.',
            HourCycle::H24,
            "5 декабря 2026 г.",
            "декабрь 2026 г.",
        ),
    ] {
        driver.simulate_locale(Some(id));
        let (l, _) = driver.calendar();
        assert_eq!(l.first_weekday, first, "{id}");
        assert_eq!(l.date_order, order, "{id}");
        assert_eq!(l.date_separator, separator, "{id}");
        assert_eq!(l.hour_cycle, cycle, "{id}");
        // The space's kind differs between versions of macOS.
        let plain = |s: String| s.replace(['\u{202f}', '\u{a0}'], " ");
        assert_eq!(plain(l.long_date(day("2026-12-05"))), long, "{id}");
        assert_eq!(plain(l.month_and_year(day("2026-12-05"))), month, "{id}");
    }
    driver.simulate_locale(None);
}

/// macOS says the locale changed: names, order and the first day of the
/// week change in place, and the chosen day stays.
fn the_calendar_follows_a_changed_system_locale() {
    let mut driver = driver(
        App::new().window(
            Window::new("Locale", || {
                let date = signal(day("2026-03-05"));
                Column::new()
                    .padding(20.0)
                    .gap(12.0)
                    .child(DatePicker::new(date).control_style(ControlStyle::Themed))
                    .child(
                        DatePicker::new(date)
                            .style(DatePickerStyle::Calendar)
                            .control_style(ControlStyle::Themed),
                    )
                    .into()
            })
            .size(420.0, 460.0),
        ),
    );
    let german = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"];
    driver.simulate_locale(Some("de_DE"));
    driver.pump(SETTLE);
    assert!(has_text(&driver, "März 2026"));
    assert_eq!(headings(&driver, &german), german);
    let x = |driver: &MacosTestDriver, text: &str| {
        let view = driver.view(find_text(driver, text)).unwrap();
        view.convertRect_toView(view.bounds(), None).origin.x
    };
    assert!(x(&driver, "05") < x(&driver, "03"), "day before month");

    driver.simulate_locale(Some("en_US"));
    driver.pump(SETTLE);
    assert!(has_text(&driver, "March 2026"));
    // "Wed" is wider than a day, so every heading is one letter.
    let english = ["S", "M", "T", "W", "T", "F", "S"];
    assert_eq!(headings(&driver, &english), english);

    driver.simulate_locale(Some("ar_EG"));
    driver.pump(SETTLE);
    assert!(has_text(&driver, "مارس 2026"));
    driver.simulate_locale(None);
}

/// Press and release the left button in the middle of `id`'s view. The
/// window is made key first: a click in one that is not only makes it so,
/// and another app on the machine may have taken the focus.
fn click(driver: &mut MacosTestDriver, window: WindowId, id: WidgetId) {
    make_key(driver, window);
    let view = driver.view(id).expect("a view");
    let host = view.window().expect("a window");
    let content = host.contentView().expect("content");
    let rect = view.convertRect_toView(view.bounds(), Some(&content));
    let (x, y) = (
        (rect.origin.x + rect.size.width / 2.0) as f32,
        (rect.origin.y + rect.size.height / 2.0) as f32,
    );
    let y = match content.isFlipped() {
        true => y,
        false => content.frame().size.height as f32 - y,
    };
    driver
        .pointer_down(window, x, y, PointerButton::Primary)
        .expect("down");
    driver.pump(SETTLE);
    driver
        .pointer_up(window, x, y, PointerButton::Primary)
        .expect("up");
    driver.pump(SETTLE);
}

/// An inline calendar: a click chooses and leaves the focus where the next
/// arrow and Return work.
fn clicks_and_keys_choose_a_day_and_the_focus_returns() {
    let mut driver = driver(
        App::new().window(
            Window::new("Days", || {
                let date = signal(day("2026-03-05"));
                let locale = CalendarLocale::default();
                Column::new()
                    .padding(20.0)
                    .child(Text::dynamic(move || date.get().to_string()))
                    .child(
                        DatePicker::new(date)
                            .style(DatePickerStyle::Calendar)
                            .locale(locale),
                    )
                    .into()
            })
            .size(420.0, 420.0),
        ),
    );
    let window = WindowId(1);
    make_key(&mut driver, window);
    let label = find_text(&driver, "18");
    assert_eq!(driver.snapshot(label).unwrap().kind, WidgetKind::Label);
    click(&mut driver, window, label);
    assert!(has_text(&driver, "2026-03-18"));
    driver
        .send_key(window, Key::ArrowDown, Modifiers::default())
        .unwrap();
    driver
        .send_key(window, Key::Enter, Modifiers::default())
        .unwrap();
    driver.pump(SETTLE);
    assert!(has_text(&driver, "2026-03-25"));
    // An assistive client sees the day as something to press.
    let tree = driver.accessibility_tree().expect("a tree");
    let line = tree
        .lines()
        .find(|l| l.contains("20 March 2026"))
        .unwrap_or_else(|| panic!("no 20 March in\n{tree}"));
    assert!(line.contains("button"), "{line}");
}

/// The widget with the test identifier `id`.
fn find_id(driver: &MacosTestDriver, id: &str) -> Option<WidgetId> {
    driver.widget_ids().into_iter().find(|&widget| {
        driver.view(widget).is_some_and(|view| {
            view.accessibilityIdentifier()
                .is_some_and(|at| at.to_string() == id)
        })
    })
}

/// The pop-up calendar: opened by a click on the field's button, a day
/// clicked in it, and the keyboard back at the button.
fn a_click_on_the_fields_button_opens_the_calendar() {
    let mut driver = driver(
        App::new().window(
            Window::new("Days", || {
                let date = signal(day("2026-03-05"));
                Column::new()
                    .padding(20.0)
                    .child(Text::dynamic(move || date.get().to_string()))
                    .child(
                        DatePicker::new(date)
                            .locale(CalendarLocale::default())
                            .test_id("due"),
                    )
                    .into()
            })
            .size(420.0, 420.0),
        ),
    );
    let window = WindowId(1);
    make_key(&mut driver, window);
    let button = find_id(&driver, "due.open").expect("the button");
    click(&mut driver, window, button);
    let day = find_id(&driver, "due.2026-03-18").expect("an open calendar");
    click(&mut driver, window, day);
    assert!(has_text(&driver, "2026-03-18"));
    assert!(find_id(&driver, "due.2026-03-18").is_none(), "closed");
    let button = driver.snapshot(find_id(&driver, "due.open").unwrap());
    assert!(button.unwrap().focused, "the button has the focus again");
    // And again, by click and by key.
    let button = find_id(&driver, "due.open").unwrap();
    click(&mut driver, window, button);
    assert!(find_id(&driver, "due.2026-03-18").is_some(), "open again");
    driver
        .send_key(window, Key::ArrowRight, Modifiers::default())
        .unwrap();
    driver
        .send_key(window, Key::Enter, Modifiers::default())
        .unwrap();
    driver.pump(SETTLE);
    assert!(has_text(&driver, "2026-03-19"));
    click(&mut driver, window, button);
    assert!(
        find_id(&driver, "due.2026-03-19").is_some(),
        "open a third time"
    );
}

/// A typed day past the last one stays while the focus is in the field and
/// is put back when it leaves, in the order this platform reports a move of
/// the focus.
fn a_typed_day_is_clamped_when_the_focus_leaves() {
    let mut driver = driver(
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
    );
    let find = |driver: &MacosTestDriver, kind: WidgetKind| {
        driver
            .widget_ids()
            .into_iter()
            .find(|id| driver.snapshot(*id).is_some_and(|s| s.kind == kind))
            .unwrap()
    };
    let window = WindowId(1);
    make_key(&mut driver, window);
    // The button puts the focus in the date's first segment, the day.
    let button = find(&driver, WidgetKind::Button);
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
    for digit in ['3', '0'] {
        driver
            .send_key(window, Key::Character(digit), Modifiers::NONE)
            .unwrap();
    }
    driver.run_for(Duration::from_millis(100));
    // The day is full, so the focus is on the month now, still in the field.
    assert!(has_text(&driver, "30"));
    assert!(
        has_text(&driver, "due 2024-10-16"),
        "not while in the field"
    );
    let input = find(&driver, WidgetKind::TextInput);
    driver.perform(input, NativeAction::Focus);
    driver.run_for(Duration::from_millis(100));
    assert!(has_text(&driver, "due 2024-10-25"));
}

/// The field follows the region's whole pattern: in Korean the year comes
/// first, and the half of the day before the hour.
fn the_field_is_in_the_regions_own_order() {
    let mut driver = driver(
        App::new().window(
            Window::new("Order", || {
                let at = signal("2026-03-05T21:05:00".parse().unwrap());
                Column::new()
                    .padding(20.0)
                    .child(
                        DateTimePicker::new(at)
                            .control_style(ControlStyle::Themed)
                            .test_id("due"),
                    )
                    .into()
            })
            .size(520.0, 200.0),
        ),
    );
    driver.simulate_locale(Some("ko_KR"));
    driver.pump(SETTLE);
    let (l, _) = driver.calendar();
    assert_eq!(l.date_order, DateOrder::YearMonthDay);
    assert_eq!(l.hour_cycle, HourCycle::H12);
    let x = |driver: &MacosTestDriver, part: &str| {
        let id = find_id(driver, &format!("due.{part}")).unwrap_or_else(|| panic!("no {part}"));
        let view = driver.view(id).unwrap();
        view.convertRect_toView(view.bounds(), None).origin.x
    };
    let y = |driver: &MacosTestDriver, part: &str| {
        let id = find_id(driver, &format!("due.{part}")).unwrap();
        let view = driver.view(id).unwrap();
        view.convertRect_toView(view.bounds(), None).origin.y
    };
    assert!(x(&driver, "year") < x(&driver, "month"), "the year first");
    assert!(x(&driver, "month") < x(&driver, "day"));
    let same_line = (y(&driver, "period") - y(&driver, "hour")).abs() < 1.0;
    assert!(
        same_line && x(&driver, "period") < x(&driver, "hour"),
        "오전 before the hour"
    );
    driver.simulate_locale(None);
}

/// A day that cannot be chosen is disabled to assistive technology and
/// still reached with the arrows; the field's group has the whole date as
/// its value.
fn an_unavailable_day_is_disabled_and_reachable() {
    let mut driver = driver(
        App::new().window(
            Window::new("Days", || {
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
                            .locale(locale)
                            .test_id("due"),
                    )
                    .into()
            })
            .size(420.0, 480.0),
        ),
    );
    let window = WindowId(1);
    let tree = driver.accessibility_tree().expect("a tree");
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
    let six = find_id(&driver, "due.2026-03-06").expect("the 6th");
    click(&mut driver, window, six);
    driver
        .send_key(window, Key::ArrowRight, Modifiers::default())
        .unwrap();
    driver.pump(SETTLE);
    let seven = find_id(&driver, "due.2026-03-07").expect("the 7th");
    assert!(
        driver.snapshot(seven).unwrap().focused,
        "the arrow reaches it"
    );
}
