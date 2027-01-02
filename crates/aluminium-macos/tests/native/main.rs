//! Native AppKit tests.
//!
//! AppKit objects may only be used on the process main thread, and libtest
//! runs tests on worker threads, so this target sets `harness = false` and
//! runs its tests one after another from `main`. Each test builds a real
//! window through [`aluminium_macos::MacosTestDriver`] and reads native state
//! back from AppKit.
//!
//! `cargo test -p aluminium-macos --test native [FILTER...]` runs the tests
//! whose names contain any filter; `--list` lists them, and `--exact` and
//! `--skip NAME` do as with libtest. On other platforms the target is empty.
//!
//! A test that is still running after five minutes is stuck: the run prints
//! the process's stacks and ends (`ALUMINIUM_TEST_STUCK_SECS` changes the
//! limit). A run that takes 4 GB of memory ends the same way, before the
//! machine runs out (`ALUMINIUM_TEST_MEMORY_MB`).

#[cfg(target_os = "macos")]
mod macos {
    mod a11y;
    mod alert_behavior;
    mod alert_suppression;
    mod animation;
    mod announce;
    mod app_menu;
    mod appearance;
    mod assist;
    mod behind;
    mod behind_again;
    mod cell_grid;
    mod chrome;
    mod colors;
    mod common;
    mod conformance;
    mod context_menu;
    mod date_picker;
    mod dialog_focus;
    mod dialogs;
    mod focus;
    mod fonts;
    mod hooks;
    mod hover;
    mod legacy;
    mod lifecycle;
    mod log_view;
    mod measure;
    mod memory;
    mod menu;
    mod menu_choice;
    mod metrics;
    mod order;
    mod pickers;
    mod pointer;
    mod popover;
    mod primitives;
    mod props;
    #[path = "../../../../aluminium-core/tests/common/ring_pages.rs"]
    mod ring_pages;
    // (A menu is over when what opened it returns: `rings.rs` has its own.)
    #[allow(dead_code)]
    #[path = "../../../../aluminium-core/tests/common/ring_rule.rs"]
    mod ring_rule;
    mod rings;
    mod screenshots;
    mod sidebar;
    #[path = "../../../../aluminium-core/tests/common/split_toolbar.rs"]
    mod split_toolbar;
    mod status_item;
    mod status_popover;
    mod surface;
    mod table;
    mod text;
    mod themed;
    mod threading;
    mod timer;
    mod typed_overrides;
    mod web_view;
    mod window;
    mod window_controls;

    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    type Test = (&'static str, fn());

    /// Far longer than any test takes, also on a busy machine: a test that
    /// is still running after so many seconds is stuck.
    const STUCK: u64 = 300;

    /// Far more than the whole suite takes (under 1 GB): a run that has this
    /// much, in MB, is running away, and would soon take all there is.
    const RUNAWAY_MB: u64 = 4096;

    /// Ends a run whose test is stuck, or takes far too much memory, and
    /// says where. A test's own time limits need the main thread back from
    /// AppKit, so a call that never returns would otherwise hold the run
    /// until something else stops it, with nothing in the log.
    struct Watchdog(Arc<Mutex<Option<(&'static str, Instant)>>>);

    impl Watchdog {
        fn new() -> Self {
            let current = Arc::new(Mutex::new(None::<(&'static str, Instant)>));
            let watched = current.clone();
            std::thread::spawn(move || loop {
                // Often: a runaway can take gigabytes in a second.
                std::thread::sleep(Duration::from_millis(100));
                // Kept until the run has ended: the main thread waits for it
                // between tests, so a test that finishes while the stacks
                // are read does not let the run end well.
                let test = watched.lock().unwrap();
                let name = test.map_or("(none)", |(name, _)| name);
                let memory = common::footprint() >> 20;
                let time = test.map_or(Duration::ZERO, |(_, since)| since.elapsed());
                let wrong = if memory >= setting("ALUMINIUM_TEST_MEMORY_MB", RUNAWAY_MB) {
                    Some(format!("takes {memory} MB of memory"))
                } else if time >= Duration::from_secs(setting("ALUMINIUM_TEST_STUCK_SECS", STUCK)) {
                    Some(format!("STUCK for {time:?}"))
                } else {
                    None
                };
                if let Some(wrong) = wrong {
                    println!("test {name} ... {wrong}, the process:");
                    let _ = std::process::Command::new("/usr/bin/sample")
                        .args([&std::process::id().to_string(), "1", "-file", "/dev/stdout"])
                        .status();
                    std::process::exit(101);
                }
            });
            Self(current)
        }

        fn watch(&self, test: Option<&'static str>) {
            *self.0.lock().unwrap() = test.map(|name| (name, Instant::now()));
        }
    }

    /// The number in an environment variable (for a debugger, or to try the
    /// watchdog), or `default`.
    fn setting(name: &str, default: u64) -> u64 {
        std::env::var(name)
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(default)
    }

    fn tests() -> Vec<Test> {
        let mut tests = Vec::new();
        tests.extend_from_slice(a11y::TESTS);
        tests.extend_from_slice(alert_behavior::TESTS);
        tests.extend_from_slice(alert_suppression::TESTS);
        tests.extend_from_slice(animation::TESTS);
        tests.extend_from_slice(app_menu::TESTS);
        tests.extend_from_slice(appearance::TESTS);
        tests.extend_from_slice(cell_grid::TESTS);
        tests.extend_from_slice(chrome::TESTS);
        tests.extend_from_slice(colors::TESTS);
        tests.extend_from_slice(conformance::TESTS);
        tests.extend_from_slice(context_menu::TESTS);
        tests.extend_from_slice(date_picker::TESTS);
        tests.extend_from_slice(dialogs::TESTS);
        tests.extend_from_slice(assist::TESTS);
        tests.extend_from_slice(behind::TESTS);
        tests.extend_from_slice(behind_again::TESTS);
        tests.extend_from_slice(dialog_focus::TESTS);
        tests.extend_from_slice(focus::TESTS);
        tests.extend_from_slice(fonts::TESTS);
        tests.extend_from_slice(hooks::TESTS);
        tests.extend_from_slice(hover::TESTS);
        tests.extend_from_slice(legacy::TESTS);
        tests.extend_from_slice(log_view::TESTS);
        tests.extend_from_slice(announce::TESTS);
        tests.extend_from_slice(menu::TESTS);
        tests.extend_from_slice(measure::TESTS);
        if memory::wanted() {
            tests.extend_from_slice(memory::TESTS);
        }
        tests.extend_from_slice(metrics::TESTS);
        tests.extend_from_slice(order::TESTS);
        tests.extend_from_slice(pickers::TESTS);
        tests.extend_from_slice(pointer::TESTS);
        tests.extend_from_slice(popover::TESTS);
        tests.extend_from_slice(primitives::TESTS);
        tests.extend_from_slice(props::TESTS);
        tests.extend_from_slice(rings::TESTS);
        tests.extend_from_slice(sidebar::TESTS);
        tests.extend_from_slice(menu_choice::TESTS);
        tests.extend_from_slice(status_item::TESTS);
        tests.extend_from_slice(status_popover::TESTS);
        tests.extend_from_slice(surface::TESTS);
        tests.extend_from_slice(table::TESTS);
        tests.extend_from_slice(text::TESTS);
        tests.extend_from_slice(themed::TESTS);
        tests.extend_from_slice(threading::TESTS);
        tests.extend_from_slice(timer::TESTS);
        tests.extend_from_slice(typed_overrides::TESTS);
        tests.extend_from_slice(web_view::TESTS);
        tests.extend_from_slice(window::TESTS);
        tests.extend_from_slice(window_controls::TESTS);
        // Last: it runs the real event loop to completion.
        tests.extend_from_slice(lifecycle::TESTS);
        tests
    }

    pub fn run() -> i32 {
        let watchdog = Watchdog::new();
        // A scenario that must own the whole process (it runs
        // `-[NSApplication run]`); a test spawns this binary to run it.
        if let Ok(name) = std::env::var(lifecycle::SCENARIO_VAR) {
            return lifecycle::run_scenario(&name);
        }
        // The smoke hook would close the windows under the tests' feet; the
        // tests that want it set it themselves.
        std::env::remove_var("ALUMINIUM_SMOKE_MS");

        let args: Vec<String> = std::env::args().skip(1).collect();
        let tests = tests();
        if args.iter().any(|a| a == "--list") {
            for (name, _) in &tests {
                println!("{name}: test");
            }
            return 0;
        }
        // As with libtest: `--exact` takes whole names, `--skip NAME` leaves out.
        let exact = args.iter().any(|a| a == "--exact");
        let (mut filters, mut skips) = (Vec::new(), Vec::new());
        let mut words = args.iter().map(String::as_str);
        while let Some(word) = words.next() {
            match word {
                "--skip" => skips.push(words.next().expect("--skip takes a name")),
                _ if word.starts_with('-') => {}
                _ => filters.push(word),
            }
        }
        let named = |name: &str, by: &[&str]| {
            by.iter()
                .any(|f| if exact { name == *f } else { name.contains(f) })
        };
        let selected: Vec<&Test> = tests
            .iter()
            .filter(|(name, _)| filters.is_empty() || named(name, &filters))
            .filter(|(name, _)| !named(name, &skips))
            .collect();

        println!("\nrunning {} native tests", selected.len());
        let mut failed = Vec::new();
        let mut leftovers = common::Leftovers::default();
        for (name, test) in &selected {
            watchdog.watch(Some(name));
            // What AppKit autoreleased in it, whole windows among it, goes with
            // it, as at the end of an event in an app.
            let passed =
                objc2::rc::autoreleasepool(|_| catch_unwind(AssertUnwindSafe(test)).is_ok());
            watchdog.watch(None);
            // Its driver is gone, and so must everything it put on screen
            // be: the next tests ask AppKit for this app's windows.
            common::wait_for_closing_animations(Duration::from_secs(5));
            let left = leftovers.new_ones();
            if !left.is_empty() {
                println!("test {name} left windows on screen: {left:?}");
            }
            if passed && left.is_empty() {
                println!("test {name} ... ok");
            } else {
                println!("test {name} ... FAILED");
                failed.push(*name);
            }
        }
        watchdog.watch(None);
        let passed = selected.len() - failed.len();
        if failed.is_empty() {
            println!("\ntest result: ok. {passed} passed; 0 failed\n");
            0
        } else {
            println!("\nfailures:");
            for name in &failed {
                println!("    {name}");
            }
            println!(
                "\ntest result: FAILED. {passed} passed; {} failed\n",
                failed.len()
            );
            1
        }
    }
}

fn main() {
    #[cfg(target_os = "macos")]
    std::process::exit(macos::run());
}
