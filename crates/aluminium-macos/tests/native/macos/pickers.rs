//! `NSDatePicker` and `NSColorWell` with the system's colour panel (W6-K3):
//! what the user does in them, with real events, and what must not reach
//! the app.

use std::cell::RefCell;
use std::ffi::{OsStr, OsString};
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Duration;

use aluminium_core::inspect::{BackendTestDriver, NativeAction, WindowCapture};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{ColorUpdate, Date, Mutation, Prop};
use aluminium_core::{
    show_alert, AlertBehavior, AlertOptions, ButtonRole, DatePicker, DatePickerStyle, Rgba,
    WidgetId, WidgetKind, WindowId,
};
use aluminium_macos::MacosTestDriver;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, Message};
use objc2_app_kit::{
    NSAppearanceCustomization, NSApplication, NSColor, NSColorPanel, NSColorPanelMode,
    NSColorSpace, NSColorWell, NSDatePicker, NSDatePickerElementFlags, NSDatePickerStyle, NSEvent,
    NSEventMask, NSEventModifierFlags, NSEventTrackingRunLoopMode, NSEventType, NSView, NSWindow,
};
use objc2_foundation::{
    NSDate, NSDateFormatter, NSNotificationCenter, NSPoint, NSProcessInfo, NSRect, NSRunLoop,
    NSRunLoopCommonModes, NSString, NSSystemTimeZoneDidChangeNotification, NSTimeZone, NSTimer,
};

use super::common::{
    click_native, driver, find_text, force_appearance, macos_major, make_key, only,
    visible_windows, QUIET, SETTLE,
};

pub const TESTS: &[(&str, fn())] = &[
    (
        "pickers::the_native_controls_are_appkits",
        the_native_controls_are_appkits,
    ),
    (
        "pickers::a_calendar_reports_clicks_and_arrow_keys",
        a_calendar_reports_clicks_and_arrow_keys,
    ),
    (
        "pickers::a_field_reports_what_is_typed",
        a_field_reports_what_is_typed,
    ),
    (
        "pickers::a_fields_calendar_opens_and_closes",
        a_fields_calendar_opens_and_closes,
    ),
    (
        "pickers::a_fields_calendar_goes_with_the_field",
        a_fields_calendar_goes_with_the_field,
    ),
    (
        "pickers::a_calendar_closes_before_a_hosted_pane_collapses",
        a_calendar_closes_before_a_hosted_pane_collapses,
    ),
    (
        "pickers::a_calendar_closes_before_a_hosted_pane_toggles",
        a_calendar_closes_before_a_hosted_pane_toggles,
    ),
    (
        "pickers::a_calendar_closes_when_the_app_moves_focus",
        a_calendar_closes_when_the_app_moves_focus,
    ),
    (
        "pickers::the_date_field_recovers_focus_after_another_window_opens",
        the_date_field_recovers_focus_after_another_window_opens,
    ),
    (
        "pickers::a_background_responder_change_leaves_the_calendar_alone",
        a_background_responder_change_leaves_the_calendar_alone,
    ),
    (
        "pickers::unbound_modified_escape_keeps_the_calendar_window_usable",
        unbound_modified_escape_keeps_the_calendar_window_usable,
    ),
    (
        "pickers::a_modified_escape_is_a_shortcut_with_a_calendar_open",
        a_modified_escape_is_a_shortcut_with_a_calendar_open,
    ),
    (
        "pickers::a_kept_date_field_reapplies_its_frame",
        a_kept_date_field_reapplies_its_frame,
    ),
    (
        "pickers::only_the_owning_field_has_calendar_focus",
        only_the_owning_field_has_calendar_focus,
    ),
    (
        "pickers::a_date_outside_the_limits_is_shown_and_a_choice_is_kept_in_them",
        a_date_outside_the_limits_is_shown_and_a_choice_is_kept_in_them,
    ),
    (
        "pickers::any_date_goes_through_appkit_unchanged",
        any_date_goes_through_appkit_unchanged,
    ),
    (
        "pickers::a_field_follows_the_systems_locale",
        a_field_follows_the_systems_locale,
    ),
    (
        "pickers::names_and_values_are_the_drawn_ones",
        names_and_values_are_the_drawn_ones,
    ),
    (
        "pickers::an_optional_date_empties_and_comes_back",
        an_optional_date_empties_and_comes_back,
    ),
    (
        "pickers::the_colour_panel_sets_the_active_well",
        the_colour_panel_sets_the_active_well,
    ),
    (
        "pickers::a_drag_in_the_colour_panel_ends_with_a_commit",
        a_drag_in_the_colour_panel_ends_with_a_commit,
    ),
    (
        "pickers::a_drag_heard_late_is_still_one_choice",
        a_drag_heard_late_is_still_one_choice,
    ),
    (
        "pickers::a_drag_whose_release_never_comes_is_one_choice",
        a_drag_whose_release_never_comes_is_one_choice,
    ),
    (
        "pickers::a_lost_release_ends_a_drag_that_has_a_loop_of_its_own",
        a_lost_release_ends_a_drag_that_has_a_loop_of_its_own,
    ),
    (
        "pickers::a_queued_key_cannot_end_a_held_or_backlogged_drag",
        a_queued_key_cannot_end_a_held_or_backlogged_drag,
    ),
    (
        "pickers::another_well_commits_the_first",
        another_well_commits_the_first,
    ),
    (
        "pickers::the_panel_never_writes_to_a_well_that_has_gone",
        the_panel_never_writes_to_a_well_that_has_gone,
    ),
    (
        "pickers::a_well_keeps_the_alpha_of_the_apps_colour",
        a_well_keeps_the_alpha_of_the_apps_colour,
    ),
    (
        "pickers::a_well_without_alpha_stays_opaque",
        a_well_without_alpha_stays_opaque,
    ),
    (
        "pickers::an_alert_blocks_the_pickers_and_the_panel",
        an_alert_blocks_the_pickers_and_the_panel,
    ),
    (
        "pickers::one_choice_in_the_panel_reaches_one_well",
        one_choice_in_the_panel_reaches_one_well,
    ),
    (
        "pickers::a_choice_does_not_outlive_a_disable_or_an_alert",
        a_choice_does_not_outlive_a_disable_or_an_alert,
    ),
    (
        "pickers::an_app_that_refuses_a_live_colour_hears_of_one_final_one",
        an_app_that_refuses_a_live_colour_hears_of_one_final_one,
    ),
    (
        "pickers::the_apps_own_panel_is_left_as_it_was",
        the_apps_own_panel_is_left_as_it_was,
    ),
    (
        "pickers::the_pickers_follow_the_time_zone_and_the_day",
        the_pickers_follow_the_time_zone_and_the_day,
    ),
    (
        "pickers::a_date_before_the_gregorian_calendar_is_not_another_one",
        a_date_before_the_gregorian_calendar_is_not_another_one,
    ),
    (
        "pickers::a_date_past_foundations_last_is_shown_as_that",
        a_date_past_foundations_last_is_shown_as_that,
    ),
    (
        "pickers::a_refused_drag_keeps_the_alpha_of_the_apps_colour",
        a_refused_drag_keeps_the_alpha_of_the_apps_colour,
    ),
    (
        "pickers::fields_line_up_with_text_fields",
        fields_line_up_with_text_fields,
    ),
    (
        "pickers::clicks_that_change_the_value_are_reported",
        clicks_that_change_the_value_are_reported,
    ),
    (
        "pickers::the_pickers_follow_the_appearance",
        the_pickers_follow_the_appearance,
    ),
];

const WINDOW: WindowId = WindowId(1);
const RED: Rgba = Rgba::rgb(255, 0, 0);
const GREEN: Rgba = Rgba::rgb(0, 255, 0);
const BLUE: Rgba = Rgba::rgb(0, 0, 255);

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn log(line: impl Into<String>) {
    LOG.with(|l| l.borrow_mut().push(line.into()));
}

fn take_log() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

fn mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("the main thread")
}

fn day(text: &str) -> Date {
    text.parse().unwrap()
}

fn app(view: impl Fn() -> View + 'static) -> MacosTestDriver {
    app_of_height(420.0, view)
}

fn app_of_height(height: f32, view: impl Fn() -> View + 'static) -> MacosTestDriver {
    take_log();
    let mut driver = driver(App::new().window(Window::new("Pickers", view).size(460.0, height)));
    make_key(&mut driver, WINDOW);
    driver
}

fn has_text(driver: &MacosTestDriver, text: &str) -> bool {
    driver
        .widget_ids()
        .into_iter()
        .any(|id| driver.snapshot(id).and_then(|s| s.text).as_deref() == Some(text))
}

fn of_kind(driver: &MacosTestDriver, kind: WidgetKind) -> Vec<WidgetId> {
    let mut ids = driver.widget_ids();
    ids.sort();
    ids.retain(|&id| driver.snapshot(id).is_some_and(|s| s.kind == kind));
    ids
}

fn date_picker(driver: &MacosTestDriver) -> Retained<NSDatePicker> {
    let view = driver.view(only(driver, WidgetKind::DatePicker)).unwrap();
    view.downcast::<NSDatePicker>().expect("an NSDatePicker")
}

fn well(driver: &MacosTestDriver, index: usize) -> Retained<NSColorWell> {
    let view = driver.view(of_kind(driver, WidgetKind::ColorWell)[index]);
    view.unwrap()
        .downcast::<NSColorWell>()
        .expect("an NSColorWell")
}

fn panel() -> Retained<NSColorPanel> {
    NSColorPanel::sharedColorPanel(mtm())
}

fn ns(color: Rgba) -> Retained<NSColor> {
    let part = |v: u8| f64::from(v) / 255.0;
    NSColor::colorWithSRGBRed_green_blue_alpha(
        part(color.r),
        part(color.g),
        part(color.b),
        part(color.a),
    )
}

fn shows(well: &NSColorWell, color: Rgba) -> bool {
    let srgb = well
        .color()
        .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
        .expect("a plain colour");
    let near = |a: f64, b: u8| (a * 255.0).round() as u8 == b;
    near(srgb.redComponent(), color.r)
        && near(srgb.greenComponent(), color.g)
        && near(srgb.blueComponent(), color.b)
}

/// Post a pointer event at a point of `window`, in its base coordinates.
fn post_pointer(window: &NSWindow, kind: NSEventType, at: NSPoint) {
    let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind,
        at,
        NSEventModifierFlags::empty(),
        NSProcessInfo::processInfo().systemUptime(),
        window.windowNumber(),
        None,
        0,
        1,
        1.0,
    )
    .expect("a mouse event");
    NSApplication::sharedApplication(mtm()).postEvent_atStart(&event, false);
}

/// Post pointer events to `window`, and run the loop.
fn pointer(driver: &mut MacosTestDriver, window: &NSWindow, events: &[(NSEventType, NSPoint)]) {
    for &(kind, at) in events {
        post_pointer(window, kind, at);
    }
    driver.run_for(Duration::from_millis(300));
}

