//! Adopted from main (#9): IME composition reports and cancellation
//! (`TextEdited` with `composing` and `cancelled`), and panic containment
//! (a panic in app code ends `run` with its message).
//!
//! Composition goes through GTK's input-method path: real X key events
//! into GTK's `GtkIMContextSimple` (Ctrl+Shift+U), or the driver's input
//! method, which emits the `GtkIMContext` signals an input method such as
//! IBus does.

use crate::harness::Case;
use aluminium_core::components::content::{Cell as TableCell, Table, TableColumn};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::TextTabKey;
use aluminium_core::view::{
    show_modal_overlay, LogHandle, LogView, OverlayHandle, OverlayPlacement,
};
use aluminium_core::{AluError, Event, TextEdit, WidgetId, WidgetKind, WindowId};
use aluminium_gtk::{GtkBackend, GtkTestDriver};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const SETTLE: Duration = Duration::from_millis(400);
const MAIN: WindowId = WindowId(1);

pub const CASES: &[Case] = &[
    (
        "composing_edits_report_the_marked_text_and_a_commit_ends_them",
        composing_edits_report_the_marked_text_and_a_commit_ends_them,
    ),
    (
        "a_commit_before_the_preedit_clears_is_reported_once",
        a_commit_before_the_preedit_clears_is_reported_once,
    ),
    (
        "a_cancelled_composition_reports_cancelled_and_shows_the_app_value",
        a_cancelled_composition_reports_cancelled_and_shows_the_app_value,
    ),
    (
        "keys_during_a_composition_go_to_the_input_method",
        keys_during_a_composition_go_to_the_input_method,
    ),
    (
        "real_keys_compose_commit_and_cancel",
        real_keys_compose_commit_and_cancel,
    ),
    (
        "unicode_entry_comes_before_a_shortcut_on_the_same_keys",
        unicode_entry_comes_before_a_shortcut_on_the_same_keys,
    ),
    (
        "a_composition_in_a_text_area_is_reported",
        a_composition_in_a_text_area_is_reported,
    ),
    (
        "a_composition_over_the_selection_replaces_it",
        a_composition_over_the_selection_replaces_it,
    ),
    (
        "tab_leaves_a_control_with_several_lines",
        tab_leaves_a_control_with_several_lines,
    ),
    (
        "an_editor_types_tabs_and_ctrl_tab_leaves_it",
        an_editor_types_tabs_and_ctrl_tab_leaves_it,
    ),
    (
        "tab_from_an_editor_stays_in_the_modal_surface",
        tab_from_an_editor_stays_in_the_modal_surface,
    ),
    (
        "the_menu_edits_nothing_behind_a_dialog",
        the_menu_edits_nothing_behind_a_dialog,
    ),
    (
        "tab_leaves_an_editor_in_a_cell_of_a_table",
        tab_leaves_an_editor_in_a_cell_of_a_table,
    ),
    (
        "a_cancel_over_a_selection_reports_what_gtk_left",
        a_cancel_over_a_selection_reports_what_gtk_left,
    ),
    (
        "app_writes_while_composing_over_a_selection_are_held",
        app_writes_while_composing_over_a_selection_are_held,
    ),
    (
        "a_composition_replaces_part_of_the_text",
        a_composition_replaces_part_of_the_text,
    ),
    (
        "real_keys_compose_over_a_selection",
        real_keys_compose_over_a_selection,
    ),
    (
        "deleting_a_selection_without_marked_text_is_a_plain_edit",
        deleting_a_selection_without_marked_text_is_a_plain_edit,
    ),
    (
        "a_handler_panic_quits_the_driver_with_its_message",
        a_handler_panic_quits_the_driver_with_its_message,
    ),
    (
        "a_timer_panic_ends_run_with_its_message",
        a_timer_panic_ends_run_with_its_message,
    ),
    (
        "the_driver_holds_the_cores_timers",
        the_driver_holds_the_cores_timers,
    ),
    (
        "a_builder_panic_ends_run_with_its_message",
        a_builder_panic_ends_run_with_its_message,
    ),
];

fn boot(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::new(app).expect("GTK test driver");
    driver.pump(SETTLE);
    driver
}

fn only(driver: &GtkTestDriver, kind: WidgetKind) -> WidgetId {
    let all: Vec<WidgetId> = driver
        .widgets()
        .into_iter()
        .filter(|(_, k)| *k == kind)
        .map(|(id, _)| id)
        .collect();
    assert_eq!(all.len(), 1, "one {kind:?}");
    all[0]
}

fn text_of(driver: &GtkTestDriver, id: WidgetId) -> String {
    driver.snapshot(id).and_then(|s| s.text).unwrap_or_default()
}

/// Every text report, as `(text, composing, discarded, cancelled)`;
/// `TextChanged` counts as a finished, uncancelled edit.
fn edits(driver: &GtkTestDriver) -> Vec<(String, bool, bool, bool)> {
    driver
        .events()
        .into_iter()
        .filter_map(|e| match e {
            Event::TextEdited(TextEdit {
                text,
                composing,
                discarded_text,
                cancelled,
                ..
            }) => Some((text, composing, discarded_text, cancelled)),
            Event::TextChanged { text, .. } => Some((text, false, false, false)),
            _ => None,
        })
        .collect()
}

