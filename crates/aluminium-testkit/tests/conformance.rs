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
//! Each child runs in its own process group (a job object on Windows),
//! killed when the child ends or times out, and its output is read with a
//! deadline, so a helper process it leaves behind cannot stall the run.
//!
//! Before the scenarios, the harness checks itself (`self_test`): it runs
//! scenarios whose child fails on purpose in each way (the listed failure,
//! a pass, a crash, an earlier step, another cause at the listed step, a
//! panic, a hang, a broken layout at the step of a listed missing hook, a
//! mismatch on another widget, a helper that outlives the child) against a
//! list that expects exactly the listed ones, and requires the verdict to
//! accept only those, each in bounded time. `--self-test` runs only this
//! check.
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
use std::cell::{Cell, RefCell};
use std::io::{Read, Write as _};
use std::panic::{self, AssertUnwindSafe};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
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
    // A self-test helper: a process that outlives its scenario child.
    if let Some(ms) = std::env::var(HELPER_VAR)
        .ok()
        .and_then(|ms| ms.parse().ok())
    {
        std::thread::sleep(Duration::from_millis(ms));
        return;
    }
    std::process::exit(run_all());
}

/// How long the parent waits for a finished or killed child's output
/// pipes to close, before it gives up on them.
const PIPE_DEADLINE: Duration = Duration::from_secs(5);