/// Click `view` at `x`, `y` from its top left.
fn click(driver: &mut MacosTestDriver, view: &NSView, x: f64, y: f64) {
    let y = match view.isFlipped() {
        true => y,
        false => view.bounds().size.height - y,
    };
    let at = view.convertPoint_toView(NSPoint::new(x, y), None);
    let window = view.window().expect("a window");
    pointer(
        driver,
        &window,
        &[
            (NSEventType::LeftMouseDown, at),
            (NSEventType::LeftMouseUp, at),
        ],
    );
}

fn click_well(driver: &mut MacosTestDriver, well: &NSColorWell) {
    make_key(driver, WINDOW);
    click(driver, well, 24.0, 12.0);
    assert!(well.isActive(), "a click opens the panel for the well");
    assert!(panel().isVisible());
}

/// The calendar AppKit opened over a field.
fn overlay() -> Option<String> {
    visible_windows()
        .into_iter()
        .find(|w| w.contains("DatePicker"))
}

fn open_calendar(driver: &mut MacosTestDriver, field: &NSDatePicker) {
    make_key(driver, WINDOW);
    assert_eq!(overlay(), None);
    click(driver, field, 12.0, 12.0);
    assert!(
        overlay().is_some(),
        "no calendar in {:?}",
        visible_windows()
    );
}

/// Press `key` through the app's event queue, as the keyboard does: AppKit
/// watches there for the Escape that closes its calendar.
fn post_key(driver: &mut MacosTestDriver, key: Key) {
    let (code, text) = match key {
        Key::Escape => (53, "\u{1b}"),
        Key::Enter => (36, "\r"),
        Key::ArrowDown => (125, "\u{f701}"),
        key => panic!("no key code for {key:?}"),
    };
    let window = driver.window(WINDOW).unwrap();
    for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
        post_key_event(&window, kind, code, text);
    }
    driver.run_for(SETTLE);
}

fn post_key_event(window: &NSWindow, kind: NSEventType, code: u16, text: &str) {
    let text = NSString::from_str(text);
    let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            kind,
            NSPoint::ZERO,
            NSEventModifierFlags::empty(),
            NSProcessInfo::processInfo().systemUptime(),
            window.windowNumber(),
            None,
            &text,
            &text,
            false,
            code,
        )
        .expect("a key event");
    NSApplication::sharedApplication(mtm()).postEvent_atStart(&event, false);
}

/// The text a field shows.
fn text_of(field: &NSDatePicker) -> String {
    let formatter = NSDateFormatter::new();
    formatter.setCalendar(field.calendar().as_deref());
    formatter.setTimeZone(field.timeZone().as_deref());
    formatter.setDateFormat(Some(&NSString::from_str("G y-MM-dd HH:mm:ss")));
    formatter.stringFromDate(&field.dateValue()).to_string()
}

fn the_native_controls_are_appkits() {
    // High enough for all of them on macOS 15 too, whose date fields are 2 pt
    // higher: in a window too low for them they would shrink.
    let driver = app_of_height(520.0, || {
        let date = signal(day("2026-03-05"));
        let at = signal("2026-03-05T21:05:07".parse::<DateTime>().unwrap());
        let time = signal(at.get_untracked().time);
        Column::new()
            .padding(20.0)
            .gap(8.0)
            .child(DatePicker::new(date))
            .child(DatePicker::new(date).style(DatePickerStyle::Calendar))
            .child(TimePicker::new(time))
            .child(TimePicker::new(time).seconds(true))
            .child(DateTimePicker::new(at))
            .child(ColorPicker::new(signal(RED)))
            .child(DatePicker::new(date).control_style(ControlStyle::Themed))
            .child(ColorPicker::new(signal(RED)).control_style(ControlStyle::Themed))
            .into()
    });
    use NSDatePickerElementFlags as Flags;
    let dates: Vec<_> = of_kind(&driver, WidgetKind::DatePicker)
        .into_iter()
        .map(|id| {
            let view = driver.view(id).unwrap();
            let picker = view.downcast::<NSDatePicker>().expect("an NSDatePicker");
            (picker.datePickerStyle(), picker.datePickerElements())
        })
        .collect();
    let field = NSDatePickerStyle::TextFieldAndStepper;
    assert_eq!(
        dates,
        [
            (field, Flags::YearMonthDay),
            (NSDatePickerStyle::ClockAndCalendar, Flags::YearMonthDay),
            (field, Flags::HourMinute),
            (field, Flags::HourMinuteSecond),
            (field, Flags::YearMonthDay | Flags::HourMinute),
        ],
        "and none for the drawn one"
    );
    assert_eq!(of_kind(&driver, WidgetKind::ColorWell).len(), 1);
    assert!(shows(&well(&driver, 0), RED));
    // As big as AppKit needs, for any date.
    for kind in [WidgetKind::DatePicker, WidgetKind::ColorWell] {
        for id in of_kind(&driver, kind) {
            let view = driver.view(id).unwrap();
            let (fit, frame) = (view.fittingSize(), view.frame().size);
            assert!(
                frame.width >= fit.width && frame.height >= fit.height,
                "{kind:?}: {frame:?} for {fit:?}"
            );
        }
    }
}

fn a_date(driver: &MacosTestDriver, text: &str) -> bool {
    has_text(driver, &format!("due {text}"))
}

fn shown_date(date: Signal<Date>) -> Text {
    Text::dynamic(move || format!("due {}", date.get()))
}

fn a_calendar_reports_clicks_and_arrow_keys() {
    let mut driver = app(|| {
        let date = signal(day("2024-10-16"));
        Column::new()
            .padding(20.0)
            .child(shown_date(date))
            .child(
                DatePicker::new(date)
                    .style(DatePickerStyle::Calendar)
                    .on_change(|d| log(d.unwrap().to_string())),
            )
            .into()
    });
    let calendar = date_picker(&driver);
    click(&mut driver, &calendar, 90.0, 80.0);
    let clicked = take_log();
    assert_eq!(clicked.len(), 1, "one change for one click: {clicked:?}");
    let chosen = day(&clicked[0]);
    assert!(a_date(&driver, &clicked[0]));
    let id = only(&driver, WidgetKind::DatePicker);
    assert!(driver.snapshot(id).unwrap().focused);
    // On the day that is chosen already.
    click(&mut driver, &calendar, 90.0, 80.0);
    assert_eq!(take_log(), [""; 0]);
    // AppKit sends no action for these.
    driver
        .send_key(WINDOW, Key::ArrowRight, Modifiers::NONE)
        .unwrap();
    driver.pump(SETTLE);
    driver
        .send_key(WINDOW, Key::ArrowDown, Modifiers::NONE)
        .unwrap();
    driver.pump(SETTLE);
    let (next, week) = (chosen.add_days(1).unwrap(), chosen.add_days(8).unwrap());
    assert_eq!(take_log(), [next.to_string(), week.to_string()]);
}

fn a_field_reports_what_is_typed() {
    let mut driver = app(|| {
        let time = signal("21:05:30".parse::<Time>().unwrap());
        Column::new()
            .padding(20.0)
            .child(TimePicker::new(time).on_change(|t| log(t.to_string())))
            .child(
                Button::new("Done")
                    .role(ButtonRole::Default)
                    .on_click(|| log("done")),
            )
            .into()
    });
    driver.simulate_locale(Some("de_DE"));
    driver.pump(SETTLE);
    let id = only(&driver, WidgetKind::DatePicker);
    driver.perform(id, NativeAction::Focus);
    assert!(driver.snapshot(id).unwrap().focused);
    for key in ['0', '8'] {
        driver
            .send_key(WINDOW, Key::Character(key), Modifiers::NONE)
            .unwrap();
        driver.run_for(Duration::from_millis(50));
    }
    // Tab goes from the hour to the minute, still in the field.
    driver.send_key(WINDOW, Key::Tab, Modifiers::NONE).unwrap();
    driver.pump(SETTLE);
    assert!(driver.snapshot(id).unwrap().focused, "in the field");
    driver
        .send_key(WINDOW, Key::ArrowUp, Modifiers::NONE)
        .unwrap();
    driver.pump(SETTLE);
    let log = take_log();
    // The seconds, which it does not show, are kept.
    assert_eq!(log.last().map(String::as_str), Some("08:06:30"), "{log:?}");
    assert!(log.iter().all(|t| t.ends_with(":30")), "{log:?}");
    // Return is the default button's.
    driver
        .send_key(WINDOW, Key::Enter, Modifiers::NONE)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(take_log(), ["done"]);
    driver.simulate_locale(None);
}

fn assert_picker_window_key(driver: &MacosTestDriver) {
    let host = driver.window(WINDOW).unwrap();
    let key = NSApplication::sharedApplication(mtm()).keyWindow().unwrap();
    assert!(std::ptr::eq(&*host, &*key));
    assert!(
        host.isKeyWindow(),
        "the window must still accept the next click"
    );
}

fn a_fields_calendar_opens_and_closes() {
    let mut driver = app(|| {
        let date = signal(day("2024-10-16"));
        Column::new()
            .padding(20.0)
            .child(shown_date(date))
            .child(DatePicker::new(date))
            .child(
                Button::new("Cancel")
                    .role(ButtonRole::Cancel)
                    .on_click(|| log("cancel")),
            )
            .child(
                Button::new("OK")
                    .role(ButtonRole::Default)
                    .on_click(|| log("ok")),
            )
            .into()
    });
    let field = date_picker(&driver);
    let id = only(&driver, WidgetKind::DatePicker);
    // The key that closes it is no button's.
    for (key, button) in [(Key::Escape, "cancel"), (Key::Enter, "ok")] {
        open_calendar(&mut driver, &field);
        // Its keyboard is the field's.
        assert!(driver.snapshot(id).unwrap().focused);
        post_key(&mut driver, key);
        assert_eq!(overlay(), None, "{key:?} closes it");
        assert_picker_window_key(&driver);
        assert!(
            driver.snapshot(id).unwrap().focused,
            "{key:?} returns to the field"
        );
        assert_eq!(take_log(), [""; 0], "{key:?}");
        post_key(&mut driver, key);
        assert_eq!(take_log(), [button]);
    }
    assert!(a_date(&driver, "2024-10-16"));
    // On some systems AppKit takes a queued Escape before the window
    // sees it. Exercise the window's own handling and reopen by click.
    open_calendar(&mut driver, &field);
    driver
        .send_key(WINDOW, Key::Escape, Modifiers::NONE)
        .unwrap();
    driver.run_for(SETTLE);
    assert_eq!(overlay(), None, "direct Escape");
    assert_picker_window_key(&driver);
    assert!(driver.snapshot(id).unwrap().focused);
    assert_eq!(take_log(), [""; 0]);
    // An arrow key in it changes the date.
    open_calendar(&mut driver, &field);
    post_key(&mut driver, Key::ArrowDown);
    assert!(!a_date(&driver, "2024-10-16"), "{:?}", text_of(&field));
    assert!(overlay().is_some());
    post_key(&mut driver, Key::Escape);
    assert_eq!(overlay(), None);
    assert_picker_window_key(&driver);
    assert_eq!(take_log(), [""; 0]);
}

