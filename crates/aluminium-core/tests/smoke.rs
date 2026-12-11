//! The `ALUMINIUM_SMOKE_MS` hook. This file holds a single test because it
//! sets a process-wide environment variable; each integration-test file is
//! its own process, so no other test can observe it.

mod common;
use common::*;

fn two_windows() -> HeadlessUi {
    HeadlessUi::new(
        App::new()
            .window(Window::new("one", || Text::new("a").into()))
            .window(Window::new("two", || Button::new("b").into())),
    )
}

#[test]
fn smoke_timer_closes_every_window_and_quits() {
    // Without the variable, init arms no timer and nothing ever quits.
    std::env::remove_var(aluminium_core::runtime::SMOKE_ENV);
    let core = UiCore::new(App::new().window(Window::new("t", || Text::new("a").into())));
    assert!(!core
        .init()
        .iter()
        .any(|m| matches!(m, Mutation::StartTimer { .. })));
    let mut ui = two_windows();
    ui.advance_timers(60_000);
    assert!(!ui.is_quit());

    std::env::set_var(aluminium_core::runtime::SMOKE_ENV, "500");
    let core = UiCore::new(App::new().window(Window::new("t", || Text::new("a").into())));
    assert!(core
        .init()
        .iter()
        .any(|m| matches!(m, Mutation::StartTimer { ms: 500, .. })));

    let mut ui = two_windows();
    ui.advance_timers(499);
    assert!(!ui.is_quit());
    assert!(ui.windows.values().all(|w| w.open));
    ui.advance_timers(1);
    assert!(ui.is_quit());
    assert!(ui.windows.values().all(|w| !w.open));
    assert!(ui.widgets.is_empty(), "every widget is destroyed");

    // An unparseable value is ignored rather than arming anything.
    std::env::set_var(aluminium_core::runtime::SMOKE_ENV, "soon");
    let core = UiCore::new(App::new().window(Window::new("t", || Text::new("a").into())));
    assert!(!core
        .init()
        .iter()
        .any(|m| matches!(m, Mutation::StartTimer { .. })));
    std::env::remove_var(aluminium_core::runtime::SMOKE_ENV);
}
