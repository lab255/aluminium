//! Native conformance: every scenario in `aluminium_testkit::conformance`
//! against this platform's backend, through its test driver, compared with
//! the headless reference after every step.
//!
//! AppKit and GTK must run on the process main thread, which libtest's
//! workers are not, so this target has its own harness (`harness = false`)
//! and runs the scenarios one after another from `main`.
//!
//! `ALUMINIUM_CONFORMANCE` picks the target:
//!
//! * `native`: the platform backend. A scenario listed in
//!   `tests/conformance/expected-fail/<platform>.txt` must fail (it is
//!   reported as an expected failure, with its reason); one that passes
//!   fails the run, as does any unlisted failure or a stale entry. Failing
//!   to start natively (no display, no backend) is an error.
//! * `headless`: the loopback `HeadlessDriver`, through the same runner and
//!   comparison. Every scenario must pass; the lists do not apply.
//! * unset: `native` where a display is available (always on macOS and
//!   Windows; on Linux when `DISPLAY` or `WAYLAND_DISPLAY` is set),
//!   otherwise `headless`, saying so.
//!
//! Each scenario runs in a child process of this binary, so a panic (which
//! can leave the core's reactive runtime unusable for whatever runs next
//! on the thread), a crash or a hang (killed after `SCENARIO_TIMEOUT`)
//! fails that scenario only.
//!
//! Arguments are substring filters on scenario names; `--list` lists them.
//! The expected-failure lists are checked for stale names whatever the
//! filter.

use aluminium_testkit::conformance::{self, Outcome};
use aluminium_testkit::{run, DriverTarget, HeadlessDriver, Scenario};
use std::cell::RefCell;
use std::io::{Read, Write as _};
use std::panic::{self, AssertUnwindSafe};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A scenario that runs longer than this has hung: its process is killed
/// and the scenario fails.
const SCENARIO_TIMEOUT: Duration = Duration::from_secs(90);

/// The wall-clock budget for the native loop to go idle after each action.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
const NATIVE_SETTLE: Duration = Duration::from_millis(250);

thread_local! {
    /// The last panic's message and location, captured by the hook.
    static PANIC: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn main() {
    std::process::exit(run_all());
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Native,
    Headless,
}

fn display_available() -> bool {
    if cfg!(target_os = "linux") {
        ["DISPLAY", "WAYLAND_DISPLAY"]
            .iter()
            .any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()))
    } else {
        aluminium_testkit::native::AVAILABLE
    }
}

fn mode() -> Result<Mode, String> {
    match std::env::var("ALUMINIUM_CONFORMANCE").as_deref() {
        Ok("native") => {
            if !aluminium_testkit::native::AVAILABLE {
                Err("ALUMINIUM_CONFORMANCE=native, but this platform has no backend".into())
            } else if !display_available() {
                Err("ALUMINIUM_CONFORMANCE=native, but no display is available \
                     (set DISPLAY, e.g. under xvfb-run)"
                    .into())
            } else {
                Ok(Mode::Native)
            }
        }
        Ok("headless") => Ok(Mode::Headless),
        Ok(other) => Err(format!(
            "ALUMINIUM_CONFORMANCE={other:?}: expected `native` or `headless`"
        )),
        Err(_) if aluminium_testkit::native::AVAILABLE && display_available() => Ok(Mode::Native),
        Err(_) => {
            println!(
                "note: no display, so conformance runs against the headless loopback driver; \
                 set ALUMINIUM_CONFORMANCE=native to require the platform backend"
            );
            Ok(Mode::Headless)
        }
    }
}

/// Set in a child process: the one scenario it runs.
const CHILD_VAR: &str = "ALUMINIUM_CONFORMANCE_CHILD";
/// The line a child prints before its outcome.
const OUTCOME: &str = "@@conformance-outcome";

fn run_all() -> i32 {
    // The smoke hook would close the windows under the scenarios' feet.
    std::env::remove_var("ALUMINIUM_SMOKE_MS");
    let scenarios = conformance::scenarios();
    let mode = match mode() {
        Ok(mode) => mode,
        Err(message) => {
            eprintln!("error: {message}");
            return 1;
        }
    };
    if let Ok(name) = std::env::var(CHILD_VAR) {
        return child(&scenarios, &name, mode);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--list") {
        for s in &scenarios {
            println!("{}: test", s.name);
        }
        return 0;
    }
    let filters: Vec<&str> = args
        .iter()
        .filter(|a| !a.starts_with('-'))
        .map(String::as_str)
        .collect();
    let all_names: Vec<String> = scenarios.iter().map(|s| s.name.clone()).collect();
    let selected: Vec<&Scenario> = scenarios
        .iter()
        .filter(|s| filters.is_empty() || filters.iter().any(|f| s.name.contains(f)))
        .collect();

    println!(
        "\nrunning {} conformance scenarios ({}), each in its own process",
        selected.len(),
        match mode {
            Mode::Native => conformance::current_platform().unwrap_or("native"),
            Mode::Headless => "headless loopback",
        }
    );
    let mut outcomes = Vec::new();
    for scenario in selected {
        print!("{} ... ", scenario.name);
        let _ = std::io::stdout().flush();
        let started = Instant::now();
        let outcome = spawn(&scenario.name, mode);
        println!(
            "{} ({:.1}s)",
            if outcome == Outcome::Passed {
                "passed"
            } else {
                "failed"
            },
            started.elapsed().as_secs_f32()
        );
        outcomes.push((scenario.name.clone(), outcome));
    }
    println!();

    match mode {
        Mode::Headless => {
            // The reference must pass everything: an expected-failure list
            // is a statement about a backend, not about the scenarios.
            let mut failed = 0;
            for (name, outcome) in &outcomes {
                match outcome {
                    Outcome::Passed => println!("conformance {name} ... ok"),
                    Outcome::Failed(message) => {
                        failed += 1;
                        println!("conformance {name} ... FAILED\n{message}");
                    }
                }
            }
            println!(
                "\nconformance (headless loopback): {} passed, {failed} failed",
                outcomes.len() - failed
            );
            // Still check every list's format and names.
            let mut bad_lists = 0;
            for platform in conformance::PLATFORMS {
                match conformance::expected_failures(platform) {
                    Ok(list) => {
                        for name in list.unknown(&all_names) {
                            bad_lists += 1;
                            println!(
                                "expected-fail/{platform}.txt lists {name:?}, which is not a scenario"
                            );
                        }
                    }
                    Err(e) => {
                        bad_lists += 1;
                        println!("{e}");
                    }
                }
            }
            i32::from(failed > 0 || bad_lists > 0)
        }
        Mode::Native => {
            let platform = conformance::current_platform().expect("native mode has a platform");
            let list = match conformance::expected_failures(platform) {
                Ok(list) => list,
                Err(e) => {
                    eprintln!("error: {e}");
                    return 1;
                }
            };
            let verdict = conformance::verdict(platform, outcomes, &list, &all_names);
            print!("{verdict}");
            i32::from(!verdict.passed())
        }
    }
}

