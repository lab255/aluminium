//! Alerts (`NSAlert`) and open panels, app-modal and as sheets, answered
//! through their own buttons.

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{
    AlertBehavior, AlertButton, AlertStyle, ButtonRole, DialogPresentation, FileDialogOptions, Key,
    WindowId,
};
use aluminium_macos::MacosTestDriver;

use objc2_app_kit::{NSAlertStyle, NSOpenPanel};

use super::common::{driver, find_text, wait_for, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "dialogs::an_alert_lays_out_its_buttons_natively_and_reports_the_sent_index",
        an_alert_lays_out_its_buttons_natively_and_reports_the_sent_index,
    ),
    (
        "dialogs::return_and_escape_choose_the_default_and_cancel_buttons",
        return_and_escape_choose_the_default_and_cancel_buttons,
    ),
    (
        "dialogs::a_sheet_alert_attaches_to_its_window",
        a_sheet_alert_attaches_to_its_window,
    ),
    (
        "dialogs::an_alert_ended_without_a_button_reports_none",
        an_alert_ended_without_a_button_reports_none,
    ),
    (
        "dialogs::sheets_on_one_window_show_one_at_a_time_in_order",
        sheets_on_one_window_show_one_at_a_time_in_order,
    ),
    (
        "dialogs::closing_a_window_ends_its_sheet_silently",
        closing_a_window_ends_its_sheet_silently,
    ),
    (
        "dialogs::closing_a_window_ends_its_modal_alert",
        closing_a_window_ends_its_modal_alert,
    ),
    (
        "dialogs::an_open_panel_returns_several_paths_as_a_sheet",
        an_open_panel_returns_several_paths_as_a_sheet,
    ),
    (
        "dialogs::an_open_panel_chooses_directories",
        an_open_panel_chooses_directories,
    ),
    (
        "dialogs::an_open_panel_without_multiple_returns_one_path",
        an_open_panel_without_multiple_returns_one_path,
    ),
    (
        "dialogs::a_save_panel_returns_the_path_it_was_given",
        a_save_panel_returns_the_path_it_was_given,
    ),
    (
        "dialogs::posts_keep_running_under_an_alert_that_posted_work_opened",
        posts_keep_running_under_an_alert_that_posted_work_opened,
    ),
    (
        "dialogs::a_sheet_waits_for_its_windows_app_modal_alert",
        a_sheet_waits_for_its_windows_app_modal_alert,
    ),
    (
        "dialogs::a_shell_alerts_cancel_action_keeps_escape",
        a_shell_alerts_cancel_action_keeps_escape,
    ),
    (
        "dialogs::escape_without_a_cancel_button_closes_the_alert_with_no_button",
        escape_without_a_cancel_button_closes_the_alert_with_no_button,
    ),
];

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static SECOND: RefCell<Option<WindowHandle>> = const { RefCell::new(None) };
}

fn log(entry: impl Into<String>) {
    let entry = entry.into();
    LOG.with(|l| l.borrow_mut().push(entry));
}

fn logged() -> Vec<String> {
    LOG.with(|l| l.borrow().clone())
}

/// Pump until `n` entries are logged (sheets complete asynchronously), or
/// five seconds pass.
fn pump_for(driver: &mut MacosTestDriver, n: usize) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while logged().len() < n && Instant::now() < deadline {
        driver.pump(Duration::from_millis(20));
    }
    driver.pump(SETTLE);
}

fn delete_alert(behavior: AlertBehavior) -> AlertOptions {
    AlertOptions::new("Delete the draft?")
        .message("You can't undo this.")
        .style(AlertStyle::Warning)
        .behavior(behavior)
        .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
        .button(AlertButton::new("Cancel").role(ButtonRole::Cancel))
        .button(AlertButton::new("Keep").role(ButtonRole::Default))
}

