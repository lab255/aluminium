//! Native tests for the app lifecycle (`lifecycle.rs`): work posted from
//! other threads through `UiHandle`, the zero-window state with timers
//! still firing, dynamic windows, and termination requests.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    Environment, Event, Key, MenuRole, Modifiers, Rgba, WidgetKind, WindowId,
};
use aluminium_core::reactive::{create_scope, dispose_scope, run_in_scope};
use aluminium_core::runtime::CloseDecision;

use super::tests::{native, nth, serial, start, window, SETTLE};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindow, IsWindowVisible, PostMessageW, SendMessageW, WM_CLOSE, WM_ENDSESSION,
    WM_QUERYENDSESSION,
};

thread_local! {
    /// The label text of [`label_app`], for closures posted from workers
    /// (a signal is `!Send`, so a worker sends a closure that finds it on
    /// the UI thread).
    static TEXT: Cell<Option<Signal<String>>> = const { Cell::new(None) };
    /// What [`zero_window_app`]'s app-wide timer has counted.
    static TICKS: Cell<u32> = const { Cell::new(0) };
}

fn label_app() -> App {
    App::new().window(
        Window::new("Posts", || {
            let text = signal(String::from("before"));
            TEXT.with(|t| t.set(Some(text)));
            Column::new()
                .padding(12.0)
                .child(Text::dynamic(move || text.get()))
                .into()
        })
        .size(320.0, 200.0),
    )
}

fn label_text(driver: &super::driver::Win32TestDriver) -> Option<String> {
    let label = nth(driver, WidgetKind::Label, 0);
    driver.snapshot(label).and_then(|s| s.text)
}

/// Pump until `done` holds or `max` passes.
fn pump_until(
    driver: &mut super::driver::Win32TestDriver,
    max: Duration,
    mut done: impl FnMut(&super::driver::Win32TestDriver) -> bool,
) -> bool {
    let deadline = Instant::now() + max;
    while Instant::now() < deadline {
        driver.pump(Duration::from_millis(50));
        if done(driver) {
            return true;
        }
    }
    done(driver)
}

#[test]
fn a_closure_posted_from_another_thread_updates_the_native_label() {
    let _serial = serial();
    let mut driver = start(label_app());
    let handle = driver.core().handle();
    std::thread::spawn(move || {
        handle.run_on_ui(|| {
            TEXT.with(|t| t.get())
                .expect("the app stored its signal")
                .set("from a worker".into());
        })
    })
    .join()
    .unwrap()
    .expect("the core accepts work");
    // Nothing touches the core here: the waker's posted message is what
    // makes the loop drain the work.
    assert!(
        pump_until(&mut driver, SETTLE * 4, |d| label_text(d).as_deref()
            == Some("from a worker")),
        "the label reads {:?}",
        label_text(&driver)
    );
    assert!(
        driver.take_events().contains(&Event::Wake),
        "the waker's message reached the core as Event::Wake"
    );
}