fn composing(text: &str) -> (String, bool, bool, bool) {
    (text.to_string(), true, false, false)
}

fn committed(text: &str) -> (String, bool, bool, bool) {
    (text.to_string(), false, false, false)
}

fn cancelled(text: &str) -> (String, bool, bool, bool) {
    (text.to_string(), false, false, true)
}

/// The conformance suite's IME app: a one-way input whose value the app
/// owns, a label showing it and the edit count, and a button writing it.
fn ime_app() -> App {
    App::new().window(Window::new("IME", || {
        let text = signal(String::from("draft"));
        let edits = signal(0);
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .child(
                TextInput::new()
                    .placeholder("Compose here")
                    .test_id("compose")
                    .text(move || text.get())
                    .on_input(move |_| edits.update(|e| *e += 1)),
            )
            .child(
                Text::dynamic(move || format!("value {:?} edits {}", text.get(), edits.get()))
                    .test_id("value"),
            )
            .child(Button::new("Reset").on_click(move || text.set("reset".to_string())))
            .into()
    }))
}

fn focused_input(driver: &mut GtkTestDriver) -> WidgetId {
    let input = only(driver, WidgetKind::TextInput);
    driver.perform(input, aluminium_core::inspect::NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(input));
    driver.clear_events();
    input
}

/// The label's text, which shows the app's value and edit count.
fn value_label(driver: &GtkTestDriver) -> String {
    driver
        .widgets()
        .into_iter()
        .map(|(id, _)| text_of(driver, id))
        .find(|t| t.starts_with("value "))
        .expect("the value label")
}

fn headless_value(ui: &HeadlessUi) -> String {
    let id = ui.find_by_test_id("value").expect("value label");
    ui.snapshot(id).and_then(|s| s.text).unwrap_or_default()
}

/// Marked text is reported as `composing` with the text the user sees
/// (the buffer with the preedit at the caret); the buffer itself is left
/// alone; the commit is one `TextEdited` that ends the composition, not a
/// `TextChanged` of its own. The app ends as the headless reference does.
fn composing_edits_report_the_marked_text_and_a_commit_ends_them() {
    let mut driver = boot(ime_app());
    assert!(driver.capabilities().ime_composition);
    let input = focused_input(&mut driver);
    driver.compose_text(input, "draftか").expect("compose");
    driver.compose_text(input, "draftかん").expect("compose");
    assert_eq!(
        edits(&driver),
        [composing("draftか"), composing("draftかん")]
    );
    assert_eq!(
        text_of(&driver, input),
        "draftかん",
        "the marked text is shown"
    );
    driver.commit_composition(input, "draft漢").expect("commit");
    assert_eq!(
        edits(&driver),
        [
            composing("draftか"),
            composing("draftかん"),
            committed("draft漢")
        ]
    );
    assert_eq!(text_of(&driver, input), "draft漢");

    let mut ui = HeadlessUi::new(ime_app());
    let id = ui.find_by_test_id("compose").expect("input");
    ui.focus(id);
    ui.compose_text(id, "draftか");
    ui.compose_text(id, "draftかん");
    ui.commit_text(id, "draft漢");
    assert_eq!(value_label(&driver), headless_value(&ui));
}

/// IBus commits before it clears the preedit: still one report, not
/// cancelled.
fn a_commit_before_the_preedit_clears_is_reported_once() {
    let mut driver = boot(ime_app());
    let input = focused_input(&mut driver);
    driver.compose_text(input, "draftか").expect("compose");
    driver
        .commit_composition_before_clearing(input, "draft漢")
        .expect("commit");
    assert_eq!(edits(&driver), [composing("draftか"), committed("draft漢")]);
    assert_eq!(text_of(&driver, input), "draft漢");
}

