//! The native date and colour pickers (`linux/pickers.rs`, wave 6, W6-K3):
//! a `GtkCalendar` in the page and a `GtkColorDialogButton`, by real X input
//! and through GTK's own dialog.

use crate::harness::{self, Case};
use aluminium_core::inspect::{BackendTestDriver, NativeAction, PointerPress};
use aluminium_core::prelude::*;
use aluminium_core::protocol::Date;
use aluminium_core::view::{show_modal_overlay, OverlayPlacement};
use aluminium_core::{
    AlertOptions, ButtonRole, DatePicker, DatePickerStyle, Rgba, WidgetId, WidgetKind, WindowId,
};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::time::Duration;

pub const CASES: &[Case] = &[
    (
        "pickers_the_native_controls_are_gtks",
        the_native_controls_are_gtks,
    ),
    (
        "pickers_a_calendar_reports_a_choice_and_not_a_look_around",
        a_calendar_reports_a_choice_and_not_a_look_around,
    ),
    (
        "pickers_a_calendar_takes_the_keyboard",
        a_calendar_takes_the_keyboard,
    ),
    (
        "pickers_the_dialog_reports_on_select_only",
        the_dialog_reports_on_select_only,
    ),
    (
        "pickers_the_dialog_goes_with_its_well",
        the_dialog_goes_with_its_well,
    ),
    (
        "pickers_a_disabled_or_blocked_picker_refuses",
        a_disabled_or_blocked_picker_refuses,
    ),
    (
        "pickers_names_and_values_are_the_drawn_ones",
        names_and_values_are_the_drawn_ones,
    ),
    (
        "pickers_an_optional_date_empties_and_comes_back",
        an_optional_date_empties_and_comes_back,
    ),
    (
        "pickers_return_in_a_calendar_does_not_answer_the_dialog_it_opens",
        return_in_a_calendar_does_not_answer_the_dialog_it_opens,
    ),
    (
        "pickers_the_apps_colour_under_an_open_dialog",
        the_apps_colour_under_an_open_dialog,
    ),
    (
        "pickers_an_open_dialog_follows_the_apps_alpha",
        an_open_dialog_follows_the_apps_alpha,
    ),
    (
        "pickers_a_choice_of_transparency_alone_is_reported",
        a_choice_of_transparency_alone_is_reported,
    ),
    ("pickers_a_calendar_takes_no_drop", a_calendar_takes_no_drop),
    (
        "pickers_a_date_gtk_does_not_have_is_shown_as_the_nearest",
        a_date_gtk_does_not_have_is_shown_as_the_nearest,
    ),
    (
        "pickers_a_calendar_marks_the_day_it_is",
        a_calendar_marks_the_day_it_is,
    ),
    (
        "pickers_a_colour_well_is_measured_for_the_first_one",
        a_colour_well_is_measured_for_the_first_one,
    ),
];

const WINDOW: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(300);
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

fn day(text: &str) -> Date {
    text.parse().unwrap()
}

fn hex(Rgba { r, g, b, a }: Rgba) -> String {
    format!("{r:02X}{g:02X}{b:02X}{a:02X}")
}

fn app(view: impl Fn() -> View + 'static) -> GtkTestDriver {
    take_log();
    let window = Window::new("Pickers", view).size(460.0, 620.0);
    let mut driver = GtkTestDriver::new(App::new().window(window)).expect("a driver");
    driver.pump(SETTLE);
    driver
}

fn of_kind(driver: &GtkTestDriver, kind: WidgetKind) -> Vec<WidgetId> {
    let all = driver.widgets().into_iter();
    all.filter(|(_, k)| *k == kind).map(|(id, _)| id).collect()
}

fn with_text(driver: &GtkTestDriver, text: &str) -> Option<WidgetId> {
    let mut all = driver.widgets().into_iter().map(|(id, _)| id);
    all.find(|&id| driver.snapshot(id).and_then(|s| s.text).as_deref() == Some(text))
}

fn press(driver: &mut GtkTestDriver, button: &str) {
    let id = with_text(driver, button).unwrap_or_else(|| panic!("no {button:?}"));
    driver.perform(id, NativeAction::Click);
    driver.run_for(SETTLE);
}

