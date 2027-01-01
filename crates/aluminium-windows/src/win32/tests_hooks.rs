//! Native tests for the driver's conformance hooks (`key_press`, the
//! composition hooks, `simulate_scale`, `simulate_system_appearance`,
//! `respond_to_next_file_dialog`, `cancel_file_dialogs`, `window_hwnd`
//! and the property readbacks), which the shared conformance
//! suite drives the backend through.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, TextEdit, WidgetKind, WindowId};

use super::driver_shell::post_key;
use super::tests::{nth, pump_until_joined, serial, start, watch_modal_dialog, window, SETTLE};
use super::tests_interaction::{
    button_named, completed_paths, dialog_app, keyboard_form, log_text, pump_until_dialog_completes,
};

use windows::Win32::UI::Input::KeyboardAndMouse::{VK_RETURN, VK_TAB};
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
    // A text input's Return submits, then activates the default button
    // (as `return_submits_a_text_input_then_clicks_the_default_button`).
    assert_eq!(log_text(&driver), "submit,ok");
    driver
        .key_press(WindowId(1), Key::Character('s'), Modifiers::CONTROL)
        .unwrap();
    assert_eq!(log_text(&driver), "submit,ok,save");
    // The modifier was released after the press: a plain Escape is a
    // plain Escape (the Cancel button), not Control+Escape.
    driver
        .key_press(WindowId(1), Key::Escape, Modifiers::NONE)
        .unwrap();
    assert_eq!(log_text(&driver), "submit,ok,save,cancel");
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
    if !super::tests_text_service::may_compose() {
        return;
    }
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
    if !super::tests_text_service::may_compose() {
        return;
    }
    let mut driver = start(bound_input_app());
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.compose_text(input, "か").unwrap();
    driver.compose_text(input, "かな").unwrap();
    driver.take_events();
    driver.cancel_composition(input).unwrap();
    let events = driver.take_events();
    assert!(
        events.contains(&Event::TextEdited(
            TextEdit::new(input, "base").cancelled(true)
        )),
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
    if super::palette::high_contrast() {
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
fn a_dialog_with_no_armed_answer_is_cancelled() {
    let _serial = serial();
    let mut driver = start(dialog_app());
    driver.perform(button_named(&driver, "Open"), NativeAction::Click);
    assert_eq!(
        completed_paths(&pump_until_dialog_completes(&mut driver)),
        vec![None]
    );
    // With nothing open, cancelling is a no-op.
    driver.cancel_file_dialogs().unwrap();
    assert!(completed_paths(&driver.take_events()).is_empty());
    assert!(driver.take_error().is_none());
}

#[test]
fn an_untitled_dialog_is_found_and_answered() {
    let _serial = serial();
    let mut driver = start(window(|| {
        Column::new()
            .child(Button::new("Open").on_click(|| {
                open_file_dialog(FileDialogOptions::default(), |_| {});
            }))
            .into()
    }));
    driver.respond_to_next_file_dialog(None).unwrap();
    driver.perform(button_named(&driver, "Open"), NativeAction::Click);
    assert_eq!(
        completed_paths(&pump_until_dialog_completes(&mut driver)),
        vec![None]
    );
}

#[test]
fn two_dialogs_from_one_handler_open_one_at_a_time_in_request_order() {
    let _serial = serial();
    let dir = std::env::temp_dir().join(format!("alu-two-dialogs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("first.txt");
    std::fs::write(&file, "first").unwrap();
    let mut driver = start(window(|| {
        let log = signal(String::new());
        Column::new()
            .child(Button::new("Open two").on_click(move || {
                for name in ["first", "second"] {
                    open_file_dialog(
                        FileDialogOptions::new(format!("Aluminium test: {name}")),
                        move |path| {
                            log.update(|l| l.push_str(&format!("{name}={};", path.is_some())))
                        },
                    );
                }
            }))
            .child(Text::dynamic(move || log.get()))
            .into()
    }));
    // The first dialog picks the file, the second is cancelled. Were the
    // second opened inside the first's modal loop, it would take the first
    // answer's place (or close first) and complete first.
    driver
        .respond_to_next_file_dialog(Some(vec![file.clone()]))
        .unwrap();
    driver.respond_to_next_file_dialog(None).unwrap();
    driver.perform(button_named(&driver, "Open two"), NativeAction::Click);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut completed = Vec::new();
    while completed.len() < 2 && std::time::Instant::now() < deadline {
        driver.pump(SETTLE);
        completed.extend(driver.take_events().into_iter().filter_map(|e| match e {
            Event::FileDialogCompleted { id, path } => Some((id, path.is_some())),
            _ => None,
        }));
    }
    assert_eq!(completed.len(), 2, "{completed:?}");
    assert!(
        completed[0].0 < completed[1].0,
        "out of request order: {completed:?}"
    );
    assert_eq!(
        completed.iter().map(|c| c.1).collect::<Vec<_>>(),
        vec![true, false],
        "each dialog got its own answer"
    );
    driver.pump(SETTLE);
    let label = nth(&driver, WidgetKind::Label, 0);
    assert_eq!(
        driver.snapshot(label).unwrap().text.as_deref(),
        Some("first=true;second=false;")
    );
    assert!(driver.take_error().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_dialog_requested_by_a_closing_window_never_opens() {
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_CLOSE};
    let _serial = serial();
    let app = App::new()
        .window(Window::new("Main", || {
            Column::new().child(Text::new("main")).into()
        }))
        .window(Window::new("Closing", || {
            // Ask for a dialog, then let the close go ahead: the request
            // is queued behind the batch that destroys the window.
            on_close_requested(|| {
                open_file_dialog(FileDialogOptions::new("Aluminium test: orphan"), |_| {});
                CloseDecision::Close
            });
            Column::new().child(Text::new("closing")).into()
        }));
    let mut driver = start(app);
    let closing = driver.window_hwnd(WindowId(2)).expect("window 2");
    // SAFETY: a message to this thread's own live window.
    unsafe {
        SendMessageW(closing, WM_CLOSE, None, None);
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut events = Vec::new();
    while std::time::Instant::now() < deadline {
        driver.pump(SETTLE);
        events.extend(driver.take_events());
    }
    assert!(
        driver.window_hwnd(WindowId(2)).is_none(),
        "window 2 is still open"
    );
    assert!(driver.window_hwnd(WindowId(1)).is_some());
    // An unowned dialog would have opened (inside the pump) and been
    // answered with a cancel by the driver.
    assert_eq!(
        completed_paths(&events),
        Vec::<Option<std::path::PathBuf>>::new(),
        "a dialog opened for a closed window"
    );
    assert!(driver.take_error().is_none());
}

#[test]
fn a_dialog_with_a_long_title_is_found() {
    use super::dialogs::find_dialog;
    use super::util::wide;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP, WS_VISIBLE,
    };
    let _serial = serial();
    // Longer than any fixed title buffer of 256 units.
    let title = "Aluminium test: ".to_string() + &"long ".repeat(80);
    let title_w = wide(&title);
    // SAFETY: a top-level window of this thread in the system dialog
    // class, destroyed below; the title outlives the call.
    let dialog = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            windows::core::w!("#32770"),
            windows::core::PCWSTR(title_w.as_ptr()),
            WS_POPUP | WS_VISIBLE,
            0,
            0,
            100,
            100,
            None,
            None,
            None,
            None,
        )
        .expect("a dialog-class window")
    };
    let found = find_dialog(0, &title);
    // SAFETY: the window created above.
    unsafe {
        let _ = DestroyWindow(dialog);
    }
    assert_eq!(
        found,
        Some(dialog),
        "a {}-unit title was not matched",
        title.len()
    );
}

#[test]
fn an_open_dialog_reports_an_armed_path_that_does_not_exist_as_given() {
    let _serial = serial();
    // As the conformance scenario does: a path in the temporary directory
    // (8.3-spelt on a runner) that names no file. The shell would answer
    // Open with a "file not found" box and keep its modal loop running.
    let file = std::env::temp_dir().join(format!("alu-absent-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let mut driver = start(dialog_app());
    driver
        .respond_to_next_file_dialog(Some(vec![file.clone()]))
        .unwrap();
    let started = std::time::Instant::now();
    driver.perform(button_named(&driver, "Open"), NativeAction::Click);
    assert_eq!(
        completed_paths(&pump_until_dialog_completes(&mut driver)),
        vec![Some(file)],
        "the armed path, spelt as armed"
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(15),
        "the dialog was answered by the watchdog, not accepted"
    );
    assert!(driver.take_error().is_none());
}

#[test]
fn a_dialog_stuck_behind_an_error_box_is_cancelled() {
    let _serial = serial();
    // A folder that doesn't exist: the dialog answers Open with an error
    // box, and stays open under it. The helper's watchdog dismisses the
    // box, then cancels the dialog, rather than leave the modal loop
    // running.
    let file = std::env::temp_dir()
        .join(format!("alu-no-such-dir-{}", std::process::id()))
        .join("absent.txt");
    let mut driver = start(dialog_app());
    driver
        .respond_to_next_file_dialog(Some(vec![file]))
        .unwrap();
    let started = std::time::Instant::now();
    driver.perform(button_named(&driver, "Open"), NativeAction::Click);
    assert_eq!(
        completed_paths(&pump_until_dialog_completes(&mut driver)),
        vec![None]
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(60));
}

/// An answer that chooses names a path; several are for a dialog with
/// `multiple` (Phase C), which Win32 now supports.
#[test]
fn a_dialog_answer_holds_at_least_one_path() {
    let _serial = serial();
    let mut driver = start(dialog_app());
    assert!(driver.respond_to_next_file_dialog(Some(vec![])).is_err());
    assert!(driver
        .respond_to_next_file_dialog(Some(vec!["a".into(), "b".into()]))
        .is_ok());
}

// ---- readbacks -------------------------------------------------------------

#[test]
fn readbacks_report_what_the_native_controls_do() {
    let _serial = serial();
    let driver = start(window(|| {
        Column::new()
            .child(
                Text::new("a long line that truncates")
                    .line_limit(1)
                    .truncation(Truncation::End),
            )
            .child(
                Text::new("middle")
                    .truncation(Truncation::Middle)
                    .line_limit(1),
            )
            .child(Text::new("wrapping").line_limit(3))
            .child(
                Button::new("Go")
                    .button_style(ButtonStyle::Prominent)
                    .control_size(ControlSize::Large),
            )
            .child(Checkbox::new("Check"))
            .into()
    }));
    let label = |n| nth(&driver, WidgetKind::Label, n);
    assert_eq!(driver.truncation(label(0)), Some(Truncation::End));
    assert_eq!(driver.truncation(label(1)), Some(Truncation::Middle));
    assert_eq!(driver.truncation(label(2)), Some(Truncation::None));
    assert_eq!(driver.line_limit(label(0)), Some(1));
    assert_eq!(driver.line_limit(label(2)), Some(3));
    assert_eq!(driver.selectable(label(0)), Some(false));
    let button = button_named(&driver, "Go");
    // Win32 has one control size; the capabilities say so, and the readback
    // reports what is drawn.
    assert_eq!(driver.button_style(button), Some(ButtonStyle::Prominent));
    assert_eq!(driver.control_size(button), Some(ControlSize::Regular));
    let check = nth(&driver, WidgetKind::Checkbox, 0);
    assert_eq!(driver.button_style(check), None);
    assert_eq!(driver.truncation(check), None);
    assert_eq!(driver.selectable(check), None);
    assert_eq!(driver.control_size(label(0)), None);
}

#[test]
fn indeterminate_reads_the_progress_bar_style() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let busy = signal(true);
        Column::new()
            .child(ProgressBar::new().indeterminate(move || busy.get()))
            .child(Button::new("done").on_click(move || busy.set(false)))
            .into()
    }));
    let bar = nth(&driver, WidgetKind::ProgressBar, 0);
    assert_eq!(driver.indeterminate(bar), Some(true));
    driver.perform(button_named(&driver, "done"), NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(driver.indeterminate(bar), Some(false));
    assert_eq!(driver.indeterminate(button_named(&driver, "done")), None);
}

#[test]
fn window_scale_is_the_scale_reported_to_the_core() {
    let _serial = serial();
    let mut driver = start(window(|| Column::new().child(Text::new("scale")).into()));
    driver.simulate_scale(WindowId(1), 1.5).unwrap();
    let reported: Vec<f32> = driver
        .take_events()
        .iter()
        .filter_map(|e| match e {
            Event::WindowScaleChanged { scale, .. } => Some(*scale),
            _ => None,
        })
        .collect();
    assert_eq!(reported.last(), Some(&1.5));
    assert_eq!(driver.window_scale(WindowId(1)), 1.5);
    assert_eq!(driver.window_scale(WindowId(7)), 1.0);
}

fn ime_app() -> App {
    window(|| {
        let text = signal(String::from("before"));
        Column::new()
            .child(TextInput::new().bind(text))
            .child(Button::new("write").on_click(move || text.set("programmatic".into())))
            .into()
    })
}

// The core already knows the input is composing when the button writes,
// so it holds the write itself; the backend never sees it and reports
// `discarded_text(false)`.
#[test]
fn a_cancelled_composition_applies_the_write_held_during_it() {
    let _serial = serial();
    if !super::tests_text_service::may_compose() {
        return;
    }
    let mut driver = start(ime_app());
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.compose_text(input, "か").unwrap();
    driver.perform(button_named(&driver, "write"), NativeAction::Click);
    driver.pump(SETTLE);
    driver.take_events();
    driver.cancel_composition(input).unwrap();
    driver.pump(SETTLE);
    let events = driver.take_events();
    assert!(
        events.contains(&Event::TextEdited(
            TextEdit::new(input, "before").cancelled(true)
        )),
        "the end was not reported as a cancel: {events:?}"
    );
    assert_eq!(
        driver.snapshot(input).unwrap().text.as_deref(),
        Some("programmatic"),
        "a cancel applies the held write"
    );
}

#[test]
fn a_committed_composition_wins_over_the_write_held_during_it() {
    let _serial = serial();
    if !super::tests_text_service::may_compose() {
        return;
    }
    let mut driver = start(ime_app());
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.compose_text(input, "か").unwrap();
    driver.perform(button_named(&driver, "write"), NativeAction::Click);
    driver.pump(SETTLE);
    driver.take_events();
    driver.commit_composition(input, "漢").unwrap();
    driver.pump(SETTLE);
    let events = driver.take_events();
    assert!(
        events.contains(&Event::TextEdited(TextEdit::new(input, "漢"))),
        "the end was not reported as a commit: {events:?}"
    );
    assert_eq!(
        driver.snapshot(input).unwrap().text.as_deref(),
        Some("漢"),
        "the user's commit beats the held write"
    );
}

/// #11's `ime-tab`: while the input composes, Tab belongs to the input
/// method, so focus stays in the input; after the commit Tab moves on.
#[test]
fn tab_during_a_composition_keeps_focus_in_the_input() {
    let _serial = serial();
    if !super::tests_text_service::may_compose() {
        return;
    }
    let mut driver = start(window(|| {
        Column::new()
            .child(TextInput::new().placeholder("Compose here"))
            .child(Button::new("Reset"))
            .into()
    }));
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.compose_text(input, "draftか").unwrap();
    driver
        .key_press(WindowId(1), Key::Tab, Modifiers::NONE)
        .unwrap();
    // One the input method let by as it is, too.
    post_key(driver.hwnd(input).unwrap(), VK_TAB);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(input), "Tab left a composing input");
    driver.commit_composition(input, "draft漢").unwrap();
    assert_eq!(
        driver.snapshot(input).unwrap().text.as_deref(),
        Some("draft漢")
    );
    // Not composing any more: Tab navigates as usual.
    driver
        .key_press(WindowId(1), Key::Tab, Modifiers::NONE)
        .unwrap();
    assert_eq!(driver.focused(), Some(button_named(&driver, "Reset")));
}

#[test]
fn return_during_a_composition_does_not_submit() {
    let _serial = serial();
    if !super::tests_text_service::may_compose() {
        return;
    }
    let mut driver = start(window(|| {
        Column::new()
            .child(TextInput::new().on_submit(|| {}))
            .into()
    }));
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.compose_text(input, "か").unwrap();
    driver.take_events();
    driver
        .key_press(WindowId(1), Key::Enter, Modifiers::NONE)
        .unwrap();
    // One the input method let by as it is, too.
    post_key(driver.hwnd(input).unwrap(), VK_RETURN);
    driver.pump(SETTLE);
    let submitted = |events: &[Event]| {
        events
            .iter()
            .filter(|e| matches!(e, Event::Submitted { .. }))
            .count()
    };
    let events = driver.take_events();
    assert_eq!(
        submitted(&events),
        0,
        "Return submitted a composing input: {events:?}"
    );
    assert_eq!(driver.focused(), Some(input));
    driver.commit_composition(input, "漢").unwrap();
    driver.take_events();
    // Not composing any more: Return submits as usual.
    driver
        .key_press(WindowId(1), Key::Enter, Modifiers::NONE)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(submitted(&driver.take_events()), 1);
}

#[test]
fn a_line_limit_with_end_truncation_ends_its_last_line_with_an_ellipsis() {
    let _serial = serial();
    const TEXT: &str = "The quick brown fox jumps over the lazy dog, again and again, \
                        until the story runs well past two lines";
    let driver = start(
        App::new().window(
            Window::new("Aluminium native test", || {
                Column::new()
                    .padding(8.0)
                    .child(
                        Text::new(TEXT)
                            .wrap()
                            .line_limit(2)
                            .truncation(Truncation::End),
                    )
                    .child(
                        Text::new("short")
                            .wrap()
                            .line_limit(2)
                            .truncation(Truncation::End),
                    )
                    .into()
            })
            .size(200.0, 240.0),
        ),
    );
    let label = |n| nth(&driver, WidgetKind::Label, n);
    let lines = driver
        .rendered_lines(label(0))
        .expect("the label paints its lines");
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        !lines[0].is_empty() && TEXT.starts_with(&lines[0]),
        "{lines:?}"
    );
    assert!(lines[1].ends_with('…'), "no final ellipsis: {lines:?}");
    assert_eq!(driver.line_limit(label(0)), Some(2));
    assert_eq!(driver.truncation(label(0)), Some(Truncation::End));
    // The window text, and so the accessible name, is the whole string.
    assert_eq!(
        driver.snapshot(label(0)).unwrap().text.as_deref(),
        Some(TEXT)
    );
    // Text that fits gets no ellipsis.
    assert_eq!(
        driver.rendered_lines(label(1)),
        Some(vec!["short".to_string()])
    );
}