/// A cancel reports `cancelled`, and a write the app made meanwhile wins:
/// the input and the app both end with it, as in the headless reference.
fn a_cancelled_composition_reports_cancelled_and_shows_the_app_value() {
    let mut driver = boot(ime_app());
    let input = focused_input(&mut driver);
    driver.compose_text(input, "draftか").expect("compose");
    let reset = driver
        .widgets()
        .into_iter()
        .find(|(id, k)| *k == WidgetKind::Button && text_of(&driver, *id) == "Reset")
        .expect("Reset")
        .0;
    driver.perform(reset, aluminium_core::inspect::NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(
        text_of(&driver, input),
        "draftか",
        "held during the composition"
    );
    driver.cancel_composition(input).expect("cancel");
    assert_eq!(edits(&driver), [composing("draftか"), cancelled("draft")]);
    assert_eq!(text_of(&driver, input), "reset");

    let mut ui = HeadlessUi::new(ime_app());
    let id = ui.find_by_test_id("compose").expect("input");
    ui.focus(id);
    ui.compose_text(id, "draftか");
    ui.click("Reset");
    ui.cancel_composition(id);
    assert_eq!(value_label(&driver), headless_value(&ui));
    assert_eq!(
        ui.snapshot(id).and_then(|s| s.text).as_deref(),
        Some("reset")
    );
}

/// Tab, Return and Escape (real key events) while there is marked text go
/// to the input method: focus stays, nothing is submitted or clicked, and
/// Return commits the marked text and Escape cancels it.
fn keys_during_a_composition_go_to_the_input_method() {
    let mut driver = boot(ime_app());
    let input = focused_input(&mut driver);
    driver.compose_text(input, "draftか").expect("compose");
    press(&mut driver, Key::Tab, Modifiers::NONE);
    assert_eq!(driver.focused(), Some(input), "Tab stays in the input");
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(edits(&driver), [composing("draftか"), committed("draftか")]);
    assert_eq!(text_of(&driver, input), "draftか");
    let quiet = |driver: &GtkTestDriver| {
        assert!(
            !driver
                .events()
                .iter()
                .any(|e| matches!(e, Event::Submitted { .. } | Event::Clicked { .. })),
            "{:?}",
            driver.events()
        )
    };
    quiet(&driver);

    driver.clear_events();
    driver.compose_text(input, "draftかん").expect("compose");
    press(&mut driver, Key::Escape, Modifiers::NONE);
    assert_eq!(
        edits(&driver),
        [composing("draftかん"), cancelled("draftか")]
    );
    quiet(&driver);
}

fn press(driver: &mut GtkTestDriver, key: Key, modifiers: Modifiers) {
    driver.key_press(MAIN, key, modifiers);
    driver.pump(SETTLE);
}

/// Type U+0061 as GTK's Unicode entry: Ctrl+Shift+U, then the hex digits.
fn unicode_entry(driver: &mut GtkTestDriver) {
    press(
        driver,
        Key::Character('u'),
        Modifiers::CONTROL | Modifiers::SHIFT,
    );
    for c in "0061".chars() {
        press(driver, Key::Character(c), Modifiers::NONE);
    }
}

/// GTK's own input method from real key events: Ctrl+Shift+U and hex
/// digits compose ("u0061" is shown), Return commits "a", Escape cancels.
fn real_keys_compose_commit_and_cancel() {
    let mut driver =
        boot(App::new().window(Window::new("Keys", || TextInput::new().autofocus().into())));
    let input = only(&driver, WidgetKind::TextInput);
    assert_eq!(driver.focused(), Some(input));
    driver.clear_events();
    unicode_entry(&mut driver);
    press(&mut driver, Key::Enter, Modifiers::NONE);
    let reported = edits(&driver);
    assert_eq!(reported.last(), Some(&committed("a")), "{reported:?}");
    assert!(
        reported[..reported.len() - 1].iter().all(|e| e.1),
        "composing until the commit: {reported:?}"
    );
    assert!(reported.contains(&composing("u0061")), "{reported:?}");

    driver.clear_events();
    unicode_entry(&mut driver);
    press(&mut driver, Key::Escape, Modifiers::NONE);
    let reported = edits(&driver);
    assert_eq!(reported.last(), Some(&cancelled("a")), "{reported:?}");
    assert!(reported.contains(&composing("au0061")), "{reported:?}");
    assert_eq!(text_of(&driver, input), "a");
}

/// Ctrl+Shift+U in a focused text control starts Unicode entry even when a
/// drawn button, a native one and a menu item have it as their shortcut;
/// with the focus elsewhere it is the shortcut's.
fn unicode_entry_comes_before_a_shortcut_on_the_same_keys() {
    let keys = Shortcut::new(Key::Character('u'), Modifiers::CONTROL | Modifiers::SHIFT);
    for case in ["drawn", "native", "menu"] {
        let hits = Rc::new(Cell::new(0));
        let hit = {
            let hits = hits.clone();
            move || hits.set(hits.get() + 1)
        };
        let button_hit = hit.clone();
        let mut app = App::new().window(Window::new("Entry", move || {
            let column = Column::new()
                .child(TextInput::new())
                .child(TextArea::new().height(60.0))
                .child(Button::new("Other"));
            let hit = button_hit.clone();
            let button = Button::new("Go").shortcut(keys).on_click(hit);
            match case {
                "drawn" => column.child(button.control_style(ControlStyle::Themed)),
                "native" => column.child(button.control_style(ControlStyle::Native)),
                _ => column,
            }
            .into()
        }));
        if case == "menu" {
            app = app.menu_bar(move || {
                let item = MenuItem::new("Go", hit.clone()).shortcut(keys);
                MenuBar::new().menu(Menu::new("Test").item(item))
            });
        }
        let mut driver = boot(app);
        for kind in [WidgetKind::TextInput, WidgetKind::TextArea] {
            let control = only(&driver, kind);
            driver.perform(control, NativeAction::Focus);
            driver.pump(SETTLE);
            unicode_entry(&mut driver);
            press(&mut driver, Key::Space, Modifiers::NONE);
            assert_eq!(text_of(&driver, control), "a", "{case}: {kind:?}");
            assert_eq!(hits.get(), 0, "{case}: {kind:?}");
        }
        let (other, _) = driver
            .widgets()
            .into_iter()
            .find(|(id, _)| text_of(&driver, *id) == "Other")
            .expect("the other button");
        driver.perform(other, NativeAction::Focus);
        driver.pump(SETTLE);
        press(&mut driver, Key::Character('u'), keys.modifiers);
        assert_eq!(hits.get(), 1, "{case}: from a button");
    }
}

/// A text area composes the same way, at its caret.
fn a_composition_in_a_text_area_is_reported() {
    let mut driver = boot(App::new().window(Window::new("Area", || {
        TextArea::new()
            .text(|| "line".to_string())
            .autofocus()
            .into()
    })));
    let area = only(&driver, WidgetKind::TextArea);
    assert_eq!(driver.focused(), Some(area));
    driver.clear_events();
    driver.compose_text(area, "lineに").expect("compose");
    driver.commit_composition(area, "line二").expect("commit");
    assert_eq!(edits(&driver), [composing("lineに"), committed("line二")]);
    assert_eq!(text_of(&driver, area), "line二");
}

/// The GTK widget with the focus: the `GtkText` inside an entry, or the
/// `GtkTextView`.
fn focus_widget() -> gtk4::Widget {
    gtk4::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk4::Window>().ok())
        .filter(|w| w.is_visible())
        .find_map(|w| gtk4::prelude::RootExt::focus(&w))
        .expect("a focused widget")
}

