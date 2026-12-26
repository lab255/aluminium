//! The choice between the platform's date picker and the drawn one, and the
//! native one's behaviour, on headless backends that have what AppKit's and
//! GTK's have (`WAVE6.md` §4.3).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use super::*;
use crate::app::{App, Window};
use crate::components::content::Field;
use crate::headless::{headless_capabilities, HeadlessUi};
use crate::protocol::{AccessibilityRole, Capabilities, Event, WidgetId, WidgetKind};
use crate::reactive::signal;
use crate::theme::{Theme, ThemeScope};
use crate::view::{Button, Column, Dyn, FocusHandle, Text};

fn date(s: &str) -> Date {
    s.parse().unwrap()
}

fn at(s: &str) -> DateTime {
    s.parse().unwrap()
}

fn appkit() -> Capabilities {
    let mut caps = headless_capabilities();
    caps.date_picker = true;
    caps.calendar = true;
    caps.calendar_limits = true;
    caps
}

fn gtk() -> Capabilities {
    let mut caps = headless_capabilities();
    caps.calendar = true;
    caps
}

fn ui(caps: Capabilities, view: impl Fn() -> View + 'static) -> HeadlessUi {
    HeadlessUi::with_capabilities(App::new().window(Window::new("t", view)), caps)
}

/// `event` as a backend sends it, whatever state the widget is in.
fn send(ui: &mut HeadlessUi, event: Event) {
    let batch = ui.core().handle_event(event);
    ui.apply_mutations(batch);
}

fn settle(ui: &mut HeadlessUi) {
    ui.run_until_idle(Duration::from_secs(1)).unwrap();
}

fn pickers(ui: &HeadlessUi) -> Vec<WidgetId> {
    let mut ids: Vec<_> = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == WidgetKind::DatePicker)
        .map(|(id, _)| *id)
        .collect();
    ids.sort();
    ids
}

/// What a picker is made of: the native widgets, by their style and parts,
/// and whether anything is drawn (a segment or a day).
fn made_of(caps: Capabilities, view: impl Fn() -> View + 'static) -> String {
    let ui = ui(caps, view);
    let mut out: Vec<String> = pickers(&ui)
        .into_iter()
        .map(|id| {
            let props = &ui.widget(id).wave6;
            format!(
                "{:?} {:?}",
                props.date_style.unwrap(),
                props.date_parts.unwrap()
            )
        })
        .collect();
    let drawn = |role| ui.widgets.values().any(|w| w.role() == role);
    if ui
        .widgets
        .values()
        .any(|w| w.kind == WidgetKind::Surface && w.role() == AccessibilityRole::Calendar)
    {
        out.push("drawn calendar".into());
    }
    if drawn(AccessibilityRole::SpinButton) {
        out.push("drawn field".into());
    }
    out.join(" + ")
}

type Make = fn() -> View;

fn day() -> DatePicker {
    DatePicker::new(signal(date("2026-12-15")))
}

fn month() -> DatePicker {
    day().style(DatePickerStyle::Calendar)
}

fn clock() -> TimePicker {
    TimePicker::new(signal("09:30".parse::<Time>().unwrap()))
}

fn moment() -> DateTimePicker {
    DateTimePicker::new(signal(at("2026-12-15T09:30:20")))
}