#[test]
fn many_posts_from_several_threads_all_run_in_order_per_thread() {
    let _serial = serial();
    let mut driver = start(label_app());
    let handle = driver.core().handle();
    let workers: Vec<_> = (0..4)
        .map(|worker| {
            let handle = handle.clone();
            std::thread::spawn(move || {
                for n in 0..25 {
                    handle
                        .run_on_ui(move || {
                            let text = TEXT.with(|t| t.get()).unwrap();
                            // Each worker's posts run in its posting order.
                            let mine = format!("w{worker} ");
                            let last = text
                                .get_untracked()
                                .split(';')
                                .rev()
                                .find_map(|s| s.strip_prefix(&mine))
                                .map(|n| n.parse::<u32>().unwrap());
                            assert_eq!(last.map_or(0, |l| l + 1), n);
                            text.update(|t| t.push_str(&format!(";{mine}{n}")));
                        })
                        .unwrap();
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    let all_ran = |d: &super::driver::Win32TestDriver| {
        label_text(d).is_some_and(|t| t.matches(';').count() == 100)
    };
    assert!(
        pump_until(&mut driver, SETTLE * 6, all_ran),
        "{} of 100 posts ran",
        label_text(&driver).map_or(0, |t| t.matches(';').count())
    );
    assert!(driver.take_error().is_none());
}

fn zero_window_app(scope: aluminium_core::reactive::Scope) -> App {
    App::new().quit_on_last_window_closed(false).window(
        Window::new("Companion", move || {
            // App-wide (owned by an outside scope), as a menu-bar
            // companion's refresh timer is.
            run_in_scope(scope, || {
                interval(100, || TICKS.with(|t| t.set(t.get() + 1))).detach();
            });
            Text::new("companion").into()
        })
        .size(320.0, 200.0),
    )
}

/// The Appliance's shape: close the only window, keep running with timers
/// firing, then open a window again from a background thread.
#[test]
fn with_the_policy_off_the_app_runs_and_ticks_with_no_window_then_reopens_one() {
    let _serial = serial();
    TICKS.with(|t| t.set(0));
    let (scope, ()) = create_scope(|| ());
    let mut driver = start(zero_window_app(scope));
    let first = driver.window_hwnd(WindowId(1)).expect("window 1 is open");

    // The user closes it, through the real message.
    // SAFETY: posting to a live window of this thread.
    unsafe { PostMessageW(Some(first), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
    driver.pump(SETTLE);
    assert!(driver.windows().is_empty(), "{:?}", driver.windows());
    // SAFETY: plain query.
    assert!(
        !unsafe { IsWindow(Some(first)) }.as_bool(),
        "the HWND is gone"
    );
    assert!(!driver.is_stopped(), "zero windows is a running state");

    // The app-wide timer keeps firing.
    let before = TICKS.with(|t| t.get());
    assert!(
        pump_until(&mut driver, Duration::from_secs(3), |_| TICKS
            .with(|t| t.get())
            >= before + 3),
        "ticks with no window: {} -> {}",
        before,
        TICKS.with(|t| t.get())
    );
    assert!(!driver.is_stopped());

    // A background thread opens a window again.
    let handle = driver.core().handle();
    std::thread::spawn(move || {
        handle.run_on_ui(|| {
            open_window(Window::new("Back", || Text::new("back again").into()).size(300.0, 160.0));
        })
    })
    .join()
    .unwrap()
    .unwrap();
    assert!(
        pump_until(&mut driver, SETTLE * 4, |d| d.windows().len() == 1),
        "no window opened"
    );
    let window = driver.windows()[0];
    let hwnd = driver.window_hwnd(window).unwrap();
    // SAFETY: plain query.
    assert!(
        unsafe { IsWindowVisible(hwnd) }.as_bool(),
        "the new window is shown"
    );
    let label = nth(&driver, WidgetKind::Label, 0);
    assert_eq!(
        driver.snapshot(label).and_then(|s| s.text).as_deref(),
        Some("back again")
    );
    assert!(driver.take_error().is_none());
    drop(driver);
    dispose_scope(scope);
}

#[test]
fn with_the_policy_on_closing_the_last_window_stops_the_backend() {
    let _serial = serial();
    let mut driver = start(label_app());
    let hwnd = driver.window_hwnd(WindowId(1)).unwrap();
    // SAFETY: posting to a live window of this thread.
    unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
    driver.pump(SETTLE);
    assert!(driver.is_stopped(), "the core quit and the backend stopped");
    assert!(driver.take_error().is_none());
}

#[test]
fn a_window_opened_from_a_click_mounts_and_a_vetoed_close_keeps_it() {
    let _serial = serial();
    let app = App::new().window(
        Window::new("Opener", || {
            Column::new()
                .padding(12.0)
                .child(Button::new("Open").on_click(|| {
                    open_window(
                        Window::new("Sticky", || {
                            on_close_requested(|| CloseDecision::Cancel);
                            Text::new("sticky").into()
                        })
                        .size(260.0, 140.0),
                    );
                }))
                .into()
        })
        .size(300.0, 200.0),
    );
    let mut driver = start(app);
    let open = nth(&driver, WidgetKind::Button, 0);
    driver.perform(open, aluminium_core::inspect::NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(driver.windows().len(), 2, "{:?}", driver.windows());
    let sticky = *driver.windows().iter().max().unwrap();
    let hwnd = driver.window_hwnd(sticky).unwrap();
    // SAFETY: plain query.
    assert!(unsafe { IsWindowVisible(hwnd) }.as_bool());
    // SAFETY: posting to a live window of this thread.
    unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
    driver.pump(SETTLE);
    assert!(
        driver.window_hwnd(sticky).is_some(),
        "a close request answered with Cancel leaves the window open"
    );
    // SAFETY: plain query.
    assert!(unsafe { IsWindow(Some(hwnd)) }.as_bool());
    assert!(driver.take_error().is_none());
}

fn broadcast_hwnd(driver: &super::driver::Win32TestDriver) -> HWND {
    let hwnd = driver.session().shared.state.borrow().shell.broadcast_hwnd;
    assert!(!hwnd.0.is_null(), "the session has its broadcast window");
    hwnd
}

#[test]
fn a_logoff_request_closes_every_window_and_ends_the_loop() {
    let _serial = serial();
    let closed = Rc::new(RefCell::new(Vec::new()));
    let app = {
        let first = closed.clone();
        let second = closed.clone();
        App::new()
            .window(Window::new("One", move || {
                let closed = first.clone();
                on_cleanup(move || closed.borrow_mut().push(1));
                Text::new("one").into()
            }))
            .window(Window::new("Two", move || {
                let closed = second.clone();
                on_cleanup(move || closed.borrow_mut().push(2));
                Text::new("two").into()
            }))
    };
    let mut driver = start(app);
    let target = broadcast_hwnd(&driver);
    // SAFETY: sending to a live window of this thread.
    let agreed =
        unsafe { SendMessageW(target, WM_QUERYENDSESSION, Some(WPARAM(0)), Some(LPARAM(0))) };
    assert_eq!(agreed.0, 1, "the app agreed to end");
    assert_eq!(*closed.borrow(), vec![1, 2], "windows closed in id order");
    assert!(driver.is_stopped());
    assert!(driver.take_error().is_none());
}

#[test]
fn a_window_that_vetoes_its_close_refuses_the_logoff() {
    let _serial = serial();
    let app = App::new().window(Window::new("Unsaved", || {
        on_close_requested(|| CloseDecision::Cancel);
        Text::new("unsaved changes").into()
    }));
    let mut driver = start(app);
    let target = broadcast_hwnd(&driver);
    // SAFETY: sending to a live window of this thread.
    let agreed =
        unsafe { SendMessageW(target, WM_QUERYENDSESSION, Some(WPARAM(0)), Some(LPARAM(0))) };
    assert_eq!(agreed.0, 0, "a window is still open: the app refused");
    driver.pump(SETTLE);
    assert!(!driver.is_stopped());
    assert_eq!(driver.windows(), vec![WindowId(1)]);
    // The session ends anyway: the loop ends.
    // SAFETY: as above.
    unsafe { SendMessageW(target, WM_ENDSESSION, Some(WPARAM(1)), Some(LPARAM(0))) };
    assert!(driver.is_stopped());
}

#[test]
fn a_logoff_with_no_window_open_is_agreed_to() {
    let _serial = serial();
    TICKS.with(|t| t.set(0));
    let (scope, ()) = create_scope(|| ());
    let mut driver = start(zero_window_app(scope));
    let first = driver.window_hwnd(WindowId(1)).unwrap();
    // SAFETY: posting to a live window of this thread.
    unsafe { PostMessageW(Some(first), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
    driver.pump(SETTLE);
    assert!(driver.windows().is_empty());
    let target = broadcast_hwnd(&driver);
    // SAFETY: sending to a live window of this thread.
    let agreed =
        unsafe { SendMessageW(target, WM_QUERYENDSESSION, Some(WPARAM(0)), Some(LPARAM(0))) };
    assert_eq!(agreed.0, 1, "nothing refused");
    drop(driver);
    dispose_scope(scope);
}

// ---- Environment ---------------------------------------------------------------

fn environment_events(events: &[Event]) -> Vec<Environment> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::EnvironmentChanged(env) => Some(*env),
            _ => None,
        })
        .collect()
}

/// The session reports the system's environment once after the initial
/// batch when it is not the default (Windows always has an accent colour
/// in the registry once personalised), with the registry's accent.
#[test]
fn the_initial_environment_is_reported_when_it_is_not_the_default() {
    let _serial = serial();
    let mut driver =
        super::driver::Win32TestDriver::new(native(window(|| Text::new("Env").into()))).unwrap();
    driver.pump(SETTLE);
    let reported = environment_events(&driver.take_events());
    match super::palette::user_accent() {
        Some(accent) => {
            assert_eq!(reported.len(), 1, "{reported:?}");
            assert_eq!(reported[0].accent, Some(accent));
        }
        None => assert!(
            reported.iter().all(|e| *e != Environment::default()),
            "{reported:?}"
        ),
    }
}

/// A setting change broadcast re-reads the environment; the same
/// environment again is not reported; the core's view follows.
#[test]
fn a_setting_change_reports_a_different_environment_once() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let environment = use_environment();
        Text::dynamic(move || format!("scale {}", environment().text_scale)).into()
    }));
    let mut env = Environment::default();
    env.reduce_motion = true;
    env.increase_contrast = true;
    env.accent = Some(Rgba::rgb(10, 20, 30));
    env.text_scale = 1.5;
    driver.simulate_environment(Some(env));
    assert_eq!(environment_events(&driver.take_events()), vec![env]);
    driver.simulate_environment(Some(env));
    assert_eq!(environment_events(&driver.take_events()), vec![]);
    env.text_scale = 2.0;
    driver.simulate_environment(Some(env));
    assert_eq!(environment_events(&driver.take_events()), vec![env]);
    assert_eq!(label_text(&driver).as_deref(), Some("scale 2"));
}

/// A worker thread opens a window through `UiHandle::run_on_ui`: the
/// waker wakes the loop, and the new top-level window is created, shown
/// and mounted.
#[test]
fn a_window_opened_from_a_worker_thread_appears() {
    let _serial = serial();
    let mut driver = start(label_app());
    assert_eq!(driver.windows().len(), 1);
    let handle = driver.core().handle();
    std::thread::spawn(move || {
        handle.run_on_ui(|| {
            open_window(
                Window::new("From a worker", || Text::new("opened from a thread").into())
                    .size(300.0, 160.0),
            );
        })
    })
    .join()
    .unwrap()
    .expect("the core accepts work");
    assert!(
        pump_until(&mut driver, SETTLE * 4, |d| d.windows().len() == 2),
        "no second window"
    );
    let window = *driver.windows().last().unwrap();
    let hwnd = driver.window_hwnd(window).expect("a native window");
    // SAFETY: plain query.
    assert!(unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd) }.as_bool());
    let labels: Vec<_> = driver
        .widgets()
        .into_iter()
        .filter_map(|id| driver.snapshot(id).and_then(|s| s.text))
        .collect();
    assert!(
        labels.iter().any(|t| t == "opened from a thread"),
        "{labels:?}"
    );
}

/// One piece of work opens two windows, and each reports its size as it
/// shows: the second report is still queued while the first one's batch is
/// applied. The row step (WAVE6.md §2.1) waits until the queue is empty, so
/// it never runs with an event left in it.
#[test]
fn the_row_step_waits_for_an_empty_queue() {
    let _serial = serial();
    let mut driver = start(label_app());
    let shared = Rc::downgrade(&driver.session().shared);
    let queued: Rc<RefCell<Vec<usize>>> = Rc::default();
    let log = queued.clone();
    aluminium_core::rows::step::set_probe(Some(Box::new(move |_| {
        if let Some(shared) = shared.upgrade() {
            log.borrow_mut().push(shared.pending.borrow().len());
        }
    })));
    let handle = driver.core().handle();
    std::thread::spawn(move || {
        handle.run_on_ui(|| {
            for name in ["One", "Two"] {
                open_window(Window::new(name, || Text::new("hi").into()).size(300.0, 160.0));
            }
        })
    })
    .join()
    .unwrap()
    .expect("the core accepts work");
    let opened = pump_until(&mut driver, SETTLE * 4, |d| d.windows().len() == 3);
    driver.pump(SETTLE);
    aluminium_core::rows::step::set_probe(None);
    assert!(opened, "no new windows");
    let queued = queued.borrow();
    assert!(!queued.is_empty(), "the step never ran");
    assert!(queued.iter().all(|n| *n == 0), "events queued: {queued:?}");
}

// ---- Explicit quit ----------------------------------------------------------------

/// A background app (policy off) whose window may veto its close.
fn background_app(veto: bool, bar: bool) -> App {
    let mut app = App::new().quit_on_last_window_closed(false).window(
        Window::new("Companion", move || {
            if veto {
                on_close_requested(|| CloseDecision::Cancel);
            }
            Text::new("companion").into()
        })
        .size(260.0, 140.0),
    );
    if bar {
        app = app.menu_bar(|| {
            MenuBar::new().menu(Menu::new("File").item(MenuItem::role(MenuRole::Quit)))
        });
    }
    app
}

/// Ctrl-Q in a background app asks the core, and once every window has
/// closed the loop ends: explicit termination works whatever the
/// quit-on-last-window-closed policy says.
#[test]
fn ctrl_q_ends_a_background_app_once_its_windows_agree() {
    let _serial = serial();
    let mut driver = start(background_app(false, false));
    driver
        .key_press(WindowId(1), Key::Character('q'), Modifiers::CONTROL)
        .unwrap();
    driver.pump(SETTLE);
    assert!(driver.windows().is_empty());
    assert!(driver.is_stopped(), "an agreed Ctrl-Q left the app running");
}

/// The Quit role from the menu bar does the same.
#[test]
fn the_quit_role_ends_a_background_app() {
    let _serial = serial();
    let mut driver = start(background_app(false, true));
    driver
        .choose_menu_item(WindowId(1), &["File", "Quit"])
        .unwrap();
    driver.pump(SETTLE);
    assert!(driver.is_stopped(), "an agreed Quit left the app running");
}

/// A window that vetoes its close cancels the quit: the app and the window
/// keep running.
#[test]
fn a_vetoed_ctrl_q_keeps_a_background_app_running() {
    let _serial = serial();
    let mut driver = start(background_app(true, false));
    driver
        .key_press(WindowId(1), Key::Character('q'), Modifiers::CONTROL)
        .unwrap();
    driver.pump(SETTLE);
    assert!(!driver.is_stopped(), "a veto did not cancel the quit");
    assert_eq!(driver.windows(), vec![WindowId(1)]);
}

/// Closing the last window the ordinary way keeps a background app
/// running.
#[test]
fn closing_the_last_window_keeps_a_background_app_running() {
    let _serial = serial();
    let mut driver = start(background_app(false, false));
    let hwnd = driver.window_hwnd(WindowId(1)).unwrap();
    // SAFETY: posting to a live window of this thread.
    unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
    driver.pump(SETTLE);
    assert!(driver.windows().is_empty());
    assert!(!driver.is_stopped(), "closing the last window quit the app");
}

/// The minimum tracking size leaves the content its minimum height below
/// a menu bar: the bar's height is added to the frame.
#[test]
fn the_minimum_window_size_makes_room_for_a_menu_bar() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, MINMAXINFO, WM_GETMINMAXINFO};
    let _serial = serial();
    let min_track = |bar: bool| {
        let mut app = App::new().window(
            Window::new("Sized", || Text::new("sized").into())
                .size(300.0, 200.0)
                .min_size(200.0, 120.0),
        );
        if bar {
            app = app.menu_bar(|| {
                MenuBar::new().menu(Menu::new("File").item(MenuItem::role(MenuRole::Quit)))
            });
        }
        let driver = start(app);
        let hwnd = driver.window_hwnd(WindowId(1)).unwrap();
        let mut mmi = MINMAXINFO::default();
        // SAFETY: the window answers into the MINMAXINFO, alive for the call.
        unsafe {
            SendMessageW(
                hwnd,
                WM_GETMINMAXINFO,
                Some(WPARAM(0)),
                Some(LPARAM(&mut mmi as *mut _ as isize)),
            );
        }
        mmi.ptMinTrackSize
    };
    let plain = min_track(false);
    let with_bar = min_track(true);
    assert_eq!(with_bar.x, plain.x);
    assert!(
        with_bar.y > plain.y + 10,
        "no room for the bar: {} without, {} with",
        plain.y,
        with_bar.y
    );
}

