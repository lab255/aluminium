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
//! A child reports its outcome on stdout after a marker line: `passed`,
//! `step <n> <kind>` and the message, or `process <what>` and the message.
//! The parent trusts a step failure only from a child that then exits with
//! status 1: any other exit (a crash, a signal, `exit(42)`), a missing
//! outcome or a timeout is a process failure, which no expected-failure
//! entry can match.
//!
//! Before the scenarios, the harness checks itself (`self_test`): it runs a
//! scenario whose child fails on purpose in each way (the listed failure,
//! a pass, a crash, an earlier step, another cause at the listed step, a
//! panic, a hang) against a list that expects exactly one of them, and
//! requires the verdict to accept only that one. `--self-test` runs only
//! this check.
//!
//! Arguments are substring filters on scenario names; `--list` lists them.
//! The expected-failure lists are checked for stale names whatever the
//! filter.

use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::prelude::*;
use aluminium_core::{WidgetId, WindowId};
use aluminium_testkit::conformance::{self, Cause, ExpectedFailures, Failure, Judgement, Outcome};
use aluminium_testkit::native::hooks::DriverHooks;
use aluminium_testkit::{
    run, DriverTarget, HeadlessDriver, Scenario, TestDriverExt, WindowAction, WindowReadback,
};
use std::cell::RefCell;
use std::io::{Read, Write as _};
use std::panic::{self, AssertUnwindSafe};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A scenario that runs longer than this has hung: its process is killed
/// and the scenario fails. `ALUMINIUM_CONFORMANCE_TIMEOUT_MS` overrides it
/// (the self-test's hang case uses a short one).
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

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Native => "native",
            Mode::Headless => "headless",
        }
    }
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
/// Set in a self-test child: how it fails.
const FAULT_VAR: &str = "ALUMINIUM_CONFORMANCE_FAULT";
/// The line a child prints before its outcome.
const OUTCOME: &str = "@@conformance-outcome";