fn no_default() -> AlertOptions {
    AlertOptions::new("Discard changes?")
        .behavior(AlertBehavior::BlockApp)
        .button(AlertButton::new("Discard").role(ButtonRole::Destructive))
        .button(AlertButton::new("Never mind").role(ButtonRole::Cancel))
}

/// A window whose "Ask" button shows the alerts `make` gives, logging each
/// answer as `alert <n>: <choice>`.
fn asking(make: fn() -> Vec<AlertOptions>) -> App {
    LOG.with(|l| l.borrow_mut().clear());
    App::new().window(
        Window::new("Ask", move || {
            Button::new("Ask")
                .on_click(move || {
                    for (n, options) in make().into_iter().enumerate() {
                        show_alert(options, move |choice| log(format!("alert {n}: {choice:?}")));
                    }
                })
                .into()
        })
        .size(480.0, 320.0),
    )
}

fn ask(driver: &mut MacosTestDriver) {
    let button = find_text(driver, "Ask");
    driver.perform(button, NativeAction::Click);
}

/// AppKit lays the first button out rightmost: the default button first,
/// then Cancel, then the rest. Return chooses the default button, Escape
/// the cancel button; the destructive button is styled so. The reported
/// index is into the buttons as the app gave them.
fn an_alert_lays_out_its_buttons_natively_and_reports_the_sent_index() {
    let mut driver = driver(asking(|| vec![delete_alert(AlertBehavior::BlockApp)]));
    driver.respond_to_next_alert(Some(0));
    ask(&mut driver);
    pump_for(&mut driver, 1);
    assert_eq!(logged(), ["alert 0: Some(0)"]);
    let alert = driver.last_alert().expect("an alert was shown");
    assert_eq!(alert.messageText().to_string(), "Delete the draft?");
    assert_eq!(alert.informativeText().to_string(), "You can't undo this.");
    assert_eq!(alert.alertStyle(), NSAlertStyle::Warning);
    let buttons = alert.buttons();
    let titles: Vec<String> = buttons.iter().map(|b| b.title().to_string()).collect();
    assert_eq!(titles, ["Keep", "Cancel", "Delete"]);
    assert!(buttons.objectAtIndex(2).hasDestructiveAction());
    assert!(!buttons.objectAtIndex(0).hasDestructiveAction());
}

/// Keys delivered to the alert window: Return chooses the default button
/// (Keep, sent last), Escape the cancel button, app-modal and as a sheet.
/// The roles decide, not AppKit's defaults: with no default button, Return
/// chooses nothing (AppKit gives it to the first button laid out, here
/// "Never mind"), and Escape chooses a cancel button with any title.
fn return_and_escape_choose_the_default_and_cancel_buttons() {
    let mut driver = driver(asking(|| {
        vec![
            delete_alert(AlertBehavior::BlockApp),
            delete_alert(AlertBehavior::Block),
            delete_alert(AlertBehavior::BlockApp),
            no_default(),
            no_default(),
        ]
    }));
    driver.respond_to_next_alert_with_key(Key::Enter);
    driver.respond_to_next_alert_with_key(Key::Enter);
    driver.respond_to_next_alert_with_key(Key::Escape);
    // Return leaves this one up; the driver ends it with no button.
    driver.respond_to_next_alert_with_key(Key::Enter);
    driver.respond_to_next_alert_with_key(Key::Escape);
    ask(&mut driver);
    pump_for(&mut driver, 5);
    assert_eq!(
        logged(),
        [
            "alert 0: Some(2)",
            "alert 1: Some(2)",
            "alert 2: Some(1)",
            "alert 3: None",
            "alert 4: Some(1)",
        ]
    );
}