/// A NavigationSplit unmounted by the app (swapped out of a `Dyn`) takes
/// its sidebar with it: every widget the sidebar had is destroyed natively
/// and gone from the backend (WS-11C2 saw a backend keep a destroyed one).
/// Collapsing at compact width only hides the sidebar, as in the reference.
#[test]
fn an_unmounted_navigation_split_leaves_no_sidebar_widget_behind() {
    use aluminium_core::components::shell::{
        NavigationSplit, Sidebar, SidebarItem, SidebarSection,
    };
    use aluminium_core::inspect::NativeAction;
    use aluminium_core::protocol::WidgetId;
    let _serial = serial();
    let selection = signal(Some("inbox"));
    let shown = signal(true);
    let driver = start(
        App::new().window(
            Window::new("Mail", move || {
                Column::new()
                    .child(Button::new("Close").on_click(move || shown.set(false)))
                    .child(Dyn::new(move || {
                        if shown.get() {
                            NavigationSplit::new(
                                move || {
                                    Sidebar::new(selection).section(
                                        SidebarSection::new("Mail")
                                            .item(SidebarItem::new("inbox", "Inbox"))
                                            .item(SidebarItem::new("sent", "Sent")),
                                    )
                                },
                                || Text::new("body"),
                            )
                            .into()
                        } else {
                            Text::new("elsewhere").into()
                        }
                    }))
                    .into()
            })
            .size(900.0, 500.0),
        ),
    );
    let mut driver = driver;
    let labelled = |driver: &super::driver::Win32TestDriver, text: &str| -> Vec<WidgetId> {
        driver
            .widgets()
            .into_iter()
            .filter(|id| {
                driver
                    .snapshot(*id)
                    .is_some_and(|s| s.text.as_deref() == Some(text))
            })
            .collect()
    };
    let sidebar = labelled(&driver, "Sent");
    assert!(!sidebar.is_empty(), "the sidebar shows at 900 points");
    let close = labelled(&driver, "Close")[0];
    driver.perform(close, NativeAction::Click);
    driver.pump(SETTLE);
    assert!(
        !labelled(&driver, "elsewhere").is_empty(),
        "the split is gone"
    );
    assert!(
        labelled(&driver, "Sent").is_empty(),
        "no sidebar label left"
    );
    let after = driver.widgets();
    for id in &sidebar {
        assert!(
            !after.contains(id),
            "{id} was destroyed but is still listed"
        );
        assert!(driver.hwnd(*id).is_none(), "{id} still has a window");
    }
    // Every widget the backend still lists is a live window.
    for id in after {
        let hwnd = driver.hwnd(id).expect("a window");
        // SAFETY: a plain query.
        assert!(
            unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(hwnd)) }.as_bool(),
            "{id} is listed without a live window"
        );
    }
}

