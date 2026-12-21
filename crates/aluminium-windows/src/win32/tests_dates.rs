//! Native tests for the user's locale (`locale.rs`) and the drawn date
//! picker that follows it. Clicks and keys on the picker are the `date-*`
//! conformance scenarios'.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::metrics::{DateOrder, HourCycle, Weekday};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Date, WidgetId, WidgetKind, WindowId};
use aluminium_core::{DatePicker, DatePickerStyle};

use std::time::Duration;

use super::driver::Win32TestDriver;
use super::locale;
use super::tests::{serial, start, window, SETTLE};

use windows::core::w;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_SETTINGCHANGE};

/// Puts the user's own locale back, whatever the test does.
struct Restore;

impl Drop for Restore {
    fn drop(&mut self) {
        locale::simulate(None);
    }
}

fn day(text: &str) -> Date {
    text.parse().unwrap()
}

#[test]
fn a_locale_is_what_windows_says() {
    let _restore = Restore;
    let mut wrong = Vec::new();
    for (name, first, order, separator, cycle, long, month) in [
        (
            "de-DE",
            Weekday::Monday,
            DateOrder::DayMonthYear,
            '.',
            HourCycle::H24,
            "5. Dezember 2026",
            "Dezember 2026",
        ),
        (
            "en-US",
            Weekday::Sunday,
            DateOrder::MonthDayYear,
            '/',
            HourCycle::H12,
            "December 5, 2026",
            "December 2026",
        ),
        (
            "ar-EG",
            Weekday::Saturday,
            DateOrder::DayMonthYear,
            '/',
            HourCycle::H12,
            "05 ديسمبر, 2026",
            "ديسمبر, 2026",
        ),
        // The month beside a day and on its own are two words.
        (
            "ru-RU",
            Weekday::Monday,
            DateOrder::DayMonthYear,
            '.',
            HourCycle::H24,
            "5 декабря 2026 г.",
            "Декабрь 2026",
        ),
    ] {
        locale::simulate(Some(name));
        let l = locale::current();
        assert_eq!(l.language, name);
        assert_eq!(l.first_weekday, first, "{name}");
        assert_eq!(l.date_order, order, "{name}");
        assert_eq!(l.date_separator, separator, "{name}");
        assert_eq!(l.hour_cycle, cycle, "{name}");
        // Spaces and commas differ between versions of Windows, and case
        // between a month's two names.
        let plain = |s: String| {
            s.replace(['\u{202f}', '\u{a0}'], " ")
                .replace(['،', ','], "")
                .to_lowercase()
        };
        let date = day("2026-12-05");
        for (got, expected) in [(l.long_date(date), long), (l.month_and_year(date), month)] {
            if plain(got.clone()) != plain(expected.into()) {
                wrong.push(format!("{name}: {got:?}, not {expected:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn the_time_is_the_users() {
    // SAFETY: a plain query.
    let system = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let now = locale::now().expect("a time");
    let minutes = |d: u16, h: u16, m: u16| (i32::from(d) * 24 + i32::from(h)) * 60 + i32::from(m);
    let ours = minutes(
        now.date.day.into(),
        now.time.hour.into(),
        now.time.minute.into(),
    );
    let theirs = minutes(system.wDay, system.wHour, system.wMinute);
    assert!((0..=1).contains(&(ours - theirs)), "{now}");
}

/// Every label's text and its left edge on the screen.
fn labels(driver: &Win32TestDriver) -> Vec<(i32, String)> {
    let shared = driver.session().shared.clone();
    let hwnds: Vec<_> = {
        let st = shared.state.borrow();
        st.widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::Label)
            .map(|(id, w)| (*id, w.hwnd))
            .collect()
    };
    let mut found: Vec<(i32, String)> = hwnds
        .into_iter()
        .filter_map(|(id, hwnd)| {
            let mut rect = windows::Win32::Foundation::RECT::default();
            // SAFETY: a live window of this thread, and a valid rectangle.
            unsafe {
                windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rect).ok()?;
            }
            let text = driver.snapshot(WidgetId(id))?.text?;
            Some((rect.left, text))
        })
        .collect();
    found.sort();
    found
}

/// What Windows sends each top-level window when Region settings change.
fn region_changed(driver: &mut Win32TestDriver) {
    let hwnd = driver.session().shared.state.borrow().broadcast_hwnd;
    let area = w!("intl");
    // SAFETY: a live window of this thread; the area is a static string.
    unsafe {
        SendMessageW(
            hwnd,
            WM_SETTINGCHANGE,
            Some(WPARAM(0)),
            Some(LPARAM(area.as_ptr() as isize)),
        );
    }
    driver.pump(SETTLE);
}

#[test]
fn the_calendar_follows_a_changed_locale() {
    let _serial = serial();
    let _restore = Restore;
    locale::simulate(Some("en-US"));
    let mut driver = start(window(|| {
        let date = signal(day("2026-03-05"));
        Column::new()
            .padding(12.0)
            .gap(8.0)
            .child(DatePicker::new(date))
            .child(DatePicker::new(date).style(DatePickerStyle::Calendar))
            .into()
    }));
    let has = |driver: &Win32TestDriver, text: &str| labels(driver).iter().any(|(_, t)| t == text);
    let left = |driver: &Win32TestDriver, text: &str| {
        labels(driver)
            .into_iter()
            .find(|(_, t)| t == text)
            .unwrap_or_else(|| panic!("no {text:?}"))
            .0
    };
    assert!(has(&driver, "March 2026"));
    assert!(left(&driver, "03") < left(&driver, "05"), "month first");

    locale::simulate(Some("de-DE"));
    region_changed(&mut driver);
    assert!(has(&driver, "März 2026"));
    assert!(left(&driver, "05") < left(&driver, "03"), "day first");
    let german = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"];
    let headings: Vec<String> = labels(&driver)
        .into_iter()
        .map(|(_, t)| t)
        .filter(|t| german.contains(&t.as_str()))
        .collect();
    assert_eq!(headings, german);

    locale::simulate(Some("ar-EG"));
    region_changed(&mut driver);
    let l = locale::current();
    assert!(has(&driver, &l.month_and_year(day("2026-03-05"))));

    // The same settings again change nothing on screen.
    let before = labels(&driver);
    region_changed(&mut driver);
    assert_eq!(labels(&driver), before);
}

/// An app with no date picker never reads the locale, at its start or
/// when the Region settings change; one with a picker reads it again then.
#[test]
fn the_locale_is_read_only_for_a_picker() {
    let _serial = serial();
    let _restore = Restore;
    locale::simulate(Some("en-US"));
    let shown = signal(false);
    let reads = locale::reads();
    let mut driver = start(window(move || {
        let date = signal(day("2026-03-05"));
        Column::new()
            .padding(12.0)
            .child(Text::new("No picker"))
            .child(aluminium_core::view::show(
                move || shown.get(),
                move || DatePicker::new(date).into(),
            ))
            .into()
    }));
    region_changed(&mut driver);
    assert_eq!(locale::reads(), reads, "read without a picker");
    shown.set(true);
    driver.pump(SETTLE);
    let with_picker = locale::reads();
    assert!(with_picker > reads, "the picker reads it");
    region_changed(&mut driver);
    assert!(locale::reads() > with_picker, "and again when it changes");
}

/// A typed day past the last one stays while the focus is in the field and
/// is put back when it leaves, in the order this platform reports a move of
/// the focus.
#[test]
fn a_typed_day_is_clamped_when_the_focus_leaves() {
    let _serial = serial();
    let mut driver = start(window(move || {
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
    }));
    let find = |driver: &Win32TestDriver, kind: WidgetKind| {
        ids(driver)
            .into_iter()
            .find(|id| driver.snapshot(*id).is_some_and(|s| s.kind == kind))
            .unwrap()
    };
    let window = WindowId(1);
    let has = |driver: &Win32TestDriver, text: &str| labels(driver).iter().any(|(_, t)| t == text);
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
    assert!(has(&driver, "30"));
    assert!(has(&driver, "due 2024-10-16"), "not while in the field");
    let input = find(&driver, WidgetKind::TextInput);
    driver.perform(input, NativeAction::Focus);
    driver.run_for(Duration::from_millis(100));
    assert!(has(&driver, "due 2024-10-25"));
}

fn ids(driver: &Win32TestDriver) -> Vec<WidgetId> {
    let shared = driver.session().shared.clone();
    let ids = shared
        .state
        .borrow()
        .widgets
        .keys()
        .copied()
        .collect::<Vec<_>>();
    ids.into_iter().map(WidgetId).collect()
}

/// A day that cannot be chosen is unavailable to UI Automation and still
/// reached with the arrows; the field's group has the date as its value.
#[test]
fn an_unavailable_day_is_disabled_and_reachable() {
    let _serial = serial();
    let mut driver = start(window(move || {
        let due = signal(day("2026-03-05"));
        Column::new()
            .padding(12.0)
            .gap(8.0)
            .child(
                DatePicker::new(due)
                    .until(day("2026-03-06"))
                    .locale(CalendarLocale::default()),
            )
            .child(
                DatePicker::new(due)
                    .until(day("2026-03-06"))
                    .locale(CalendarLocale::default())
                    .style(DatePickerStyle::Calendar),
            )
            .into()
    }));
    let tree = driver.a11y_tree().unwrap();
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
    let day_named = |driver: &Win32TestDriver, name: &str| {
        let st = driver.session().shared.state.borrow();
        let found = st
            .widgets
            .iter()
            .find(|(_, w)| w.a11y.label == name)
            .map(|(id, _)| WidgetId(*id));
        found.unwrap_or_else(|| panic!("no {name:?}"))
    };
    // The chosen day is the calendar's Tab stop: from it to the 6th, the
    // last that can be chosen, and on to the 7th.
    let five = day_named(&driver, "5 March 2026");
    driver.perform(five, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(five), "the 5th has the focus");
    for (to, name) in [(6, "6 March 2026"), (7, "7 March 2026")] {
        driver
            .send_key(WindowId(1), Key::ArrowRight, Modifiers::NONE)
            .unwrap();
        driver.pump(SETTLE);
        let want = day_named(&driver, name);
        assert_eq!(driver.focused(), Some(want), "the arrow reaches the {to}th");
    }
}