/// Run one scenario in a child process, so a panic (which can leave the
/// core's reactive runtime unusable), a crash or a hang affects only that
/// scenario.
fn spawn(name: &str, mode: Mode) -> Outcome {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => return Outcome::Failed(format!("cannot find the test binary: {e}")),
    };
    let child = Command::new(exe)
        .env(CHILD_VAR, name)
        .env(
            "ALUMINIUM_CONFORMANCE",
            match mode {
                Mode::Native => "native",
                Mode::Headless => "headless",
            },
        )
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(e) => return Outcome::Failed(format!("cannot start the scenario process: {e}")),
    };
    // Drain both pipes on threads so a chatty child cannot block.
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_string(&mut text);
            }
            text
        })
    };
    let stdout = read(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let stderr = read(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() > SCENARIO_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Outcome::Failed(format!("lost the scenario process: {e}")),
        }
    };
    let stdout = stdout.join().unwrap_or_default();
    let stderr = stderr.join().unwrap_or_default();
    let tail = |text: &str| -> String {
        let lines: Vec<&str> = text.lines().collect();
        lines[lines.len().saturating_sub(20)..].join("\n")
    };
    let Some(status) = status else {
        return Outcome::Failed(format!(
            "hung: still running after {}s\nstderr:\n{}",
            SCENARIO_TIMEOUT.as_secs(),
            tail(&stderr)
        ));
    };
    match stdout.split_once(&format!("{OUTCOME}\n")) {
        Some((_, rest)) if rest.starts_with("passed") && status.success() => Outcome::Passed,
        Some((_, rest)) => Outcome::Failed(
            rest.strip_prefix("failed\n")
                .unwrap_or(rest)
                .trim_end()
                .to_string(),
        ),
        None => Outcome::Failed(format!(
            "the scenario process ended without an outcome ({status})\nstderr:\n{}",
            tail(&stderr)
        )),
    }
}

/// The child: run `name` and print its outcome.
fn child(scenarios: &[Scenario], name: &str, mode: Mode) -> i32 {
    let Some(scenario) = scenarios.iter().find(|s| s.name == name) else {
        println!("{OUTCOME}\nfailed\nno scenario named {name:?}");
        return 1;
    };
    panic::set_hook(Box::new(|info| {
        let message = match info.payload().downcast_ref::<&str>() {
            Some(s) => s.to_string(),
            None => info
                .payload()
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_else(|| "panic".to_string()),
        };
        let location = info
            .location()
            .map(|l| format!(" at {}:{}", l.file(), l.line()))
            .unwrap_or_default();
        PANIC.with(|p| *p.borrow_mut() = Some(format!("panicked: {message}{location}")));
    }));
    let outcome = match panic::catch_unwind(AssertUnwindSafe(|| run_one(scenario, mode))) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(message)) => Err(message),
        Err(_) => Err(PANIC
            .with(|p| p.borrow_mut().take())
            .unwrap_or_else(|| "panicked".to_string())),
    };
    match outcome {
        Ok(()) => {
            println!("{OUTCOME}\npassed");
            0
        }
        Err(message) => {
            println!("{OUTCOME}\nfailed\n{message}");
            1
        }
    }
}

fn run_one(scenario: &Scenario, mode: Mode) -> Result<(), String> {
    match mode {
        Mode::Headless => {
            let mut target = DriverTarget::new(HeadlessDriver::new(scenario.app()), scenario.app());
            run(scenario, &mut target)
                .map(drop)
                .map_err(|e| e.to_string())
        }
        Mode::Native => run_native(scenario),
    }
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn run_native(scenario: &Scenario) -> Result<(), String> {
    let driver = aluminium_testkit::native::launch(scenario.app())
        .map_err(|e| format!("the driver could not start: {e}"))?;
    let mut target = DriverTarget::new(driver, scenario.app());
    target.settle = NATIVE_SETTLE;
    let result = run(scenario, &mut target);
    drop(target);
    result.map(drop).map_err(|e| e.to_string())
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn run_native(_: &Scenario) -> Result<(), String> {
    Err("this platform has no native backend".into())
}