fn a_fields_calendar_goes_with_the_field() {
    let mut driver = app(|| {
        let (date, enabled, hidden, around, there) = (
            signal(day("2024-10-16")),
            signal(true),
            signal(false),
            signal(false),
            signal(true),
        );
        Column::new()
            .padding(20.0)
            .gap(8.0)
            .child(shown_date(date))
            .child(Button::new("disable").on_click(move || enabled.set(false)))
            .child(Button::new("hide").on_click(move || hidden.set(true)))
            .child(Button::new("hide around").on_click(move || around.set(true)))
            .child(Button::new("remove").on_click(move || there.set(false)))
            .child(Button::new("back").on_click(move || {
                enabled.set(true);
                hidden.set(false);
                around.set(false);
                there.set(true);
            }))
            .child(Button::new("other date").on_click(move || date.set(day("2025-02-03"))))
            .child(Column::new().hidden(around).child(Dyn::new(move || {
                match there.get() {
                    true => DatePicker::new(date)
                        .enabled(enabled)
                        .hidden(hidden)
                        .on_change(|d| log(format!("date {d:?}")))
                        .into(),
                    false => Text::new("gone").into(),
                }
            })))
            .child(TextInput::new())
            .into()
    });
    let press = |driver: &mut MacosTestDriver, name: &str| {
        let id = find_text(driver, name);
        driver.perform(id, NativeAction::Click);
        driver.run_for(SETTLE);
    };
    for name in ["disable", "hide", "hide around", "remove"] {
        let field = date_picker(&driver);
        open_calendar(&mut driver, &field);
        press(&mut driver, name);
        assert_eq!(overlay(), None, "{name}");
        assert_picker_window_key(&driver);
        assert!(a_date(&driver, "2024-10-16"), "{name}: no choice");
        assert_eq!(take_log(), [""; 0], "{name}");
        let focused = driver
            .widget_ids()
            .into_iter()
            .find(|&id| driver.snapshot(id).is_some_and(|s| s.focused));
        assert_eq!(focused, None, "{name}: the focus goes nowhere else");
        if name == "disable" {
            assert!(!field.isEnabled() && !field.isHidden());
        }
        press(&mut driver, "back");
    }
    // The app's date moves the open calendar, which stays.
    let field = date_picker(&driver);
    open_calendar(&mut driver, &field);
    press(&mut driver, "other date");
    assert!(overlay().is_some());
    assert_eq!(text_of(&field), "AD 2025-02-03 00:00:00");
    press(&mut driver, "disable");
    assert_eq!(overlay(), None);
    assert!(a_date(&driver, "2025-02-03"));
    assert_eq!(take_log(), [""; 0]);
}

fn a_calendar_closes_before_a_hosted_pane_collapses() {
    collapse_with_calendar(false);
}

fn a_calendar_closes_before_a_hosted_pane_toggles() {
    collapse_with_calendar(true);
}

fn collapse_with_calendar(toggle: bool) {
    use aluminium_core::protocol::{PaneRole, SplitPane};
    use aluminium_core::{Pane, SplitView};

    for index in [0, 2] {
        take_log();
        let mut driver = driver(
            App::new().window(
                Window::new("Dates", || {
                    let pane = || {
                        Pane::new(
                            Column::new().padding(24.0).child(
                                DatePicker::new(signal(day("2024-10-16")))
                                    .on_change(|_| log("changed")),
                            ),
                        )
                        .collapsible()
                    };
                    SplitView::new()
                        .pane(pane().size(220.0).sidebar())
                        .pane(Pane::new(Text::new("Content")).size(360.0))
                        .pane(pane().inspector())
                        .into()
                })
                .size(900.0, 500.0),
            ),
        );
        let controller = driver.sidebar_controller(WINDOW).expect("hosted split");
        let item = controller.splitViewItems().objectAtIndex(index);
        let fields = of_kind(&driver, WidgetKind::DatePicker);
        let field = driver
            .view(fields[index / 2])
            .unwrap()
            .downcast::<NSDatePicker>()
            .unwrap();
        assert!(!item.isCollapsed());
        open_calendar(&mut driver, &field);
        if toggle {
            // Send the action directly, as a menu can, bypassing the toolbar.
            // SAFETY: both actions accept a nil sender.
            unsafe {
                if index == 0 {
                    controller.toggleSidebar(None);
                } else {
                    controller.toggleInspector(None);
                }
            }
        } else {
            let mut panes = vec![
                SplitPane::new(220.0)
                    .role(PaneRole::Sidebar)
                    .collapsible(true),
                SplitPane::new(360.0),
                SplitPane::new(318.0)
                    .role(PaneRole::Inspector)
                    .collapsible(true),
            ];
            panes[index].collapsed = true;
            panes[index].size = 0.0;
            let id = only(&driver, WidgetKind::SplitView);
            driver.apply(vec![Mutation::SetProp {
                id,
                prop: Prop::SplitPanes(panes),
            }]);
        }
        assert_eq!(overlay(), None, "as pane {index} starts collapsing");
        assert!(driver.pump_until(Duration::from_secs(3), |_| item.isCollapsed()));
        driver.run_for(SETTLE);
        assert_eq!(overlay(), None);
        assert_eq!(take_log(), [""; 0]);
    }
}

fn a_calendar_closes_when_the_app_moves_focus() {
    let mut driver = app(|| {
        let date = signal(day("2024-10-16"));
        Column::new()
            .padding(20.0)
            .child(shown_date(date))
            .child(DatePicker::new(date).on_change(|_| log("changed")))
            .child(TextInput::new())
            .child(
                Button::new("Cancel")
                    .role(ButtonRole::Cancel)
                    .on_click(|| log("cancel")),
            )
            .into()
    });
    let field = date_picker(&driver);
    let owner = only(&driver, WidgetKind::DatePicker);
    let input = only(&driver, WidgetKind::TextInput);
    open_calendar(&mut driver, &field);
    driver.apply(vec![Mutation::Focus { id: owner }]);
    assert!(overlay().is_some(), "the same field keeps its calendar");
    driver.apply(vec![Mutation::Focus { id: input }]);
    driver.run_for(SETTLE);
    assert_eq!(overlay(), None);
    assert!(driver.snapshot(input).unwrap().focused);
    assert!(!driver.snapshot(owner).unwrap().focused);
    assert_picker_window_key(&driver);
    // A native focus move without a click goes through the same loss.
    open_calendar(&mut driver, &field);
    driver.perform(input, NativeAction::Focus);
    driver.run_for(SETTLE);
    assert_eq!(overlay(), None);
    assert!(driver.snapshot(input).unwrap().focused);
    assert!(a_date(&driver, "2024-10-16"));
    assert_eq!(take_log(), [""; 0]);
}

fn calendar_with_companion() -> (MacosTestDriver, Retained<NSDatePicker>) {
    let mut driver = app(|| {
        let date = signal(day("2024-10-16"));
        Column::new()
            .padding(20.0)
            .child(shown_date(date))
            .child(DatePicker::new(date).on_change(|_| log("changed")))
            .into()
    });
    let field = date_picker(&driver);
    open_calendar(&mut driver, &field);
    driver
        .core()
        .handle()
        .run_on_ui(|| {
            aluminium_core::runtime::open_window(
                Window::new("Companion", || {
                    Column::new()
                        .child(
                            TextInput::new()
                                .autofocus()
                                .on_focus(|got| log(if got { "focused" } else { "blurred" })),
                        )
                        .child(
                            TextInput::new()
                                .text(|| "second".into())
                                .on_focus(|_| log("second")),
                        )
                        .into()
                })
                .size(300.0, 180.0),
            );
        })
        .unwrap();
    assert!(driver.pump_until(Duration::from_secs(3), |d| {
        d.window(WindowId(2)).is_some_and(|w| w.isKeyWindow())
    }));
    driver.run_for(SETTLE);
    assert_eq!(take_log(), ["focused"]);
    make_key(&mut driver, WINDOW);
    driver.run_for(SETTLE);
    assert_eq!(take_log(), ["blurred"]);
    (driver, field)
}

fn the_date_field_recovers_focus_after_another_window_opens() {
    let (driver, _) = calendar_with_companion();
    assert_picker_window_key(&driver);
    let owner = only(&driver, WidgetKind::DatePicker);
    assert!(driver.snapshot(owner).unwrap().focused);
    assert!(a_date(&driver, "2024-10-16"));
}

fn a_background_responder_change_leaves_the_calendar_alone() {
    let (mut driver, field) = calendar_with_companion();
    // AppKit may have dismissed the panel when the companion became key.
    if overlay().is_none() {
        open_calendar(&mut driver, &field);
    }
    let second = driver.view(find_text(&driver, "second")).unwrap();
    let background = driver.window(WindowId(2)).unwrap();
    assert_picker_window_key(&driver);
    assert!(!background.isKeyWindow());
    assert!(background.makeFirstResponder(Some(&second)));
    driver.run_for(SETTLE);
    assert_eq!(take_log(), [""; 0]);
    assert!(overlay().is_some());
    let owner = only(&driver, WidgetKind::DatePicker);
    assert!(driver.snapshot(owner).unwrap().focused);
    assert_picker_window_key(&driver);
    assert!(!background.isKeyWindow());
    post_key(&mut driver, Key::ArrowDown);
    assert!(!a_date(&driver, "2024-10-16"));
    assert_eq!(take_log(), ["changed"]);
    post_key(&mut driver, Key::Escape);
    assert_picker_window_key(&driver);
}

fn unbound_modified_escape_keeps_the_calendar_window_usable() {
    let mut driver = app(|| {
        Column::new()
            .padding(20.0)
            .child(DatePicker::new(signal(day("2024-10-16"))).on_change(|_| log("changed")))
            .child(
                Button::new("Cancel")
                    .role(ButtonRole::Cancel)
                    .on_click(|| log("cancel")),
            )
            .into()
    });
    let field = date_picker(&driver);
    open_calendar(&mut driver, &field);
    driver
        .send_key(WINDOW, Key::Escape, Modifiers::SHIFT)
        .unwrap();
    driver.run_for(SETTLE);
    assert_picker_window_key(&driver);
    let owner = only(&driver, WidgetKind::DatePicker);
    assert!(driver.snapshot(owner).unwrap().focused);
    assert_eq!(take_log(), [""; 0]);
    if overlay().is_some() {
        post_key(&mut driver, Key::Escape);
    }
    open_calendar(&mut driver, &field);
    post_key(&mut driver, Key::Escape);
    assert_picker_window_key(&driver);
    assert_eq!(take_log(), [""; 0]);
}

fn a_modified_escape_is_a_shortcut_with_a_calendar_open() {
    let mut driver = app(|| {
        Column::new()
            .padding(20.0)
            .child(DatePicker::new(signal(day("2024-10-16"))))
            .child(
                Button::new("Shortcut")
                    .shortcut(aluminium_core::Shortcut::new(Key::Escape, Modifiers::SHIFT))
                    .on_click(|| log("shortcut")),
            )
            .into()
    });
    let field = date_picker(&driver);
    open_calendar(&mut driver, &field);
    driver
        .send_key(WINDOW, Key::Escape, Modifiers::SHIFT)
        .unwrap();
    driver.run_for(SETTLE);
    assert_eq!(take_log(), ["shortcut"]);
    assert!(overlay().is_some());
    post_key(&mut driver, Key::Escape);
    assert_eq!(overlay(), None);
    assert_eq!(take_log(), [""; 0]);
}