#[test]
fn a_slider_reads_back_its_committed_value_exactly() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let value = signal(127.0);
        Column::new()
            .child(Slider::new(0.0, 255.0).bind(value))
            .child(Button::new("Eighty").on_click(move || value.set(80.0)))
            .into()
    }));
    let slider = nth(&driver, WidgetKind::Slider, 0);
    // 127 of 255 falls between two of the trackbar's 1,000 ticks.
    assert_eq!(driver.snapshot(slider).unwrap().value, Some(127.0));
    driver.perform(button_named(&driver, "Eighty"), NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(driver.snapshot(slider).unwrap().value, Some(80.0));
}

#[test]
fn submit_reaches_an_input_without_focus() {
    let _serial = serial();
    let mut driver = start(window(|| {
        Column::new()
            .child(
                TextInput::new()
                    .placeholder("What needs doing?")
                    .on_submit(|| {}),
            )
            .child(Button::new("Other"))
            .into()
    }));
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(button_named(&driver, "Other"), NativeAction::Focus);
    driver.pump(SETTLE);
    driver.take_events();
    driver.perform(input, NativeAction::Submit);
    driver.pump(SETTLE);
    let events = driver.take_events();
    assert!(
        events.contains(&Event::Submitted { id: input }),
        "no Submitted in {events:?}"
    );
    // The action does not move focus (nor does the headless reference).
    assert_eq!(driver.focused(), Some(button_named(&driver, "Other")));
}