fn calendar(driver: &GtkTestDriver) -> gtk4::Calendar {
    let id = of_kind(driver, WidgetKind::DatePicker)[0];
    let widget = driver.native_widget(id).unwrap();
    widget.downcast().expect("a GtkCalendar")
}

fn well(driver: &GtkTestDriver) -> gtk4::ColorDialogButton {
    let id = of_kind(driver, WidgetKind::ColorWell)[0];
    let widget = driver.native_widget(id).unwrap();
    widget.downcast().expect("a GtkColorDialogButton")
}

fn date_of(calendar: &gtk4::Calendar) -> String {
    calendar.date().format("%Y-%m-%d").unwrap().to_string()
}

fn inside(root: &gtk4::Widget) -> Vec<gtk4::Widget> {
    let mut all = vec![root.clone()];
    let mut child = root.first_child();
    while let Some(widget) = child {
        all.extend(inside(&widget));
        child = widget.next_sibling();
    }
    all
}

/// The label of day `number` of the month shown.
fn day_label(calendar: &gtk4::Calendar, number: &str) -> gtk4::Widget {
    inside(calendar.upcast_ref())
        .into_iter()
        .find(|w| {
            w.has_css_class("day-number")
                && !w.has_css_class("other-month")
                && w.downcast_ref::<gtk4::Label>()
                    .is_some_and(|l| l.text() == number)
        })
        .unwrap_or_else(|| panic!("no day {number}"))
}

/// The calendar's buttons: the month before and after, then the years.
fn chevron(calendar: &gtk4::Calendar, index: usize) -> gtk4::Widget {
    let mut buttons = inside(calendar.upcast_ref())
        .into_iter()
        .filter(|w| w.is::<gtk4::Button>());
    buttons.nth(index).expect("a chevron")
}

/// Click `widget` with the real pointer.
fn click(driver: &mut GtkTestDriver, widget: &gtk4::Widget) {
    // Points are counted from the window's content, below a header bar.
    let ancestors = std::iter::successors(Some(widget.clone()), |w| w.parent());
    let root = ancestors
        .filter(|w| w.css_name() == "alu-canvas")
        .last()
        .expect("the window's canvas");
    let centre =
        gtk4::graphene::Point::new(widget.width() as f32 / 2.0, widget.height() as f32 / 2.0);
    let at = widget.compute_point(&root, &centre).unwrap();
    let press = PointerPress::new(PointerButton::Primary);
    driver.pointer_down(WINDOW, at.x(), at.y(), press).unwrap();
    driver.pointer_up(WINDOW, at.x(), at.y(), press).unwrap();
    driver.run_for(Duration::from_millis(100));
}

/// The dialog a colour well opened.
pub(crate) fn dialog() -> Option<gtk4::Window> {
    gtk4::Window::list_toplevels()
        .into_iter()
        .filter(|w| w.type_().name() == "GtkColorChooserDialog" && w.is_visible())
        .find_map(|w| w.downcast().ok())
}

fn open_dialog(driver: &mut GtkTestDriver) -> gtk4::Window {
    assert!(dialog().is_none());
    let id = of_kind(driver, WidgetKind::ColorWell)[0];
    driver.perform(id, NativeAction::Click);
    driver.run_for(SETTLE);
    dialog().expect("the well's dialog")
}

/// Pick `color` in `dialog`, which stays open.
#[allow(deprecated)]
fn pick(dialog: &gtk4::Window, color: Rgba) {
    let part = |v: u8| f32::from(v) / 255.0;
    let rgba = gtk4::gdk::RGBA::new(part(color.r), part(color.g), part(color.b), part(color.a));
    let chooser = dialog.dynamic_cast_ref::<gtk4::ColorChooser>().unwrap();
    chooser.set_rgba(&rgba);
}

/// The colour `dialog` has.
fn hex_in(dialog: &gtk4::Window) -> String {
    let color = chosen_in(dialog);
    let part = |v: f32| (v * 255.0).round() as u8;
    hex(Rgba {
        r: part(color.red()),
        g: part(color.green()),
        b: part(color.blue()),
        a: part(color.alpha()),
    })
}