fn a_kept_date_field_reapplies_its_frame() {
    use aluminium_core::protocol::DateStyle;
    use objc2_app_kit::NSUserInterfaceLayoutDirection as Direction;

    let mut driver = app(|| {
        Column::new()
            .padding(20.0)
            .child(DatePicker::new(signal(day("2024-10-16"))))
            .into()
    });
    let id = only(&driver, WidgetKind::DatePicker);
    let field = date_picker(&driver);
    let slot = driver.snapshot(id).unwrap().frame;
    let adjusted = NSProcessInfo::processInfo()
        .operatingSystemVersion()
        .majorVersion
        == 26;
    let check = |driver: &MacosTestDriver, left: f64| {
        let frame = field.frame();
        let expanded = adjusted && left != 0.0;
        assert_eq!(
            frame.origin.x,
            f64::from(slot.x) - if expanded { left } else { 0.0 }
        );
        assert_eq!(
            frame.size.width,
            f64::from(slot.width) + if expanded { 5.0 } else { 0.0 }
        );
        assert_eq!(driver.snapshot(id).unwrap().frame, slot);
    };
    let set =
        |driver: &mut MacosTestDriver, prop| driver.apply(vec![Mutation::SetProp { id, prop }]);
    field.setUserInterfaceLayoutDirection(Direction::LeftToRight);
    check(&driver, 1.0);
    set(&mut driver, Prop::ControlSize(ControlSize::Small));
    check(&driver, 0.0);
    set(&mut driver, Prop::ControlSize(ControlSize::Regular));
    check(&driver, 1.0);
    set(&mut driver, Prop::DateStyle(DateStyle::Calendar));
    check(&driver, 0.0);
    set(&mut driver, Prop::DateStyle(DateStyle::Field));
    check(&driver, 1.0);
    field.setUserInterfaceLayoutDirection(Direction::RightToLeft);
    check(&driver, 4.0);
    field.setUserInterfaceLayoutDirection(Direction::LeftToRight);
    check(&driver, 1.0);
}

/// A calendar can cover multiple fields. Disabling a neighbour must
/// leave the calendar open and the focus on the original field.
fn only_the_owning_field_has_calendar_focus() {
    for (own, count, bottom) in [(0, 3, false), (1, 3, false), (2, 3, false), (6, 7, true)] {
        let mut driver = app(move || {
            let date = signal(day("2024-10-16"));
            let fields = (0..count).map(|i| {
                let enabled = signal(true);
                let field = DatePicker::new(date).enabled(enabled);
                // Also exercise a field wider than the calendar.
                let field = if bottom { field.width(200.0) } else { field };
                Row::new()
                    .gap(120.0)
                    .child(field)
                    .child(Button::new(format!("disable {i}")).on_click(move || enabled.set(false)))
            });
            let mut column = Column::new().padding(20.0).gap(2.0);
            if bottom {
                column = column.child(Spacer::new()).grow();
            }
            fields.fold(column, Column::child).into()
        });
        // At the bottom of the screen AppKit pushes the panel upwards.
        if bottom {
            driver
                .window(WINDOW)
                .unwrap()
                .setFrameOrigin(NSPoint::new(60.0, 0.0));
            driver.run_for(SETTLE);
        }
        let ids = of_kind(&driver, WidgetKind::DatePicker);
        let view = driver.view(ids[own]).unwrap();
        open_calendar(&mut driver, &view.downcast::<NSDatePicker>().unwrap());
        let focused = |driver: &MacosTestDriver| -> Vec<usize> {
            (0..count)
                .filter(|&i| driver.snapshot(ids[i]).unwrap().focused)
                .collect()
        };
        assert_eq!(focused(&driver), [own]);
        // Disable the owner last.
        for i in (1..=count).map(|offset| (own + offset) % count) {
            assert!(overlay().is_some(), "{own}: open until {i}");
            assert_eq!(focused(&driver), [own], "before {i}");
            let id = find_text(&driver, &format!("disable {i}"));
            driver.perform(id, NativeAction::Click);
            driver.run_for(SETTLE);
        }
        assert_eq!(overlay(), None, "{own}");
        assert!(focused(&driver).is_empty(), "{own}");
    }
}

fn a_date_outside_the_limits_is_shown_and_a_choice_is_kept_in_them() {
    let mut driver = app(|| {
        let date = signal(day("2024-12-24"));
        Column::new()
            .padding(20.0)
            .child(shown_date(date))
            .child(
                DatePicker::new(date)
                    .range(day("2024-10-07")..=day("2024-10-25"))
                    .on_change(|d| log(d.unwrap().to_string())),
            )
            .into()
    });
    let field = date_picker(&driver);
    assert_eq!(text_of(&field), "AD 2024-12-24 00:00:00");
    assert_eq!(take_log(), [""; 0], "showing it is no choice");
    let id = only(&driver, WidgetKind::DatePicker);
    let choose = |driver: &mut MacosTestDriver, date: &str| {
        let at = format!("{date}T00:00:00").parse().unwrap();
        driver.perform(id, NativeAction::SetDate(at));
        driver.pump(SETTLE);
    };
    // Between the last day and the one shown: AppKit lets it, the core not.
    choose(&mut driver, "2024-11-15");
    assert_eq!(take_log(), ["2024-10-25"]);
    assert_eq!(text_of(&field), "AD 2024-10-25 00:00:00");
    choose(&mut driver, "2024-10-10");
    assert_eq!(take_log(), ["2024-10-10"]);
    choose(&mut driver, "2023-01-01");
    assert_eq!(take_log(), ["2024-10-07"]);
    assert_eq!(text_of(&field), "AD 2024-10-07 00:00:00");
}

/// Any year, and an hour that the clocks of some zone skip.
fn any_date_goes_through_appkit_unchanged() {
    let mut driver = app(|| {
        let at = signal("2026-03-05T21:05:00".parse::<DateTime>().unwrap());
        let texts = [
            "1582-10-15T12:00:00",
            "1901-12-13T00:00:00",
            "2026-03-29T02:30:00",
            "2028-02-29T23:59:00",
            "9999-12-31T23:59:00",
        ];
        let mut column = Column::new()
            .padding(20.0)
            .child(DateTimePicker::new(at).on_change(|d| log(d.to_string())));
        for text in texts {
            column = column.child(
                Button::new(text).on_click(move || at.set(text.parse::<DateTime>().unwrap())),
            );
        }
        column.into()
    });
    let field = date_picker(&driver);
    let id = only(&driver, WidgetKind::DatePicker);
    for button in of_kind(&driver, WidgetKind::Button) {
        let text = driver.snapshot(button).unwrap().text.unwrap();
        driver.perform(button, NativeAction::Click);
        driver.pump(SETTLE);
        let year = text[..4].parse::<u32>().unwrap();
        let shown = format!("AD {year}{}", text[4..].replace('T', " "));
        assert_eq!(text_of(&field), shown);
        assert_eq!(take_log(), [""; 0], "{text}: showing it is no choice");
        // And back: a minute less.
        let at = text.parse::<DateTime>().unwrap();
        let minute = at.time.minute ^ 1;
        let other = DateTime::new(at.date, Time::new(at.time.hour, minute, 0).unwrap());
        driver.perform(id, NativeAction::SetDate(other));
        driver.pump(SETTLE);
        assert_eq!(take_log(), [other.to_string()]);
    }
}

fn a_field_follows_the_systems_locale() {
    let mut driver = app(|| {
        let at = signal("2026-03-05T21:05:00".parse::<DateTime>().unwrap());
        Column::new()
            .padding(20.0)
            .align(Align::Start)
            .child(DateTimePicker::new(at).on_change(|d| log(d.to_string())))
            .into()
    });
    let field = date_picker(&driver);
    let width = |driver: &mut MacosTestDriver, locale: &str| {
        driver.simulate_locale(Some(locale));
        driver.run_for(QUIET);
        let field = date_picker(driver);
        let identifier = field.locale().unwrap().localeIdentifier().to_string();
        assert_eq!(identifier, locale);
        let (frame, fit) = (field.frame().size, field.fittingSize());
        assert!(
            // Its width is for the widest date.
            frame.width >= fit.width && frame.width <= fit.width + 8.0,
            "{locale}: {frame:?} for {fit:?}"
        );
        frame.width
    };
    let german = width(&mut driver, "de_DE");
    let korean = width(&mut driver, "ko_KR");
    assert_ne!(german, korean, "오후 takes room");
    assert_eq!(text_of(&field), "AD 2026-03-05 21:05:00");
    assert!(std::ptr::eq(&*date_picker(&driver), &*field), "in place");
    assert_eq!(take_log(), [""; 0], "a new language is no choice");
    driver.simulate_locale(None);
}

/// `label` and `value` of the tree's line with `id`.
fn spoken(tree: &str, id: &str) -> (String, String) {
    let line = tree
        .lines()
        .find(|l| l.contains(&format!("id={id:?}")))
        .unwrap_or_else(|| panic!("no {id} in\n{tree}"));
    let label = line.split('"').nth(1).unwrap_or_default().to_owned();
    let value = line.split(" value=").nth(1).unwrap_or_default();
    (
        label,
        value.split('"').nth(1).unwrap_or_default().to_owned(),
    )
}

/// Assistive technology hears the same name and value from both looks.
fn names_and_values_are_the_drawn_ones() {
    let mut driver = app(|| {
        let date = signal(day("2026-03-05"));
        let time = signal("21:05:30".parse::<Time>().unwrap());
        let color = signal(RED);
        let mut column = Column::new().padding(20.0).gap(8.0);
        for (look, style) in [
            ("native", ControlStyle::Native),
            ("drawn", ControlStyle::Themed),
        ] {
            column = column
                .child(
                    DatePicker::new(date)
                        .control_style(style)
                        .a11y_label("Due")
                        .test_id(format!("{look}.date")),
                )
                .child(
                    TimePicker::new(time)
                        .control_style(style)
                        .a11y_label("At")
                        .test_id(format!("{look}.time")),
                )
                .child(
                    ColorPicker::new(color)
                        .control_style(style)
                        .a11y_label("Accent")
                        .test_id(format!("{look}.color")),
                );
        }
        column
            .child(Button::new("change").on_click(move || {
                date.set(day("2027-04-06"));
                color.set(BLUE);
            }))
            .into()
    });
    for step in ["at first", "changed"] {
        let tree = driver.accessibility_tree().expect("a tree");
        for (part, label) in [("date", "Due"), ("time", "At"), ("color", "Accent")] {
            let native = spoken(&tree, &format!("native.{part}"));
            assert_eq!(native, spoken(&tree, &format!("drawn.{part}")), "{step}");
            assert_eq!(native.0, label, "{tree}");
            assert!(!native.1.is_empty(), "{tree}");
        }
        assert!(tree.contains("calendar \"Due\""), "{tree}");
        assert!(tree.contains("color-well \"Accent\""), "{tree}");
        let button = find_text(&driver, "change");
        driver.perform(button, NativeAction::Click);
        driver.pump(SETTLE);
    }
}