#[test]
fn set_value_reaches_a_number_input_without_focus() {
    let _serial = serial();
    let mut driver = start(window(|| {
        Column::new()
            .child(NumberInput::new(0.0, 10.0).step(0.25))
            .child(Button::new("Other"))
            .into()
    }));
    let number = nth(&driver, WidgetKind::NumberInput, 0);
    driver.perform(button_named(&driver, "Other"), NativeAction::Focus);
    driver.pump(SETTLE);
    driver.take_events();
    driver.perform(number, NativeAction::SetValue(7.25));
    driver.pump(SETTLE);
    let events = driver.take_events();
    assert!(
        events.contains(&Event::ValueChanged {
            id: number,
            value: 7.25
        }),
        "no ValueChanged(7.25) in {events:?}"
    );
    assert_eq!(driver.focused(), Some(button_named(&driver, "Other")));
}

/// The text events for `input` in `events`: `TextEdited` and `TextChanged`.
fn text_events(events: &[Event], input: aluminium_core::protocol::WidgetId) -> Vec<Event> {
    events
        .iter()
        .filter(|e| match e {
            Event::TextEdited(edit) => edit.id == input,
            Event::TextChanged { id, .. } => *id == input,
            _ => false,
        })
        .cloned()
        .collect()
}

#[test]
fn ending_a_composition_reports_its_final_text_once() {
    let _serial = serial();
    if !super::tests_text_service::may_compose() {
        return;
    }
    let mut driver = start(window(|| {
        Column::new()
            .child(TextInput::new().placeholder("Compose here"))
            .into()
    }));
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.take_events();
    driver.compose_text(input, "か").unwrap();
    driver.compose_text(input, "かん").unwrap();
    driver.commit_composition(input, "漢").unwrap();
    driver.pump(SETTLE);
    assert_eq!(
        text_events(&driver.take_events(), input),
        vec![
            Event::TextEdited(TextEdit::new(input, "か").composing(true)),
            Event::TextEdited(TextEdit::new(input, "かん").composing(true)),
            Event::TextEdited(TextEdit::new(input, "漢")),
        ],
        "a commit"
    );
    driver.compose_text(input, "漢か").unwrap();
    driver.cancel_composition(input).unwrap();
    driver.pump(SETTLE);
    assert_eq!(
        text_events(&driver.take_events(), input),
        vec![
            Event::TextEdited(TextEdit::new(input, "漢か").composing(true)),
            Event::TextEdited(TextEdit::new(input, "漢").cancelled(true)),
        ],
        "a cancel"
    );
}

