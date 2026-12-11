//! Application lifecycle: system termination, and the full `Backend::run`.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use aluminium_core::prelude::*;
use aluminium_core::WindowId;
use aluminium_macos::MacosBackend;

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationTerminateReply};

use super::common::driver;
use super::window::SavedFrames;

pub const TESTS: &[(&str, fn())] = &[
    (
        "lifecycle::the_gallery_runs_natively_and_exits_through_its_smoke_hook",
        the_gallery_runs_natively_and_exits_through_its_smoke_hook,
    ),
    (
        "lifecycle::a_system_terminate_closes_the_windows_then_terminates_now",
        a_system_terminate_closes_the_windows_then_terminates_now,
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