fn run_all() -> i32 {
    // The smoke hook would close the windows under the scenarios' feet.
    std::env::remove_var("ALUMINIUM_SMOKE_MS");
    if let Ok(name) = std::env::var(CHILD_VAR) {
        return child(&name);
    }
    let mode = match mode() {
        Ok(mode) => mode,
        Err(message) => {
            eprintln!("error: {message}");
            return 1;
        }
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--list") {
        for s in conformance::scenarios() {
            println!("{}: test", s.name);
        }
        return 0;
    }
    if let Err(message) = self_test() {
        println!("{message}");
        return 1;
    }
    if args.iter().any(|a| a == "--self-test") {
        return 0;
    }
    let scenarios = conformance::scenarios();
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
        let outcome = spawn(&scenario.name, mode, None);
        println!(
            "{} ({:.1}s)",
            match &outcome {
                Outcome::Passed => "passed".to_string(),
                Outcome::Failed(failure) => format!("failed: {}", failure.cause),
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
                    Outcome::Failed(failure) => {
                        failed += 1;
                        println!(
                            "conformance {name} ... FAILED ({})\n{}",
                            failure.cause, failure.message
                        );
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

fn timeout() -> Duration {
    std::env::var("ALUMINIUM_CONFORMANCE_TIMEOUT_MS")
        .ok()
        .and_then(|ms| ms.parse().ok())
        .map(Duration::from_millis)
        .unwrap_or(SCENARIO_TIMEOUT)
}

/// Run one scenario in a child process, so a panic (which can leave the
/// core's reactive runtime unusable), a crash or a hang affects only that
/// scenario. `fault` makes a self-test child fail on purpose.
fn spawn(name: &str, mode: Mode, fault: Option<(&str, Duration)>) -> Outcome {
    let process = |what: String, message: String| Outcome::Failed(Failure::process(what, message));
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => return process("no test binary".into(), e.to_string()),
    };
    let mut command = Command::new(exe);
    command
        .env(CHILD_VAR, name)
        .env("ALUMINIUM_CONFORMANCE", mode.name())
        .env_remove(FAULT_VAR)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let limit = match fault {
        Some((fault, limit)) => {
            command.env(FAULT_VAR, fault);
            limit
        }
        None => timeout(),
    };
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => return process("could not start".into(), e.to_string()),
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
            Ok(None) if started.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return process("lost".into(), e.to_string()),
        }
    };
    let stdout = stdout.join().unwrap_or_default();
    let stderr = stderr.join().unwrap_or_default();
    let tail = |text: &str| -> String {
        let lines: Vec<&str> = text.lines().collect();
        lines[lines.len().saturating_sub(20)..].join("\n")
    };
    let Some(status) = status else {
        return process(
            format!("hung (killed after {:.1}s)", limit.as_secs_f32()),
            format!("stderr:\n{}", tail(&stderr)),
        );
    };
    let reported = stdout
        .split_once(&format!("{OUTCOME}\n"))
        .map(|(_, rest)| rest.split_once('\n').unwrap_or((rest, "")));
    match (reported, status.code()) {
        (Some(("passed", _)), Some(0)) => Outcome::Passed,
        (Some((head, message)), Some(1)) if head != "passed" => {
            match parse_failure(head, message.trim_end()) {
                Some(failure) => Outcome::Failed(failure),
                None => process(
                    "garbled outcome".into(),
                    format!("{head}\n{message}\nstderr:\n{}", tail(&stderr)),
                ),
            }
        }
        (Some((head, _)), _) => process(
            format!("exited with {status} after reporting {head:?}"),
            format!("stderr:\n{}", tail(&stderr)),
        ),
        (None, _) => process(
            format!("crashed: exited with {status} without an outcome"),
            format!("stderr:\n{}", tail(&stderr)),
        ),
    }
}

/// A child's failure line: `step <n> <kind>` or `process <what>`.
fn parse_failure(head: &str, message: &str) -> Option<Failure> {
    if let Some(what) = head.strip_prefix("process ") {
        return Some(Failure::process(what, message));
    }
    let rest = head.strip_prefix("step ")?;
    let (step, kind) = rest.split_once(' ')?;
    Some(Failure {
        cause: Cause::Step {
            step: step.parse().ok()?,
            kind: aluminium_testkit::FailureKind::parse(kind).ok()?,
        },
        message: message.to_string(),
    })
}

/// The child: run the scenario named `name` and print its outcome.
fn child(name: &str) -> i32 {
    let mode = match mode() {
        Ok(mode) => mode,
        Err(message) => {
            println!("{OUTCOME}\nprocess bad mode\n{message}");
            return 1;
        }
    };
    // Example replays freeze the examples' free-running clocks (see
    // `aluminium_testkit::examples::freeze_timers`).
    aluminium_testkit::examples::freeze_timers();
    let fault = std::env::var(FAULT_VAR).ok();
    if fault.as_deref() == Some("crash") {
        std::process::exit(42);
    }
    if fault.as_deref() == Some("hang") {
        loop {
            std::thread::sleep(Duration::from_secs(3600));
        }
    }
    let scenario = if name == SELF_TEST {
        Some(self_test_scenario())
    } else {
        conformance::scenarios()
            .into_iter()
            .find(|s| s.name == name)
    };
    let Some(scenario) = scenario else {
        println!("{OUTCOME}\nprocess unknown scenario\nno scenario named {name:?}");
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
    let outcome = panic::catch_unwind(AssertUnwindSafe(|| match fault {
        Some(fault) => run_self_test_child(&scenario, &fault),
        None => run_one(&scenario, mode),
    }));
    match outcome {
        Ok(Ok(())) => {
            println!("{OUTCOME}\npassed");
            0
        }
        Ok(Err(failure)) => {
            let head = match &failure.cause {
                Cause::Step { step, kind } => format!("step {step} {kind}"),
                Cause::Process(what) => format!("process {what}"),
            };
            println!("{OUTCOME}\n{head}\n{}", failure.message);
            1
        }
        Err(_) => {
            let message = PANIC
                .with(|p| p.borrow_mut().take())
                .unwrap_or_else(|| "panicked".to_string());
            println!("{OUTCOME}\nprocess panicked\n{message}");
            1
        }
    }
}

fn run_one(scenario: &Scenario, mode: Mode) -> Result<(), Failure> {
    match mode {
        Mode::Headless => {
            let mut target = DriverTarget::new(HeadlessDriver::new(scenario.app()), scenario.app());
            run(scenario, &mut target)
                .map(drop)
                .map_err(|e| Failure::of_error(&e))
        }
        Mode::Native => run_native(scenario),
    }
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn run_native(scenario: &Scenario) -> Result<(), Failure> {
    let driver = aluminium_testkit::native::launch(scenario.app())
        .map_err(|e| Failure::process("the driver could not start", e))?;
    let mut target = DriverTarget::new(driver, scenario.app());
    target.settle = NATIVE_SETTLE;
    let result = run(scenario, &mut target);
    drop(target);
    result.map(drop).map_err(|e| Failure::of_error(&e))
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn run_native(_: &Scenario) -> Result<(), Failure> {
    Err(Failure::process(
        "no backend",
        "this platform has no native backend",
    ))
}

// ---- the self-test --------------------------------------------------------

const SELF_TEST: &str = "self-test";

/// Step 1 is the one the self-test's list expects to fail.
fn self_test_scenario() -> Scenario {
    Scenario::new(SELF_TEST, || {
        App::new().window(Window::new("Self-test", || {
            Column::new().padding(16.0).child(Text::new("ready")).into()
        }))
    })
    .expect_shown("ready")
    .a11y("tree")
    .expect_shown("ready")
}

/// The list the self-test judges against.
const SELF_TEST_LIST: &str =
    "self-test: step 1 missing-hook a11y_tree — the self-test's listed failure\n";

/// Each fault, and whether the verdict must accept it.
const SELF_TEST_CASES: [(&str, &str); 7] = [
    ("listed", "expected failure"),
    ("pass", "unexpected pass"),
    ("crash", "failed"),
    ("earlier", "failed"),
    ("other-cause", "failed"),
    ("panic", "failed"),
    ("hang", "failed"),
];

/// Run the self-test scenario's child once per fault and check the verdict
/// on each.
fn self_test() -> Result<(), String> {
    let list = ExpectedFailures::parse(SELF_TEST_LIST)?;
    let names = vec![SELF_TEST.to_string()];
    let mut problems = Vec::new();
    for (fault, want) in SELF_TEST_CASES {
        let outcome = spawn(
            SELF_TEST,
            Mode::Headless,
            Some((fault, Duration::from_millis(1_500))),
        );
        let verdict = conformance::verdict(
            "self-test",
            vec![(SELF_TEST.to_string(), outcome)],
            &list,
            &names,
        );
        let judgement = &verdict.judgements[0].1;
        let have = match judgement {
            Judgement::Passed => "passed",
            Judgement::ExpectedFailure { .. } => "expected failure",
            Judgement::UnexpectedPass { .. } => "unexpected pass",
            Judgement::Failed { .. } => "failed",
        };
        if have != want {
            problems.push(format!(
                "self-test {fault:?}: judged {have}, expected {want}\n{verdict}"
            ));
        }
    }
    if problems.is_empty() {
        println!(
            "self-test: the verdict accepts only the listed failure ({} cases)",
            SELF_TEST_CASES.len()
        );
        Ok(())
    } else {
        Err(format!(
            "the conformance harness's self-test failed:\n{}",
            problems.join("\n")
        ))
    }
}

/// A driver with no hooks at all, for the genuine missing-hook message.
struct NoHooks;
impl DriverHooks for NoHooks {}

/// The loopback driver, failing as `fault` says.
struct FaultyDriver {
    inner: HeadlessDriver,
    fault: String,
}

impl BackendTestDriver for FaultyDriver {
    fn pump(&mut self, max: Duration) {
        self.inner.pump(max);
    }
    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        let mut snapshot = self.inner.snapshot(id)?;
        if self.fault == "earlier" && snapshot.text.as_deref() == Some("ready") {
            snapshot.text = Some("not ready".into());
        }
        Some(snapshot)
    }
    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        self.inner.perform(id, action);
    }
}

impl TestDriverExt for FaultyDriver {
    fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
        self.inner.perform_window(window, action);
    }
    fn window(&self, window: WindowId) -> WindowReadback {
        self.inner.window(window)
    }
    fn accessibility_dump(&self) -> Result<String, String> {
        match self.fault.as_str() {
            "pass" => self.inner.accessibility_dump(),
            "other-cause" => Ok(self
                .inner
                .accessibility_dump()?
                .replace("\"ready\"", "\"steady\"")),
            "panic" => panic!("the self-test's driver panics on purpose"),
            _ => NoHooks.a11y_tree(),
        }
    }
}

fn run_self_test_child(scenario: &Scenario, fault: &str) -> Result<(), Failure> {
    let driver = FaultyDriver {
        inner: HeadlessDriver::new(scenario.app()),
        fault: fault.to_string(),
    };
    let mut target = DriverTarget::new(driver, scenario.app());
    run(scenario, &mut target)
        .map(drop)
        .map_err(|e| Failure::of_error(&e))
}