fn an_optional_date_empties_and_comes_back() {
    let mut driver = app(|| {
        let date = signal(None::<Date>);
        Column::new()
            .padding(20.0)
            .child(Text::dynamic(move || {
                format!("due {:?}", date.get().map(|d| d.to_string()))
            }))
            .child(
                DatePicker::optional(date)
                    .empty_label("Add date")
                    .test_id("due"),
            )
            .child(Button::new("empty").on_click(move || date.set(None)))
            .into()
    });
    for _ in 0..2 {
        assert_eq!(of_kind(&driver, WidgetKind::DatePicker).len(), 0);
        let add = find_text(&driver, "Add date");
        driver.perform(add, NativeAction::Click);
        driver.run_for(SETTLE);
        let id = only(&driver, WidgetKind::DatePicker);
        assert!(driver.snapshot(id).unwrap().focused, "it takes the focus");
        assert!(!has_text(&driver, "due None"));
        // With its calendar open.
        let field = date_picker(&driver);
        open_calendar(&mut driver, &field);
        let empty = find_text(&driver, "empty");
        driver.perform(empty, NativeAction::Click);
        driver.run_for(SETTLE);
        assert_eq!(overlay(), None);
        assert!(has_text(&driver, "due None"));
    }
}

fn hex(Rgba { r, g, b, a }: Rgba) -> String {
    format!("{r:02X}{g:02X}{b:02X}{a:02X}")
}

/// Two wells, `A` and `B`, which log what they hear.
fn two_wells(update: ColorUpdate) -> MacosTestDriver {
    app(move || {
        let (a, b) = (signal(RED), signal(BLUE));
        let (enabled, hidden, there) = (signal(true), signal(false), signal(true));
        Column::new()
            .padding(20.0)
            .gap(8.0)
            .align(Align::Start)
            .child(Text::dynamic(move || {
                format!("{} {}", hex(a.get()), hex(b.get()))
            }))
            .child(Column::new().hidden(hidden).child(Dyn::new(move || {
                match there.get() {
                    true => ColorPicker::new(a)
                        .update(update)
                        .enabled(enabled)
                        .on_change(|c| log(format!("A {}", hex(c))))
                        .into(),
                    false => Text::new("gone").into(),
                }
            })))
            .child(
                ColorPicker::new(b)
                    .update(update)
                    .alpha(true)
                    .on_change(|c| log(format!("B {}", hex(c)))),
            )
            .child(Button::new("disable").on_click(move || enabled.set(false)))
            .child(Button::new("hide around").on_click(move || hidden.set(true)))
            .child(Button::new("remove").on_click(move || there.set(false)))
            .child(Button::new("back").on_click(move || {
                enabled.set(true);
                hidden.set(false);
                there.set(true);
            }))
            .child(Button::new("green").on_click(move || a.set(GREEN)))
            .into()
    })
}

fn the_colour_panel_sets_the_active_well() {
    let mut driver = two_wells(ColorUpdate::Live);
    let (a, b) = (well(&driver, 0), well(&driver, 1));
    click_well(&mut driver, &a);
    assert!(!b.isActive());
    panel().setColor(&ns(GREEN));
    driver.run_for(SETTLE);
    assert_eq!(take_log(), ["A 00FF00FF"], "once");
    assert!(shows(&a, GREEN) && shows(&b, BLUE));
    // The app's colour goes to the panel and is not heard back.
    panel().setColor(&ns(BLUE));
    driver.run_for(SETTLE);
    take_log();
    let green = find_text(&driver, "green");
    driver.perform(green, NativeAction::Click);
    driver.run_for(SETTLE);
    assert_eq!(take_log(), [""; 0]);
    assert!(shows(&a, GREEN));
    let shown = panel().color();
    let shown = shown.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace());
    assert_eq!(shown.map(|c| c.greenComponent().round()), Some(1.0));
    // A colour outside sRGB is brought into it.
    let wide = NSColor::colorWithDisplayP3Red_green_blue_alpha(0.0, 1.0, 0.0, 1.0);
    panel().setColor(&NSColor::redColor());
    driver.run_for(SETTLE);
    take_log();
    panel().setColor(&wide);
    driver.run_for(SETTLE);
    assert_eq!(take_log(), ["A 00FF00FF"]);
    // By key, too.
    let id = of_kind(&driver, WidgetKind::ColorWell)[1];
    make_key(&mut driver, WINDOW);
    driver.perform(id, NativeAction::Focus);
    driver
        .send_key(WINDOW, Key::Space, Modifiers::NONE)
        .unwrap();
    driver.run_for(SETTLE);
    assert!(b.isActive() && !a.isActive(), "Space opens it");
    assert!(shows(&b, BLUE), "with its own colour");
    // The user closes the panel; the next click opens it again.
    panel().close();
    driver.run_for(SETTLE);
    assert!(!b.isActive());
    assert_eq!(take_log(), [""; 0]);
    click_well(&mut driver, &a);
}

fn views(view: &NSView) -> Vec<Retained<NSView>> {
    let mut all = vec![view.retain()];
    for child in view.subviews().iter() {
        all.extend(views(&child));
    }
    all
}

/// Drag across the panel's colour wheel.
fn drag_in_panel(driver: &mut MacosTestDriver) {
    let events = drag_on_wheel();
    pointer(driver, &panel(), &events);
}

/// The events of a drag over the panel's wheel.
fn drag_on_wheel() -> Vec<(NSEventType, NSPoint)> {
    let panel = panel();
    let content = panel.contentView().expect("content");
    let wheel = views(&content)
        .into_iter()
        .find(|v| {
            let name = v.class().name().to_string_lossy();
            name.ends_with("NSColorPickerWheelView")
        })
        .expect("a colour wheel");
    let area = wheel.convertRect_toView(wheel.bounds(), None);
    let at = |dx: f64| {
        NSPoint::new(
            area.origin.x + area.size.width / 2.0 + 10.0 + dx,
            area.origin.y + area.size.height / 2.0,
        )
    };
    let mut events = vec![(NSEventType::LeftMouseDown, at(0.0))];
    events.extend((1..=4).map(|i| (NSEventType::LeftMouseDragged, at(8.0 * f64::from(i)))));
    events.push((NSEventType::LeftMouseUp, at(32.0)));
    events
}

/// The pointer moves over the wheel, and is let go of.
fn a_drag_in_the_colour_panel_ends_with_a_commit() {
    for update in [ColorUpdate::Live, ColorUpdate::OnCommit] {
        let mut driver = two_wells(update);
        let a = well(&driver, 0);
        click_well(&mut driver, &a);
        panel().setMode(NSColorPanelMode::Wheel);
        driver.run_for(Duration::from_millis(500));
        take_log();
        drag_in_panel(&mut driver);
        let heard = take_log();
        let last = heard.last().unwrap_or_else(|| {
            let names: Vec<_> = views(&panel().contentView().unwrap())
                .iter()
                .map(|v| format!("{} {:?}", v.class().name().to_string_lossy(), v.frame()))
                .collect();
            panic!("the drag is not heard: {names:#?}")
        });
        assert!(has_text(&driver, &format!("{} 0000FFFF", &last[2..])));
        match update {
            ColorUpdate::Live => assert!(heard.len() > 1, "each step: {heard:?}"),
            _ => assert_eq!(heard.len(), 1, "the last one only"),
        }
    }
}

/// Run `step` again and again, also while AppKit follows a drag, until it
/// returns `false`.
fn every(time: Duration, step: impl FnMut() -> bool + 'static) {
    let step = RefCell::new(step);
    let block = RcBlock::new(move |timer: NonNull<NSTimer>| {
        if !step.borrow_mut()() {
            // SAFETY: the timer is alive while its block runs.
            unsafe { timer.as_ref() }.invalidate();
        }
    });
    // SAFETY: the block takes the timer, as the API requires; the mode is
    // Foundation's immutable common-modes constant.
    unsafe {
        let timer = NSTimer::timerWithTimeInterval_repeats_block(time.as_secs_f64(), true, &block);
        NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
    }
}

/// The button is up, and its release never came: something else took the
/// pointer. The choice is made once, with whatever happens next.
fn a_drag_whose_release_never_comes_is_one_choice() {
    for update in [ColorUpdate::Live, ColorUpdate::OnCommit] {
        for next in ["the pointer moves", "a key", "the panel closes"] {
            let what = format!("{update:?}, {next}");
            let mut driver = two_wells(update);
            let a = well(&driver, 0);
            click_well(&mut driver, &a);
            panel().setMode(NSColorPanelMode::Wheel);
            driver.run_for(Duration::from_millis(500));
            let id = of_kind(&driver, WidgetKind::ColorWell)[0];
            driver.take_color_reports(id);
            take_log();
            let mut events = drag_on_wheel();
            let up = events.pop().expect("the release");
            let window = driver.window(WINDOW).unwrap();
            // What the app has heard before AppKit is let out of the drag.
            let heard = Rc::new(RefCell::new(Vec::new()));
            let (h, mut n) = (heard.clone(), 0);
            every(Duration::from_millis(100), move || {
                n += 1;
                match n {
                    1 => {
                        for &(kind, at) in &events {
                            post_pointer(&panel(), kind, at);
                        }
                    }
                    5 => match next {
                        "the pointer moves" => {
                            post_pointer(&panel(), NSEventType::MouseMoved, up.1)
                        }
                        "a key" => post_key_event(&window, NSEventType::KeyDown, 125, "\u{f701}"),
                        _ => panel().close(),
                    },
                    10 => h.borrow_mut().extend(take_log()),
                    11 => post_pointer(&panel(), up.0, up.1),
                    _ => {}
                }
                n < 11
            });
            driver.run_for(Duration::from_millis(2000));
            let told = driver.take_color_reports(id);
            let finals = told.iter().filter(|(_, committed)| *committed).count();
            assert_eq!(finals, 1, "{what}: {told:?}");
            assert!(told.last().unwrap().1, "{what}: {told:?}");
            assert_eq!(take_log(), [""; 0], "{what}: heard by now");
            assert!(!heard.borrow().is_empty(), "{what}");
        }
    }
}

/// Take only events that a tracking loop is interested in.
fn tracking_event(mask: NSEventMask, seconds: f64) -> Option<Retained<NSEvent>> {
    NSApplication::sharedApplication(mtm()).nextEventMatchingMask_untilDate_inMode_dequeue(
        mask,
        Some(&NSDate::dateWithTimeIntervalSinceNow(seconds)),
        // SAFETY: AppKit's immutable mode constant.
        unsafe { NSEventTrackingRunLoopMode },
        true,
    )
}