/// Select characters `from..to` of the focused text widget, as a drag does.
fn select(from: i32, to: i32) {
    let widget = focus_widget();
    if let Some(text) = widget.dynamic_cast_ref::<gtk4::Editable>() {
        text.select_region(from, to);
    } else {
        let view = widget.downcast_ref::<gtk4::TextView>().expect("text view");
        let buffer = view.buffer();
        buffer.select_range(&buffer.iter_at_offset(from), &buffer.iter_at_offset(to));
    }
}

/// An app of one text control holding "draft", which it owns (one-way).
fn control_app(kind: WidgetKind) -> App {
    App::new().window(Window::new("Selection", move || {
        let text = || "draft".to_string();
        match kind {
            WidgetKind::TextArea => TextArea::new().text(text).into(),
            _ => TextInput::new().text(text).into(),
        }
    }))
}

/// Text composed over the selection takes its place. GTK deletes the
/// selection when the input method starts, before there is marked text:
/// that is part of the composition, not an edit the app sees (the input
/// would read "" between "draft" and "か"). Both orders of ending it, in
/// an entry and in a text area.
fn a_composition_over_the_selection_replaces_it() {
    for kind in [WidgetKind::TextInput, WidgetKind::TextArea] {
        for commit_first in [false, true] {
            let case = format!("{kind:?}, commit first: {commit_first}");
            let mut driver = boot(control_app(kind));
            let input = only(&driver, kind);
            driver.perform(input, NativeAction::Focus);
            driver.pump(SETTLE);
            select(0, 5);
            driver.clear_events();
            driver.compose_text(input, "か").expect("compose");
            assert_eq!(edits(&driver), [composing("か")], "{case}");
            assert_eq!(text_of(&driver, input), "か", "{case}");
            driver.compose_text(input, "かん").expect("compose");
            if commit_first {
                driver.commit_composition_before_clearing(input, "漢")
            } else {
                driver.commit_composition(input, "漢")
            }
            .expect("commit");
            assert_eq!(
                edits(&driver),
                [composing("か"), composing("かん"), committed("漢")],
                "{case}"
            );
            assert_eq!(text_of(&driver, input), "漢", "{case}");
        }
    }
}

/// GTK does not put a selection back when the input method cancels: the
/// report has the text without it, as `cancelled`.
fn a_cancel_over_a_selection_reports_what_gtk_left() {
    for kind in [WidgetKind::TextInput, WidgetKind::TextArea] {
        let mut driver = boot(control_app(kind));
        let input = only(&driver, kind);
        driver.perform(input, NativeAction::Focus);
        driver.pump(SETTLE);
        select(1, 5);
        driver.clear_events();
        driver.compose_text(input, "dか").expect("compose");
        driver.cancel_composition(input).expect("cancel");
        assert_eq!(
            edits(&driver),
            [composing("dか"), cancelled("d")],
            "{kind:?}"
        );
    }
}

