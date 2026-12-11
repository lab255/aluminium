//! The `ALUMINIUM_SMOKE_MS` hook. This file holds a single test because it
//! sets a process-wide environment variable; each integration-test file is
//! its own process, so no other test can observe it.

mod common;
use common::*;

/// Two windows whose scopes reset their appearance override on cleanup,
/// which needs the window being closed to be the current window.
fn windows_with_cleanup() -> HeadlessUi {
    let content = || {
        on_cleanup(|| set_window_appearance(WindowAppearance::System));
        Text::new("a").into()
    };
    HeadlessUi::new(
        App::new()
            .window(Window::new("one", content).appearance(WindowAppearance::Dark))
            .window(Window::new("two", content)),
    )
}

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

    // Cleanup that targets its own window runs with that window current,
    // exactly as when the user closes it.
    let mut ui = windows_with_cleanup();
    ui.request_close(WindowId(1));
    assert_eq!(
        ui.windows[&WindowId(1)].appearance,
        WindowAppearance::System
    );
    let mut ui = windows_with_cleanup();
    ui.advance_timers(500);
    assert!(ui.is_quit());
    assert!(ui.windows.values().all(|w| !w.open));
    assert_eq!(
        ui.windows[&WindowId(1)].appearance,
        WindowAppearance::System
    );

    // Unparseable, zero and out-of-range values are ignored rather than
    // arming anything. 4294967296 is 2^32: a u32 cast would make it a zero
    // interval on Win32, so it must not reach a backend.
    let armed = |value: &str| {
        std::env::set_var(aluminium_core::runtime::SMOKE_ENV, value);
        let core = UiCore::new(App::new().window(Window::new("t", || Text::new("a").into())));
        core.init().into_iter().find_map(|m| match m {
            Mutation::StartTimer { ms, .. } => Some(ms),
            _ => None,
        })
    };
    for rejected in [
        "soon",
        "0",
        "-5",
        "2147483648",
        "4294967296",
        "18446744073709551616",
    ] {
        assert_eq!(armed(rejected), None, "{rejected} must not arm a timer");
    }
    assert_eq!(
        armed(" 2147483647 "),
        Some(aluminium_core::runtime::SMOKE_MAX_MS)
    );
    assert_eq!(armed("1"), Some(1));
    std::env::remove_var(aluminium_core::runtime::SMOKE_ENV);
}