/// Choose `color` in `dialog` and press Select, or Cancel.
#[allow(deprecated)]
fn answer(driver: &mut GtkTestDriver, dialog: &gtk4::Window, color: Rgba, select: bool) {
    pick(dialog, color);
    driver.run_for(Duration::from_millis(100));
    let response = match select {
        true => gtk4::ResponseType::Ok,
        false => gtk4::ResponseType::Cancel,
    };
    dialog
        .downcast_ref::<gtk4::Dialog>()
        .unwrap()
        .response(response);
    driver.run_for(SETTLE);
}

fn the_native_controls_are_gtks() {
    let mut driver = app(|| {
        let date = signal(day("2026-03-05"));
        Column::new()
            .padding(20.0)
            .gap(8.0)
            .align(Align::Start)
            .child(DatePicker::new(date).style(DatePickerStyle::Calendar))
            .child(ColorPicker::new(signal(RED)))
            // Drawn: GTK has no field, and no limits; and as asked for.
            .child(DatePicker::new(date))
            .child(ColorPicker::new(signal(RED)).control_style(ControlStyle::Themed))
            .into()
    });
    assert_eq!(of_kind(&driver, WidgetKind::DatePicker).len(), 1);
    assert_eq!(of_kind(&driver, WidgetKind::ColorWell).len(), 1);
    assert_eq!(date_of(&calendar(&driver)), "2026-03-05");
    assert_eq!(well(&driver).rgba(), gtk4::gdk::RGBA::RED);
    // Both have the room they ask for.
    for kind in [WidgetKind::DatePicker, WidgetKind::ColorWell] {
        let id = of_kind(&driver, kind)[0];
        let widget = driver.native_widget(id).unwrap();
        let frame = driver.frame(id).unwrap();
        let natural = |o| widget.measure(o, -1).1 as f32;
        assert!(frame.width >= natural(gtk4::Orientation::Horizontal));
        assert!(frame.height >= natural(gtk4::Orientation::Vertical));
    }
    assert_eq!(driver.allocation_mismatches().len(), 0);
    driver.pump(SETTLE);
}

fn a_calendar_reports_a_choice_and_not_a_look_around() {
    let mut driver = app(|| {
        let date = signal(day("2026-01-31"));
        Column::new()
            .padding(20.0)
            .align(Align::Start)
            .child(
                DatePicker::new(date)
                    .style(DatePickerStyle::Calendar)
                    .on_change(|d| log(d.unwrap().to_string())),
            )
            .child(Text::dynamic(move || format!("due {}", date.get())))
            .child(Button::new("april").on_click(move || date.set(day("2026-04-02"))))
            .into()
    });
    let calendar = calendar(&driver);
    let browsed = || calendar.has_css_class("alu-browsed");
    click(&mut driver, &day_label(&calendar, "20"));
    assert_eq!(take_log(), ["2026-01-20"]);
    assert!(with_text(&driver, "due 2026-01-20").is_some());
    click(&mut driver, &day_label(&calendar, "20"));
    assert_eq!(take_log(), [""; 0], "it is chosen already");
    // The next month, twice, and a year back: no day is chosen.
    for index in [1, 1, 2] {
        click(&mut driver, &chevron(&calendar, index));
        assert_eq!(take_log(), [""; 0]);
        assert!(browsed());
    }
    assert_eq!(date_of(&calendar), "2025-03-20", "GTK's own day");
    // The day GTK has already: it says nothing, and it is a choice.
    click(&mut driver, &day_label(&calendar, "20"));
    assert_eq!(take_log(), ["2025-03-20"]);
    assert!(!browsed());
    // Back where it was: the day chosen is shown again.
    click(&mut driver, &chevron(&calendar, 1));
    assert!(browsed());
    click(&mut driver, &chevron(&calendar, 0));
    assert!(!browsed());
    // A day of the next month, in this one's last week.
    let other = inside(calendar.upcast_ref())
        .into_iter()
        .rfind(|w| w.has_css_class("day-number") && w.has_css_class("other-month"))
        .unwrap();
    click(&mut driver, &other);
    let log = take_log();
    assert_eq!(log.len(), 1, "one choice: {log:?}");
    assert!(log[0].starts_with("2025-04-"), "{log:?}");
    // The app's date moves it, also while the user looks elsewhere.
    click(&mut driver, &chevron(&calendar, 0));
    press(&mut driver, "april");
    assert_eq!(date_of(&calendar), "2026-04-02");
    assert!(!browsed());
    assert_eq!(take_log(), [""; 0]);
}