/// A write by the app while the composition over the selection is open is
/// held: a cancel shows it, a commit wins over it. The app ends as the
/// headless reference does, with as many edits.
fn app_writes_while_composing_over_a_selection_are_held() {
    for commit in [false, true] {
        let mut driver = boot(ime_app());
        let input = focused_input(&mut driver);
        select(0, 5);
        driver.compose_text(input, "か").expect("compose");
        let reset = driver
            .widgets()
            .into_iter()
            .find(|(id, k)| *k == WidgetKind::Button && text_of(&driver, *id) == "Reset")
            .expect("Reset")
            .0;
        driver.perform(reset, NativeAction::Click);
        driver.pump(SETTLE);
        assert_eq!(text_of(&driver, input), "か", "held");

        let mut ui = HeadlessUi::new(ime_app());
        let id = ui.find_by_test_id("compose").expect("input");
        ui.focus(id);
        ui.compose_text(id, "か");
        ui.click("Reset");
        let (end, shown) = if commit {
            // The text the composition replaced: still the user's edit.
            driver.commit_composition(input, "draft").expect("commit");
            ui.commit_text(id, "draft");
            (committed("draft"), "draft")
        } else {
            driver.cancel_composition(input).expect("cancel");
            ui.cancel_composition(id);
            (cancelled(""), "reset")
        };
        assert_eq!(edits(&driver), [composing("か"), end]);
        assert_eq!(text_of(&driver, input), shown);
        assert_eq!(value_label(&driver), headless_value(&ui));
        assert_eq!(ui.snapshot(id).and_then(|s| s.text).as_deref(), Some(shown));
    }
}

/// A selection inside the text, and then a second composition over part of
/// what the first one committed.
fn a_composition_replaces_part_of_the_text() {
    for kind in [WidgetKind::TextInput, WidgetKind::TextArea] {
        let mut driver = boot(control_app(kind));
        let input = only(&driver, kind);
        driver.perform(input, NativeAction::Focus);
        driver.pump(SETTLE);
        select(1, 4);
        driver.clear_events();
        driver.compose_text(input, "dかt").expect("compose");
        assert_eq!(text_of(&driver, input), "dかt", "{kind:?}");
        driver.commit_composition(input, "d漢字t").expect("commit");
        select(1, 3);
        driver.compose_text(input, "dじt").expect("compose again");
        driver.commit_composition(input, "d時t").expect("commit");
        assert_eq!(
            edits(&driver),
            [
                composing("dかt"),
                committed("d漢字t"),
                composing("dじt"),
                committed("d時t")
            ],
            "{kind:?}"
        );
        assert_eq!(text_of(&driver, input), "d時t", "{kind:?}");
    }
}

/// GTK's own input method over a selection, from real key events.
fn real_keys_compose_over_a_selection() {
    for kind in [WidgetKind::TextInput, WidgetKind::TextArea] {
        for (key, end) in [(Key::Space, committed("a")), (Key::Escape, cancelled(""))] {
            let mut driver = boot(control_app(kind));
            let input = only(&driver, kind);
            driver.perform(input, NativeAction::Focus);
            driver.pump(SETTLE);
            select(0, 5);
            driver.clear_events();
            unicode_entry(&mut driver);
            press(&mut driver, key, Modifiers::NONE);
            let reported = edits(&driver);
            assert_eq!(reported.last(), Some(&end), "{kind:?}: {reported:?}");
            assert!(
                reported[..reported.len() - 1].iter().all(|e| e.1),
                "composing until the end: {kind:?}: {reported:?}"
            );
            assert!(reported.contains(&composing("u0061")), "{reported:?}");
        }
    }
}

