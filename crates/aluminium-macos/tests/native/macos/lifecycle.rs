//! Application lifecycle: system termination, and the full `Backend::run`.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use aluminium_core::prelude::*;
use aluminium_core::{Backend, UiCore, WindowId};
use aluminium_macos::MacosBackend;

use block2::StackBlock;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationTerminateReply, NSButton, NSView};
use objc2_foundation::NSTimer;

use super::common::driver;

/// Set to a scenario name, this binary runs that scenario instead of the
/// tests and exits with its status.
pub const SCENARIO_VAR: &str = "ALUMINIUM_NATIVE_SCENARIO";

pub const TESTS: &[(&str, fn())] = &[
    (
        "lifecycle::the_capabilities_known_before_the_start_are_those_declared",
        the_capabilities_known_before_the_start_are_those_declared,
    ),
    (
        "lifecycle::quitting_with_an_open_status_menu_ends_the_run_loop",
        quitting_with_an_open_status_menu_ends_the_run_loop,
    ),
    (
        "lifecycle::quitting_in_a_panel_queued_behind_a_web_sheet",
        quitting_in_a_panel_queued_behind_a_web_sheet,
    ),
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
        "lifecycle::a_windowless_app_runs_through_run_with_until_terminated",
        a_windowless_app_runs_through_run_with_until_terminated,
    ),
    (
        "lifecycle::a_windowless_app_runs_until_it_opens_a_window_and_quits",
        a_windowless_app_runs_until_it_opens_a_window_and_quits,
    ),
    (
        "lifecycle::a_status_item_app_stays_running_opens_its_menu_and_quits_from_it",
        a_status_item_app_stays_running_opens_its_menu_and_quits_from_it,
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

/// `App::new().run_with(MacosBackend::new())`, an app with no windows,
/// started as a child process: `run_with` does not refuse it, and the app
/// does not quit at startup but runs `-[NSApplication run]` showing
/// nothing until a system terminate (as from the Dock's Quit) ends it.
/// The terminate exits the process with status 0 from inside AppKit, so
/// `run` returning at all, `Ok` or `Err`, fails the scenario.
fn a_windowless_app_runs_through_run_with_until_terminated() {
    let status = run_scenario_process("windowless-run-with", &[], Duration::from_secs(20));
    let status = status.expect("the windowless app was still running 20 s after it started");
    assert!(status.success(), "the scenario exited with {status}");
}

/// An app with no windows, started as a child process through
/// `MacosBackend::run` (what `App::run_with` calls) under the real
/// `-[NSApplication run]`: `run` neither refuses it nor quits at startup.
/// The app shows nothing, then opens a window posted from a background
/// thread through its `UiHandle`, then quits from another posted closure,
/// and `run` returns `Ok`.
fn a_windowless_app_runs_until_it_opens_a_window_and_quits() {
    let status = run_scenario_process("windowless-start", &[], Duration::from_secs(20));
    let status = status.expect("the windowless app was still running 20 s after it started");
    assert!(status.success(), "the scenario exited with {status}");
}

/// A menu-bar app (accessory policy, no windows, one status item with a
/// menu), started as a child process under the real `-[NSApplication
/// run]`: it does not quit at startup, its status item's menu opens from
/// a click on the item, and choosing "Quit Appliance" there, whose handler
/// calls `request_quit()`, quits it through `QuitRequested`, so `run`
/// returns `Ok`.
fn a_status_item_app_stays_running_opens_its_menu_and_quits_from_it() {
    let status = run_scenario_process("status-item-only", &[], Duration::from_secs(30));
    let status = status.expect("the status item app was still running 30 s after it started");
    assert!(status.success(), "the scenario exited with {status}");
}

/// An app with a window quits while its status menu is open: the menu goes,
/// and `run` returns, without the user closing it first.
fn quitting_with_an_open_status_menu_ends_the_run_loop() {
    let status = run_scenario_process("menu-quit", &[], Duration::from_secs(20));
    let status = status.expect("the app was still running 20 s after it quit");
    assert!(status.success(), "the scenario exited with {status}");
}

/// Run the scenario `name` in this process; the exit status is the result.
pub fn run_scenario(name: &str) -> i32 {
    match name {
        "modal-quit" => modal_quit(),
        "web-modal-quit" => web_modal_quit(),
        "handler-panic" => handler_panic(),
        "menu-quit" => menu_quit(),
        "activate-on-launch" => activate_on_launch(),
        "windowless-start" => windowless_start(),
        "windowless-run-with" => windowless_run_with(),
        "status-item-only" => status_item_only(),
        "screenshots" => super::screenshots::run(),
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

/// See [`a_windowless_app_runs_through_run_with_until_terminated`]. A
/// native timer, once `-[NSApplication run]` is going, checks that no
/// window is visible and then sends `terminate:`, whose `TerminateNow`
/// exits the process with status 0.
fn windowless_run_with() -> i32 {
    let terminate = StackBlock::new(|_timer: std::ptr::NonNull<NSTimer>| {
        let titles = visible_titles();
        if !titles.is_empty() {
            eprintln!("a windowless app shows {titles:?}");
            std::process::exit(4);
        }
        let mtm = MainThreadMarker::new().expect("main thread");
        NSApplication::sharedApplication(mtm).terminate(None);
    })
    .copy();
    // SAFETY: the block takes the timer, as the API requires.
    let _timer =
        unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0, false, &terminate) };
    match App::new().run_with(MacosBackend::new()) {
        Ok(()) => {
            eprintln!("run returned before the terminate");
            3
        }
        Err(error) => {
            eprintln!("run failed: {error}");
            1
        }
    }
}

/// See [`a_windowless_app_runs_until_it_opens_a_window_and_quits`]. Native
/// timers, once `-[NSApplication run]` is going, check
/// that no window is visible, then post `open_window` from a background
/// thread; later they check that the window is visible and post `quit`.
/// Exits 0 when every check passed and `run` returned `Ok`.
fn windowless_start() -> i32 {
    // `App::run_with` is `backend.run(UiCore::new(app))`; the core is
    // built here so the handle can be taken first. Nothing in a windowless
    // app runs inside the core before `run` to take it with `ui_handle`.
    let core = UiCore::new(App::new());
    HANDLE.with(|slot| *slot.borrow_mut() = Some(core.handle()));
    let post = |work: fn()| {
        let Some(handle) = HANDLE.with(|slot| slot.borrow().clone()) else {
            eprintln!("no UiHandle was taken at startup");
            return false;
        };
        std::thread::spawn(move || handle.run_on_ui(work).is_ok())
            .join()
            .unwrap_or(false)
    };
    let open = StackBlock::new(move |_timer: std::ptr::NonNull<NSTimer>| {
        let titles = visible_titles();
        if !titles.is_empty() {
            eprintln!("a windowless app shows {titles:?}");
            return;
        }
        if !post(|| {
            open_window(Window::new("Companion", || {
                Text::new("opened later").into()
            }));
        }) {
            eprintln!("the UI refused the posted open_window");
            return;
        }
        STEP.set(1);
    })
    .copy();
    let close = StackBlock::new(move |_timer: std::ptr::NonNull<NSTimer>| {
        if STEP.get() != 1 {
            return;
        }
        let titles = visible_titles();
        if titles != ["Companion"] {
            eprintln!("after the posted open_window the app shows {titles:?}");
            return;
        }
        STEP.set(2);
        if !post(quit) {
            eprintln!("the UI refused the posted quit");
            STEP.set(1);
        }
    })
    .copy();
    // SAFETY: the blocks take the timer, as the API requires.
    let _timers = unsafe {
        (
            NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0, false, &open),
            NSTimer::scheduledTimerWithTimeInterval_repeats_block(2.5, false, &close),
        )
    };
    match MacosBackend::new().run(core) {
        Ok(()) => match STEP.get() {
            2 => 0,
            step => {
                eprintln!("run returned at step {step} of 2");
                3
            }
        },
        Err(error) => {
            eprintln!("run failed: {error}");
            1
        }
    }
}