/// The child's process group (Unix) or job object (Windows): everything it
/// starts, so a timeout or the end of the scenario stops helpers too.
#[cfg(unix)]
mod group {
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};

    pub fn prepare(command: &mut Command) {
        command.process_group(0);
    }

    pub struct Group(u32);

    pub fn attach(child: &Child) -> Group {
        Group(child.id())
    }

    impl Group {
        pub fn kill(&self) {
            let _ = Command::new("kill")
                .args(["-KILL", "--", &format!("-{}", self.0)])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

#[cfg(windows)]
mod group {
    use std::os::windows::io::AsRawHandle;
    use std::process::{Child, Command};
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject,
    };

    pub fn prepare(_: &mut Command) {}

    pub struct Group(Option<HANDLE>);

    pub fn attach(child: &Child) -> Group {
        // SAFETY: a new, unnamed job object, and the child's live handle.
        unsafe {
            let Ok(job) = CreateJobObjectW(None, None) else {
                return Group(None);
            };
            let _ = AssignProcessToJobObject(job, HANDLE(child.as_raw_handle()));
            Group(Some(job))
        }
    }

    impl Group {
        pub fn kill(&self) {
            if let Some(job) = self.0 {
                // SAFETY: the job object this group owns.
                unsafe {
                    let _ = TerminateJobObject(job, 1);
                }
            }
        }
    }

    impl Drop for Group {
        fn drop(&mut self) {
            if let Some(job) = self.0.take() {
                // SAFETY: the job object this group owns, closed once.
                unsafe {
                    let _ = CloseHandle(job);
                }
            }
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod group {
    use std::process::{Child, Command};
    pub fn prepare(_: &mut Command) {}
    pub struct Group;
    pub fn attach(_: &Child) -> Group {
        Group
    }
    impl Group {
        pub fn kill(&self) {}
    }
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
/// Set in a self-test helper: how long it sleeps, in milliseconds.
const HELPER_VAR: &str = "ALUMINIUM_CONFORMANCE_HELPER_MS";
/// `light` or `dark`: run every child as if the desktop had that
/// appearance, through its argument domain, which overrides the user's
/// settings for that process only (on macOS, `-AppleInterfaceStyle Dark`
/// or `-NSRequiresAquaSystemAppearance YES`). The results must be the same
/// either way.
const HOST_APPEARANCE_VAR: &str = "ALUMINIUM_CONFORMANCE_HOST_APPEARANCE";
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
    if cfg!(target_os = "macos") {
        match std::env::var(HOST_APPEARANCE_VAR).as_deref() {
            Ok("dark") => {
                command.args(["-AppleInterfaceStyle", "Dark"]);
            }
            Ok("light") => {
                command.args(["-NSRequiresAquaSystemAppearance", "YES"]);
            }
            _ => {}
        }
    }
    group::prepare(&mut command);
    let limit = match fault {
        Some((fault, limit)) => {
            command.env(FAULT_VAR, fault);
            limit
        }
        None => timeout(),
    };
    let mut child: Child = match command.spawn() {
        Ok(child) => child,
        Err(e) => return process("could not start".into(), e.to_string()),
    };
    let group = group::attach(&child);
    // Drain both pipes on threads so a chatty child cannot block. A helper
    // the child started may hold them open, so they are read with a
    // deadline (below), never joined.
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_string(&mut text);
            }
            let _ = tx.send(text);
        });
        rx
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
                group.kill();
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                group.kill();
                return process("lost".into(), e.to_string());
            }
        }
    };
    // The child is done; nothing it started may outlive it.
    group.kill();
    let deadline = Instant::now() + PIPE_DEADLINE;
    let collect = |rx: mpsc::Receiver<String>| {
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap_or_default()
    };
    let stdout = collect(stdout);
    let stderr = collect(stderr);
    if matches!(
        name,
        "scroll-to-visible"
            | "pointer-scrolled"
            | "popover-in-scroll"
            | "scroll-bars"
            | "color-picker-low-window"
            | "gallery-rs"
            | "theme-rs"
    ) {
        for line in stderr
            .lines()
            .filter(|line| line.contains("[scroll-probe]"))
        {
            eprintln!("{name} {line}");
        }
    }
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
    let mut fault = std::env::var(FAULT_VAR).ok();
    // `helper-<fault>`: start a helper that inherits this child's output
    // and outlives it, then fail as `<fault>`.
    if let Some(rest) = fault.as_deref().and_then(|f| f.strip_prefix("helper-")) {
        let rest = rest.to_string();
        if let Ok(exe) = std::env::current_exe() {
            let _ = Command::new(exe)
                .env_clear()
                .env(HELPER_VAR, "60000")
                .stdin(Stdio::null())
                .spawn();
        }
        fault = Some(rest);
    }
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
    } else if name == SELF_TEST_WIDGETS {
        Some(self_test_widgets_scenario())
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
            let mut target =
                DriverTarget::new(HeadlessDriver::for_scenario(scenario), scenario.app());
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
const SELF_TEST_WIDGETS: &str = "self-test-widgets";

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

/// Two labels with the same field: the list expects `#1.text` to differ
/// at step 0, so `#2.text` differing there is another failure.
fn self_test_widgets_scenario() -> Scenario {
    Scenario::new(SELF_TEST_WIDGETS, || {
        App::new().window(Window::new("Self-test", || {
            Column::new()
                .padding(16.0)
                .child(Text::new("first"))
                .child(Text::new("second"))
                .into()
        }))
    })
    .expect(
        aluminium_testkit::Locator::nth(aluminium_core::WidgetKind::Label, 0),
        aluminium_testkit::Expect::Enabled(true),
    )
}

/// The list the self-test judges against.
const SELF_TEST_LIST: &str = "\
self-test: step 1 missing-hook a11y_tree — the self-test's listed failure (owner WS-7)
self-test-widgets: step 0 mismatch #1.text — the self-test's listed mismatch (owner WS-7)
";

/// Each scenario and fault, and the judgement the verdict must give.
const SELF_TEST_CASES: [(&str, &str, &str); 12] = [
    (SELF_TEST, "listed", "expected failure"),
    (SELF_TEST, "pass", "unexpected pass"),
    (SELF_TEST, "crash", "failed"),
    (SELF_TEST, "earlier", "failed"),
    (SELF_TEST, "other-cause", "failed"),
    (SELF_TEST, "panic", "failed"),
    (SELF_TEST, "hang", "failed"),
    // The listed hook is missing, but the layout broke at the same step.
    (SELF_TEST, "masked", "failed"),
    // A helper that keeps the child's output open must not hold up the
    // run, whether the child finishes or hangs.
    (SELF_TEST, "helper-listed", "expected failure"),
    (SELF_TEST, "helper-hang", "failed"),
    (SELF_TEST_WIDGETS, "first-label", "expected failure"),
    // The same field, on the other widget.
    (SELF_TEST_WIDGETS, "second-label", "failed"),
];

/// How long one self-test case may take, the helper cases included: the
/// hang limit with room to spare, but less than the pipe deadline, so a
/// helper left alive (holding the pipes until the deadline) fails the case.
const SELF_TEST_CASE_LIMIT: Duration = Duration::from_millis(4_500);

/// Run each self-test case's child and check the verdict on it.
fn self_test() -> Result<(), String> {
    let list = ExpectedFailures::parse(SELF_TEST_LIST)?;
    let names = vec![SELF_TEST.to_string(), SELF_TEST_WIDGETS.to_string()];
    let mut problems = Vec::new();
    for (scenario, fault, want) in SELF_TEST_CASES {
        let started = Instant::now();
        let outcome = spawn(
            scenario,
            Mode::Headless,
            Some((fault, Duration::from_millis(1_500))),
        );
        let took = started.elapsed();
        if std::env::var_os("ALUMINIUM_CONFORMANCE_SELF_TEST_TIMES").is_some() {
            eprintln!("self-test {scenario} {fault:?}: {:.2}s", took.as_secs_f32());
        }
        let verdict = conformance::verdict(
            "self-test",
            vec![(scenario.to_string(), outcome)],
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
                "self-test {scenario} {fault:?}: judged {have}, expected {want}\n{verdict}"
            ));
        }
        if took > SELF_TEST_CASE_LIMIT {
            problems.push(format!(
                "self-test {scenario} {fault:?}: took {:.1}s, more than {}s",
                took.as_secs_f32(),
                SELF_TEST_CASE_LIMIT.as_secs()
            ));
        }
    }
    if problems.is_empty() {
        println!(
            "self-test: the verdict accepts only the listed failures ({} cases)",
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
    /// Set once the layout is broken (the `masked` fault).
    broken: Cell<bool>,
}

impl BackendTestDriver for FaultyDriver {
    fn pump(&mut self, max: Duration) {
        self.inner.pump(max);
    }
    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        let mut snapshot = self.inner.snapshot(id)?;
        let text = snapshot.text.clone().unwrap_or_default();
        let wrong = match self.fault.as_str() {
            "earlier" => text == "ready",
            "first-label" => text == "first",
            "second-label" => text == "second",
            _ => false,
        };
        if wrong {
            snapshot.text = Some(format!("not {text}"));
        }
        if self.broken.get() {
            snapshot.frame.width = 1.0;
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
            "masked" => {
                self.broken.set(true);
                NoHooks.a11y_tree()
            }
            _ => NoHooks.a11y_tree(),
        }
    }
}

fn run_self_test_child(scenario: &Scenario, fault: &str) -> Result<(), Failure> {
    let driver = FaultyDriver {
        inner: HeadlessDriver::new(scenario.app()),
        fault: fault.to_string(),
        broken: Cell::new(false),
    };
    let mut target = DriverTarget::new(driver, scenario.app());
    run(scenario, &mut target)
        .map(drop)
        .map_err(|e| Failure::of_error(&e))
}