/// A `Dyn` that rebuilds at a breakpoint as the window is resized (the
/// theme playground's preview, WS-11C4): after each resize the backend has
/// exactly the widgets the core has (the headless reference, resized the
/// same way), and no destroyed one.
#[test]
fn a_breakpoint_rebuild_on_resize_leaves_no_destroyed_widget() {
    use aluminium_core::protocol::WindowId;
    use aluminium_core::responsive::{use_breakpoint, Breakpoint};
    use std::collections::BTreeSet;
    let _serial = serial();
    let app = || {
        App::new().window(
            Window::new("Preview", || {
                let breakpoint = use_breakpoint();
                let wide = memo(move || breakpoint.get() == Breakpoint::Expanded);
                Scroll::new(Dyn::new(move || {
                    let part = |name: &str| {
                        Surface::new()
                            .padding(8.0)
                            .child(Scroll::new(Text::new(name.to_string())).height(60.0))
                    };
                    if wide.get() {
                        Row::new()
                            .gap(8.0)
                            .child(part("left"))
                            .child(part("right"))
                            .into()
                    } else {
                        Column::new()
                            .gap(8.0)
                            .child(part("top"))
                            .child(part("bottom"))
                            .into()
                    }
                }))
                .grow()
                .into()
            })
            .size(1100.0, 500.0),
        )
    };
    let mut driver = start(app());
    let mut shadow = aluminium_core::headless::HeadlessUi::with_capabilities(
        native(app()),
        driver.core().capabilities(),
    );
    let ids = |driver: &super::driver::Win32TestDriver| -> BTreeSet<u64> {
        driver.widgets().into_iter().map(|id| id.0).collect()
    };
    let check = |driver: &super::driver::Win32TestDriver,
                 shadow: &aluminium_core::headless::HeadlessUi,
                 at: &str| {
        let native = ids(driver);
        let reference: BTreeSet<u64> = shadow.widgets.keys().map(|id| id.0).collect();
        let extra: Vec<_> = native.difference(&reference).collect();
        let missing: Vec<_> = reference.difference(&native).collect();
        assert!(
            extra.is_empty() && missing.is_empty(),
            "{at}: the backend also has {extra:?} and lacks {missing:?} (window {:?})",
            driver
                .window_snapshot(WindowId(1))
                .map(|w| (w.width, w.height))
        );
    };
    check(&driver, &shadow, "at 1100");
    for width in [800.0, 1100.0, 640.0, 1200.0] {
        shadow.resize(WindowId(1), width, 500.0);
        driver.resize_window(WindowId(1), width, 500.0).unwrap();
        driver.pump(SETTLE);
        check(&driver, &shadow, &format!("at {width}"));
    }
}

