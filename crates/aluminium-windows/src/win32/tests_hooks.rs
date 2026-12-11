//! Native tests for the driver's conformance hooks (`key_press`, the
//! composition hooks, `simulate_scale`, `simulate_system_appearance`,
//! `cancel_file_dialogs`, `window_hwnd`), which the shared conformance
//! suite drives the backend through.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, TextEdit, WidgetKind, WindowId};

use super::tests::{nth, serial, start, window, SETTLE};
use super::tests_interaction::{
    button_named, completed_paths, dialog_app, keyboard_form, log_text,
};

use windows::Win32::UI::WindowsAndMessaging::GetWindowTextW;

#[test]
fn window_hwnd_is_the_open_top_level_window() {
    let _serial = serial();
    let driver = start(window(|| Column::new().child(Text::new("x")).into()));
    let hwnd = driver.window_hwnd(WindowId(1)).expect("window 1");
    let mut title = [0u16; 64];
    // SAFETY: the buffer is valid for its length.
    let n = unsafe { GetWindowTextW(hwnd, &mut title) } as usize;
    assert_eq!(
        String::from_utf16_lossy(&title[..n]),
        "Aluminium native test"
    );
    assert!(driver.window_hwnd(WindowId(2)).is_none());
}

#[test]
fn key_press_reaches_the_focused_control_with_its_modifiers() {
    let _serial = serial();
    let mut driver = start(keyboard_form());
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    driver
        .key_press(WindowId(1), Key::Enter, Modifiers::NONE)
        .unwrap();
    assert_eq!(log_text(&driver), "submit");
    driver
        .key_press(WindowId(1), Key::Character('s'), Modifiers::CONTROL)
        .unwrap();
    assert_eq!(log_text(&driver), "submit,save");
    // The modifier was released after the press: a plain Escape is a
    // plain Escape (the Cancel button), not Control+Escape.
    driver
        .key_press(WindowId(1), Key::Escape, Modifiers::NONE)
        .unwrap();
    assert_eq!(log_text(&driver), "submit,save,cancel");
    assert!(driver
        .key_press(WindowId(9), Key::Enter, Modifiers::NONE)
        .is_err());
}

#[test]
fn key_press_types_characters_into_the_focused_input() {
    let _serial = serial();
    let mut driver = start(window(|| Column::new().child(TextInput::new()).into()));
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    for c in ['h', 'i'] {
        driver
            .key_press(WindowId(1), Key::Character(c), Modifiers::NONE)
            .unwrap();
    }
    driver
        .key_press(WindowId(1), Key::Character('a'), Modifiers::SHIFT)
        .unwrap();
    assert_eq!(driver.snapshot(input).unwrap().text.as_deref(), Some("hiA"));
}

fn bound_input_app() -> App {
    window(|| {
        let text = signal(String::from("base"));
        Column::new()
            .child(TextInput::new().bind(text))
            .child(Button::new("write").on_click(move || text.set("from the app".into())))
            .into()
    })
}

#[test]
fn compose_then_commit_reports_provisional_then_final_text() {
    let _serial = serial();
    let mut driver = start(bound_input_app());
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.compose_text(input, "か").unwrap();
    assert!(driver.take_events().contains(&Event::TextEdited(
        TextEdit::new(input, "か").composing(true)
    )));
    driver.commit_composition(input, "蚊").unwrap();
    let events = driver.take_events();
    assert!(
        events.contains(&Event::TextEdited(TextEdit::new(input, "蚊"))),
        "no final edit in {events:?}"
    );
    assert_eq!(driver.snapshot(input).unwrap().text.as_deref(), Some("蚊"));
    assert!(
        driver.commit_composition(input, "x").is_err(),
        "a commit with no composition was accepted"
    );
}

#[test]
fn cancel_composition_restores_the_text_from_before_it() {
    let _serial = serial();
    let mut driver = start(bound_input_app());
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.compose_text(input, "か").unwrap();
    driver.compose_text(input, "かな").unwrap();
    driver.take_events();
    driver.cancel_composition(input).unwrap();
    let events = driver.take_events();
    assert!(
        events.contains(&Event::TextEdited(TextEdit::new(input, "base"))),
        "no final edit back to the base text in {events:?}"
    );
    assert_eq!(
        driver.snapshot(input).unwrap().text.as_deref(),
        Some("base")
    );
    // Only text inputs compose.
    let button = button_named(&driver, "write");
    assert!(driver.compose_text(button, "x").is_err());
}

#[test]
fn simulate_scale_reports_the_new_scale() {
    let _serial = serial();
    let mut driver = start(window(|| Column::new().child(Text::new("scale")).into()));
    driver.simulate_scale(WindowId(1), 2.0).unwrap();
    let events = driver.take_events();
    assert!(
        events.contains(&Event::WindowScaleChanged {
            window: WindowId(1),
            scale: 2.0
        }),
        "no WindowScaleChanged in {events:?}"
    );
    assert!(driver.take_error().is_none());
}

#[test]
fn simulate_system_appearance_reports_the_change() {
    let _serial = serial();
    if super::appearance::high_contrast() {
        return; // high contrast pins the palette
    }
    let mut driver = start(window(|| Column::new().child(Text::new("x")).into()));
    driver
        .simulate_system_appearance(Some(Appearance::Dark))
        .unwrap();
    driver
        .simulate_system_appearance(Some(Appearance::Light))
        .unwrap();
    driver.simulate_system_appearance(None).unwrap();
    let events = driver.take_events();
    assert!(events.contains(&Event::WindowAppearanceChanged {
        window: WindowId(1),
        appearance: Appearance::Dark
    }));
    assert!(events.contains(&Event::WindowAppearanceChanged {
        window: WindowId(1),
        appearance: Appearance::Light
    }));
}

#[test]
fn an_unanswered_dialog_waits_and_cancel_file_dialogs_dismisses_it() {
    let _serial = serial();
    let mut driver = start(dialog_app());
    driver.perform(button_named(&driver, "Open"), NativeAction::Click);
    // No helper is armed: the dialog stays queued and the pump returns.
    driver.pump(SETTLE);
    assert!(completed_paths(&driver.take_events()).is_empty());
    driver.cancel_file_dialogs().unwrap();
    assert_eq!(completed_paths(&driver.take_events()), vec![None]);
    // With nothing open, cancelling is a no-op.
    driver.cancel_file_dialogs().unwrap();
    assert!(completed_paths(&driver.take_events()).is_empty());
    assert!(driver.take_error().is_none());
}

#[test]
fn cancel_file_dialogs_finds_an_untitled_dialog() {
    let _serial = serial();
    let mut driver = start(window(|| {
        Column::new()
            .child(Button::new("Open").on_click(|| {
                open_file_dialog(FileDialogOptions::default(), |_| {});
            }))
            .into()
    }));
    driver.perform(button_named(&driver, "Open"), NativeAction::Click);
    driver.pump(SETTLE);
    driver.cancel_file_dialogs().unwrap();
    assert_eq!(completed_paths(&driver.take_events()), vec![None]);
}