/// See [`a_status_item_app_stays_running_opens_its_menu_and_quits_from_it`].
/// A native timer, a second after `run` starts, checks the app is still
/// running with no windows and the accessory policy, then clicks the
/// status item's button (`performClick:`, as a click on the menu bar does).
/// A timer inside the menu's tracking loop records that the menu opened
/// and chooses "Quit Appliance". Exits 0 when the menu opened, the
/// handler ran, and `run` returned `Ok`.
fn status_item_only() -> i32 {
    use objc2_app_kit::{NSApplicationActivationPolicy, NSMenu, NSStatusBarButton};
    use objc2_foundation::{NSNotification, NSNotificationCenter, NSRunLoop, NSRunLoopCommonModes};

    let app = App::new()
        .activation_policy(aluminium_core::protocol::ActivationPolicy::Accessory)
        .status_item(|| {
            StatusItem::new("Appliance")
                .icon(aluminium_core::Icon::Cloud)
                .menu(
                    Menu::new("")
                        .item(MenuItem::new("Status", || {}))
                        .separator()
                        .item(MenuItem::new("Quit Appliance", || {
                            STEP.set(3);
                            aluminium_core::request_quit();
                        })),
                )
        });
    let center = NSNotificationCenter::defaultCenter();
    let began = StackBlock::new(|note: std::ptr::NonNull<NSNotification>| {
        // SAFETY: the notification is alive while the block runs.
        let note = unsafe { note.as_ref() };
        if let Some(menu) = note.object().and_then(|o| o.downcast::<NSMenu>().ok()) {
            if menu.indexOfItemWithTitle(&objc2_foundation::NSString::from_str("Quit Appliance"))
                >= 0
            {
                MENU.with(|slot| *slot.borrow_mut() = Some(menu));
            }
        }
    })
    .copy();
    // SAFETY: the name is an immutable AppKit constant; the block takes
    // the notification, as the API requires.
    let _observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(objc2_app_kit::NSMenuDidBeginTrackingNotification),
            None,
            None,
            &began,
        )
    };
    let click = StackBlock::new(move |_timer: std::ptr::NonNull<NSTimer>| {
        let mtm = MainThreadMarker::new().expect("main thread");
        // App windows, not the status bar's own (which can't be main).
        let shown: Vec<String> = NSApplication::sharedApplication(mtm)
            .windows()
            .iter()
            .filter(|w| w.isVisible() && w.canBecomeMainWindow())
            .map(|w| w.title().to_string())
            .collect();
        if !shown.is_empty() {
            eprintln!("a status item app shows windows {shown:?}");
            return;
        }
        let ns_app = NSApplication::sharedApplication(mtm);
        if ns_app.activationPolicy() != NSApplicationActivationPolicy::Accessory {
            eprintln!("the app is not an accessory app");
            return;
        }
        // The status item's button lives in a status bar window of ours.
        let button = ns_app.windows().iter().find_map(|w| {
            let content = w.contentView()?;
            content
                .clone()
                .downcast::<NSStatusBarButton>()
                .ok()
                .or_else(|| find_status_button(&content))
        });
        let Some(button) = button else {
            eprintln!("no status bar button");
            return;
        };
        STEP.set(1);
        // Inside the menu's tracking loop: note the menu is open, then
        // choose the item.
        let answer = StackBlock::new(|timer: std::ptr::NonNull<NSTimer>| {
            let Some(menu) = MENU.with(|slot| slot.borrow().clone()) else {
                return; // not open yet; the timer repeats
            };
            // SAFETY: the timer is alive while its block runs.
            unsafe { timer.as_ref() }.invalidate();
            STEP.set(2);
            let index =
                menu.indexOfItemWithTitle(&objc2_foundation::NSString::from_str("Quit Appliance"));
            menu.cancelTrackingWithoutAnimation();
            menu.performActionForItemAtIndex(index);
        })
        .copy();
        // SAFETY: the block takes the timer; the mode is an immutable
        // Foundation constant.
        unsafe {
            let timer = NSTimer::timerWithTimeInterval_repeats_block(0.1, true, &answer);
            NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
            button.performClick(None);
        }
        let _: &Retained<NSStatusBarButton> = &button;
    })
    .copy();
    // SAFETY: the block takes the timer, as the API requires.
    let _timer =
        unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0, false, &click) };
    match MacosBackend::new().run(UiCore::new(app)) {
        Ok(()) => match STEP.get() {
            3 => 0,
            step => {
                eprintln!(
                    "run returned at step {step} of 3 (1 clicked, 2 menu open, 3 chose Quit)"
                );
                3
            }
        },
        Err(error) => {
            eprintln!("run failed: {error}");
            1
        }
    }
}