/// A sheet alert is attached to its window and blocks neither the handler
/// that shows it nor the event loop: the handler has ended while the alert is
/// up, and the answer comes later, from its completion handler.
fn a_sheet_alert_attaches_to_its_window() {
    LOG.with(|l| l.borrow_mut().clear());
    let mut driver = driver(
        App::new().window(
            Window::new("Ask", || {
                Button::new("Ask")
                    .on_click(|| {
                        show_alert(delete_alert(AlertBehavior::Block), |choice| {
                            log(format!("answer: {choice:?}"))
                        });
                        log("shown");
                    })
                    .into()
            })
            .size(480.0, 320.0),
        ),
    );
    // Nobody answers until the test does, so no answer can come first.
    driver.hold_next_alert();
    ask(&mut driver);
    wait_for(&mut driver, "the sheet", |driver| {
        driver.attached_sheet(WindowId(1)).is_some()
    });
    assert_eq!(logged(), ["shown"]);
    let alert = driver.last_alert().expect("an alert was shown");
    // "Keep", the default button, is laid out first and was sent last.
    // SAFETY: a click on a live button, on the main thread.
    unsafe { alert.buttons().objectAtIndex(0).performClick(None) };
    pump_for(&mut driver, 2);
    assert_eq!(logged(), ["shown", "answer: Some(2)"]);
    wait_for(&mut driver, "the sheet's end", |driver| {
        driver.attached_sheet(WindowId(1)).is_none()
    });
}

/// A shell `Alert` with a destructive action and a cancel action titled
/// "Keep" and no default (WS-10B review, round 2): the sheet's Keep
/// button answers Escape and nothing answers Return, so Escape ends the
/// sheet with Keep and Return can never choose Delete.
fn a_shell_alerts_cancel_action_keeps_escape() {
    use aluminium_core::components::shell::{ActionRole, Alert, AlertAction};
    LOG.with(|l| l.borrow_mut().clear());
    let app = App::new().window(
        Window::new("Ask", || {
            Button::new("Ask")
                .on_click(|| {
                    Alert::new("Delete the draft?")
                        .action(AlertAction::destructive("Delete"))
                        .action(AlertAction::new("Keep", ActionRole::Cancel))
                        .on_choose(|choice| log(format!("alert 0: {choice:?}")))
                        .show();
                })
                .into()
        })
        .size(480.0, 320.0),
    );
    let mut driver = driver(app);
    driver.respond_to_next_alert_with_key(Key::Escape);
    ask(&mut driver);
    pump_for(&mut driver, 1);
    assert_eq!(logged(), ["alert 0: Some(1)"], "Escape chose Keep");
    let alert = driver.last_alert().expect("an alert was shown");
    let keys: Vec<(String, String)> = alert
        .buttons()
        .iter()
        .map(|b| (b.title().to_string(), b.keyEquivalent().to_string()))
        .collect();
    assert!(
        keys.contains(&("Keep".into(), "\u{1b}".into())),
        "Keep answers Escape: {keys:?}"
    );
    assert!(
        keys.iter().all(|(_, k)| k != "\r"),
        "nothing answers Return: {keys:?}"
    );
}

/// Dismissing an alert presses Escape, which answers with its Cancel-role
/// button (the contract); an alert without one, and an unarmed alert, end
/// with no button and report `None`.
fn an_alert_ended_without_a_button_reports_none() {
    let mut driver = driver(asking(|| {
        vec![
            delete_alert(AlertBehavior::BlockApp),
            AlertOptions::new("Saved.").button(AlertButton::new("OK")),
            delete_alert(AlertBehavior::Block),
        ]
    }));
    driver.respond_to_next_alert(None);
    driver.respond_to_next_alert(None);
    ask(&mut driver);
    pump_for(&mut driver, 3);
    assert_eq!(
        logged(),
        ["alert 0: Some(1)", "alert 1: None", "alert 2: None"]
    );
}

