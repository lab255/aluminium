//! Work posted from other threads, and the app's life with no windows.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::tree::{AppEvent, Op};
use aluminium_core::{WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationTerminateReply};
use objc2_foundation::NSString;

use super::common::{driver, only, wait_for, QUIET};

pub const TESTS: &[(&str, fn())] = &[
    (
        "threading::a_post_from_a_background_thread_changes_the_native_label_after_the_loop_wakes",
        a_post_from_a_background_thread_changes_the_native_label_after_the_loop_wakes,
    ),
    (
        "threading::posted_ops_from_a_background_thread_reach_the_native_tree",
        posted_ops_from_a_background_thread_reach_the_native_tree,
    ),
    (
        "threading::many_posts_beyond_one_drain_budget_all_run",
        many_posts_beyond_one_drain_budget_all_run,
    ),
    (
        "threading::a_background_thread_opens_a_window_while_none_is_open",
        a_background_thread_opens_a_window_while_none_is_open,
    ),
    (
        "threading::the_app_activates_once_for_its_first_window",
        the_app_activates_once_for_its_first_window,
    ),
    (
        "threading::a_windowless_app_starts_idle_and_opens_a_window_from_a_background_thread",
        a_windowless_app_starts_idle_and_opens_a_window_from_a_background_thread,
    ),
    (
        "threading::with_no_windows_app_timers_keep_firing",
        with_no_windows_app_timers_keep_firing,
    ),
    (
        "threading::with_no_windows_a_system_terminate_quits_and_terminates_now",
        with_no_windows_a_system_terminate_quits_and_terminates_now,
    ),
    (
        "threading::with_no_windows_the_quit_item_quits",
        with_no_windows_the_quit_item_quits,
    ),
    (
        "threading::the_app_never_terminates_after_its_last_window_closes",
        the_app_never_terminates_after_its_last_window_closes,
    ),
    (
        "threading::a_window_that_refuses_to_close_cancels_termination",
        a_window_that_refuses_to_close_cancels_termination,
    ),
];

thread_local! {
    /// The label text signal of the window under test, on the main thread.
    static LABEL: RefCell<Option<Signal<String>>> = const { RefCell::new(None) };
}

/// A window whose label shows a signal kept in [`LABEL`].
fn labelled(keep_running: bool) -> App {
    App::new().quit_on_last_window_closed(!keep_running).window(
        Window::new("Posts", || {
            let text = signal(String::from("waiting"));
            LABEL.with(|slot| *slot.borrow_mut() = Some(text));
            Column::new()
                .padding(16.0)
                .child(Text::dynamic(move || text.get()))
                .into()
        })
        .size(260.0, 80.0),
    )
}

fn set_label(text: &str) {
    let text = text.to_string();
    LABEL.with(|slot| {
        if let Some(signal) = *slot.borrow() {
            signal.set(text);
        }
    });
}

fn label_text(driver: &MacosTestDriver) -> String {
    let label = only(driver, WidgetKind::Label);
    driver
        .snapshot(label)
        .and_then(|s| s.text)
        .expect("label text")
}

/// Pump until `done` holds or `limit` passes; returns whether it held.
fn pump_until(
    driver: &mut MacosTestDriver,
    limit: Duration,
    mut done: impl FnMut(&MacosTestDriver) -> bool,
) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if done(driver) {
            return true;
        }
        driver.run_for(Duration::from_millis(20));
    }
    done(driver)
}

/// The acceptance test for the waker: a thread posts work through a
/// `UiHandle`, the backend's waker wakes the main run loop, and the native
/// label changes. Nothing else wakes the loop: no timer runs and the test
/// sends no event, so without the waker the post would wait forever.
fn a_post_from_a_background_thread_changes_the_native_label_after_the_loop_wakes() {
    let mut driver = driver(labelled(false));
    assert_eq!(label_text(&driver), "waiting");
    let handle = driver.core().handle();
    let poster = std::thread::spawn(move || {
        handle
            .run_on_ui(|| set_label("posted from a thread"))
            .expect("the UI accepts work");
    });
    poster.join().expect("the posting thread");
    assert!(
        pump_until(&mut driver, Duration::from_secs(2), |d| {
            label_text(d) == "posted from a thread"
        }),
        "the native label still reads {:?}",
        label_text(&driver)
    );
}

