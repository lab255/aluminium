//! WS-1 Phase D2: the app lifecycle. `App::on_start` runs once with the
//! core current, before (or without) any window, and `ui_handle()` works
//! inside the menu-bar and status-item builders, so a windowless menu-bar
//! app reaches the core without a `RefCell` slot.

use aluminium_core::headless::HeadlessUi;
use aluminium_core::prelude::*;
use aluminium_core::{ActivationPolicy, StatusItem, UiHandle};
use std::cell::RefCell;
use std::rc::Rc;

/// Run `work` on another thread and wait for it, then drain what it
/// posted, as a backend's waker would.
fn on_another_thread(ui: &mut HeadlessUi, work: impl FnOnce() + Send + 'static) {
    std::thread::spawn(work).join().expect("worker thread");
    ui.flush();
}

fn title(ui: &HeadlessUi) -> String {
    let items: Vec<_> = ui.chrome.status_items.values().collect();
    assert_eq!(items.len(), 1, "one status item");
    items[0].title.clone()
}

#[test]
fn a_windowless_app_gets_a_ui_handle_in_on_start_and_a_thread_posts_through_it() {
    let status = signal(String::from("starting"));
    let handle: Rc<RefCell<Option<UiHandle>>> = Rc::default();
    let slot = handle.clone();
    let mut ui = HeadlessUi::new(
        App::new()
            .quit_on_last_window_closed(false)
            .status_item(move || StatusItem::new(status.get()))
            .on_start(move |cx| {
                assert!(
                    aluminium_core::runtime::WindowHandle::current().is_none(),
                    "no window is current in on_start"
                );
                assert!(ui_handle().is_some(), "the core is current in on_start");
                // Kept only so the test can post later; the app needs none.
                *slot.borrow_mut() = Some(cx.ui_handle());
            }),
    );
    assert!(ui.windows.is_empty(), "no window was ever created");
    assert!(!ui.is_quit(), "a windowless app keeps running");
    assert_eq!(title(&ui), "starting");

    let handle = handle.borrow().clone().expect("on_start ran during init");
    let setter = handle.setter(&status);
    on_another_thread(&mut ui, move || {
        setter.set("posted".into());
        handle
            .run_on_ui(|| {
                // Runs on the UI thread, with the core current.
                assert!(ui_handle().is_some());
            })
            .expect("the app is running");
    });
    assert_eq!(title(&ui), "posted", "the setter's write reached the item");
}

#[test]
fn a_handler_posted_from_on_start_runs_on_the_ui_thread() {
    let count = signal(0);
    let ui_thread = std::thread::current().id();
    let worker: Rc<RefCell<Option<std::thread::JoinHandle<()>>>> = Rc::default();
    let slot = worker.clone();
    let mut ui = HeadlessUi::new(
        App::new()
            .quit_on_last_window_closed(false)
            .status_item(move || StatusItem::new(format!("count {}", count.get())))
            .on_start(move |cx| {
                let handle = cx.ui_handle();
                let set_count = handle.setter(&count);
                // The background thread is started here, from the hook.
                *slot.borrow_mut() = Some(std::thread::spawn(move || {
                    for n in 1..=3 {
                        set_count.set(n);
                    }
                    handle
                        .run_on_ui(move || {
                            assert_eq!(std::thread::current().id(), ui_thread);
                        })
                        .expect("running");
                }));
            }),
    );
    worker
        .borrow_mut()
        .take()
        .expect("started in on_start")
        .join()
        .unwrap();
    ui.flush();
    assert_eq!(title(&ui), "count 3");
}