/// Two sheets for one window: the second waits until the first ends and
/// AppKit has detached it, and each reports its own button. Read from the
/// presentation record rather than from whichever alert is up when `ask`
/// returns: where beginning a sheet runs a nested loop, the first can be
/// answered, and the second presented, before `ask` returns.
fn sheets_on_one_window_show_one_at_a_time_in_order() {
    let mut driver = driver(asking(|| {
        vec![
            AlertOptions::new("First")
                .behavior(AlertBehavior::Block)
                .button(AlertButton::new("A"))
                .button(AlertButton::new("B")),
            AlertOptions::new("Second")
                .behavior(AlertBehavior::Block)
                .button(AlertButton::new("C"))
                .button(AlertButton::new("D")),
        ]
    }));
    driver.respond_to_next_alert(Some(1));
    driver.respond_to_next_alert(Some(0));
    ask(&mut driver);
    pump_for(&mut driver, 2);
    assert_eq!(logged(), ["alert 0: Some(1)", "alert 1: Some(0)"]);
    assert_eq!(
        driver.presented_dialogs(),
        [("First".to_string(), false), ("Second".to_string(), false)],
        "in order, and none over another on the window"
    );
    let second = driver.last_alert().expect("the second sheet");
    assert_eq!(second.messageText().to_string(), "Second");
}

thread_local! {
    static TICKER: RefCell<Option<aluminium_core::IntervalHandle>> =
        const { RefCell::new(None) };
}

/// An app-modal alert is up on a window when the window's timer asks for a
/// sheet on it: the sheet waits until the alert ends ("one at a time per
/// window, in order"), rather than attaching under it.
fn a_sheet_waits_for_its_windows_app_modal_alert() {
    LOG.with(|l| l.borrow_mut().clear());
    let app = App::new().window(
        Window::new("Ask", || {
            Button::new("Ask")
                .on_click(|| {
                    show_alert(
                        AlertOptions::new("Modal").behavior(AlertBehavior::BlockApp),
                        |_| log("modal done"),
                    );
                    let ticker = aluminium_core::interval(150, || {
                        if let Some(ticker) = TICKER.with(|t| t.borrow_mut().take()) {
                            ticker.cancel();
                            show_alert(
                                AlertOptions::new("Sheet").behavior(AlertBehavior::Block),
                                |_| log("sheet done"),
                            );
                        }
                    });
                    TICKER.with(|t| *t.borrow_mut() = Some(ticker));
                })
                .into()
        })
        .size(480.0, 320.0),
    );
    let mut driver = driver(app);
    // The modal alert stays up until the driver's fallback ends it, a
    // second or more after it shows; the sheet is answered at once.
    driver.respond_to_next_alert_with_key(Key::Character('x'));
    driver.respond_to_next_alert(Some(0));
    ask(&mut driver);
    pump_for(&mut driver, 2);
    assert_eq!(logged(), ["modal done", "sheet done"]);
    assert_eq!(
        driver.presented_dialogs(),
        [("Modal".to_string(), false), ("Sheet".to_string(), false)],
        "the sheet was presented over the alert"
    );
}

/// A second window shows a sheet and queues another; the app closes the
/// window while the first is up. The sheet ends, nothing is reported, and
/// the queued one is never shown.
fn closing_a_window_ends_its_sheet_silently() {
    LOG.with(|l| l.borrow_mut().clear());
    let app = App::new().quit_on_last_window_closed(false).window(
        Window::new("Main", || {
            Button::new("Open")
                .on_click(|| {
                    let handle = open_window(Window::new("Second", || {
                        Button::new("Ask")
                            .on_click(|| {
                                for n in 0..2 {
                                    show_alert(
                                        AlertOptions::new(format!("Sheet {n}"))
                                            .behavior(AlertBehavior::Block),
                                        move |choice| log(format!("alert {n}: {choice:?}")),
                                    );
                                }
                            })
                            .into()
                    }));
                    SECOND.with(|s| *s.borrow_mut() = Some(handle));
                })
                .into()
        })
        .size(320.0, 200.0),
    );
    let mut driver = driver(app);
    let open = find_text(&driver, "Open");
    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    driver.respond_to_next_alert(Some(0));
    driver.respond_to_next_alert(Some(0));
    let ask = find_text(&driver, "Ask");
    driver.perform(ask, NativeAction::Click);
    let alert = driver.last_alert().expect("the first sheet");
    assert_eq!(alert.messageText().to_string(), "Sheet 0");
    SECOND.with(|s| s.borrow().as_ref().expect("opened").close());
    let batch = driver.core().flush();
    driver.apply(batch);
    wait_for(
        &mut driver,
        "the end of the window and its sheet",
        |driver| driver.window(WindowId(2)).is_none() && !alert.window().isVisible(),
    );
    driver.run_for(Duration::from_millis(400));
    assert!(logged().is_empty(), "{:?}", logged());
    assert_eq!(
        driver
            .last_alert()
            .map(|a| a.messageText().to_string())
            .as_deref(),
        Some("Sheet 0"),
        "the queued sheet was shown"
    );
}