/// Ops posted by a client on another thread (a language binding, say)
/// build native widgets once the loop wakes.
fn posted_ops_from_a_background_thread_reach_the_native_tree() {
    use aluminium_core::tree::{NodeId, NodeKind};
    let mut driver = driver(labelled(false));
    let handle = driver.core().handle();
    let window = WindowId(100);
    let root = NodeId(1);
    let label = NodeId(2);
    let poster = std::thread::spawn(move || {
        let mut options = aluminium_core::tree::WindowOptions::new("From ops");
        options.width = 200.0;
        options.height = 60.0;
        handle
            .post_ops(vec![
                Op::CreateNode {
                    id: root,
                    kind: NodeKind::Column,
                },
                Op::CreateNode {
                    id: label,
                    kind: NodeKind::Label,
                },
                Op::SetProp {
                    id: label,
                    prop: aluminium_core::Prop::Text("built off the main thread".into()),
                },
                Op::InsertChild {
                    parent: root,
                    child: label,
                    before: None,
                },
                Op::OpenWindow {
                    window,
                    options,
                    root,
                },
            ])
            .expect("the UI accepts ops");
    });
    poster.join().expect("the posting thread");
    assert!(
        pump_until(&mut driver, Duration::from_secs(2), |d| d
            .window(window)
            .is_some()),
        "the posted window never opened natively"
    );
    let native = driver.window(window).expect("window");
    assert_eq!(native.title().to_string(), "From ops");
    let texts: Vec<String> = driver
        .widget_ids()
        .into_iter()
        .filter_map(|id| driver.snapshot(id).and_then(|s| s.text))
        .collect();
    assert!(
        texts.iter().any(|t| t == "built off the main thread"),
        "{texts:?}"
    );
}

/// The core drains a bounded number of posts per wake and asks for another
/// wake for the rest; every post still runs, in order.
fn many_posts_beyond_one_drain_budget_all_run() {
    let mut driver = driver(labelled(false));
    let handle = driver.core().handle();
    let poster = std::thread::spawn(move || {
        for i in 0..300 {
            let text = format!("post {i}");
            handle
                .run_on_ui(move || set_label(&text))
                .expect("the UI accepts work");
        }
    });
    poster.join().expect("the posting thread");
    assert!(
        pump_until(&mut driver, Duration::from_secs(3), |d| label_text(d)
            == "post 299"),
        "the label stopped at {:?}",
        label_text(&driver)
    );
}

/// The menu-bar companion case: every window is closed, the core keeps
/// running (its policy says so), and a background thread opens a window,
/// which appears natively.
fn a_background_thread_opens_a_window_while_none_is_open() {
    let mut driver = driver(labelled(true));
    close_through_the_window(&mut driver, WindowId(1));
    assert!(!driver.is_quit(), "the policy keeps the app running");
    assert!(driver.window(WindowId(1)).is_none());
    let handle = driver.core().handle();
    std::thread::spawn(move || {
        handle
            .run_on_ui(|| {
                aluminium_core::runtime::open_window(Window::new("Reopened", || {
                    Text::new("back again").into()
                }));
            })
            .expect("the UI accepts work");
    })
    .join()
    .expect("the posting thread");
    let opened = pump_until(&mut driver, Duration::from_secs(2), |d| {
        native_titles(d).iter().any(|t| t == "Reopened")
    });
    assert!(opened, "windows: {:?}", native_titles(&driver));
    driver.run_for(QUIET);
}