fn a_calendar_takes_the_keyboard() {
    let mut driver = app(|| {
        let date = signal(day("2026-03-10"));
        Column::new()
            .padding(20.0)
            .align(Align::Start)
            .child(
                DatePicker::new(date)
                    .style(DatePickerStyle::Calendar)
                    .commit(DateCommit::OnEnd)
                    .on_change(|d| log(d.unwrap().to_string())),
            )
            .child(
                Button::new("Done")
                    .role(ButtonRole::Default)
                    .on_click(|| log("done")),
            )
            .into()
    });
    let id = of_kind(&driver, WidgetKind::DatePicker)[0];
    driver.perform(id, NativeAction::Focus);
    driver.run_for(SETTLE);
    assert_eq!(driver.focused(), Some(id));
    driver.key_press(WINDOW, Key::ArrowRight, Modifiers::NONE);
    driver.key_press(WINDOW, Key::Space, Modifiers::NONE);
    driver.run_for(SETTLE);
    let chosen = date_of(&calendar(&driver));
    assert_eq!(take_log(), [""; 0], "not before the end");
    // Return ends it, and is the default button's as well.
    driver.key_press(WINDOW, Key::Enter, Modifiers::NONE);
    driver.run_for(SETTLE);
    assert_ne!(chosen, "2026-03-10");
    assert_eq!(take_log(), [chosen, "done".to_owned()]);
}

fn color_app(alpha: bool) -> GtkTestDriver {
    app(move || {
        let color = signal(RED);
        let (enabled, hidden, around, there) =
            (signal(true), signal(false), signal(false), signal(true));
        Column::new()
            .padding(20.0)
            .gap(8.0)
            .align(Align::Start)
            .child(Text::dynamic(move || hex(color.get())))
            .child(Column::new().hidden(around).child(Dyn::new(move || {
                match there.get() {
                    true => ColorPicker::new(color)
                        .alpha(alpha)
                        .enabled(enabled)
                        .hidden(hidden)
                        .on_change(|c| log(hex(c)))
                        .into(),
                    false => Text::new("gone").into(),
                }
            })))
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
            .child(Button::new("red").on_click(move || color.set(RED)))
            .child(Button::new("green").on_click(move || color.set(GREEN)))
            .child(Button::new("blue").on_click(move || color.set(BLUE)))
            .into()
    })
}

fn the_dialog_reports_on_select_only() {
    let mut driver = color_app(false);
    let open = open_dialog(&mut driver);
    answer(&mut driver, &open, GREEN, false);
    assert_eq!(take_log(), [""; 0], "cancelled");
    let open = open_dialog(&mut driver);
    // The app's colour is shown while it is open.
    press(&mut driver, "blue");
    assert_eq!(well(&driver).rgba(), gtk4::gdk::RGBA::BLUE);
    assert_eq!(take_log(), [""; 0]);
    answer(&mut driver, &open, GREEN, true);
    assert_eq!(take_log(), ["00FF00FF"]);
    assert!(with_text(&driver, "00FF00FF").is_some());
    // With an alpha, and without.
    drop(driver);
    for (alpha, says) in [(true, "00FF0080"), (false, "00FF00FF")] {
        let mut driver = color_app(alpha);
        let open = open_dialog(&mut driver);
        answer(&mut driver, &open, Rgba { a: 0x80, ..GREEN }, true);
        assert_eq!(take_log(), [says]);
    }
}

fn the_dialog_goes_with_its_well() {
    let mut driver = color_app(false);
    for name in ["disable", "hide", "hide around", "remove"] {
        open_dialog(&mut driver);
        press(&mut driver, name);
        assert!(dialog().is_none(), "{name}");
        assert_eq!(take_log(), [""; 0], "{name}");
        press(&mut driver, "back");
        assert!(with_text(&driver, "FF0000FF").is_some(), "{name}");
    }
    // It opens again, and works.
    let open = open_dialog(&mut driver);
    answer(&mut driver, &open, GREEN, true);
    assert_eq!(take_log(), ["00FF00FF"]);
}