#[test]
fn ui_handle_works_in_the_menu_bar_builder_at_startup_and_on_rebuilds() {
    let label = signal(String::from("Sync"));
    let synced = signal(false);
    let builds = Rc::new(RefCell::new(Vec::<bool>::new()));
    let taken: Rc<RefCell<Option<UiHandle>>> = Rc::default();
    let (b, t) = (builds.clone(), taken.clone());
    let mut ui = HeadlessUi::new(App::new().quit_on_last_window_closed(false).menu_bar(
        move || {
            let handle = ui_handle();
            b.borrow_mut().push(handle.is_some());
            if t.borrow().is_none() {
                *t.borrow_mut() = handle;
            }
            MenuBar::new().menu(Menu::new("File").item(MenuItem::new(label.get(), || {})))
        },
    ));
    assert_eq!(
        *builds.borrow(),
        [true],
        "built once at startup, core current"
    );
    // A rebuild caused outside any core entry point (a test, or an app
    // callback) still sees the core.
    label.set("Sync Now".into());
    ui.flush();
    assert_eq!(*builds.borrow(), [true, true]);
    assert!(ui.menu_item(&["File", "Sync Now"]).is_some());

    // The handle taken in the builder works from another thread.
    let handle = taken.borrow().clone().expect("taken at startup");
    let set_synced = handle.setter(&synced);
    on_another_thread(&mut ui, move || set_synced.set(true));
    assert!(synced.get_untracked());
}

#[test]
fn ui_handle_works_in_a_status_item_builder() {
    let polls = signal(0);
    let builds = Rc::new(RefCell::new(Vec::<bool>::new()));
    let b = builds.clone();
    let mut ui = HeadlessUi::new(App::new().quit_on_last_window_closed(false).status_item(
        move || {
            let handle = ui_handle();
            b.borrow_mut().push(handle.is_some());
            StatusItem::new(format!("polls {}", polls.get()))
        },
    ));
    polls.set(1);
    ui.flush();
    assert_eq!(*builds.borrow(), [true, true]);
    assert_eq!(title(&ui), "polls 1");
}

#[test]
fn on_start_runs_once_before_the_windows_in_the_order_added() {
    let order = Rc::new(RefCell::new(Vec::<String>::new()));
    let (o1, o2, o3) = (order.clone(), order.clone(), order.clone());
    let greeting = signal(String::new());
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("Main", move || {
                o3.borrow_mut().push("window".into());
                Text::dynamic(move || greeting.get()).into()
            }))
            .on_start(move |_| {
                o1.borrow_mut().push("first".into());
                greeting.set("set in on_start".into());
            })
            .on_start(move |_| o2.borrow_mut().push("second".into())),
    );
    assert_eq!(*order.borrow(), ["first", "second", "window"]);
    assert!(ui.has_text("set in on_start"), "the window saw it at build");
    // Later batches do not run the hooks again.
    greeting.set("later".into());
    ui.flush();
    assert_eq!(order.borrow().len(), 3);
}

#[test]
fn on_start_can_open_a_window_and_its_effects_live_as_long_as_the_app() {
    let ticks = signal(0);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let s = seen.clone();
    let mut ui = HeadlessUi::new(App::new().quit_on_last_window_closed(false).on_start(
        move |cx| {
            // An effect created here belongs to the app, not to a window.
            effect(move || s.borrow_mut().push(ticks.get()));
            cx.open_window(Window::new("Opened at start", || Text::new("hello").into()));
        },
    ));
    assert_eq!(ui.windows.len(), 1);
    assert!(ui.has_text("hello"));
    let window = *ui.windows.keys().next().unwrap();
    ui.request_close(window);
    assert!(ui.windows.values().all(|w| !w.open), "closed");
    ticks.set(1);
    ui.flush();
    assert_eq!(*seen.borrow(), [0, 1], "the effect outlives the window");
}