/// Opens the status menu with `performClick:`, and quits from a timer in its
/// tracking loop. Exits 0 when `run` returned soon after that.
fn menu_quit() -> i32 {
    use objc2_foundation::{NSRunLoop, NSRunLoopCommonModes};
    let app = App::new()
        .window(Window::new("Host", || Text::new("host").into()).size(240.0, 80.0))
        .status_item(|| {
            StatusItem::new("Appliance").menu(Menu::new("").item(MenuItem::new("Status", || {})))
        });
    let core = UiCore::new(app);
    let handle = core.handle();
    let quit_at = std::rc::Rc::new(std::cell::Cell::new(None));
    let asked = quit_at.clone();
    let click = StackBlock::new(move |_: std::ptr::NonNull<NSTimer>| {
        let mtm = MainThreadMarker::new().expect("main thread");
        let windows = NSApplication::sharedApplication(mtm).windows();
        let mut contents = windows.iter().filter_map(|w| w.contentView());
        let Some(button) = contents.find_map(|content| {
            let own = content.clone().downcast().ok();
            own.or_else(|| find_status_button(&content))
        }) else {
            eprintln!("no status bar button");
            return;
        };
        let (handle, asked) = (handle.clone(), asked.clone());
        let quit = block2::RcBlock::new(move |_: std::ptr::NonNull<NSTimer>| {
            asked.set(Some(std::time::Instant::now()));
            let _ = handle.run_on_ui(aluminium_core::request_quit);
        });
        // SAFETY: the block takes the timer; the mode is an immutable
        // Foundation constant.
        unsafe {
            let timer = NSTimer::timerWithTimeInterval_repeats_block(0.5, false, &quit);
            NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
            button.performClick(None);
        }
    })
    .copy();
    // SAFETY: the block takes the timer, as the API requires.
    let _timer =
        unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0, false, &click) };
    if let Err(error) = MacosBackend::new().run(core) {
        eprintln!("run failed: {error}");
        return 1;
    }
    match quit_at.get() {
        Some(at) if at.elapsed() < Duration::from_secs(3) => 0,
        at => {
            eprintln!("run returned late, or before the quit: {at:?}");
            3
        }
    }
}