fn a_disabled_or_blocked_picker_refuses() {
    let mut driver = app(|| {
        let (date, color) = (signal(day("2026-03-05")), signal(RED));
        let enabled = signal(true);
        Column::new()
            .padding(20.0)
            .align(Align::Start)
            .child(
                DatePicker::new(date)
                    .style(DatePickerStyle::Calendar)
                    .enabled(enabled)
                    .on_change(|d| log(d.unwrap().to_string())),
            )
            .child(
                ColorPicker::new(color)
                    .enabled(enabled)
                    .on_change(|c| log(hex(c))),
            )
            .child(Button::new("ask").on_click(|| show_alert(AlertOptions::new("Wait"), |_| {})))
            .child(Button::new("disable").on_click(move || enabled.set(false)))
            .into()
    });
    let (calendar, well) = (calendar(&driver), well(&driver));
    for name in ["ask", "disable"] {
        press(&mut driver, name);
        // As something other than the pointer would: GTK keeps that off.
        well.set_rgba(&gtk4::gdk::RGBA::GREEN);
        driver.run_for(SETTLE);
        assert_eq!(take_log(), [""; 0], "{name}");
        assert_eq!(well.rgba(), gtk4::gdk::RGBA::RED, "{name}: put back");
        assert_eq!(date_of(&calendar), "2026-03-05");
        if let Some((alert, _, _)) = driver.alerts().first().cloned() {
            driver.respond_to_alert(alert, Some(0)).unwrap();
            driver.run_for(SETTLE);
        }
    }
    click(&mut driver, &day_label(&calendar, "20"));
    assert_eq!(take_log(), [""; 0]);
    assert_eq!(date_of(&calendar), "2026-03-05");
    assert_eq!(
        driver
            .snapshot(of_kind(&driver, WidgetKind::ColorWell)[0])
            .map(|s| s.enabled),
        Some(false)
    );
}

fn names_and_values_are_the_drawn_ones() {
    if !harness::accessibility_bus_available() {
        return;
    }
    let mut driver = app(|| {
        let (date, color) = (signal(day("2026-03-05")), signal(RED));
        let enabled = signal(true);
        let mut column = Column::new().padding(20.0).gap(8.0).align(Align::Start);
        for (look, style) in [
            ("native", ControlStyle::Native),
            ("drawn", ControlStyle::Themed),
        ] {
            column = column
                .child(
                    DatePicker::new(date)
                        .style(DatePickerStyle::Calendar)
                        .control_style(style)
                        .enabled(enabled)
                        .a11y_label("Due")
                        .test_id(format!("{look}.date")),
                )
                .child(
                    ColorPicker::new(color)
                        .control_style(style)
                        .enabled(enabled)
                        .a11y_label("Accent")
                        .test_id(format!("{look}.color")),
                );
        }
        column
            .child(Button::new("change").on_click(move || {
                date.set(day("2027-04-06"));
                color.set(BLUE);
                enabled.set(false);
            }))
            .into()
    });
    for step in ["at first", "changed and disabled"] {
        let tree = driver.a11y_tree().expect("AT-SPI tree");
        let said = |id: &str| {
            let line = tree
                .lines()
                .find(|l| l.contains(&format!("id={id:?}")))
                .unwrap_or_else(|| panic!("no {id} in\n{tree}"));
            let value = line.split(" value=\"").nth(1).unwrap_or_default();
            (
                line.split('"').nth(1).unwrap_or_default().to_owned(),
                value.split('"').next().unwrap_or_default().to_owned(),
                line.contains(" disabled"),
            )
        };
        for (part, label) in [("date", "Due"), ("color", "Accent")] {
            let native = said(&format!("native.{part}"));
            let drawn = said(&format!("drawn.{part}"));
            assert_eq!(
                (&native.0, &native.1),
                (&drawn.0, &drawn.1),
                "{step}\n{tree}"
            );
            assert_eq!(native.0, label, "{tree}");
            assert!(!native.1.is_empty(), "{tree}");
            assert_eq!(native.2, step != "at first", "{part}: disabled\n{tree}");
        }
        press(&mut driver, "change");
    }
}

