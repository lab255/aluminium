//! Timers keep ticking in AppKit's non-default run-loop modes.

use std::time::{Duration, Instant};

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::WidgetKind;
use aluminium_macos::MacosTestDriver;

use objc2_app_kit::{NSEventTrackingRunLoopMode, NSModalPanelRunLoopMode};
use objc2_foundation::{NSDate, NSRunLoop, NSString};

use super::common::{driver, only, wait_for};

pub const TESTS: &[(&str, fn())] = &[
    (
        "timer::a_timer_ticks_while_the_loop_runs_in_event_tracking_mode",
        a_timer_ticks_while_the_loop_runs_in_event_tracking_mode,
    ),
    (
        "timer::a_timer_ticks_while_the_loop_runs_in_modal_panel_mode",
        a_timer_ticks_while_the_loop_runs_in_modal_panel_mode,
    ),
    (
        "timer::the_driver_holds_the_cores_timers",
        the_driver_holds_the_cores_timers,
    ),
];

/// An app whose label counts the ticks of a 20ms interval.
fn ticker() -> App {
    App::new().window(
        Window::new("Ticks", || {
            let ticks = signal(0u32);
            let timer = interval(20, move || ticks.update(|t| *t += 1));
            on_cleanup(move || timer.cancel());
            Column::new()
                .padding(16.0)
                .child(Text::dynamic(move || format!("Ticks: {}", ticks.get())))
                .into()
        })
        .size(240.0, 80.0),
    )
}

fn ticks(driver: &MacosTestDriver) -> u32 {
    let label = only(driver, WidgetKind::Label);
    let text = driver
        .snapshot(label)
        .and_then(|s| s.text)
        .expect("label text");
    text.trim_start_matches("Ticks: ")
        .parse()
        .expect("tick count")
}

/// Run the main run loop in `mode` only, as AppKit does during live resize
/// and menu tracking (event tracking) or under a modal panel.
fn run_in_mode(mode: &NSString, duration: Duration) {
    let run_loop = NSRunLoop::currentRunLoop();
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        let until = NSDate::dateWithTimeIntervalSinceNow(0.05);
        // `runMode:beforeDate:` returns after one input source fires or at
        // the date; timers do not end it, so loop to the deadline.
        run_loop.runMode_beforeDate(mode, &until);
    }
}

fn assert_ticks_in(mode: &NSString) {
    let driver = driver(ticker());
    let before = ticks(&driver);
    run_in_mode(mode, Duration::from_millis(400));
    let after = ticks(&driver);
    assert!(
        after > before,
        "no tick while the loop ran only in {mode}: {before} -> {after}"
    );
}

fn a_timer_ticks_while_the_loop_runs_in_event_tracking_mode() {
    // SAFETY: an immutable NSString constant exported by AppKit.
    assert_ticks_in(unsafe { NSEventTrackingRunLoopMode });
}

fn a_timer_ticks_while_the_loop_runs_in_modal_panel_mode() {
    // SAFETY: an immutable NSString constant exported by AppKit.
    assert_ticks_in(unsafe { NSModalPanelRunLoopMode });
}

/// `MacosTestDriver::hold_timers`: no tick reaches the app while they are
/// held, and they tick again after.
fn the_driver_holds_the_cores_timers() {
    let mut driver = driver(ticker());
    wait_for(&mut driver, "a tick", |d| ticks(d) > 0);
    driver.hold_timers(true);
    let held = ticks(&driver);
    driver.run_for(Duration::from_millis(300));
    assert_eq!(ticks(&driver), held, "a held timer ticked");
    driver.hold_timers(false);
    wait_for(&mut driver, "a tick after the hold", |d| ticks(d) > held);
}
