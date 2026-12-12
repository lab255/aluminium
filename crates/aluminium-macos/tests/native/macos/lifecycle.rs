//! Application lifecycle: system termination, and the full `Backend::run`.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use aluminium_core::prelude::*;
use aluminium_core::WindowId;
use aluminium_macos::MacosBackend;

use block2::StackBlock;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationTerminateReply, NSButton, NSView};
use objc2_foundation::NSTimer;

use super::common::driver;
use super::window::SavedFrames;

/// Set to a scenario name, this binary runs that scenario instead of the
/// tests and exits with its status.
pub const SCENARIO_VAR: &str = "ALUMINIUM_NATIVE_SCENARIO";

pub const TESTS: &[(&str, fn())] = &[
    (
        "lifecycle::quitting_with_an_open_file_panel_ends_the_run_loop",
        quitting_with_an_open_file_panel_ends_the_run_loop,
    ),
    (
        "lifecycle::the_gallery_runs_natively_and_exits_through_its_smoke_hook",
        the_gallery_runs_natively_and_exits_through_its_smoke_hook,
    ),
    (
        "lifecycle::a_system_terminate_closes_the_windows_then_terminates_now",
        a_system_terminate_closes_the_windows_then_terminates_now,
    ),
    (
        "lifecycle::a_panicking_handler_ends_run_with_its_message",
        a_panicking_handler_ends_run_with_its_message,
    ),
    (
        "lifecycle::an_app_launched_behind_another_is_active_once_its_window_shows",
        an_app_launched_behind_another_is_active_once_its_window_shows,
    ),
    (
        "lifecycle::backend_run_returns_after_the_smoke_hook_quits",
        backend_run_returns_after_the_smoke_hook_quits,
    ),
];

fn two_windows() -> App {
    App::new()
        .window(Window::new("One", || Text::new("One").into()))
        .window(Window::new("Two", || Text::new("Two").into()))
}

/// Logout, restart and the Dock's Quit ask the delegate whether to
/// terminate. The core closes every window and quits, and the answer is
/// `TerminateNow`: `TerminateCancel` would make logout report that the app
/// refused to quit.
fn a_system_terminate_closes_the_windows_then_terminates_now() {
    let driver = driver(two_windows());
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    let delegate: Retained<AnyObject> = {
        // SAFETY: `delegate` returns the application delegate or nil.
        let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![&*app, delegate] };
        delegate.expect("the backend installs an application delegate")
    };
    // Ask the delegate directly, as `-[NSApplication terminate:]` would;
    // calling `terminate:` itself would end this test process.
    // SAFETY: the delegate implements `applicationShouldTerminate:`.
    let reply: NSApplicationTerminateReply =
        unsafe { msg_send![&*delegate, applicationShouldTerminate: &*app] };
    assert_eq!(reply, NSApplicationTerminateReply::TerminateNow);
    assert!(driver.is_quit(), "the core quit");
    assert!(driver.window(WindowId(1)).is_none() && driver.window(WindowId(2)).is_none());
}

/// The whole backend, `run` and all: with `ALUMINIUM_SMOKE_MS` set, the
/// core's smoke timer closes the windows and `run` returns `Ok`. This must
/// be the last test: `run` drives `-[NSApplication run]`.
fn backend_run_returns_after_the_smoke_hook_quits() {
    // `run` autosaves window frames; leave no trace in the user defaults.
    let _saved = SavedFrames::cleared(&[1, 2]);
    std::env::set_var("ALUMINIUM_SMOKE_MS", "300");
    let result = two_windows().run_with(MacosBackend::new());
    std::env::remove_var("ALUMINIUM_SMOKE_MS");
    result.expect("run returns Ok after Quit");
}

/// The design review's acceptance check, `ALUMINIUM_SMOKE_MS=1500 cargo
/// run -p gallery-rs` exits 0, run on the AppKit backend as a child
/// process: the gallery builds every widget kind natively, and the smoke
/// hook closes its windows.
fn the_gallery_runs_natively_and_exits_through_its_smoke_hook() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut child = Command::new(env!("CARGO"))
        .args(["run", "--quiet", "-p", "gallery-rs"])
        .current_dir(&workspace)
        .env("ALUMINIUM_SMOKE_MS", "1500")
        .env_remove("ALUMINIUM_HEADLESS")
        .spawn()
        .expect("cargo runs");
    // Generous: the first run may have to build the gallery.
    let deadline = Instant::now() + Duration::from_secs(600);
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait for the gallery") {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("the gallery did not exit");
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(status.success(), "the gallery exited with {status}");
}