fn find_status_button(view: &NSView) -> Option<Retained<objc2_app_kit::NSStatusBarButton>> {
    view.subviews().iter().find_map(|child| {
        child
            .clone()
            .downcast::<objc2_app_kit::NSStatusBarButton>()
            .ok()
            .or_else(|| find_status_button(&child))
    })
}

/// Titles of this process's visible windows.
fn visible_titles() -> Vec<String> {
    let mtm = MainThreadMarker::new().expect("main thread");
    NSApplication::sharedApplication(mtm)
        .windows()
        .iter()
        .filter(|w| w.isVisible())
        .map(|w| w.title().to_string())
        .collect()
}

thread_local! {
    static ACTIVE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    static PRESSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static HANDLE: std::cell::RefCell<Option<aluminium_core::UiHandle>> =
        const { std::cell::RefCell::new(None) };
    static STEP: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    static MENU: std::cell::RefCell<Option<Retained<objc2_app_kit::NSMenu>>> =
        const { std::cell::RefCell::new(None) };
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

fn the_capabilities_known_before_the_start_are_those_declared() {
    let before = MacosBackend::capabilities();
    let driver = driver(App::new().window(Window::new("Caps", || Text::new("x").into())));
    assert_eq!(driver.core().capabilities(), before);
    assert!(before.tables && before.cell_grid);
}

fn quitting_in_a_panel_queued_behind_a_web_sheet() {
    let status = run_scenario_process(
        "web-modal-quit",
        &[("ALUMINIUM_SMOKE_MS", "5000")],
        Duration::from_secs(20),
    )
    .expect("the app did not exit after its last window closed");
    assert!(status.success(), "the app exited with {status}");
}

/// The web sheet's completion starts the waiting file panel. Observe its
/// nested loop before the smoke timer closes the last window.
fn web_modal_quit() -> i32 {
    use objc2_foundation::{NSRunLoop, NSRunLoopCommonModes};
    let app = App::new().window(Window::new("Web modal", || {
        let mut queued = false;
        aluminium_core::interval(100, move || {
            if queued {
                return;
            }
            let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
            for window in app.windows().iter() {
                if let Some(sheet) = window.attachedSheet() {
                    queued = true;
                    aluminium_core::open_file_dialog(Default::default(), |_| {});
                    window.endSheet(&sheet);
                    break;
                }
            }
        })
        .detach();
        WebView::new("data:text/html,%3Cscript%3Ealert(1)%3C/script%3E").into()
    }));
    let observed = std::rc::Rc::new(std::cell::Cell::new(false));
    let saw_panel = observed.clone();
    let tick = StackBlock::new(move |_timer: std::ptr::NonNull<NSTimer>| {
        let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
        if app.modalWindow().is_some() {
            saw_panel.set(true);
        }
    });
    // SAFETY: the timer copies the block, whose argument is the timer.
    let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(0.1, true, &tick) };
    // SAFETY: the timer and the standard run-loop mode are valid here.
    unsafe { NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
    let result = app.run_with(MacosBackend::new());
    timer.invalidate();
    if result.is_ok() && observed.get() {
        0
    } else {
        1
    }
}