/// A post from a background thread closes the second window while its
/// `BlockApp` alert is up: the alert goes at once (the driver would
/// otherwise end it only after a second), and nothing is reported.
fn closing_a_window_ends_its_modal_alert() {
    LOG.with(|l| l.borrow_mut().clear());
    let app = App::new().quit_on_last_window_closed(false).window(
        Window::new("Main", || {
            Button::new("Open")
                .on_click(|| {
                    let handle = open_window(Window::new("Second", || {
                        Button::new("Ask")
                            .on_click(|| {
                                show_alert(
                                    AlertOptions::new("Modal").behavior(AlertBehavior::BlockApp),
                                    |choice| log(format!("alert: {choice:?}")),
                                );
                            })
                            .into()
                    }));
                    SECOND.with(|s| *s.borrow_mut() = Some(handle));
                })
                .into()
        })
        .size(320.0, 200.0),
    );
    let mut driver = driver(app);
    let open = find_text(&driver, "Open");
    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    // A key no button answers: the alert stays up until the driver's
    // fallback ends it, a second or more after it shows.
    driver.respond_to_next_alert_with_key(Key::Character('x'));
    let handle = driver.core().handle();
    let poster = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        handle
            .run_on_ui(|| SECOND.with(|s| s.borrow().as_ref().expect("opened").close()))
            .expect("the core is running");
    });
    let ask = find_text(&driver, "Ask");
    let started = Instant::now();
    driver.perform(ask, NativeAction::Click);
    let elapsed = started.elapsed();
    poster.join().expect("poster");
    let (panel, _) = driver.app_alert().expect("the alert is up");
    driver.pump(SETTLE);
    assert!(!panel.isVisible(), "the alert outlived its window");
    assert!(driver.app_alert().is_none());
    assert!(driver.window(WindowId(2)).is_none());
    assert!(
        elapsed < Duration::from_millis(800),
        "the alert outlived its window: {elapsed:?}"
    );
    assert!(logged().is_empty(), "{:?}", logged());
}