#[test]
fn a_simulated_scale_keeps_the_windows_logical_size() {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
    let _serial = serial();
    let mut driver = start(window(|| Column::new().child(Text::new("scale")).into()));
    let hwnd = driver.window_hwnd(WindowId(1)).unwrap();
    let client = |h| {
        let mut r = RECT::default();
        // SAFETY: r is valid for writes; h is live.
        unsafe { GetClientRect(h, &mut r) }.unwrap();
        (r.right - r.left, r.bottom - r.top)
    };
    let (w, h) = client(hwnd);
    driver.simulate_scale(WindowId(1), 1.5).unwrap();
    let (w2, h2) = client(hwnd);
    // The client area grows by the scale, so the content keeps its size in
    // logical units (the frame around it is not part of the content).
    let scaled = |v: i32| (v as f32 * 1.5).round() as i32;
    assert!(
        (w2 - scaled(w)).abs() <= 1 && (h2 - scaled(h)).abs() <= 1,
        "{w}x{h} became {w2}x{h2}, not {}x{}",
        scaled(w),
        scaled(h)
    );
}

// ---- Phase C file dialogs ----------------------------------------------------

/// An app that chooses several files, or a folder, and shows the count.
fn choose_app() -> App {
    window(|| {
        let result = signal(String::from("none"));
        Column::new()
            .child(Button::new("Files").on_click(move || {
                choose_files(
                    FileDialogOptions::new("Aluminium test: files")
                        .allowed_extensions(["txt"])
                        .multiple(true),
                    move |paths| result.set(format!("{} chosen", paths.len())),
                )
            }))
            .child(Button::new("Folder").on_click(move || {
                choose_files(
                    FileDialogOptions::new("Aluminium test: folder").directories(true),
                    move |paths| result.set(format!("{} chosen", paths.len())),
                )
            }))
            .child(Text::dynamic(move || result.get()))
            .into()
    })
}