/// Every row of the table of `WAVE6.md` §4.3: the control each option
/// selects on AppKit and on GTK, beside the default it is an option of.
#[test]
fn each_option_selects_the_control_the_table_names() {
    const FIELD: &str = "drawn field";
    const CALENDAR: &str = "drawn calendar";
    let rows: &[(&str, Make, &str, &str)] = &[
        ("date", || day().into(), "Field Date", FIELD),
        ("time", || clock().into(), "Field Time", FIELD),
        ("both", || moment().into(), "Field DateAndTime", FIELD),
        (
            "calendar",
            || month().into(),
            "Calendar Date",
            "Calendar Date",
        ),
        (
            "field, asked for",
            || day().style(DatePickerStyle::Field).into(),
            "Field Date",
            FIELD,
        ),
        (
            "range",
            || day().range(date("2026-01-01")..=date("2026-12-31")).into(),
            "Field Date",
            FIELD,
        ),
        (
            "range of a calendar",
            || {
                month()
                    .range(date("2026-01-01")..=date("2026-12-31"))
                    .into()
            },
            "Calendar Date",
            CALENDAR,
        ),
        (
            "from",
            || month().from(date("2026-01-01")).into(),
            "Calendar Date",
            CALENDAR,
        ),
        (
            "until",
            || month().until(date("2026-12-31")).into(),
            "Calendar Date",
            CALENDAR,
        ),
        (
            "disabled_days",
            || {
                day()
                    .disabled_days(DisabledDays::Weekdays(vec![Weekday::Sunday]))
                    .into()
            },
            FIELD,
            FIELD,
        ),
        (
            "disabled_days of a calendar",
            || {
                month()
                    .disabled_days(DisabledDays::Dates(vec![date("2026-12-25")]))
                    .into()
            },
            CALENDAR,
            CALENDAR,
        ),
        (
            "disabled_days, none",
            || month().disabled_days(DisabledDays::default()).into(),
            "Calendar Date",
            "Calendar Date",
        ),
        (
            "disabled_days that can change",
            || month().disabled_days(DisabledDays::default).into(),
            CALENDAR,
            CALENDAR,
        ),
        (
            "first_weekday",
            || month().first_weekday(Weekday::Monday).into(),
            CALENDAR,
            CALENDAR,
        ),
        (
            "locale",
            || month().locale(CalendarLocale::default()).into(),
            CALENDAR,
            CALENDAR,
        ),
        (
            "locale of a field",
            || day().locale(CalendarLocale::default()).into(),
            FIELD,
            FIELD,
        ),
        (
            "week_numbers",
            || month().week_numbers(true).into(),
            CALENDAR,
            CALENDAR,
        ),
        (
            "week_numbers, off",
            || month().week_numbers(false).into(),
            "Calendar Date",
            "Calendar Date",
        ),
        (
            "closes_on_choice",
            || day().closes_on_choice(true).into(),
            FIELD,
            FIELD,
        ),
        (
            "closes_on_choice of a calendar",
            || month().closes_on_choice(false).into(),
            "Calendar Date",
            "Calendar Date",
        ),
        (
            "at the end",
            || day().commit(DateCommit::OnEnd).into(),
            FIELD,
            FIELD,
        ),
        (
            "at the end, in the page",
            || month().commit(DateCommit::OnEnd).into(),
            "Calendar Date",
            "Calendar Date",
        ),
        (
            "at the end, a time",
            || clock().commit(DateCommit::OnEnd).into(),
            FIELD,
            FIELD,
        ),
        (
            "seconds",
            || clock().seconds(true).into(),
            "Field TimeWithSeconds",
            FIELD,
        ),
        // `DateParts` names no date with a time and its seconds.
        (
            "seconds of both",
            || moment().seconds(true).into(),
            FIELD,
            FIELD,
        ),
        (
            "a calendar with a time",
            || moment().style(DatePickerStyle::Calendar).into(),
            "Calendar Date + Field Time",
            "Calendar Date + drawn field",
        ),
        (
            "a calendar with a time and seconds",
            || {
                moment()
                    .style(DatePickerStyle::Calendar)
                    .seconds(true)
                    .into()
            },
            "Calendar Date + Field TimeWithSeconds",
            "Calendar Date + drawn field",
        ),
        (
            "a calendar with a time, at the end",
            || {
                moment()
                    .style(DatePickerStyle::Calendar)
                    .commit(DateCommit::OnEnd)
                    .into()
            },
            "Calendar Date + drawn field",
            "Calendar Date + drawn field",
        ),
        (
            "optional",
            || DatePicker::optional(signal(Some(date("2026-12-15")))).into(),
            "Field Date",
            FIELD,
        ),
        (
            "optional, empty",
            || DatePicker::optional(signal(None)).into(),
            "",
            "",
        ),
        (
            "Themed",
            || day().control_style(ControlStyle::Themed).into(),
            FIELD,
            FIELD,
        ),
        (
            "Themed calendar",
            || month().control_style(ControlStyle::Themed).into(),
            CALENDAR,
            CALENDAR,
        ),
        (
            "Native",
            || day().control_style(ControlStyle::Native).into(),
            "Field Date",
            FIELD,
        ),
        (
            "a kit theme",
            || ThemeScope::new(Theme::aluminium(), month()).into(),
            CALENDAR,
            CALENDAR,
        ),
        (
            "Native in a kit theme",
            || {
                ThemeScope::new(
                    Theme::aluminium(),
                    month().control_style(ControlStyle::Native),
                )
                .into()
            },
            "Calendar Date",
            "Calendar Date",
        ),
    ];
    let mut wrong = Vec::new();
    for (what, make, on_appkit, on_gtk) in rows {
        for (name, caps, want) in [("AppKit", appkit(), on_appkit), ("GTK", gtk(), on_gtk)] {
            let got = made_of(caps, *make);
            if got != **want {
                wrong.push(format!("{what} on {name}: {got:?}, not {want:?}"));
            }
        }
        // Neither has one: Win32, whose pickers stay drawn.
        let got = made_of(headless_capabilities(), *make);
        assert!(!got.contains("Date"), "{what}: {got}");
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The choice is made as the picker mounts: a value, a limit or the like
/// that changes later leaves the widget as it is.
#[test]
fn what_changes_later_keeps_the_widget() {
    let value = signal(date("2026-12-15"));
    let last = signal(date("2026-12-31"));
    let mut ui = ui(appkit(), move || {
        DatePicker::new(value).until(move || last.get()).into()
    });
    let id = pickers(&ui)[0];
    last.set(date("2026-12-20"));
    value.set(date("2026-12-18"));
    settle(&mut ui);
    assert_eq!(pickers(&ui), [id]);
    let props = &ui.widget(id).wave6;
    assert_eq!(props.date, Some(at("2026-12-18T00:00:00")));
    assert_eq!(props.date_limits, (None, Some(at("2026-12-20T23:59:59"))));
}

/// Under a theme switched while the app runs, a picker is what it would be
/// had it mounted there, and keeps the focus.
#[test]
fn a_picker_follows_the_theme_between_the_tiers() {
    let value = signal(date("2026-12-15"));
    let theme = signal(Theme::system());
    let mut ui = ui(appkit(), move || {
        ThemeScope::new(theme, DatePicker::new(value).test_id("due")).into()
    });
    let id = pickers(&ui)[0];
    ui.focus(id);
    theme.set(Theme::aluminium());
    settle(&mut ui);
    assert_eq!(pickers(&ui), []);
    let focused = ui
        .focused()
        .and_then(|id| ui.widget(id).a11y_identifier.clone());
    assert!(focused.is_some_and(|id| id.starts_with("due.")));
    theme.set(Theme::system());
    settle(&mut ui);
    assert_eq!(ui.focused(), pickers(&ui).first().copied());
}

/// The name and the value assistive technology reads are the drawn
/// picker's, whatever the options and the state.
#[test]
fn a_native_picker_has_the_name_and_value_of_the_drawn_one() {
    let value = signal(at("2026-12-15T09:30:20"));
    type Build = fn(crate::reactive::Signal<DateTime>) -> DateTimePicker;
    let views: [(&str, Build); 3] = [
        ("plain", |v| DateTimePicker::new(v).a11y_label("Starts")),
        ("calendar", |v| {
            DateTimePicker::new(v)
                .style(DatePickerStyle::Calendar)
                .a11y_label("Starts")
        }),
        ("disabled", |v| {
            DateTimePicker::new(v).enabled(false).a11y_label("Starts")
        }),
    ];
    for (what, make) in views {
        let read = |caps| {
            let ui = ui(caps, move || make(value).test_id("starts").into());
            let w = ui.widget(ui.find_by_test_id("starts").unwrap());
            (
                w.accessible_name().map(str::to_owned),
                w.text.clone(),
                w.enabled,
            )
        };
        let drawn = read(headless_capabilities());
        assert_eq!(read(appkit()), drawn, "{what}");
        assert_eq!(drawn.0.as_deref(), Some("Starts"));
        assert!(drawn.1.contains("2026"), "{drawn:?}");
    }
    // A form names it.
    let read = |caps| {
        let ui = ui(caps, || {
            Field::new("Due", || day().test_id("due"))
                .required(true)
                .into()
        });
        let w = ui.widget(ui.find_by_test_id("due").unwrap());
        (w.accessible_name().map(str::to_owned), w.text.clone())
    };
    assert_eq!(read(appkit()), read(headless_capabilities()));
}

/// No part of a picker that is made of more than one is left without a
/// name of its own.
#[test]
fn the_parts_of_a_composed_picker_are_named() {
    let ui = ui(appkit(), || {
        moment()
            .style(DatePickerStyle::Calendar)
            .a11y_label("Starts")
            .test_id("starts")
            .into()
    });
    assert_eq!(ui.unlabeled_interactive(), []);
    let of = |id: &str| ui.widget(ui.find_by_test_id(id).unwrap());
    assert_eq!(of("starts.calendar").a11y_label.as_deref(), Some("Date"));
    assert_eq!(of("starts.time").a11y_label.as_deref(), Some("Time"));
    assert!(!of("starts.time").text.contains("2026"));
}

/// What an app hears of the same choices is the same from both.
#[test]
fn the_app_hears_what_it_hears_from_a_drawn_picker() {
    let heard: Rc<RefCell<Vec<String>>> = Rc::default();
    let run = |caps, act: fn(&mut HeadlessUi)| {
        let heard = heard.clone();
        let value = signal(date("2026-12-15"));
        let h = heard.clone();
        let mut ui = ui(caps, move || {
            let h = h.clone();
            DatePicker::new(value)
                .style(DatePickerStyle::Calendar)
                .test_id("due")
                .on_change(move |v| h.borrow_mut().push(format!("{v:?} {}", value.get())))
                .into()
        });
        act(&mut ui);
        settle(&mut ui);
        heard.take()
    };
    let native = run(appkit(), |ui| {
        let id = pickers(ui)[0];
        for day in ["2026-12-17", "2026-12-17", "2026-12-18"] {
            ui.set_date(id, day_start(date(day)));
        }
    });
    let drawn = run(headless_capabilities(), |ui| {
        for day in ["due.2026-12-17", "due.2026-12-17", "due.2026-12-18"] {
            let id = ui.find_by_test_id(day).unwrap();
            ui.click_id(id);
        }
    });
    assert_eq!(native, drawn);
    assert_eq!(native.len(), 2);
}

/// A value past a limit is brought back, and the widget shows what the
/// picker has rather than what it reported.
#[test]
fn a_native_value_is_kept_within_the_limits() {
    let value = signal(date("2026-12-15"));
    let mut ui = ui(appkit(), move || {
        DatePicker::new(value).until(date("2026-12-20")).into()
    });
    let id = pickers(&ui)[0];
    ui.set_date(id, at("2026-12-28T00:00:00"));
    assert_eq!(value.get_untracked(), date("2026-12-20"));
    assert_eq!(ui.widget(id).wave6.date, Some(at("2026-12-20T00:00:00")));
    // Again, where nothing changes in the app.
    ui.set_date(id, at("2026-12-28T00:00:00"));
    assert_eq!(ui.widget(id).wave6.date, Some(at("2026-12-20T00:00:00")));
}

/// No picker lets the user choose a year outside 1 to 9999, limits or none.
/// A native control may: it is put back, also from a year the app set.
#[test]
fn a_native_year_no_picker_takes_is_put_back() {
    let day = |year| DateTime::new(Date::new(year, 12, 31).unwrap(), Time::default());
    let heard: Rc<RefCell<Vec<Date>>> = Rc::default();
    for (app, chosen) in [(9999, 10_000), (1, 0), (999_999, 506_713)] {
        let value = signal(day(app).date);
        let h = heard.clone();
        let mut ui = ui(appkit(), move || {
            let h = h.clone();
            DatePicker::new(value)
                .on_change(move |d| h.borrow_mut().extend(d))
                .into()
        });
        let id = pickers(&ui)[0];
        ui.set_date(id, day(chosen));
        assert_eq!(ui.widget(id).wave6.date, Some(day(app)), "{chosen}");
        assert_eq!(value.get_untracked(), day(app).date);
        assert_eq!(heard.take(), []);
        ui.set_date(id, at("2026-12-28T00:00:00"));
        assert_eq!(heard.take(), [date("2026-12-28")]);
    }
}

/// One the app sets past them is shown as it is.
#[test]
fn the_apps_own_value_is_shown_past_the_limits() {
    let value = signal(date("2030-01-01"));
    let ui = ui(appkit(), move || {
        DatePicker::new(value).until(date("2026-12-20")).into()
    });
    let id = pickers(&ui)[0];
    assert_eq!(ui.widget(id).wave6.date, Some(at("2030-01-01T00:00:00")));
    assert_eq!(value.get_untracked(), date("2030-01-01"));
}

/// An app that answers a choice with a value of its own sees that one.
#[test]
fn the_apps_answer_is_shown() {
    let value = signal(date("2026-12-15"));
    let mut ui = ui(appkit(), move || {
        DatePicker::new(value)
            .on_change(move |_| value.set(date("2026-12-15")))
            .into()
    });
    let id = pickers(&ui)[0];
    ui.set_date(id, at("2026-12-28T00:00:00"));
    assert_eq!(ui.widget(id).wave6.date, Some(at("2026-12-15T00:00:00")));
}

/// The time of a native date picker, and the seconds one does not show,
/// stay as they are.
#[test]
fn what_a_native_picker_does_not_show_is_kept() {
    let value = signal(at("2026-12-15T09:30:20"));
    let mut ui = ui(appkit(), move || {
        DateTimePicker::new(value)
            .style(DatePickerStyle::Calendar)
            .into()
    });
    let ids = pickers(&ui);
    ui.set_date(ids[0], at("2026-12-17T00:00:00"));
    assert_eq!(value.get_untracked(), at("2026-12-17T09:30:20"));
    ui.set_date(ids[1], at("1970-01-01T11:45:00"));
    assert_eq!(value.get_untracked(), at("2026-12-17T11:45:20"));
}

/// With `OnEnd` the app hears of a native calendar's day once the focus has
/// left it, and of the last one only; at once where it never had the focus.
#[test]
fn a_native_calendar_commits_at_the_end() {
    let value = signal(date("2026-12-15"));
    let mut ui = ui(appkit(), move || {
        Column::new()
            .child(
                DatePicker::new(value)
                    .style(DatePickerStyle::Calendar)
                    .commit(DateCommit::OnEnd),
            )
            .child(Button::new("Next").test_id("next"))
            .into()
    });
    let id = pickers(&ui)[0];
    ui.focus(id);
    ui.set_date(id, at("2026-12-17T00:00:00"));
    ui.set_date(id, at("2026-12-18T00:00:00"));
    settle(&mut ui);
    assert_eq!(value.get_untracked(), date("2026-12-15"));
    let next = ui.find_by_test_id("next").unwrap();
    ui.focus(next);
    settle(&mut ui);
    assert_eq!(value.get_untracked(), date("2026-12-18"));
    ui.set_date(id, at("2026-12-21T00:00:00"));
    assert_eq!(value.get_untracked(), date("2026-12-21"));
}

/// The app's value replaces what was not committed.
#[test]
fn the_apps_value_replaces_a_native_calendars_uncommitted_day() {
    let value = signal(date("2026-12-15"));
    let mut ui = ui(appkit(), move || {
        month_of(value).commit(DateCommit::OnEnd).into()
    });
    let id = pickers(&ui)[0];
    ui.focus(id);
    ui.set_date(id, at("2026-12-17T00:00:00"));
    value.set(date("2027-02-03"));
    settle(&mut ui);
    assert_eq!(ui.widget(id).wave6.date, Some(at("2027-02-03T00:00:00")));
    ui.blur();
    settle(&mut ui);
    assert_eq!(value.get_untracked(), date("2027-02-03"));
}

fn month_of(value: crate::reactive::Signal<Date>) -> DatePicker {
    DatePicker::new(value).style(DatePickerStyle::Calendar)
}

/// What a calendar that is still open sends after its picker was disabled
/// or hidden changes nothing.
#[test]
fn a_disabled_or_hidden_picker_takes_nothing() {
    for hide in [false, true] {
        let value = signal(date("2026-12-15"));
        let off = signal(false);
        let mut ui = ui(appkit(), move || {
            month_of(value)
                .commit(DateCommit::OnEnd)
                .enabled(move || hide || !off.get())
                .hidden(move || hide && off.get())
                .into()
        });
        let id = pickers(&ui)[0];
        ui.focus(id);
        ui.set_date(id, at("2026-12-17T00:00:00"));
        off.set(true);
        settle(&mut ui);
        let late = Event::DateChanged {
            id,
            value: at("2026-12-19T00:00:00"),
        };
        send(&mut ui, late);
        settle(&mut ui);
        assert_eq!(value.get_untracked(), date("2026-12-15"), "hidden: {hide}");
        off.set(false);
        settle(&mut ui);
        assert_eq!(ui.widget(id).wave6.date, Some(at("2026-12-15T00:00:00")));
        assert_eq!(value.get_untracked(), date("2026-12-15"));
    }
}

/// An empty picker is a button, a set one the native picker with a button
/// that empties it: there and back, with the focus.
#[test]
fn an_optional_picker_goes_to_none_and_back() {
    let value = signal(Some(date("2026-12-15")));
    let mut ui = ui(appkit(), move || {
        DatePicker::optional(value)
            .a11y_label("Due")
            .test_id("due")
            .into()
    });
    assert_eq!(pickers(&ui).len(), 1);
    let clear = ui.find_by_test_id("due.clear").unwrap();
    ui.click_id(clear);
    settle(&mut ui);
    assert_eq!(value.get_untracked(), None);
    assert_eq!(pickers(&ui), []);
    let empty = ui.find_by_test_id("due.empty").unwrap();
    assert_eq!(ui.focused(), Some(empty));
    assert_eq!(ui.widget(empty).text, "No date");
    ui.click_id(empty);
    settle(&mut ui);
    // Headless today.
    assert_eq!(value.get_untracked(), Some(date("2026-01-15")));
    assert_eq!(ui.focused(), pickers(&ui).first().copied());
    // The app does the same.
    value.set(None);
    settle(&mut ui);
    assert_eq!(pickers(&ui), []);
    value.set(Some(date("2026-03-01")));
    settle(&mut ui);
    let id = pickers(&ui)[0];
    assert_eq!(ui.widget(id).wave6.date, Some(at("2026-03-01T00:00:00")));
}

/// A rebuild around it keeps the widget, and an open calendar with it, for a
/// picker of the same value only: one of another gets a widget of its own.
#[test]
fn a_native_picker_is_not_reused_for_another_value() {
    let (first, second) = (signal(date("2026-12-15")), signal(date("2026-06-01")));
    let which = signal(0);
    let mut ui = ui(appkit(), move || {
        Dyn::new(move || {
            let value = if which.get() < 2 { first } else { second };
            month_of(value).into()
        })
        .into()
    });
    let id = pickers(&ui)[0];
    which.set(1);
    settle(&mut ui);
    assert_eq!(pickers(&ui), [id], "the same value");
    which.set(2);
    settle(&mut ui);
    assert_ne!(pickers(&ui), [id], "another value");
    assert_eq!(pickers(&ui).len(), 1);
    send(
        &mut ui,
        Event::DateChanged {
            id,
            value: at("2026-12-19T00:00:00"),
        },
    );
    assert_eq!(first.get_untracked(), date("2026-12-15"));
    assert_eq!(second.get_untracked(), date("2026-06-01"));
}

/// A rebuild in the middle of a choice, by an app that reads the value
/// around the picker, keeps the day that is not committed.
#[test]
fn an_uncommitted_day_survives_a_rebuild_of_the_same_picker() {
    let value = signal(date("2026-12-15"));
    let other = signal(0);
    let mut ui = ui(appkit(), move || {
        Dyn::new(move || {
            other.get();
            month_of(value).commit(DateCommit::OnEnd).into()
        })
        .into()
    });
    let id = pickers(&ui)[0];
    ui.focus(id);
    ui.set_date(id, at("2026-12-17T00:00:00"));
    other.set(1);
    settle(&mut ui);
    assert_eq!(pickers(&ui), [id]);
    assert_eq!(ui.widget(id).wave6.date, Some(at("2026-12-17T00:00:00")));
    ui.blur();
    settle(&mut ui);
    assert_eq!(value.get_untracked(), date("2026-12-17"));
}

/// It is as large as the backend says, and no narrower; the app's own width
/// wins.
#[test]
fn a_native_picker_has_the_backends_size() {
    let ui = ui(appkit(), || {
        Column::new()
            .child(day().test_id("own"))
            .child(day().width(200.0).test_id("given"))
            .child(month().test_id("month"))
            .into()
    });
    let frame = |id: &str| {
        let f = ui.widget(ui.find_by_test_id(id).unwrap()).frame;
        (f.width, f.height)
    };
    assert_eq!(frame("own"), (102.0, 24.0));
    assert_eq!(frame("given"), (200.0, 24.0));
    assert_eq!(frame("month"), (139.0, 148.0));
}

/// The app's handle focuses the native widget.
#[test]
fn the_apps_handle_focuses_a_native_picker() {
    let handle = FocusHandle::new();
    let h = handle.clone();
    let mut ui = ui(appkit(), move || {
        Column::new()
            .child(Text::new("x"))
            .child(day().focus_handle(&h))
            .into()
    });
    handle.focus();
    settle(&mut ui);
    assert_eq!(ui.focused(), pickers(&ui).first().copied());
}