thread_local! {
    static CLOSED_AT: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    static ALERT_DONE_AT: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// Work posted from a worker opens a window and an app-modal alert, so the
/// alert comes up inside the posted work. A second post, 250 ms
/// later, closes the window: it runs while the alert is still up (posts
/// do not wait for the alert), long before the
/// driver's fallback ends the alert.
fn posts_keep_running_under_an_alert_that_posted_work_opened() {
    LOG.with(|l| l.borrow_mut().clear());
    CLOSED_AT.set(None);
    ALERT_DONE_AT.set(None);
    let app = App::new()
        .quit_on_last_window_closed(false)
        .window(Window::new("Main", || Text::new("main").into()).size(320.0, 200.0));
    let mut driver = driver(app);
    driver.pump(SETTLE);
    // A key no button answers: the alert stays up until the driver's
    // fallback ends it, a second or more after it shows.
    driver.respond_to_next_alert_with_key(Key::Character('x'));
    let handle = driver.core().handle();
    let poster = std::thread::spawn(move || {
        handle
            .run_on_ui(|| {
                // The builder shows the alert, so it is in the batch the
                // post produces.
                let second = open_window(Window::new("Second", || {
                    show_alert(
                        AlertOptions::new("Waiting for a worker").behavior(AlertBehavior::BlockApp),
                        |choice| {
                            ALERT_DONE_AT.set(Some(Instant::now()));
                            log(format!("alert: {choice:?}"));
                        },
                    );
                    Text::new("second").into()
                }));
                SECOND.with(|s| *s.borrow_mut() = Some(second));
            })
            .expect("the core is running");
        std::thread::sleep(Duration::from_millis(250));
        handle
            .run_on_ui(|| {
                CLOSED_AT.set(Some(Instant::now()));
                SECOND.with(|s| s.borrow().as_ref().expect("opened").close());
            })
            .expect("the core is running");
    });
    let started = Instant::now();
    let deadline = started + Duration::from_secs(6);
    while (CLOSED_AT.get().is_none() || driver.last_alert().is_none()) && Instant::now() < deadline
    {
        driver.pump(Duration::from_millis(20));
    }
    poster.join().expect("poster");
    driver.pump(SETTLE);
    assert!(driver.last_alert().is_some(), "the alert never showed");
    let closed = CLOSED_AT.get().expect("the second post never ran");
    let ended = ALERT_DONE_AT.get().unwrap_or_else(Instant::now);
    assert!(
        closed < ended,
        "the close ran {:?} after the alert ended",
        closed.duration_since(ended)
    );
    assert!(
        closed.duration_since(started) < Duration::from_millis(900),
        "the close waited {:?}",
        closed.duration_since(started)
    );
    assert!(driver.window(WindowId(2)).is_none());
}

/// A window whose "Choose" button calls `choose_files` with `options`,
/// logging the paths.
fn choosing(options: fn() -> FileDialogOptions) -> App {
    LOG.with(|l| l.borrow_mut().clear());
    App::new().window(
        Window::new("Choose", move || {
            Button::new("Choose")
                .on_click(move || {
                    choose_files(options(), |paths| {
                        let paths: Vec<String> =
                            paths.iter().map(|p| p.display().to_string()).collect();
                        log(paths.join(","));
                    })
                })
                .into()
        })
        .size(480.0, 320.0),
    )
}

fn choose(driver: &mut MacosTestDriver) {
    let button = find_text(driver, "Choose");
    driver.perform(button, NativeAction::Click);
}

fn open_panel(driver: &MacosTestDriver) -> objc2::rc::Retained<NSOpenPanel> {
    driver
        .last_file_panel()
        .expect("a panel was shown")
        .downcast::<NSOpenPanel>()
        .expect("an open panel")
}

fn an_open_panel_returns_several_paths_as_a_sheet() {
    let mut driver = driver(choosing(|| {
        FileDialogOptions::new("Pick")
            .multiple(true)
            .presentation(DialogPresentation::Sheet)
    }));
    driver
        .respond_to_next_file_dialog(Some(vec![PathBuf::from("/tmp/a"), PathBuf::from("/tmp/b")]))
        .unwrap();
    choose(&mut driver);
    assert!(logged().is_empty(), "a sheet does not block");
    pump_for(&mut driver, 1);
    assert_eq!(logged(), ["/tmp/a,/tmp/b"]);
    let panel = open_panel(&driver);
    assert!(panel.allowsMultipleSelection());
    assert!(panel.canChooseFiles());
    assert!(!panel.canChooseDirectories());
}

fn an_open_panel_chooses_directories() {
    let mut driver = driver(choosing(|| {
        FileDialogOptions::new("Pick a folder")
            .directories(true)
            .allowed_extensions(["txt"])
    }));
    driver
        .respond_to_next_file_dialog(Some(vec![PathBuf::from("/tmp")]))
        .unwrap();
    choose(&mut driver);
    pump_for(&mut driver, 1);
    assert_eq!(logged(), ["/tmp"]);
    let panel = open_panel(&driver);
    assert!(panel.canChooseDirectories());
    assert!(!panel.canChooseFiles());
    assert!(!panel.allowsMultipleSelection());
}

/// Without `multiple`, at most one path comes back, and a cancel returns
/// none.
fn an_open_panel_without_multiple_returns_one_path() {
    let mut driver = driver(choosing(|| FileDialogOptions::new("Pick")));
    driver
        .respond_to_next_file_dialog(Some(vec![PathBuf::from("/tmp/a"), PathBuf::from("/tmp/b")]))
        .unwrap();
    choose(&mut driver);
    pump_for(&mut driver, 1);
    driver.respond_to_next_file_dialog(None).unwrap();
    choose(&mut driver);
    pump_for(&mut driver, 2);
    assert_eq!(logged(), ["/tmp/a", ""]);
}

/// A save panel's choice goes in as a user types it (its directory and
/// name) and comes back read from the panel's own URL, both app-modal and
/// as a sheet; cancelled, it returns nothing.
fn a_save_panel_returns_the_path_it_was_given() {
    LOG.with(|l| l.borrow_mut().clear());
    let directory = std::env::temp_dir()
        .canonicalize()
        .expect("the temporary directory");
    let target = directory.join("ws4c-save-test.txt");
    let app = App::new().window(
        Window::new("Save", || {
            Column::new()
                .child(Button::new("Save").on_click(|| {
                    save_file_dialog(FileDialogOptions::new("Save"), |path| {
                        log(path.map(|p| p.display().to_string()).unwrap_or_default())
                    })
                }))
                .child(Button::new("Save as sheet").on_click(|| {
                    save_file_dialog(
                        FileDialogOptions::new("Save").presentation(DialogPresentation::Sheet),
                        |path| log(path.map(|p| p.display().to_string()).unwrap_or_default()),
                    )
                }))
                .into()
        })
        .size(480.0, 320.0),
    );
    let mut driver = driver(app);
    for (n, button) in ["Save", "Save as sheet"].into_iter().enumerate() {
        driver
            .respond_to_next_file_dialog(Some(vec![target.clone()]))
            .unwrap();
        let id = find_text(&driver, button);
        driver.perform(id, NativeAction::Click);
        pump_for(&mut driver, n + 1);
    }
    driver.respond_to_next_file_dialog(None).unwrap();
    let id = find_text(&driver, "Save");
    driver.perform(id, NativeAction::Click);
    pump_for(&mut driver, 3);
    // AppKit may report the directory through `/var` or its target
    // `/private/var`: compare with the directory resolved.
    let resolved: Vec<String> = logged()
        .iter()
        .map(|p| {
            let path = PathBuf::from(p);
            match (
                path.parent().and_then(|d| d.canonicalize().ok()),
                path.file_name(),
            ) {
                (Some(directory), Some(name)) => directory.join(name).display().to_string(),
                _ => p.clone(),
            }
        })
        .collect();
    let expected = target.display().to_string();
    assert_eq!(resolved, [expected.as_str(), expected.as_str(), ""]);
}

/// Escape closes an alert that has no Cancel-role button, with no button
/// reported: a sheet and an app-modal one alike.
fn escape_without_a_cancel_button_closes_the_alert_with_no_button() {
    fn erase(behavior: AlertBehavior) -> AlertOptions {
        AlertOptions::new("Erase everything?")
            .behavior(behavior)
            .button(AlertButton::new("Erase").role(ButtonRole::Destructive))
    }
    let mut driver = driver(asking(|| {
        vec![erase(AlertBehavior::Block), erase(AlertBehavior::BlockApp)]
    }));
    super::common::make_key(&mut driver, WindowId(1));
    driver.respond_to_next_alert_with_key(Key::Escape);
    driver.respond_to_next_alert_with_key(Key::Escape);
    let started = Instant::now();
    ask(&mut driver);
    pump_for(&mut driver, 2);
    let mut answers = logged();
    answers.sort();
    assert_eq!(answers, ["alert 0: None", "alert 1: None"]);
    // The driver ends an app-modal alert a key left up after a second.
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "the key did not answer"
    );
}