/// The app activates once, as its first window is shown (started from a
/// terminal it would otherwise open behind it, inactive), and not again:
/// a window opened later, here with none open, as a menu-bar app opens
/// one, does not take the focus again on the backend's initiative.
fn the_app_activates_once_for_its_first_window() {
    let mut driver = driver(labelled(true));
    assert_eq!(
        driver.activations(),
        1,
        "the first window activates the app"
    );
    close_through_the_window(&mut driver, WindowId(1));
    assert!(driver.window(WindowId(1)).is_none());
    assert_eq!(driver.activations(), 1);
    let handle = driver.core().handle();
    handle
        .run_on_ui(|| {
            aluminium_core::runtime::open_window(Window::new("Later", || {
                Text::new("hello").into()
            }));
        })
        .expect("the UI accepts work");
    let opened = pump_until(&mut driver, Duration::from_secs(2), |d| {
        native_titles(d).iter().any(|t| t == "Later")
    });
    assert!(opened, "windows: {:?}", native_titles(&driver));
    driver.run_for(QUIET);
    assert_eq!(driver.activations(), 1, "a later window activated again");
}

/// The menu-bar companion's start: an app with no windows launches (with
/// the default quit policy, which applies only once a window has closed),
/// shows nothing, keeps running and does not take the focus from the app
/// in front. A background thread opens a window through `UiHandle`, which
/// appears natively, and the app still does not activate: the window was not
/// part of its launch, and an app that wants to come forward calls `focus()`.
fn a_windowless_app_starts_idle_and_opens_a_window_from_a_background_thread() {
    let mut driver = driver(App::new());
    driver.run_for(QUIET);
    assert!(!driver.is_quit(), "a windowless app quit at startup");
    assert!(
        native_titles(&driver).is_empty(),
        "{:?}",
        native_titles(&driver)
    );
    assert_eq!(driver.activations(), 0, "activated with no window to show");
    let handle = driver.core().handle();
    std::thread::spawn(move || {
        handle
            .run_on_ui(|| {
                aluminium_core::runtime::open_window(Window::new("Companion", || {
                    Text::new("opened later").into()
                }));
            })
            .expect("the UI accepts work");
    })
    .join()
    .expect("the posting thread");
    let opened = pump_until(&mut driver, Duration::from_secs(2), |d| {
        native_titles(d).iter().any(|t| t == "Companion")
    });
    assert!(opened, "windows: {:?}", native_titles(&driver));
    driver.run_for(QUIET);
    assert_eq!(
        driver.activations(),
        0,
        "a window from background work activated the app"
    );
    assert!(!driver.is_quit());
}

/// Titles of this app's open native windows.
fn native_titles(_driver: &MacosTestDriver) -> Vec<String> {
    let mtm = MainThreadMarker::new().expect("main thread");
    NSApplication::sharedApplication(mtm)
        .windows()
        .iter()
        .filter(|w| w.isVisible())
        .map(|w| w.title().to_string())
        .collect()
}

/// Close a window as the user does, through its close button's path
/// (`performClose:` asks the window delegate, which asks the core), then
/// watch a while, so that a quit the close should not have caused has had
/// its time before the caller looks.
fn close_through_the_window(driver: &mut MacosTestDriver, window: WindowId) {
    let native = driver.window(window).expect("window");
    native.performClose(None);
    wait_for(driver, "the window closed", |d| d.window(window).is_none());
    driver.run_for(QUIET);
}

/// With the quit-on-last-window policy off, closing the last window leaves
/// app-owned timers running (here one an ops client started): zero windows
/// is a running state, and only the core stops timers.
fn with_no_windows_app_timers_keep_firing() {
    let mut driver = driver(labelled(true));
    driver
        .core()
        .apply_ops(&[Op::StartTimer {
            id: 7,
            ms: 40,
            repeat: true,
        }])
        .expect("an ops client starts a timer");
    let batch = driver.core().flush();
    driver.apply(batch);
    close_through_the_window(&mut driver, WindowId(1));
    assert!(driver.window(WindowId(1)).is_none(), "the window closed");
    assert!(!driver.is_quit());
    let _ = driver.core().take_app_events();
    driver.run_for(Duration::from_millis(400));
    let ticks = driver
        .core()
        .take_app_events()
        .into_iter()
        .filter(|e| matches!(e, AppEvent::Timer { id: 7, .. }))
        .count();
    assert!(
        ticks >= 3,
        "the timer ticked {ticks} times in 400ms with no window open"
    );
}