/// In a tracking loop that takes only the drag's events, the next
/// unrelated event waits in the queue and never becomes current.
fn a_lost_release_ends_a_drag_that_has_a_loop_of_its_own() {
    let next = |kind: NSEventType| match kind {
        NSEventType::KeyDown => {
            let window = NSApplication::sharedApplication(mtm()).keyWindow();
            post_key_event(&window.expect("a key window"), kind, 125, "\u{f701}");
        }
        kind => post_pointer(&panel(), kind, NSPoint::new(60.0, 60.0)),
    };
    for (kind, old_key) in [
        (NSEventType::MouseMoved, false),
        (NSEventType::KeyDown, false),
        (NSEventType::LeftMouseDown, false),
        (NSEventType::MouseMoved, true),
    ] {
        let mut driver = two_wells(ColorUpdate::OnCommit);
        let a = well(&driver, 0);
        click_well(&mut driver, &a);
        take_log();
        if old_key {
            // The tracking loop will leave this earlier key waiting even
            // after the drag and the next pointer move have arrived.
            next(NSEventType::KeyDown);
        }
        let drag = NSEventMask::LeftMouseDragged | NSEventMask::LeftMouseUp;
        for color in [GREEN, BLUE] {
            next(NSEventType::LeftMouseDragged);
            assert!(tracking_event(drag, 0.5).is_some());
            panel().setColor(&ns(color));
            assert!(tracking_event(drag, 0.25).is_none());
            assert_eq!(take_log(), [""; 0], "{kind:?}: the drag goes on");
        }
        next(kind);
        assert!(tracking_event(drag, 0.5).is_none());
        assert_eq!(take_log(), ["A 0000FFFF"], "{kind:?}");
        // The event still belongs to AppKit. Take it out here so the
        // extra press cannot start a real drag without a release.
        if old_key {
            assert!(tracking_event(NSEventMask::KeyDown, 0.0).is_some());
        }
        assert!(tracking_event(NSEventMask(1 << kind.0), 0.0).is_some());
        driver.run_for(SETTLE);
        assert_eq!(take_log(), [""; 0], "{kind:?}: once");
    }
}

/// A key can arrive while the user is holding the button, or before
/// AppKit has processed the whole drag. Neither is a lost release.
fn a_queued_key_cannot_end_a_held_or_backlogged_drag() {
    for held in [true, false] {
        let mut driver = two_wells(ColorUpdate::OnCommit);
        let a = well(&driver, 0);
        click_well(&mut driver, &a);
        let id = of_kind(&driver, WidgetKind::ColorWell)[0];
        let at = NSPoint::new(50.0, 50.0);
        take_log();
        post_pointer(&panel(), NSEventType::LeftMouseDragged, at);
        assert!(tracking_event(NSEventMask::LeftMouseDragged, 0.5).is_some());
        if held {
            driver.perform(
                id,
                NativeAction::SetColor {
                    color: GREEN,
                    committed: false,
                },
            );
        } else {
            panel().setColor(&ns(GREEN));
        }
        post_key_event(&panel(), NSEventType::KeyDown, 125, "\u{f701}");
        if !held {
            post_pointer(&panel(), NSEventType::LeftMouseUp, at);
        }
        assert!(tracking_event(NSEventMask::LeftMouseDragged, 0.25).is_none());
        assert_eq!(take_log(), [""; 0], "held: {held}");
        assert!(tracking_event(NSEventMask::KeyDown, 0.0).is_some());
        if held {
            choose(&mut driver, id, GREEN, true);
        } else {
            assert!(tracking_event(NSEventMask::LeftMouseUp, 0.0).is_some());
            driver.run_for(SETTLE);
        }
        assert_eq!(take_log(), ["A 00FF00FF"], "held: {held}");
    }
}

/// A busy app gets the events of a drag late, when the user has let go of
/// the button already. It is over with its last event, not before.
fn a_drag_heard_late_is_still_one_choice() {
    for update in [ColorUpdate::Live, ColorUpdate::OnCommit] {
        let mut driver = two_wells(update);
        let a = well(&driver, 0);
        click_well(&mut driver, &a);
        panel().setMode(NSColorPanelMode::Wheel);
        driver.run_for(Duration::from_millis(500));
        let id = of_kind(&driver, WidgetKind::ColorWell)[0];
        driver.take_color_reports(id);
        // Longer apart than the backend looks for the release.
        let mut left = drag_on_wheel().into_iter();
        every(Duration::from_millis(100), move || {
            let next = left.next();
            if let Some((kind, at)) = next {
                post_pointer(&panel(), kind, at);
            }
            next.is_some()
        });
        driver.run_for(Duration::from_millis(1500));
        let told = driver.take_color_reports(id);
        let finals = told.iter().filter(|(_, committed)| *committed).count();
        assert_eq!(finals, 1, "{update:?}: {told:?}");
        assert!(told.last().unwrap().1, "{update:?}: {told:?}");
        assert_eq!(told.len() > 1, update == ColorUpdate::Live, "{told:?}");
    }
}

/// A colour still on its way when another well takes the panel is the first
/// one's, before the second has any.
fn another_well_commits_the_first() {
    let mut driver = two_wells(ColorUpdate::OnCommit);
    let ids = of_kind(&driver, WidgetKind::ColorWell);
    let (a, b) = (well(&driver, 0), well(&driver, 1));
    click_well(&mut driver, &a);
    let going = NativeAction::SetColor {
        color: GREEN,
        committed: false,
    };
    driver.perform(ids[0], going);
    driver.run_for(QUIET);
    assert_eq!(take_log(), [""; 0], "it is not over");
    click_well(&mut driver, &b);
    assert!(!a.isActive());
    assert_eq!(take_log(), ["A 00FF00FF"]);
    assert!(shows(&b, BLUE), "B starts with its own");
    panel().setColor(&ns(RED));
    driver.run_for(SETTLE);
    assert_eq!(take_log(), ["B FF0000FF"]);
    assert!(shows(&a, GREEN), "and A has its own");
    // The panel closing ends a choice, too.
    let going = NativeAction::SetColor {
        color: BLUE,
        committed: false,
    };
    driver.perform(ids[1], going);
    panel().close();
    driver.run_for(SETTLE);
    assert_eq!(take_log(), ["B 0000FFFF"]);
}

fn the_panel_never_writes_to_a_well_that_has_gone() {
    let mut driver = two_wells(ColorUpdate::OnCommit);
    for name in ["disable", "hide around", "remove"] {
        let a = well(&driver, 0);
        click_well(&mut driver, &a);
        let id = of_kind(&driver, WidgetKind::ColorWell)[0];
        let going = NativeAction::SetColor {
            color: GREEN,
            committed: false,
        };
        driver.perform(id, going);
        let button = find_text(&driver, name);
        driver.perform(button, NativeAction::Click);
        driver.run_for(QUIET);
        assert!(!a.isActive(), "{name}");
        assert!(!panel().isVisible(), "{name}: nothing to choose for");
        panel().setColor(&ns(BLUE));
        driver.run_for(QUIET);
        assert_eq!(take_log(), [""; 0], "{name}");
        assert!(has_text(&driver, "FF0000FF 0000FFFF"), "{name}");
        if name == "disable" {
            assert!(shows(&a, RED), "it shows the app's colour again");
            // An assistive app presses it all the same.
            // SAFETY: `performClick:` takes a nullable sender.
            unsafe { a.performClick(None) };
            a.activate(true);
            assert!(!a.isActive());
        }
        let back = find_text(&driver, "back");
        driver.perform(back, NativeAction::Click);
        driver.run_for(SETTLE);
    }
    // Its window closes.
    let a = well(&driver, 0);
    click_well(&mut driver, &a);
    drop(driver);
    assert!(!a.isActive());
    assert!(!panel().isVisible());
}

fn a_well_keeps_the_alpha_of_the_apps_colour() {
    const FAINT: Rgba = Rgba::new(0xFF, 0xCC, 0x00, 0x80);
    let mut driver = app(|| {
        let (color, alpha) = (signal(FAINT), signal(true));
        Column::new()
            .padding(20.0)
            .child(
                ColorPicker::new(color)
                    .alpha(move || alpha.get())
                    .on_change(|c| log(hex(c))),
            )
            .child(Button::new("opaque").on_click(move || alpha.set(false)))
            .child(Button::new("faint").on_click(move || alpha.set(true)))
            .into()
    });
    let alpha_of = |well: &NSColorWell| (well.color().alphaComponent() * 255.0).round();
    // The colour reaches the well before it may have alpha.
    assert_eq!(alpha_of(&well(&driver, 0)), 128.0);
    // Opening the panel does not make it opaque either, nor report.
    let a = well(&driver, 0);
    click_well(&mut driver, &a);
    assert_eq!(alpha_of(&a), 128.0);
    assert_eq!((panel().color().alphaComponent() * 255.0).round(), 128.0);
    assert_eq!(take_log(), [""; 0]);
    for (button, wanted) in [("opaque", 255.0), ("faint", 128.0)] {
        let button = find_text(&driver, button);
        driver.perform(button, NativeAction::Click);
        driver.run_for(SETTLE);
        assert_eq!(alpha_of(&well(&driver, 0)), wanted);
    }
    assert_eq!(take_log(), [""; 0]);
}

fn a_well_without_alpha_stays_opaque() {
    let mut driver = two_wells(ColorUpdate::Live);
    let (a, b) = (well(&driver, 0), well(&driver, 1));
    let faint = ns(Rgba {
        a: 128,
        ..Rgba::rgb(0, 255, 0)
    });
    click_well(&mut driver, &a);
    assert!(!panel().showsAlpha());
    panel().setColor(&faint);
    driver.run_for(SETTLE);
    assert_eq!(take_log(), ["A 00FF00FF"]);
    click_well(&mut driver, &b);
    assert!(panel().showsAlpha());
    panel().setColor(&faint);
    driver.run_for(SETTLE);
    assert_eq!(take_log(), ["B 00FF0080"]);
}

fn an_alert_blocks_the_pickers_and_the_panel() {
    let mut driver = app(|| {
        let (date, color) = (signal(day("2024-10-16")), signal(RED));
        let mut column = Column::new()
            .padding(20.0)
            .gap(8.0)
            .child(DatePicker::new(date).on_change(|d| log(d.unwrap().to_string())))
            .child(ColorPicker::new(color).on_change(|c| log(hex(c))));
        for (name, behavior) in [
            ("sheet", AlertBehavior::Block),
            ("app", AlertBehavior::BlockApp),
        ] {
            column = column.child(Button::new(name).on_click(move || {
                show_alert(AlertOptions::new(name).behavior(behavior), |_| {});
            }));
        }
        column.into()
    });
    let date = only(&driver, WidgetKind::DatePicker);
    let (field, well) = (date_picker(&driver), well(&driver, 0));
    for name in ["sheet", "app"] {
        click_well(&mut driver, &well);
        driver.hold_next_alert();
        let button = find_text(&driver, name);
        driver.perform(button, NativeAction::Click);
        driver.run_for(Duration::from_millis(600));
        let alert = driver.last_alert().expect("an alert");
        assert!(alert.window().isVisible(), "{name}");
        panel().setColor(&ns(GREEN));
        driver.run_for(QUIET);
        driver.perform(
            date,
            NativeAction::SetDate("2025-01-01T00:00:00".parse().unwrap()),
        );
        driver.run_for(QUIET);
        assert_eq!(take_log(), [""; 0], "{name}");
        assert!(shows(&well, RED), "{name}: put back");
        assert_eq!(text_of(&field), "AD 2024-10-16 00:00:00", "{name}");
        let ok = alert.buttons().firstObject().expect("a button");
        click_native(&mut driver, &ok);
        driver.run_for(Duration::from_millis(600));
        assert!(!alert.window().isVisible(), "{name}");
        panel().close();
        driver.run_for(QUIET);
        assert!(!well.isActive());
    }
}