/// An input method that starts and shows no marked text has only deleted
/// the selection: that is reported, once, as a plain edit, and the input
/// takes the app's writes again.
fn deleting_a_selection_without_marked_text_is_a_plain_edit() {
    let mut driver = boot(ime_app());
    let input = focused_input(&mut driver);
    select(0, 5);
    driver.start_empty_composition(input).expect("start");
    assert_eq!(edits(&driver), [committed("")]);
    let reset = driver
        .widgets()
        .into_iter()
        .find(|(id, k)| *k == WidgetKind::Button && text_of(&driver, *id) == "Reset")
        .expect("Reset")
        .0;
    driver.perform(reset, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(text_of(&driver, input), "reset", "nothing is held");
}

/// A click handler that panics, reached through a real key event (Return
/// clicks the default button): the core contains it and quits, and its
/// message is kept for `run` to return.
fn a_handler_panic_quits_the_driver_with_its_message() {
    let mut driver = boot(App::new().window(Window::new("Panic", || {
        Button::new("Boom")
            .role(ButtonRole::Default)
            .on_click(|| panic!("boom from a click"))
            .into()
    })));
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert!(driver.is_quit(), "the panic quits");
    assert_eq!(
        driver.core().take_panic().as_deref(),
        Some("boom from a click")
    );
}

/// Quit the default application after `ms`, so a case that should have
/// ended `run` by itself cannot hang the suite.
fn quit_after(ms: u64) -> glib::SourceId {
    glib::timeout_add_local_once(Duration::from_millis(ms), || {
        if let Some(app) = gio::Application::default() {
            app.quit();
        }
    })
}

fn expect_panic_error(result: Result<(), AluError>, message: &str) {
    match result {
        Err(AluError::Backend(error)) => assert!(
            error.contains(message),
            "the error names the panic: {error:?}"
        ),
        other => panic!("expected the panic as the error, got {other:?}"),
    }
}

/// `GtkTestDriver::hold_timers`: no tick reaches the app while they are
/// held, and they tick again after.
fn the_driver_holds_the_cores_timers() {
    let ticks = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = ticks.clone();
    let app = App::new().window(Window::new("Ticks", move || {
        let counted = counted.clone();
        interval(20, move || counted.set(counted.get() + 1)).detach();
        Text::new("Ticks").into()
    }));
    let mut driver = GtkTestDriver::new(app).expect("driver");
    let pump_for = |driver: &mut GtkTestDriver, ms, done: &dyn Fn() -> bool| {
        let until = std::time::Instant::now() + Duration::from_millis(ms);
        while !done() && std::time::Instant::now() < until {
            driver.pump(Duration::from_millis(10));
        }
        done()
    };
    assert!(pump_for(&mut driver, 10_000, &|| ticks.get() > 0), "a tick");
    driver.hold_timers(true);
    let held = ticks.get();
    pump_for(&mut driver, 300, &|| false);
    assert_eq!(ticks.get(), held, "a held timer ticked");
    driver.hold_timers(false);
    assert!(
        pump_for(&mut driver, 10_000, &|| ticks.get() > held),
        "a tick after the hold"
    );
}

/// A timer callback (app code run from a real GLib timeout) that panics
/// ends `run`, which returns the panic's message.
fn a_timer_panic_ends_run_with_its_message() {
    let guard = quit_after(5_000);
    let result = App::new()
        .window(Window::new("Timer panic", || {
            interval(50, || panic!("boom from a timer")).detach();
            Text::new("ticking").into()
        }))
        .run_with(GtkBackend::new());
    guard.remove();
    expect_panic_error(result, "boom from a timer");
}

/// A builder that panics while the first window is built ends `run` the
/// same way.
fn a_builder_panic_ends_run_with_its_message() {
    let guard = quit_after(5_000);
    let result = App::new()
        .window(Window::new("Builder panic", || {
            panic!("boom from a builder")
        }))
        .run_with(GtkBackend::new());
    guard.remove();
    expect_panic_error(result, "boom from a builder");
}

/// A field, a text area with `tab` (or no choice at all), a log view and a
/// field; a button counts the presses of Ctrl-Shift-Tab, the window's own
/// shortcut.
fn several_lines(tab: Option<TextTabKey>) -> App {
    App::new().window(Window::new("Lines", move || {
        let text = signal("kept".to_string());
        let hits = signal(0);
        let output = LogHandle::new();
        output.append("a line\n");
        let area = TextArea::new().height(60.0).bind(text);
        Column::new()
            .child(TextInput::new().placeholder("before"))
            .child(match tab {
                Some(tab) => area.tab_key(tab),
                None => area,
            })
            .child(LogView::new(&output).height(60.0))
            .child(TextInput::new().placeholder("after"))
            .child(
                Button::new("Next page")
                    .shortcut(Shortcut::new(
                        Key::Tab,
                        Modifiers::CONTROL | Modifiers::SHIFT,
                    ))
                    .on_click(move || hits.update(|n| *n += 1)),
            )
            .child(Text::dynamic(move || {
                format!("value {:?} hits {}", text.get(), hits.get())
            }))
            .into()
    }))
}

/// The kind of the widget GTK's focus is in: a log view is never reported
/// focused.
fn focus_kind(driver: &GtkTestDriver) -> Option<WidgetKind> {
    let window = driver.window(MAIN)?;
    let focus = gtk4::prelude::RootExt::focus(&window)?;
    let (_, kind) = driver.widgets().into_iter().find(|(id, kind)| {
        let stop = matches!(
            kind,
            WidgetKind::TextInput | WidgetKind::TextArea | WidgetKind::LogView
        );
        stop && driver
            .native_widget(*id)
            .is_some_and(|w| focus == w || focus.is_ancestor(&w))
    })?;
    Some(kind)
}

/// Put the focus in the text area, the caret behind its text.
fn into_area(driver: &mut GtkTestDriver) -> WidgetId {
    let area = only(driver, WidgetKind::TextArea);
    driver.perform(area, NativeAction::Focus);
    driver.pump(SETTLE);
    area
}

/// Tab and Shift-Tab leave a text area and a log view, as every other
/// control, and so does Ctrl-Tab; Ctrl-Shift-Tab is the window's shortcut's
/// first. None types a tab, which `GtkTextView` does by itself, or keeps.
fn tab_leaves_a_control_with_several_lines() {
    use WidgetKind::{LogView, TextArea, TextInput};
    let mut driver = boot(several_lines(None));
    into_area(&mut driver);
    for (held, next) in [
        (Modifiers::NONE, LogView),
        (Modifiers::NONE, TextInput),
        (Modifiers::SHIFT, LogView),
        (Modifiers::SHIFT, TextArea),
        (Modifiers::SHIFT, TextInput),
        (Modifiers::NONE, TextArea),
        (Modifiers::CONTROL, LogView),
        (Modifiers::CONTROL, TextInput),
    ] {
        press(&mut driver, Key::Tab, held);
        assert_eq!(focus_kind(&driver), Some(next), "{held:?}");
    }
    let area = into_area(&mut driver);
    press(&mut driver, Key::Tab, Modifiers::CONTROL | Modifiers::SHIFT);
    assert_eq!(driver.focused(), Some(area));
    assert_eq!(value_label(&driver), "value \"kept\" hits 1");
}

/// With `TextTabKey::InsertsTab`: Tab types a tab, Shift-Tab changes
/// nothing, and Ctrl-Tab and Ctrl-Shift-Tab leave, before the window's
/// shortcut. A composition has them all first.
fn an_editor_types_tabs_and_ctrl_tab_leaves_it() {
    let mut driver = boot(several_lines(Some(TextTabKey::InsertsTab)));
    let both = Modifiers::CONTROL | Modifiers::SHIFT;
    let area = into_area(&mut driver);
    press(&mut driver, Key::Tab, Modifiers::NONE);
    assert_eq!(driver.focused(), Some(area));
    let typed = value_label(&driver);
    assert!(
        typed.contains("\\t") && typed.replace("\\t", "") == "value \"kept\" hits 0",
        "{typed}"
    );
    press(&mut driver, Key::Tab, Modifiers::SHIFT);
    assert_eq!(driver.focused(), Some(area));
    assert_eq!(value_label(&driver), typed);
    press(&mut driver, Key::Tab, Modifiers::CONTROL);
    assert_eq!(focus_kind(&driver), Some(WidgetKind::LogView));
    into_area(&mut driver);
    press(&mut driver, Key::Tab, both);
    assert_eq!(focus_kind(&driver), Some(WidgetKind::TextInput));
    assert_eq!(value_label(&driver), typed);

    into_area(&mut driver);
    let composed = format!("{}か", text_of(&driver, area));
    driver.compose_text(area, &composed).expect("compose");
    for held in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::CONTROL, both] {
        press(&mut driver, Key::Tab, held);
        assert_eq!(driver.focused(), Some(area), "{held:?}");
    }
    assert!(value_label(&driver).ends_with("hits 0"));
}