/// Appliance's pattern, example-sized: an accessory menu-bar app with a
/// status item and no window, a background poller that reports through a
/// `UiHandle` taken in `on_start`, and a Quit item. No `RefCell` slot.
#[test]
fn a_menu_bar_app_with_a_background_poller_needs_no_handle_slot() {
    #[derive(Clone, PartialEq, Debug)]
    enum Health {
        Unknown,
        Up(u32),
        Down,
    }
    let health = signal(Health::Unknown);
    let poller: Rc<RefCell<Option<std::thread::JoinHandle<()>>>> = Rc::default();
    let p = poller.clone();
    let app = App::new()
        .activation_policy(ActivationPolicy::Accessory)
        .quit_on_last_window_closed(false)
        .status_item(move || {
            let title = match health.get() {
                Health::Unknown => "Appliance …".to_string(),
                Health::Up(n) => format!("Appliance ✓ {n}"),
                Health::Down => "Appliance ✗".to_string(),
            };
            StatusItem::new(title).menu(
                Menu::new("")
                    .item(MenuItem::new("Refresh", || {}))
                    .separator()
                    .item(MenuItem::role(MenuRole::Quit)),
            )
        })
        .on_start(move |cx| {
            let report = cx.ui_handle().setter(&health);
            *p.borrow_mut() = Some(std::thread::spawn(move || {
                for n in 1..=5 {
                    report.set(Health::Up(n));
                }
                report.set(Health::Down);
            }));
        });
    let mut ui = HeadlessUi::new(app);
    assert_eq!(ui.chrome.activation_policy, ActivationPolicy::Accessory);
    assert!(ui.windows.is_empty());
    poller.borrow_mut().take().unwrap().join().unwrap();
    ui.flush();
    assert_eq!(title(&ui), "Appliance ✗");
    let (id, _) = ui.status_item("Appliance ✗").unwrap();
    ui.choose_status_menu_item(id, &["Quit"]).unwrap();
    assert!(
        ui.is_quit(),
        "the tray's Quit item quits the windowless app"
    );
}

// ---- exact idle (WS-1D2 task 4) ---------------------------------------------

use std::time::Duration;

/// A timer that, 250 ms in, posts work through a `UiHandle` and stops:
/// the app is idle exactly when that work has run, at 250 ms of clock.
#[test]
fn run_until_idle_ends_exactly_when_no_post_or_timer_remains() {
    let shown = signal(String::from("waiting"));
    let mut ui = HeadlessUi::new(App::new().window(Window::new("Idle", move || {
        let handle = ui_handle().expect("core current");
        let timer: Rc<RefCell<Option<aluminium_core::IntervalHandle>>> = Rc::default();
        let slot = timer.clone();
        *timer.borrow_mut() = Some(interval(250, move || {
            // The post is delayed by the timer, and runs after this tick.
            let setter = handle.setter(&shown);
            handle
                .run_on_ui(move || setter.set("posted".into()))
                .unwrap();
            if let Some(t) = slot.borrow_mut().take() {
                t.cancel();
            }
        }));
        Text::dynamic(move || shown.get()).into()
    })));
    assert!(ui.has_timers(), "the timer is running");
    assert!(!ui.has_posted_work());
    assert_eq!(ui.next_timer_due(), Some(250));
    let elapsed = ui.run_until_idle(Duration::from_secs(10)).unwrap();
    assert_eq!(
        elapsed,
        Duration::from_millis(250),
        "exactly the timer's delay"
    );
    assert!(ui.has_text("posted"), "the delayed post ran");
    assert!(!ui.has_timers() && !ui.has_posted_work());
    // Idle stays idle: no time passes.
    assert_eq!(ui.run_until_idle(Duration::ZERO).unwrap(), Duration::ZERO);
}