fn an_optional_date_empties_and_comes_back() {
    let mut driver = app(|| {
        let date = signal(None::<Date>);
        Column::new()
            .padding(20.0)
            .align(Align::Start)
            .child(
                DatePicker::optional(date)
                    .style(DatePickerStyle::Calendar)
                    .empty_label("Add date")
                    .on_change(|d| log(format!("{:?}", d.map(|d| d.to_string())))),
            )
            .child(Button::new("empty").on_click(move || date.set(None)))
            .into()
    });
    for _ in 0..2 {
        assert_eq!(of_kind(&driver, WidgetKind::DatePicker).len(), 0);
        press(&mut driver, "Add date");
        assert_eq!(take_log().len(), 1);
        let calendar = calendar(&driver);
        let to = match date_of(&calendar).ends_with("-20") {
            true => "21",
            false => "20",
        };
        click(&mut driver, &day_label(&calendar, to));
        assert_eq!(take_log().len(), 1);
        press(&mut driver, "empty");
    }
}

/// Return in a calendar ends the choice. The key is that calendar's where
/// the app asks something then: not the question's default button's too.
fn return_in_a_calendar_does_not_answer_the_dialog_it_opens() {
    let mut driver = app(|| {
        let date = signal(day("2026-03-10"));
        Column::new()
            .padding(20.0)
            .child(
                DatePicker::new(date)
                    .style(DatePickerStyle::Calendar)
                    .commit(aluminium_core::DateCommit::OnEnd)
                    .on_change(|d| {
                        log(d.unwrap().to_string());
                        let sure = || {
                            Button::new("Sure")
                                .role(ButtonRole::Default)
                                .on_click(|| log("sure"))
                                .into()
                        };
                        // Open to the end of the test.
                        std::mem::forget(show_modal_overlay(OverlayPlacement::Center, sure));
                    }),
            )
            .into()
    });
    let calendar = calendar(&driver);
    click(&mut driver, &day_label(&calendar, "20"));
    assert_eq!(take_log(), [""; 0], "it is not over");
    driver.key_press(WINDOW, Key::Enter, Modifiers::NONE);
    driver.run_for(SETTLE);
    assert_eq!(take_log(), ["2026-03-20"]);
    driver.key_press(WINDOW, Key::Enter, Modifiers::NONE);
    driver.run_for(SETTLE);
    assert_eq!(take_log(), ["sure"], "the next one does");
}

/// What the colour chooser in `dialog` has.
#[allow(deprecated)]
fn chosen_in(dialog: &gtk4::Window) -> gtk4::gdk::RGBA {
    dialog
        .dynamic_cast_ref::<gtk4::ColorChooser>()
        .unwrap()
        .rgba()
}

/// Press Select in `dialog` with the colour it has.
#[allow(deprecated)]
fn select(driver: &mut GtkTestDriver, dialog: &gtk4::Window) {
    dialog
        .downcast_ref::<gtk4::Dialog>()
        .unwrap()
        .response(gtk4::ResponseType::Ok);
    driver.run_for(SETTLE);
}

/// The app's colour changes while the dialog is open.
#[allow(deprecated)]
fn the_apps_colour_under_an_open_dialog() {
    let mut driver = color_app(false);
    // Untouched, it follows: Select writes nothing over the app's.
    let open = open_dialog(&mut driver);
    press(&mut driver, "blue");
    assert_eq!(chosen_in(&open), gtk4::gdk::RGBA::BLUE);
    select(&mut driver, &open);
    assert_eq!(take_log(), [""; 0]);
    assert!(with_text(&driver, "0000FFFF").is_some());
    drop(driver);
    // The user's choice in it stays, and wins.
    let mut driver = color_app(false);
    let open = open_dialog(&mut driver);
    let chooser = open.dynamic_cast_ref::<gtk4::ColorChooser>().unwrap();
    chooser.set_rgba(&gtk4::gdk::RGBA::GREEN);
    press(&mut driver, "blue");
    assert!(with_text(&driver, "0000FFFF").is_some());
    assert_eq!(chosen_in(&open), gtk4::gdk::RGBA::GREEN);
    select(&mut driver, &open);
    assert_eq!(take_log(), ["00FF00FF"]);
    assert!(with_text(&driver, "00FF00FF").is_some());
    drop(driver);
    // Also where the app had that very colour in between, and where the
    // user went back to the one it opened with.
    for (picks, says) in [(&[GREEN][..], "00FF00FF"), (&[GREEN, RED], "FF0000FF")] {
        let mut driver = color_app(false);
        let open = open_dialog(&mut driver);
        for &color in picks {
            pick(&open, color);
        }
        for app in ["green", "red", "blue"] {
            press(&mut driver, app);
            assert_eq!(hex_in(&open), says, "{app}");
        }
        select(&mut driver, &open);
        assert_eq!(take_log(), [says]);
        assert!(with_text(&driver, says).is_some());
        // The next dialog is untouched.
        let open = open_dialog(&mut driver);
        press(&mut driver, "blue");
        assert_eq!(hex_in(&open), "0000FFFF");
        answer(&mut driver, &open, BLUE, false);
    }
}