/// The text of a field and the edge of a well in light and dark, by what
/// AppKit resolves its colours with.
fn the_pickers_follow_the_appearance() {
    let mut driver = app(|| {
        Column::new()
            .padding(20.0)
            .child(DatePicker::new(signal(day("2024-10-16"))))
            .child(ColorPicker::new(signal(RED)))
            .into()
    });
    let window = driver.window(WINDOW).unwrap();
    let mut names = Vec::new();
    for name in [
        "NSAppearanceNameAqua",
        "NSAppearanceNameDarkAqua",
        "NSAppearanceNameAccessibilityAqua",
        "NSAppearanceNameAccessibilityDarkAqua",
    ] {
        force_appearance(&window, name);
        driver.run_for(QUIET);
        let of = |view: &NSView| view.effectiveAppearance().name().to_string();
        let (date, well) = (date_picker(&driver), well(&driver, 0));
        assert_eq!(of(&date), of(&well));
        names.push(of(&date));
        let label = window.contentView().unwrap();
        assert_eq!(of(&date), of(&label));
    }
    names.dedup();
    assert_eq!(names.len(), 4, "{names:?}");
}

/// The first and last column of row `y` that `shot` draws anything in, in
/// points from the window's left.
fn drawn_from_to(shot: &WindowCapture, scale: f64, y: f64) -> (f64, f64) {
    let row = (y * scale) as usize * shot.width as usize;
    let pixel = |x: usize| &shot.rgba[(row + x) * 4..][..3];
    let drawn = |x: &usize| {
        pixel(*x)
            .iter()
            .zip(pixel(0))
            .any(|(a, b)| a.abs_diff(*b) > 3)
    };
    let columns = 0..shot.width as usize;
    let first = columns.clone().find(drawn).expect("something drawn");
    let last = columns.rev().find(drawn).expect("something drawn");
    (first as f64 / scale, (last + 1) as f64 / scale)
}

/// How far outside its frame AppKit draws a plain `NSDatePicker` of `parts`,
/// on the left and on the right, in the driver's window.
fn plain_field_outside(
    driver: &mut MacosTestDriver,
    parts: aluminium_core::protocol::DateParts,
    middle: bool,
) -> (f64, f64) {
    use aluminium_core::protocol::DateParts;
    use NSDatePickerElementFlags as Flags;
    let content = driver.window(WINDOW).unwrap().contentView().unwrap();
    let plain = NSDatePicker::new(mtm());
    plain.setDatePickerStyle(NSDatePickerStyle::TextFieldAndStepper);
    plain.setDatePickerElements(match parts {
        DateParts::Date => Flags::YearMonthDay,
        DateParts::Time => Flags::HourMinute,
        _ => Flags::YearMonthDay | Flags::HourMinute,
    });
    let fit = plain.fittingSize();
    // Below everything the test's app shows.
    let top = 300.0;
    let from_top = |y: f64| match content.isFlipped() {
        true => y,
        false => content.bounds().size.height - y - fit.height,
    };
    plain.setFrame(NSRect::new(NSPoint::new(20.0, from_top(top)), fit));
    content.addSubview(&plain);
    driver.run_for(SETTLE);
    let shot = driver.capture_window(WINDOW).unwrap();
    plain.removeFromSuperview();
    let scale = f64::from(shot.width) / content.bounds().size.width;
    let y = top
        + if middle {
            fit.height / 2.0
        } else {
            fit.height - 5.0
        };
    let (left, right) = drawn_from_to(&shot, scale, y);
    (20.0 - left, right - 20.0 - fit.width)
}

/// Both edges of a native date field are drawn where a native text field's
/// are. AppKit draws the stepper 4pt outside the frame of a subclass that
/// overrides a mouse method.
///
/// Before macOS 26 it does not, and draws the stepper 2pt inside the frame:
/// there the field must look as a plain `NSDatePicker` does.
fn fields_line_up_with_text_fields() {
    use aluminium_core::protocol::{DateParts, DateStyle};

    let mut driver = app(|| {
        let at = signal("2024-10-17T09:30".parse::<DateTime>().unwrap());
        let time = signal(at.get_untracked().time);
        Column::new()
            .padding(20.0)
            .gap(8.0)
            .child(TextInput::new())
            .child(DatePicker::new(signal(day("2024-10-16"))))
            .child(TimePicker::new(time))
            .child(DateTimePicker::new(at))
            .into()
    });
    for name in ["NSAppearanceNameAqua", "NSAppearanceNameDarkAqua"] {
        let window = driver.window(WINDOW).unwrap();
        force_appearance(&window, name);
        driver.run_for(SETTLE);
        let shot = driver.capture_window(WINDOW).unwrap();
        let scale = f64::from(shot.width) / window.contentView().unwrap().bounds().size.width;
        let input = only(&driver, WidgetKind::TextInput);
        let pickers = of_kind(&driver, WidgetKind::DatePicker);
        let parts = [DateParts::Date, DateParts::Time, DateParts::DateAndTime];
        assert_eq!(pickers.len(), parts.len());
        let mut older = Vec::new();
        for middle in [true, false] {
            // Check the straight sides and the row near the bottom independently.
            let outside = |id: WidgetId| {
                let frame = driver.snapshot(id).unwrap().frame;
                let y = frame.y
                    + if middle {
                        frame.height / 2.0
                    } else {
                        frame.height - 5.0
                    };
                let (left, right) = drawn_from_to(&shot, scale, f64::from(y));
                let x = f64::from(frame.x);
                (x - left, right - x - f64::from(frame.width))
            };
            let text = outside(input);
            for (&id, parts) in pickers.iter().zip(parts) {
                let size = driver.core().metrics().date_picker_size(
                    parts,
                    DateStyle::Field,
                    ControlSize::Regular,
                );
                // The driver must report the slot the column assigned, even
                // when AppKit needs a wider view to paint it.
                let frame = driver.snapshot(id).unwrap().frame;
                assert_eq!((frame.x, frame.width), (20.0, size.width), "{id}");
                let drawn = outside(id);
                let row = if middle { "middle" } else { "bottom" };
                assert_eq!(drawn.0, text.0, "{name}: the left edge of {id} ({row})");
                if macos_major() < 26 {
                    older.push((id, parts, middle, drawn));
                    continue;
                }
                // A text field's border is just outside its frame, a stepper's
                // just inside.
                assert!(
                    (text.1 - 1.0..=text.1).contains(&drawn.1),
                    "{name}: {id} is drawn {}pt outside on the right ({row}), a text field {}pt",
                    drawn.1,
                    text.1
                );
            }
        }
        for (id, parts, middle, drawn) in older {
            let plain = plain_field_outside(&mut driver, parts, middle);
            assert_eq!(drawn, plain, "{name}: {id} and AppKit's own, {middle}");
        }
    }
}

/// Whatever a click changes is reported, also where it only ends the typing
/// of a part.
fn clicks_that_change_the_value_are_reported() {
    for style in [DatePickerStyle::Field, DatePickerStyle::Calendar] {
        let mut driver = app(move || {
            Column::new()
                .padding(20.0)
                .align(Align::Start)
                .child(
                    DatePicker::new(signal(day("2024-10-16")))
                        .style(style)
                        .on_change(|d| log(d.unwrap().to_string())),
                )
                .into()
        });
        let picker = date_picker(&driver);
        let size = picker.bounds().size;
        let mut told = "2024-10-16".to_string();
        let mut check = |what: &str| {
            told = take_log().pop().unwrap_or(told.clone());
            assert!(
                text_of(&picker).contains(&told),
                "{what}: {} but told {told}",
                text_of(&picker)
            );
        };
        // The calendar has a day every 20pt or so; the field its parts, the
        // stepper and the edges.
        let mut x = 4.0;
        while x < size.width {
            for y in [size.height / 4.0, size.height - 6.0] {
                click(&mut driver, &picker, x, y);
                check(&format!("click {x},{y}"));
                if style == DatePickerStyle::Field {
                    driver
                        .send_key(WINDOW, Key::Character('2'), Modifiers::NONE)
                        .unwrap();
                }
            }
            x += 17.0;
        }
    }
}

/// A colour of the user's in the panel for the well `id`; `committed`: they
/// have let go.
fn choose(driver: &mut MacosTestDriver, id: WidgetId, color: Rgba, committed: bool) {
    driver.perform(id, NativeAction::SetColor { color, committed });
    driver.run_for(QUIET);
}

/// AppKit can have several wells active, all of which the panel writes to.
fn one_choice_in_the_panel_reaches_one_well() {
    let mut driver = two_wells(ColorUpdate::Live);
    let (a, b) = (well(&driver, 0), well(&driver, 1));
    a.activate(false);
    b.activate(false);
    driver.run_for(QUIET);
    assert_eq!((a.isActive(), b.isActive()), (false, true));
    panel().setColor(&ns(GREEN));
    driver.run_for(SETTLE);
    assert_eq!(take_log(), ["B 00FF00FF"]);
    assert!(shows(&a, RED));
}

/// A colour of a drag that the app has not heard, as the well is disabled
/// and enabled again, or an alert goes up, before the pointer is let go.
fn a_choice_does_not_outlive_a_disable_or_an_alert() {
    let mut driver = app(|| {
        let (color, enabled) = (signal(RED), signal(true));
        let mut column = Column::new()
            .padding(20.0)
            .gap(8.0)
            .child(
                ColorPicker::new(color)
                    .update(ColorUpdate::OnCommit)
                    .enabled(enabled)
                    .on_change(|c| log(hex(c))),
            )
            .child(Button::new("disable").on_click(move || enabled.set(false)))
            .child(Button::new("enable").on_click(move || enabled.set(true)));
        for (name, behavior) in [
            ("sheet", AlertBehavior::Block),
            ("app", AlertBehavior::BlockApp),
        ] {
            column = column.child(Button::new(name).on_click(move || {
                show_alert(AlertOptions::new(name).behavior(behavior), |_| {});
            }));
        }
        column.into()
    });
    let id = only(&driver, WidgetKind::ColorWell);
    let well = well(&driver, 0);
    click_well(&mut driver, &well);
    choose(&mut driver, id, GREEN, false);
    for name in ["disable", "enable"] {
        let button = find_text(&driver, name);
        driver.perform(button, NativeAction::Click);
    }
    driver.run_for(QUIET);
    assert!(shows(&well, RED), "it shows the app's colour");
    click_well(&mut driver, &well);
    panel().close();
    driver.run_for(QUIET);
    assert_eq!(take_log(), [""; 0], "disabled");

    for name in ["sheet", "app"] {
        click_well(&mut driver, &well);
        choose(&mut driver, id, GREEN, false);
        driver.hold_next_alert();
        let button = find_text(&driver, name);
        driver.perform(button, NativeAction::Click);
        driver.run_for(Duration::from_millis(600));
        let alert = driver.last_alert().expect("an alert");
        assert!(alert.window().isVisible(), "{name}");
        assert!(shows(&well, RED), "{name}: put back at once");
        // The pointer is let go of, and the panel closed.
        choose(&mut driver, id, GREEN, true);
        panel().close();
        driver.run_for(QUIET);
        assert_eq!(take_log(), [""; 0], "{name}");
        assert!(shows(&well, RED), "{name}: put back");
        let ok = alert.buttons().firstObject().expect("a button");
        click_native(&mut driver, &ok);
        driver.run_for(Duration::from_millis(600));
        assert_eq!(take_log(), [""; 0], "{name}: nor afterwards");
    }
}