#[test]
fn run_until_idle_drains_posted_work_and_fails_on_a_timer_that_never_stops() {
    let ticks = signal(0u32);
    let handle: Rc<RefCell<Option<UiHandle>>> = Rc::default();
    let slot = handle.clone();
    let mut ui = HeadlessUi::new(
        App::new()
            .on_start(move |cx| *slot.borrow_mut() = Some(cx.ui_handle()))
            .window(Window::new("Clock", move || {
                interval(1000, move || ticks.update(|t| *t += 1)).detach();
                Text::dynamic(move || format!("{}", ticks.get())).into()
            })),
    );
    let handle = handle.borrow().clone().unwrap();
    let setter = handle.setter(&ticks);
    std::thread::spawn(move || setter.set(100)).join().unwrap();
    assert!(ui.has_posted_work(), "posted, not yet run");
    let error = ui.run_until_idle(Duration::from_millis(3500)).unwrap_err();
    assert!(error.contains("still running"), "{error}");
    assert_eq!(ticks.get_untracked(), 103, "the post ran, then three ticks");
}

/// A signal written on the UI thread outside any event leaves mutations
/// pending with nothing posted. Idle means a flush has nothing to send,
/// so `run_until_idle` applies them rather than returning with the old
/// text on screen.
#[test]
fn run_until_idle_flushes_signal_writes_made_outside_an_event() {
    let shown = signal(String::from("before"));
    let mut ui = HeadlessUi::new(App::new().window(Window::new("Idle", move || {
        Text::dynamic(move || shown.get()).into()
    })));
    shown.set("after".into());
    assert!(!ui.has_posted_work(), "nothing is posted");
    assert_eq!(ui.run_until_idle(Duration::ZERO).unwrap(), Duration::ZERO);
    assert!(ui.has_text("after"), "{:?}", ui.texts());
}

/// A budget shorter than the next timer is spent, not discarded: a later
/// call carries on, so repeated short calls make progress.
#[test]
fn run_until_idle_spends_a_short_budget_so_the_next_call_continues() {
    let ticks = signal(0u32);
    let mut ui = HeadlessUi::new(App::new().window(Window::new("Clock", move || {
        let timer: Rc<RefCell<Option<aluminium_core::IntervalHandle>>> = Rc::default();
        let slot = timer.clone();
        *timer.borrow_mut() = Some(interval(100, move || {
            ticks.update(|t| *t += 1);
            if let Some(t) = slot.borrow_mut().take() {
                t.cancel();
            }
        }));
        Text::dynamic(move || format!("{}", ticks.get())).into()
    })));
    let error = ui.run_until_idle(Duration::from_millis(75)).unwrap_err();
    assert!(error.contains("still running"), "{error}");
    assert_eq!(ui.next_timer_due(), Some(25), "75 ms of the 100 were spent");
    assert_eq!(
        ui.run_until_idle(Duration::from_millis(75)).unwrap(),
        Duration::from_millis(25)
    );
    assert_eq!(ticks.get_untracked(), 1);
}

/// A repeating timer whose period is `u64::MAX` ms, under an unbounded
/// budget, reports that it never stops instead of overflowing the clock.
#[test]
fn run_until_idle_does_not_overflow_on_a_maximal_timer() {
    let mut ui = HeadlessUi::new(App::new().window(Window::new("Forever", move || {
        interval(u64::MAX, || {}).detach();
        Text::new("x").into()
    })));
    let error = ui.run_until_idle(Duration::MAX).unwrap_err();
    assert!(error.contains("still running"), "{error}");
}

/// Advancing a timer with a period near `u64::MAX` by a jump that, added
/// to what it has already run, passes `u64::MAX`, does not overflow the
/// clock: 1 ms, then `u64::MAX` ms, fires it exactly once.
#[test]
fn advancing_a_maximal_timer_past_u64_max_does_not_overflow() {
    let ticks = signal(0u32);
    let mut ui = HeadlessUi::new(App::new().window(Window::new("Forever", move || {
        interval(u64::MAX, move || ticks.update(|t| *t += 1)).detach();
        Text::new("x").into()
    })));
    ui.advance_timers(1);
    ui.advance_timers(u64::MAX);
    assert_eq!(ticks.get_untracked(), 1);
    assert_eq!(ui.next_timer_due(), Some(u64::MAX - 1));
}