/// WS-11C2's notes no-selection scene (#51): with `Auto` drawing themed
/// controls, as a user's app does (no native pin), choosing another folder
/// replaces the list's rows and swaps the focused editor (a themed title
/// field and a text area) for an empty state. After every step the backend
/// has exactly the widgets its own core has: none the core destroyed, none
/// it lacks.
#[test]
fn a_list_and_editor_rebuild_leaves_the_backend_with_the_cores_widgets() {
    use aluminium_core::inspect::NativeAction;
    use aluminium_core::protocol::WidgetId;
    use std::collections::BTreeSet;
    let _serial = serial();
    let folder = signal("Work");
    let selected = signal(Some(0usize));
    let app = App::new().window(
        Window::new("Notes", move || {
            let rows = move || -> Vec<&'static str> {
                match folder.get() {
                    "Work" => vec!["Design review", "Release notes", "Hiring loop"],
                    _ => vec!["Sourdough", "Weeknight dal"],
                }
            };
            Row::new()
                .gap(8.0)
                .child(
                    Column::new()
                        .gap(4.0)
                        .child(
                            Button::new("Recipes")
                                .a11y_label("Recipes")
                                .on_click(move || {
                                    batch(|| {
                                        folder.set("Recipes");
                                        selected.set(None);
                                    })
                                }),
                        )
                        .child(
                            Surface::new()
                                .a11y_label("Notes")
                                .child(
                                    Scroll::new(Dyn::new(move || {
                                        let mut list = Column::new();
                                        for title in rows() {
                                            list = list.child(
                                                Surface::new()
                                                    .padding(4.0)
                                                    .child(Text::new(title))
                                                    .child(Text::new(format!("{title}, a line"))),
                                            );
                                        }
                                        list.into()
                                    }))
                                    .height(200.0),
                                )
                                .child(Button::new("New Note")),
                        ),
                )
                .child(Dyn::new(move || match selected.get() {
                    Some(_) => Column::new()
                        .gap(4.0)
                        .child(Text::new("12 December 2026"))
                        .child(
                            TextInput::new()
                                .text(|| "Design review".to_string())
                                .a11y_label("Title"),
                        )
                        .child(
                            TextArea::new()
                                .text(|| "Agenda".to_string())
                                .a11y_label("Note")
                                .grow(),
                        )
                        .grow()
                        .into(),
                    None => Column::new()
                        .child(Text::new("No Note Selected"))
                        .child(Button::new("New Note"))
                        .into(),
                }))
                .into()
        })
        .size(800.0, 480.0),
    );
    // No `native` pin: the themed tier, as the visual captures run it.
    let mut driver = super::driver::Win32TestDriver::new(app).expect("start the Win32 backend");
    driver.pump(SETTLE);
    let check = |driver: &super::driver::Win32TestDriver, at: &str| {
        let backend: BTreeSet<u64> = driver.widgets().into_iter().map(|id| id.0).collect();
        let core: BTreeSet<u64> = driver
            .core()
            .document_order()
            .into_iter()
            .flat_map(|(_, ids)| ids)
            .map(|id| id.0)
            .collect();
        let extra: Vec<_> = backend.difference(&core).collect();
        let missing: Vec<_> = core.difference(&backend).collect();
        assert!(
            extra.is_empty() && missing.is_empty(),
            "{at}: the backend also has {extra:?} and lacks {missing:?}"
        );
    };
    check(&driver, "at start");
    let find = |driver: &super::driver::Win32TestDriver, label: &str| -> WidgetId {
        let st = driver.session().shared.state.borrow();
        let found = st
            .content
            .widgets
            .iter()
            .filter(|(_, w)| w.a11y.label == label)
            .map(|(id, _)| WidgetId(*id))
            .min();
        found.unwrap_or_else(|| panic!("no widget labelled {label:?}"))
    };
    // Focus in the title field, as a user editing the note has it.
    let title = find(&driver, "Title");
    driver.perform(title, NativeAction::Focus);
    driver.pump(SETTLE);
    check(&driver, "with the title focused");
    let recipes = find(&driver, "Recipes");
    driver.perform(recipes, NativeAction::Click);
    driver.pump(SETTLE);
    assert!(
        driver.widgets().into_iter().any(|id| driver
            .snapshot(id)
            .is_some_and(|s| s.text.as_deref() == Some("No Note Selected"))),
        "the click reached the app"
    );
    check(&driver, "after choosing Recipes");
}