/// An app that answers a colour of a drag with the one it had, or another:
/// one report for each colour, none for the answer, and one final one.
fn an_app_that_refuses_a_live_colour_hears_of_one_final_one() {
    for (name, answer) in [("refuses", RED), ("clamps", Rgba::rgb(1, 100, 1))] {
        let mut driver = app(move || {
            let color = signal(RED);
            Column::new()
                .padding(20.0)
                .child(ColorPicker::new(color).on_change(move |c| {
                    log(hex(c));
                    color.set(answer);
                }))
                .into()
        });
        let id = only(&driver, WidgetKind::ColorWell);
        let well = well(&driver, 0);
        click_well(&mut driver, &well);
        driver.take_color_reports(id);
        for color in [GREEN, BLUE] {
            choose(&mut driver, id, color, false);
            assert!(shows(&well, answer), "{name}: the answer is shown");
            // Nor does the panel's own view of the answer come back.
            driver.run_for(QUIET);
        }
        choose(&mut driver, id, BLUE, false);
        driver.perform(
            id,
            NativeAction::SetColor {
                color: answer,
                committed: true,
            },
        );
        driver.run_for(QUIET);
        panel().close();
        driver.run_for(QUIET);
        let told = driver.take_color_reports(id);
        let expected = [(GREEN, false), (BLUE, false), (answer, true)];
        assert_eq!(told, expected, "{name}");
        assert_eq!(take_log().len(), 2, "{name}: what the app hears");
    }
}

/// The well is opaque without `.alpha`; the app's colour stays what it is.
fn a_refused_drag_keeps_the_alpha_of_the_apps_colour() {
    const FAINT: Rgba = Rgba::new(0x33, 0x66, 0x99, 0x40);
    let mut driver = app(|| {
        let color = signal(FAINT);
        Column::new()
            .padding(20.0)
            .child(Text::dynamic(move || hex(color.get())))
            .child(ColorPicker::new(color).on_change(move |c| {
                log(hex(c));
                if c == GREEN {
                    color.set(FAINT);
                }
            }))
            .into()
    });
    let id = only(&driver, WidgetKind::ColorWell);
    let well = well(&driver, 0);
    click_well(&mut driver, &well);
    driver.take_color_reports(id);
    choose(&mut driver, id, GREEN, false);
    assert!(shows(&well, FAINT), "the answer is shown");
    // The pointer lets go where it is.
    driver.perform(
        id,
        NativeAction::SetColor {
            color: FAINT,
            committed: true,
        },
    );
    driver.run_for(QUIET);
    let told = driver.take_color_reports(id);
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(told[1].1, "a final one: {told:?}");
    assert_eq!(take_log(), ["00FF00FF"], "what the app hears");
    assert!(has_text(&driver, "33669940"));
}

fn the_apps_own_panel_is_left_as_it_was() {
    let mut driver = two_wells(ColorUpdate::Live);
    let (a, b) = (well(&driver, 0), well(&driver, 1));
    let panel = panel();
    for (continuous, alpha) in [(false, true), (true, false)] {
        panel.setContinuous(continuous);
        panel.setShowsAlpha(alpha);
        panel.orderFront(None);
        click_well(&mut driver, &b);
        assert!(panel.isContinuous() && panel.showsAlpha());
        // From one of ours to another it is still not the app's.
        click_well(&mut driver, &a);
        assert!(panel.isContinuous() && !panel.showsAlpha());
        let disable = find_text(&driver, "disable");
        driver.perform(disable, NativeAction::Click);
        driver.run_for(QUIET);
        assert!(!a.isActive());
        assert!(panel.isVisible(), "the app had it open");
        assert_eq!(
            (panel.isContinuous(), panel.showsAlpha()),
            (continuous, alpha)
        );
        let back = find_text(&driver, "back");
        driver.perform(back, NativeAction::Click);
        driver.run_for(QUIET);
        panel.close();
    }
    panel.setContinuous(true);
}

/// The day it is now at `hours` from UTC.
fn today(hours: i64) -> Date {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    let hours = now.as_secs() as i64 / 3600 + hours;
    day("1970-01-01").add_days(hours / 24).unwrap()
}

/// The user's zone changes while the pickers are up: the same date and time
/// are shown, and "today" is the new zone's.
fn the_pickers_follow_the_time_zone_and_the_day() {
    /// Foundation's system zone, which is the user's, is `TZ` where set.
    fn set_tz(zone: Option<&OsStr>) {
        match zone {
            Some(zone) => std::env::set_var("TZ", zone),
            None => std::env::remove_var("TZ"),
        }
        NSTimeZone::resetSystemTimeZone();
    }
    struct Restore(Option<OsString>);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_tz(self.0.as_deref());
        }
    }
    let _restore = Restore(std::env::var_os("TZ"));
    let set_zone = |driver: &mut MacosTestDriver, name: &str| {
        set_tz(Some(name.as_ref()));
        // SAFETY: the name is a constant Foundation exports; no object.
        unsafe {
            NSNotificationCenter::defaultCenter()
                .postNotificationName_object(NSSystemTimeZoneDidChangeNotification, None);
        }
        driver.run_for(SETTLE);
    };
    let mut driver = app(|| {
        let at = signal("2024-10-16T09:30".parse::<DateTime>().unwrap());
        // The drawn ones say in the tree which day is today.
        let drawn = |hours: i64| {
            DatePicker::new(signal(today(hours)))
                .style(DatePickerStyle::Calendar)
                .control_style(ControlStyle::Themed)
                .test_id("drawn")
        };
        Column::new()
            .padding(20.0)
            .child(DateTimePicker::new(at).on_change(|d| log(d.to_string())))
            .child(drawn(14))
            .child(drawn(-11))
            .into()
    });
    let field = date_picker(&driver);
    // 25 hours apart: never the same day.
    for (zone, hours) in [("Pacific/Kiritimati", 14), ("Pacific/Pago_Pago", -11)] {
        set_zone(&mut driver, zone);
        let offset = field.timeZone().expect("a zone").secondsFromGMT();
        assert_eq!(offset, hours * 3600, "{zone}");
        assert_eq!(text_of(&field), "AD 2024-10-16 09:30:00", "{zone}");
        let tree = driver.accessibility_tree().expect("a tree");
        let found = tree.lines().find(|line| line.contains("Today"));
        let found = found.unwrap_or_else(|| panic!("no today in\n{tree}"));
        let id = format!("drawn.{}", today(i64::try_from(hours).unwrap()));
        assert!(found.contains(&id), "{zone}: {found} for {id}");
    }
    assert_eq!(take_log(), [""; 0], "no choice");
}

/// Foundation's calendar is Julian before 15 October 1582, the protocol's is
/// not: that day is shown for an earlier one, and the date is kept.
/// Foundation has a wrong date, or none, for later ones.
fn a_date_past_foundations_last_is_shown_as_that() {
    let years = [506_713, 506_714, 999_999, i32::MAX];
    let mut driver = app(move || {
        let at = signal("2026-03-05T21:05:00".parse::<DateTime>().unwrap());
        let mut column = Column::new()
            .padding(20.0)
            .child(DateTimePicker::new(at).on_change(|d| log(d.date.year.to_string())));
        for year in years {
            let far = DateTime::new(
                Date::new(year, 12, 31).unwrap(),
                Time::new(23, 58, 0).unwrap(),
            );
            column = column.child(Button::new(year.to_string()).on_click(move || at.set(far)));
        }
        column
            .child(
                Button::new("near")
                    .on_click(move || at.set("2026-03-05T21:05:00".parse().unwrap())),
            )
            .into()
    });
    let field = date_picker(&driver);
    let id = only(&driver, WidgetKind::DatePicker);
    let click = |driver: &mut MacosTestDriver, button: &str| {
        let button = find_text(driver, button);
        driver.perform(button, NativeAction::Click);
        driver.pump(SETTLE);
    };
    for year in years {
        click(&mut driver, &year.to_string());
        assert_eq!(text_of(&field), "AD 506713-02-05 23:58:00", "{year}");
        assert_eq!(take_log(), [""; 0], "{year}: showing it is no choice");
        click(&mut driver, "near");
        assert_eq!(text_of(&field), "AD 2026-03-05 21:05:00", "{year}");
    }
    // No picker lets the user choose in such a year: it is put back.
    click(&mut driver, "999999");
    let choose = |driver: &mut MacosTestDriver, at: &str| {
        driver.perform(id, NativeAction::SetDate(at.parse().unwrap()));
        driver.pump(SETTLE);
        take_log()
    };
    let refused = DateTime::new(
        Date::new(506_713, 2, 5).unwrap(),
        Time::new(23, 57, 0).unwrap(),
    );
    driver.perform(id, NativeAction::SetDate(refused));
    driver.pump(SETTLE);
    assert_eq!(take_log(), [""; 0]);
    assert_eq!(text_of(&field), "AD 506713-02-05 23:58:00");
    // From there to one they may.
    assert_eq!(choose(&mut driver, "2026-03-06T10:00:00"), ["2026"]);
    assert_eq!(text_of(&field), "AD 2026-03-06 10:00:00");
}

fn a_date_before_the_gregorian_calendar_is_not_another_one() {
    let mut driver = app(|| {
        let at = signal("1500-02-28T23:59:00".parse::<DateTime>().unwrap());
        Column::new()
            .padding(20.0)
            .child(DateTimePicker::new(at).on_change(|d| log(d.to_string())))
            .child(
                Button::new("oldest")
                    .on_click(move || at.set("0001-01-01T00:00:00".parse().unwrap())),
            )
            .into()
    });
    let field = date_picker(&driver);
    let id = only(&driver, WidgetKind::DatePicker);
    assert_eq!(text_of(&field), "AD 1582-10-15 23:59:00");
    let choose = |driver: &mut MacosTestDriver, at: &str| {
        driver.perform(id, NativeAction::SetDate(at.parse().unwrap()));
        driver.pump(SETTLE);
        take_log()
    };
    // Its time is another; the day is what it was.
    assert_eq!(
        choose(&mut driver, "1582-10-15T22:58:00"),
        ["1500-02-28T22:58:00"]
    );
    let oldest = find_text(&driver, "oldest");
    driver.perform(oldest, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(text_of(&field), "AD 1582-10-15 00:00:00");
    assert_eq!(take_log(), [""; 0], "showing it is no choice");
    assert_eq!(
        choose(&mut driver, "1582-10-16T00:00:00"),
        ["1582-10-16T00:00:00"]
    );
}