/// Whether an alpha can be chosen follows the app in an open dialog.
fn an_open_dialog_follows_the_apps_alpha() {
    #[allow(deprecated)]
    fn offers(dialog: &gtk4::Window) -> bool {
        let chooser = dialog.dynamic_cast_ref::<gtk4::ColorChooser>().unwrap();
        chooser.uses_alpha()
    }
    let mut driver = app(|| {
        let (color, alpha) = (signal(Rgba { a: 0x40, ..RED }), signal(false));
        Column::new()
            .padding(20.0)
            .align(Align::Start)
            .child(
                ColorPicker::new(color)
                    .alpha(move || alpha.get())
                    .on_change(|c| log(hex(c))),
            )
            .child(Button::new("faint").on_click(move || alpha.set(true)))
            .child(Button::new("opaque").on_click(move || alpha.set(false)))
            .into()
    });
    let open = open_dialog(&mut driver);
    assert!(!offers(&open));
    for (button, alpha, says) in [
        ("faint", true, "FF000040"),
        ("opaque", false, "FF0000FF"),
        ("faint", true, "FF000040"),
    ] {
        press(&mut driver, button);
        assert_eq!(offers(&open), alpha, "{button}");
        assert_eq!(hex_in(&open), says, "{button}: the app's colour");
    }
    select(&mut driver, &open);
    assert_eq!(take_log(), [""; 0], "the user picked nothing");
    // A colour picked stays, and is as the app has it on Select.
    let open = open_dialog(&mut driver);
    pick(&open, Rgba { a: 0x80, ..GREEN });
    press(&mut driver, "opaque");
    press(&mut driver, "faint");
    select(&mut driver, &open);
    assert_eq!(take_log(), ["00FF0080"]);
}

fn a_choice_of_transparency_alone_is_reported() {
    let mut driver = app(|| {
        let color = signal(Rgba { a: 0x40, ..RED });
        Column::new()
            .padding(20.0)
            .align(Align::Start)
            .child(Text::dynamic(move || hex(color.get())))
            .child(
                ColorPicker::new(color)
                    .alpha(true)
                    .on_change(|c| log(hex(c))),
            )
            .into()
    });
    let shown = |driver: &GtkTestDriver| (well(driver).rgba().alpha() * 255.0).round();
    assert_eq!(shown(&driver), 64.0);
    for (color, says) in [(RED, "FF0000FF"), (Rgba { a: 0x80, ..RED }, "FF000080")] {
        let open = open_dialog(&mut driver);
        answer(&mut driver, &open, color, true);
        assert_eq!(take_log(), [says]);
        assert!(with_text(&driver, says).is_some());
        assert_eq!(shown(&driver), f32::from(color.a));
    }
}

/// GTK's own calendar takes a dropped date and tells nobody.
fn a_calendar_takes_no_drop() {
    let mut driver = app(|| {
        let date = signal(day("2026-03-10"));
        Column::new()
            .padding(20.0)
            .child(DatePicker::new(date).style(DatePickerStyle::Calendar))
            .into()
    });
    let targets = |calendar: &gtk4::Calendar| {
        let all = calendar.observe_controllers();
        let all = all.iter::<gtk4::glib::Object>().flatten();
        all.filter(|c| c.is::<gtk4::DropTarget>() || c.is::<gtk4::DropTargetAsync>())
            .count()
    };
    assert!(targets(&gtk4::Calendar::new()) > 0, "GTK still has one");
    let calendar = calendar(&driver);
    assert_eq!(targets(&calendar), 0);
    driver.run_for(SETTLE);
    assert_eq!(date_of(&calendar), "2026-03-10");
}