fn application_delegate() -> Retained<AnyObject> {
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: `delegate` returns the application delegate or nil.
    let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![&*app, delegate] };
    delegate.expect("the backend installs an application delegate")
}

/// Logout, restart or the Dock's Quit with no window open: nothing can
/// refuse, so the core quits and the answer is `TerminateNow`, never
/// `TerminateCancel` (which would cancel the logout).
fn with_no_windows_a_system_terminate_quits_and_terminates_now() {
    let mut driver = driver(labelled(true));
    close_through_the_window(&mut driver, WindowId(1));
    assert!(!driver.is_quit());
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    let delegate = application_delegate();
    // Ask the delegate directly, as `-[NSApplication terminate:]` would;
    // calling `terminate:` itself would end this test process.
    // SAFETY: the delegate implements `applicationShouldTerminate:`.
    let reply: NSApplicationTerminateReply =
        unsafe { msg_send![&*delegate, applicationShouldTerminate: &*app] };
    assert_eq!(reply, NSApplicationTerminateReply::TerminateNow);
    assert!(driver.is_quit(), "the core quit");
}

/// The app menu's Quit (Command-Q) with no window open quits the core.
fn with_no_windows_the_quit_item_quits() {
    let mut driver = driver(labelled(true));
    close_through_the_window(&mut driver, WindowId(1));
    assert!(!driver.is_quit());
    let mtm = MainThreadMarker::new().expect("main thread");
    let menu = NSApplication::sharedApplication(mtm)
        .mainMenu()
        .expect("main menu");
    let app_menu = menu
        .itemAtIndex(0)
        .and_then(|i| i.submenu())
        .expect("app menu");
    let quit = app_menu
        .itemArray()
        .iter()
        .find(|item| item.title().to_string().starts_with("Quit"))
        .expect("a Quit item");
    let index = app_menu.indexOfItem(&quit);
    app_menu.performActionForItemAtIndex(index);
    wait_for(&mut driver, "Quit with no windows quit the core", |d| {
        d.is_quit()
    });
    assert!(driver.is_quit(), "Quit with no windows quit the core");
}

/// AppKit asks whether to terminate once the last window closes; the
/// answer is no, whatever the policy: the core decides.
fn the_app_never_terminates_after_its_last_window_closes() {
    let driver = driver(labelled(true));
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    let delegate = application_delegate();
    let selector = NSString::from_str("applicationShouldTerminateAfterLastWindowClosed:");
    // SAFETY: `respondsToSelector:` takes a selector.
    let responds: bool = unsafe {
        msg_send![&*delegate, respondsToSelector: objc2::runtime::Sel::register(
            &std::ffi::CString::new(selector.to_string()).expect("selector")
        )]
    };
    assert!(responds, "the delegate answers the question explicitly");
    // SAFETY: the delegate implements the method (checked above).
    let terminate: bool =
        unsafe { msg_send![&*delegate, applicationShouldTerminateAfterLastWindowClosed: &*app] };
    assert!(!terminate);
    drop(driver);
}

/// A window whose close handler keeps it open refuses termination: only
/// then is the answer `TerminateCancel`.
fn a_window_that_refuses_to_close_cancels_termination() {
    let app = App::new().window(Window::new("Unsaved", || {
        on_close_requested(|| CloseDecision::Cancel);
        Text::new("unsaved changes").into()
    }));
    let driver = driver(app);
    let mtm = MainThreadMarker::new().expect("main thread");
    let ns_app = NSApplication::sharedApplication(mtm);
    let delegate = application_delegate();
    // SAFETY: the delegate implements `applicationShouldTerminate:`.
    let reply: NSApplicationTerminateReply =
        unsafe { msg_send![&*delegate, applicationShouldTerminate: &*ns_app] };
    assert_eq!(reply, NSApplicationTerminateReply::TerminateCancel);
    assert!(!driver.is_quit());
    assert!(
        driver.window(WindowId(1)).is_some(),
        "the window stayed open"
    );
}