/// A dialog with two fields and a text area of `tab`, over a field.
fn editor_in_a_modal(tab: Option<TextTabKey>) -> App {
    App::new().window(
        Window::new("Modal", move || {
            show_modal_overlay(OverlayPlacement::Center, move || {
                Column::new()
                    .child(TextInput::new().a11y_label("first"))
                    .child(TextInput::new().a11y_label("second"))
                    .child(editor("editor".to_string(), tab))
                    .into()
            });
            TextInput::new().a11y_label("behind").into()
        })
        .size(400.0, 300.0),
    )
}

/// A dialog with nothing that takes the focus leaves it in the field behind,
/// but the menu's Select All and Delete do nothing there until it closes.
fn the_menu_edits_nothing_behind_a_dialog() {
    let shown: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    let (open, close) = (shown.clone(), shown.clone());
    let app = App::new()
        .window(Window::new("Menu", move || {
            let open = open.clone();
            let show = move || {
                let notice = || Text::new("Notice").into();
                let notice = show_modal_overlay(OverlayPlacement::Center, notice);
                *open.borrow_mut() = Some(notice);
            };
            let open = Button::new("Open").shortcut(Shortcut::new(Key::F(5), Modifiers::NONE));
            let field = TextInput::new();
            Column::new().child(field).child(open.on_click(show)).into()
        }))
        .menu_bar(move || {
            let close = close.clone();
            let close = MenuItem::new("Close", move || {
                let notice = close.borrow_mut().take();
                notice.unwrap().close();
            });
            let key = Shortcut::new(Key::F(6), Modifiers::NONE);
            let edit = Menu::new("Edit").item(close.shortcut(key));
            let edit = edit.item(MenuItem::role(MenuRole::SelectAll));
            MenuBar::new().menu(edit.item(MenuItem::role(MenuRole::Delete)))
        });
    let mut driver = boot(app);
    let field = only(&driver, WidgetKind::TextInput);
    driver.perform(field, NativeAction::Focus);
    driver.type_text(MAIN, "kept");
    driver.pump(SETTLE);
    assert_eq!(text_of(&driver, field), "kept");
    let edit = |driver: &mut GtkTestDriver| {
        for item in ["Select All", "Delete"] {
            driver.choose_menu_item(MAIN, &["Edit", item]).unwrap();
            driver.pump(SETTLE);
        }
    };
    driver.key_press(MAIN, Key::F(5), Modifiers::NONE);
    driver.pump(SETTLE);
    assert!(shown.borrow().is_some(), "no dialog");
    assert_eq!(driver.focused(), Some(field));
    if cfg!(feature = "libadwaita") {
        // The menu is in the header bar, and does not open; its keys work.
        for item in ["Select All", "Delete", "Close"] {
            let chosen = driver.choose_menu_item(MAIN, &["Edit", item]);
            assert!(chosen.is_err(), "{item} of the primary menu");
        }
        let control = |key| (Key::Character(key), Modifiers::CONTROL);
        for (key, modifiers) in [control('a'), (Key::Delete, Modifiers::NONE)] {
            driver.key_press(MAIN, key, modifiers);
            driver.pump(SETTLE);
        }
        assert!(shown.borrow().is_some(), "the dialog went");
    } else {
        edit(&mut driver);
    }
    assert_eq!(text_of(&driver, field), "kept", "behind the dialog");
    if cfg!(feature = "libadwaita") {
        driver.key_press(MAIN, Key::F(6), Modifiers::NONE);
    } else {
        let close = driver.choose_menu_item(MAIN, &["Edit", "Close"]);
        close.unwrap();
    }
    driver.pump(SETTLE);
    assert!(shown.borrow().is_none(), "the dialog stays");
    edit(&mut driver);
    assert_eq!(text_of(&driver, field), "");
}