/// GLib has the years 1 to 9999. The nearest date is shown for one outside,
/// and the app keeps its own.
fn a_date_gtk_does_not_have_is_shown_as_the_nearest() {
    let mut driver = app(|| {
        let date = signal(day("2026-12-25"));
        let mut column = Column::new()
            .padding(20.0)
            .child(Text::dynamic(move || format!("{:?}", date.get())))
            .child(
                DatePicker::new(date)
                    .style(DatePickerStyle::Calendar)
                    .on_change(|d| log(d.unwrap().to_string())),
            );
        for (name, year) in [("late", 10_000), ("early", -44)] {
            column = column.child(
                Button::new(name).on_click(move || date.set(Date::new(year, 3, 15).unwrap())),
            );
        }
        column.into()
    });
    let calendar = calendar(&driver);
    for (name, shows, number, chosen) in [
        ("late", "9999-12-31", "30", "9999-12-30"),
        ("early", "0001-01-01", "2", "0001-01-02"),
    ] {
        press(&mut driver, name);
        let date = calendar.date();
        let (y, m, d) = (date.year(), date.month(), date.day_of_month());
        assert_eq!(format!("{y:04}-{m:02}-{d:02}"), shows);
        assert!(!calendar.has_css_class("alu-browsed"), "{name}");
        let first = day_label(&calendar, shows[8..].trim_start_matches('0'));
        click(&mut driver, &first);
        assert_eq!(take_log(), [""; 0], "{name}: it is no other date");
        click(&mut driver, &day_label(&calendar, number));
        assert_eq!(take_log(), [chosen], "{name}");
    }
}

/// Today is another day once the user is in another zone, or at midnight:
/// looked for as the calendar is shown again, and by a timer.
fn a_calendar_marks_the_day_it_is() {
    let marked = |calendar: &gtk4::Calendar| {
        let all = inside(calendar.upcast_ref()).into_iter();
        let today = all.filter(|w| w.has_css_class("today"));
        let labels = today.filter_map(|w| w.downcast::<gtk4::Label>().ok());
        labels.map(|l| l.text().to_string()).collect::<Vec<_>>()
    };
    struct Restore(Option<std::ffi::OsString>);
    impl Drop for Restore {
        fn drop(&mut self) {
            match &self.0 {
                Some(zone) => std::env::set_var("TZ", zone),
                None => std::env::remove_var("TZ"),
            }
        }
    }
    let _restore = Restore(std::env::var_os("TZ"));
    let mut numbers = Vec::new();
    // 25 hours apart: never the same day.
    std::env::set_var("TZ", "<+14>-14");
    let mut driver = app(|| {
        let now = gtk4::glib::DateTime::now_local().unwrap();
        let of = |n: i32| u8::try_from(n).unwrap();
        let today = Date::new(now.year(), of(now.month()), of(now.day_of_month())).unwrap();
        let hidden = signal(false);
        Column::new()
            .padding(20.0)
            .child(
                DatePicker::new(signal(today))
                    .style(DatePickerStyle::Calendar)
                    .hidden(hidden),
            )
            .child(Button::new("hide").on_click(move || hidden.set(true)))
            .child(Button::new("show").on_click(move || hidden.set(false)))
            .into()
    });
    let calendar = calendar(&driver);
    numbers.push(marked(&calendar));
    press(&mut driver, "hide");
    std::env::set_var("TZ", "<-11>11");
    press(&mut driver, "show");
    numbers.push(marked(&calendar));
    assert_eq!(numbers[0].len(), 1, "{numbers:?}");
    // On the first of a month the other is not in it.
    assert_ne!(numbers[0], numbers[1]);
}

/// An app without a colour well does not pay for measuring one.
fn a_colour_well_is_measured_for_the_first_one() {
    let driver = app(|| Button::new("no picker").into());
    assert!(!driver.has_measured_a_color_well());
    drop(driver);
    let driver = color_app(false);
    assert!(driver.has_measured_a_color_well());
}
