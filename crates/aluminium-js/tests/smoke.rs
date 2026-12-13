//! The `ALUMINIUM_SMOKE_MS` hook on a script app, whose windows an ops
//! client opened (`Op::OpenWindow`) rather than the Rust builders. This
//! file holds a single test because it sets a process-wide environment
//! variable; each integration-test file is its own process.

use aluminium_js::load_app;
use std::path::Path;

#[test]
fn the_smoke_timer_closes_a_script_apps_windows_and_quits() {
    std::env::set_var("ALUMINIUM_SMOKE_MS", "500");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/counter.ts");
    let script = load_app(&path).expect("counter.ts loads");
    let mut ui = script.app.headless();
    std::env::remove_var("ALUMINIUM_SMOKE_MS");
    assert!(ui.windows.values().all(|w| w.open));
    ui.advance_timers(499);
    assert!(!ui.is_quit());
    ui.advance_timers(1);
    assert!(ui.is_quit(), "the smoke tick ends the app");
    assert!(ui.windows.values().all(|w| !w.open), "every window closed");
    assert!(ui.widgets.is_empty(), "every widget is destroyed");
    assert!(script.errors.is_empty(), "{:?}", script.errors.messages());
}