/// A table of three rows, each a field, a text area of `tab` and a field,
/// between two fields.
fn editors_in_a_table(tab: Option<TextTabKey>) -> App {
    let input = |name: &'static str| {
        move |i: &u32| {
            let label = format!("{name} {i}");
            TableCell::view(move || TextInput::new().a11y_label(label.clone()))
        }
    };
    let area = move |i: &u32| {
        let label = format!("editor {i}");
        TableCell::view(move || editor(label.clone(), tab))
    };
    App::new().window(
        Window::new("Cells", move || {
            Column::new()
                .child(TextInput::new().a11y_label("before"))
                .child(
                    Table::new(|| vec![0u32, 1, 2], |i: &u32| *i)
                        .label("table")
                        .column(TableColumn::new("a", "A", input("first")))
                        .column(TableColumn::new("b", "B", area))
                        .column(TableColumn::new("c", "C", input("last"))),
                )
                .child(TextInput::new().a11y_label("after"))
                .into()
        })
        .size(600.0, 400.0),
    )
}

fn editor(label: String, tab: Option<TextTabKey>) -> TextArea {
    let area = TextArea::new().a11y_label(label);
    match tab {
        Some(tab) => area.tab_key(tab),
        None => area,
    }
}

/// Each of the keys that leave the text area `area` goes to `after`, or
/// back to `before`.
fn check_ways_out(
    driver: &mut GtkTestDriver,
    tab: Option<TextTabKey>,
    area: &str,
    [before, after]: [&str; 2],
) {
    let both = Modifiers::CONTROL | Modifiers::SHIFT;
    let mut ways = vec![(Modifiers::CONTROL, after), (both, before)];
    if tab.is_none() {
        ways.extend([(Modifiers::NONE, after), (Modifiers::SHIFT, before)]);
    }
    for (held, to) in ways {
        let now = tab_from(driver, area, held);
        assert_eq!(now.as_deref(), Some(to), "{tab:?} {area} {held:?}");
        let area = labelled(driver, area);
        assert_eq!(driver.snapshot(area).unwrap().text.as_deref(), Some(""));
    }
}

/// The widget labelled `label`.
fn labelled(driver: &GtkTestDriver, label: &str) -> WidgetId {
    let ids = driver.widgets().into_iter().map(|(id, _)| id);
    let named = |id: &WidgetId| name_of(driver, *id).as_deref() == Some(label);
    ids.into_iter()
        .find(named)
        .unwrap_or_else(|| panic!("no {label}"))
}

fn name_of(driver: &GtkTestDriver, id: WidgetId) -> Option<String> {
    driver.snapshot(id)?.a11y_label
}

/// Press Tab with `held` in the widget labelled `from`: the label of the
/// widget that has the focus then.
fn tab_from(driver: &mut GtkTestDriver, from: &str, held: Modifiers) -> Option<String> {
    let from = labelled(driver, from);
    driver.perform(from, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(from));
    press(driver, Key::Tab, held);
    name_of(driver, driver.focused()?)
}

/// From the last control of a dialog, an editor, Tab goes round to the first
/// one: never to what is behind the dialog.
fn tab_from_an_editor_stays_in_the_modal_surface() {
    for tab in [None, Some(TextTabKey::InsertsTab)] {
        let mut driver = boot(editor_in_a_modal(tab));
        check_ways_out(&mut driver, tab, "editor", ["second", "first"]);
    }
}

/// Tab leaves an editor in a table's cell for where it goes from any other
/// control there: the next one of the row, and from the last one what is
/// after the table.
fn tab_leaves_an_editor_in_a_cell_of_a_table() {
    for tab in [None, Some(TextTabKey::InsertsTab)] {
        let mut driver = boot(editors_in_a_table(tab));
        for row in 0..3 {
            let [first, area, last] = ["first", "editor", "last"].map(|n| format!("{n} {row}"));
            check_ways_out(&mut driver, tab, &area, [&first, &last]);
        }
        let out = tab_from(&mut driver, "last 2", Modifiers::NONE);
        assert_eq!(out.as_deref(), Some("after"));
    }
}