fn finished_paths(events: &[Event]) -> Vec<Vec<std::path::PathBuf>> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::FileDialogFinished(result) => Some(result.paths.clone()),
            _ => None,
        })
        .collect()
}

fn pump_until_finished(
    driver: &mut super::driver::Win32TestDriver,
) -> Vec<Vec<std::path::PathBuf>> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut events = Vec::new();
    while std::time::Instant::now() < deadline {
        driver.pump(SETTLE);
        events.extend(driver.take_events());
        if !finished_paths(&events).is_empty() {
            break;
        }
    }
    finished_paths(&events)
}

fn canonical(paths: &[std::path::PathBuf]) -> Vec<std::path::PathBuf> {
    let mut paths: Vec<_> = paths
        .iter()
        .map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()))
        .collect();
    paths.sort();
    paths
}

#[test]
fn a_multiple_open_dialog_returns_every_file_chosen() {
    let _serial = serial();
    let dir = std::env::temp_dir().join(format!("alu-multi-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let files = vec![dir.join("one.txt"), dir.join("two.txt")];
    for f in &files {
        std::fs::write(f, "x").unwrap();
    }
    let mut driver = start(choose_app());
    driver
        .respond_to_next_file_dialog(Some(files.clone()))
        .unwrap();
    driver.perform(button_named(&driver, "Files"), NativeAction::Click);
    let finished = pump_until_finished(&mut driver);
    assert_eq!(finished.len(), 1, "{finished:?}");
    assert_eq!(canonical(&finished[0]), canonical(&files));
    driver.pump(SETTLE);
    let label = nth(&driver, WidgetKind::Label, 0);
    assert_eq!(
        driver.snapshot(label).unwrap().text.as_deref(),
        Some("2 chosen")
    );
    // Cancelling reports an empty list.
    driver.respond_to_next_file_dialog(None).unwrap();
    driver.perform(button_named(&driver, "Files"), NativeAction::Click);
    assert_eq!(
        pump_until_finished(&mut driver),
        vec![Vec::<std::path::PathBuf>::new()]
    );
    assert!(driver.take_error().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_directories_dialog_returns_the_folder_chosen() {
    let _serial = serial();
    let dir = std::env::temp_dir().join(format!("alu-folder-{}", std::process::id()));
    let folder = dir.join("picked");
    std::fs::create_dir_all(&folder).unwrap();
    let mut driver = start(choose_app());
    driver
        .respond_to_next_file_dialog(Some(vec![folder.clone()]))
        .unwrap();
    driver.perform(button_named(&driver, "Folder"), NativeAction::Click);
    let finished = pump_until_finished(&mut driver);
    assert_eq!(finished.len(), 1, "{finished:?}");
    assert_eq!(canonical(&finished[0]), canonical(&[folder]));
    assert!(driver.take_error().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_app_modal_file_dialog_disables_the_other_windows_while_it_shows() {
    let _serial = serial();
    use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    let app = App::new()
        .window(
            Window::new("Main", || {
                Button::new("Open")
                    .on_click(|| {
                        choose_files(
                            FileDialogOptions::new("Aluminium test: modal")
                                .presentation(DialogPresentation::Modal),
                            |_| {},
                        )
                    })
                    .into()
            })
            .size(200.0, 100.0),
        )
        .window(Window::new("Other", || Text::new("other").into()).size(200.0, 100.0));
    let mut driver = start(app);
    let main = driver.window_hwnd(WindowId(1)).unwrap();
    let other = driver.window_hwnd(WindowId(2)).unwrap();
    // Nothing armed: the dialog stays open until the helper cancels it.
    driver.leave_unarmed_dialogs_open();
    let watcher = watch_modal_dialog(main, other);
    driver.perform(button_named(&driver, "Open"), NativeAction::Click);
    assert_eq!(
        pump_until_joined(&mut driver, watcher),
        Some(false),
        "the other window is disabled while the dialog shows"
    );
    driver.pump(SETTLE);
    assert!(
        driver
            .take_events()
            .iter()
            .any(|e| matches!(e, Event::FileDialogCompleted { path: None, .. })),
        "cancelled"
    );
    // SAFETY: plain query.
    assert!(
        unsafe { IsWindowEnabled(other) }.as_bool(),
        "enabled again afterwards"
    );
    assert!(unsafe { IsWindowEnabled(main) }.as_bool());
}

/// A text area over drawn buttons on Return with Control, Control+Shift and
/// the Windows key. `taken` is whether they are enabled.
fn return_shortcuts(taken: bool) -> App {
    window(move || {
        let log = signal(String::new());
        let button = move |title: &str, modifiers, c| {
            Button::new(title)
                .control_style(ControlStyle::Themed)
                .shortcut(Shortcut::new(Key::Enter, modifiers))
                .enabled(taken)
                .on_click(move || log.update(|l| l.push(c)))
        };
        Column::new()
            .child(TextArea::new().height(80.0))
            .child(button("Send", Modifiers::CONTROL, 'c'))
            .child(button(
                "Send all",
                Modifiers::CONTROL | Modifiers::SHIFT,
                's',
            ))
            .child(button("Send now", Modifiers::META, 'w'))
            .child(Text::dynamic(move || format!("pressed {}", log.get())))
            .into()
    })
}

fn returns() -> [Modifiers; 3] {
    [
        Modifiers::CONTROL,
        Modifiers::CONTROL | Modifiers::SHIFT,
        Modifiers::META,
    ]
}

fn pressed(driver: &super::driver::Win32TestDriver) -> String {
    driver
        .widgets()
        .into_iter()
        .filter_map(|id| driver.snapshot(id)?.text)
        .find(|t| t.starts_with("pressed "))
        .expect("the log")
}

#[test]
fn return_with_control_or_the_windows_key_in_a_text_area_is_a_shortcuts() {
    let _serial = serial();
    if !super::tests_text_service::may_compose() {
        return;
    }
    let mut driver = start(return_shortcuts(true));
    let area = nth(&driver, WidgetKind::TextArea, 0);
    driver.perform(area, NativeAction::Focus);
    driver.pump(SETTLE);
    for modifiers in returns() {
        driver
            .key_press(WindowId(1), Key::Enter, modifiers)
            .unwrap();
        driver.pump(SETTLE);
    }
    assert_eq!(pressed(&driver), "pressed csw");
    assert_eq!(driver.snapshot(area).unwrap().text.as_deref(), Some(""));
    // Return alone, and with Shift, stays the text area's.
    for modifiers in [Modifiers::NONE, Modifiers::SHIFT] {
        driver
            .key_press(WindowId(1), Key::Enter, modifiers)
            .unwrap();
        driver.pump(SETTLE);
    }
    assert_eq!(pressed(&driver), "pressed csw");
    assert_eq!(driver.snapshot(area).unwrap().text.as_deref(), Some("\n\n"));
    // While the input method composes, none of them is a shortcut's.
    driver.compose_text(area, "か").unwrap();
    for modifiers in returns() {
        driver
            .key_press(WindowId(1), Key::Enter, modifiers)
            .unwrap();
        driver.pump(SETTLE);
    }
    assert_eq!(pressed(&driver), "pressed csw");
    let text = driver.snapshot(area).unwrap().text.unwrap_or_default();
    assert!(text.ends_with('か'), "typed into the composition: {text:?}");
    assert_eq!(driver.focused(), Some(area));
}

/// With no enabled shortcut on it, the `EDIT` gets the key: a newline, but
/// for Control+Shift+Return, for which Windows makes no character (it never
/// typed anything in a text field).
#[test]
fn return_no_shortcut_takes_is_the_text_areas() {
    let _serial = serial();
    let mut driver = start(return_shortcuts(false));
    let area = nth(&driver, WidgetKind::TextArea, 0);
    driver.perform(area, NativeAction::Focus);
    driver.pump(SETTLE);
    let mut lines = Vec::new();
    for modifiers in returns() {
        driver
            .key_press(WindowId(1), Key::Enter, modifiers)
            .unwrap();
        driver.pump(SETTLE);
        let text = driver.snapshot(area).unwrap().text.unwrap_or_default();
        lines.push(text.matches('\n').count());
    }
    assert_eq!(pressed(&driver), "pressed ");
    assert_eq!(
        lines,
        [1, 1, 2],
        "newlines after Control, Control+Shift, Windows key"
    );
}