/// Run this test binary as a child process in `scenario`, with `env`, and
/// return its exit status, or `None` if it was still running after
/// `limit` (it is killed then).
fn run_scenario_process(
    scenario: &str,
    env: &[(&str, &str)],
    limit: Duration,
) -> Option<std::process::ExitStatus> {
    let mut command = Command::new(std::env::current_exe().expect("the test binary"));
    command.env(SCENARIO_VAR, scenario);
    for (key, value) in env {
        command.env(key, value);
    }
    let mut child = command.spawn().expect("the scenario process starts");
    let deadline = Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait().expect("wait for the scenario") {
            return Some(status);
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The smoke timer closes the last window while a file panel opened from a
/// button is still running its modal loop. Stopping the app ends the
/// panel's loop; the outer `-[NSApplication run]` must then stop too, so
/// `run` returns and the process exits instead of idling with no windows.
fn quitting_with_an_open_file_panel_ends_the_run_loop() {
    let status = run_scenario_process(
        "modal-quit",
        &[("ALUMINIUM_SMOKE_MS", "1500")],
        Duration::from_secs(20),
    );
    let status = status.expect("the app was still running 20 s after its last window closed");
    assert!(status.success(), "the app exited with {status}");
}

/// A click handler panics under `-[NSApplication run]`: the core contains
/// the panic and quits, and `run` returns the panic's message as its error
/// (exit status 0 from the scenario) instead of losing it.
fn a_panicking_handler_ends_run_with_its_message() {
    let status = run_scenario_process("handler-panic", &[], Duration::from_secs(30));
    let status = status.expect("the app was still running 30 s after its handler panicked");
    assert!(status.success(), "the scenario exited with {status}");
}

/// Started as a child process while another app (this test process, or
/// whatever the user has in front) is active, as from a terminal, the app
/// is active, its window key, once `run` has shown the window: not left
/// behind with inactive traffic lights.
fn an_app_launched_behind_another_is_active_once_its_window_shows() {
    let status = run_scenario_process(
        "activate-on-launch",
        &[("ALUMINIUM_SMOKE_MS", "2500")],
        Duration::from_secs(20),
    );
    let status = status.expect("the app was still running 20 s after its smoke timer");
    assert!(status.success(), "the scenario exited with {status}");
}

/// Run the scenario `name` in this process; the exit status is the result.
pub fn run_scenario(name: &str) -> i32 {
    match name {
        "modal-quit" => modal_quit(),
        "handler-panic" => handler_panic(),
        "activate-on-launch" => activate_on_launch(),
        other => {
            eprintln!("unknown scenario {other:?}");
            2
        }
    }
}

/// A window whose button opens a file panel. A native timer presses the
/// button once `-[NSApplication run]` is going; `ALUMINIUM_SMOKE_MS` (set
/// by the parent test) then closes the window under the open panel.
fn modal_quit() -> i32 {
    let app = App::new().window(Window::new("Modal", || {
        Button::new("Open…")
            .on_click(|| aluminium_core::open_file_dialog(Default::default(), |_| {}))
            .into()
    }));
    let press = StackBlock::new(|_timer: std::ptr::NonNull<NSTimer>| {
        let mtm = MainThreadMarker::new().expect("main thread");
        for window in NSApplication::sharedApplication(mtm).windows().iter() {
            if let Some(button) = window.contentView().and_then(|view| find_button(&view)) {
                PRESSED.set(true);
                // SAFETY: a plain push button; its action goes to the backend.
                unsafe { button.performClick(None) };
                return;
            }
        }
    })
    .copy();
    // SAFETY: the block takes the timer, as the API requires.
    let _timer =
        unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.3, false, &press) };
    match app.run_with(MacosBackend::new()) {
        Ok(()) if !PRESSED.get() => {
            eprintln!("the button was never pressed, so no panel opened");
            3
        }
        Ok(()) => 0,
        Err(error) => {
            eprintln!("run failed: {error}");
            1
        }
    }
}

/// A window whose button panics when clicked. A native timer clicks it
/// once `-[NSApplication run]` is going (through the button's own action,
/// as a click does). Exits 0 when `run` returns the panic's message.
fn handler_panic() -> i32 {
    const MESSAGE: &str = "the handler panicked on purpose";
    let app = App::new().window(Window::new("Panic", || {
        Button::new("Panic").on_click(|| panic!("{MESSAGE}")).into()
    }));
    let press = StackBlock::new(|_timer: std::ptr::NonNull<NSTimer>| {
        let mtm = MainThreadMarker::new().expect("main thread");
        for window in NSApplication::sharedApplication(mtm).windows().iter() {
            if let Some(button) = window.contentView().and_then(|view| find_button(&view)) {
                PRESSED.set(true);
                // SAFETY: a plain push button; its action goes to the backend.
                unsafe { button.performClick(None) };
                return;
            }
        }
    })
    .copy();
    // SAFETY: the block takes the timer, as the API requires.
    let _timer =
        unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.3, false, &press) };
    match app.run_with(MacosBackend::new()) {
        Ok(()) => {
            eprintln!("run returned Ok (pressed: {})", PRESSED.get());
            1
        }
        Err(error) if error.to_string().contains(MESSAGE) => 0,
        Err(error) => {
            eprintln!("run failed without the panic's message: {error}");
            1
        }
    }
}

/// A window, and a native timer that reads, once `-[NSApplication run]`
/// is going, whether the app is active with the window key. Exits 0 if so;
/// `ALUMINIUM_SMOKE_MS` (set by the parent test) ends the run.
fn activate_on_launch() -> i32 {
    let app = App::new().window(Window::new("Front", || Text::new("in front").into()));
    let check = StackBlock::new(|_timer: std::ptr::NonNull<NSTimer>| {
        let mtm = MainThreadMarker::new().expect("main thread");
        let app = NSApplication::sharedApplication(mtm);
        let key = app.keyWindow().map(|w| w.title().to_string());
        ACTIVE.set(Some(app.isActive() && key.as_deref() == Some("Front")));
        if !app.isActive() || key.is_none() {
            eprintln!("active: {}, key window: {key:?}", app.isActive());
        }
    })
    .copy();
    // SAFETY: the block takes the timer, as the API requires.
    let _timer =
        unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0, false, &check) };
    match app.run_with(MacosBackend::new()) {
        Ok(()) => match ACTIVE.get() {
            Some(true) => 0,
            Some(false) => 4,
            None => {
                eprintln!("the check never ran");
                3
            }
        },
        Err(error) => {
            eprintln!("run failed: {error}");
            1
        }
    }
}

thread_local! {
    static ACTIVE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    static PRESSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn find_button(view: &NSView) -> Option<Retained<NSButton>> {
    for child in view.subviews().iter() {
        if let Ok(button) = child.clone().downcast::<NSButton>() {
            return Some(button);
        }
        if let Some(button) = find_button(&child) {
            return Some(button);
        }
    }
    None
}
