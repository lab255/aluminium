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
//! * `native-controls`: Win32 once more, with the common controls in the place
//!   of those that the kit draws, which `native` runs on there. Judged by
//!   `expected-fail/windows-native-controls.txt`.
//! * `headless`: the loopback `HeadlessDriver`, through the same runner and
//!   comparison. Every scenario must pass; the lists do not apply.
//! * `ios-simulator`: the UIKit backend, in a simulator, from a Mac: each
//!   child is a launch of this same test, built for the simulator as an app
//!   (`tests/conformance/ios/run-simulator.sh` builds and installs it, and
//!   sets the variables this mode needs). Judged as `native` is, against
//!   `expected-fail/ios.txt`.
//! * `winui`: the WinUI content, on Windows, in a build with the feature
//!   `winui`, run from a folder with WinUI's files and with their manifest
//!   (docs/TESTING.md). Judged as `native` is, against `expected-fail/winui.txt`,
//!   which may also list an app that the content refuses, with the message.
//! * unset: `headless`, saying so. A native run opens windows and moves the
//!   pointer of whoever is at the machine: it has to be asked for.
//!
//! Each scenario runs in a child process of this binary, so a panic (which
//! can leave the core's reactive runtime unusable for whatever runs next
//! on the thread), a crash or a hang (killed after `SCENARIO_TIMEOUT`)
//! fails that scenario only.
//!
//! A child reports its outcome on stdout after a marker line: `passed`,
//! `step <n> <kind>` and the message, `start` and the message of a backend that
//! refuses the app, or `process <what>` and the message.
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
//! mismatch on another widget, a helper that outlives the child, an app that
//! is refused in the listed words and in others) against a
//! list that expects exactly the listed ones, and requires the verdict to
//! accept only those, each in bounded time. `--self-test` runs only this
//! check.
//!
//! In the simulator the check runs the same faults through the app, without
//! the helper (an iOS app starts no processes), and adds: a scenario broken
//! on purpose on the UIKit backend itself, which must fail; the same one
//! unbroken from an app that crashes as it exits, which must fail too; and
//! from an app without `UIApplicationSceneManifest` in its `Info.plist`,
//! which must pass. Outside the simulator, on Unix, a script stands in for
//! `simctl` and gives the troubles that it has given.
//!
//! Arguments are substring filters on scenario names; `--list` lists them. In
//! the simulator a filter that matches no scenario fails the run.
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
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// A scenario that runs longer than this has hung: its process is killed
/// and the scenario fails. `ALUMINIUM_CONFORMANCE_TIMEOUT_MS` overrides it
/// (the self-test's hang case uses a short one).
const SCENARIO_TIMEOUT: Duration = Duration::from_secs(90);
/// The same in the simulator. `web-view-failure` goes on to more than thirty of
/// a page's dialogs, one after another, each with UIKit's animations: over a
/// minute on a fast Mac. A simulator that has only just started is slow too.
const SIMULATOR_TIMEOUT: Duration = Duration::from_secs(300);
/// How long an app in the simulator may take to start, if its scenario has as
/// long. A first launch on a CI runner has taken 44 s.
const START_LIMIT: Duration = Duration::from_secs(120);
/// How long `simctl` has to say that an app has ended, which it does within two
/// seconds or so. Then the harness goes by what it has seen itself.
const END_PATIENCE: Duration = Duration::from_secs(10);

/// The wall-clock budget for the native loop to go idle after each action.
#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "ios"
))]
const NATIVE_SETTLE: Duration = Duration::from_millis(250);

thread_local! {
    /// The last panic's message and location, captured by the hook.
    static PANIC: RefCell<Option<String>> = const { RefCell::new(None) };
    /// What the test kit said on a child's stderr, to print after its
    /// result: a scenario that passed can have been slow.
    static NOTES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The time spent on a launch that came to nothing.
    static LOST: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    /// In the harness's check of itself: the script that stands in for
    /// `simctl`, and what goes wrong with it.
    static STAND_IN: RefCell<Option<(PathBuf, &'static str)>> = const { RefCell::new(None) };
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
    // UIKit starts the scenario, from its own run loop.
    #[cfg(target_os = "ios")]
    {
        app_exit::report_at_exit();
        report(&format!("{STARTED}{}", std::process::id()));
        aluminium_mobile::run_tests(|| app_exit::exit(run_all()));
    }
    #[cfg(not(target_os = "ios"))]
    std::process::exit(run_all());
}

/// The test app's exit status, reported as late as the app can.
#[cfg(target_os = "ios")]
mod app_exit {
    use std::ffi::c_int;
    use std::sync::atomic::{AtomicI32, Ordering};

    /// No status: the app is ending in some other way.
    const NONE: i32 = -1;
    static STATUS: AtomicI32 = AtomicI32::new(NONE);

    extern "C" {
        fn atexit(handler: extern "C" fn()) -> c_int;
    }

    extern "C" fn report_status() {
        let status = STATUS.load(Ordering::Relaxed);
        if status != NONE {
            super::report(&format!("{}{status}", super::EXIT));
        }
    }

    extern "C" fn crash() {
        std::process::abort();
    }

    /// Exit handlers run last registered first. Registered before UIKit
    /// starts, this one runs after every handler the app adds, so a crash in
    /// one of those leaves no status.
    pub fn report_at_exit() {
        // SAFETY: the handler is a plain function that does not unwind.
        assert_eq!(unsafe { atexit(report_status) }, 0);
    }

    /// The self-test's crash on the way out.
    pub fn crash_at_exit() {
        // SAFETY: as above.
        assert_eq!(unsafe { atexit(crash) }, 0);
    }

    pub fn exit(status: i32) -> ! {
        STATUS.store(status, Ordering::Relaxed);
        std::process::exit(status)
    }
}

/// Run tests that no scenario can say, one after another. The parent prints a
/// line for each that has passed: `ran <the call>`.
#[cfg(target_os = "ios")]
macro_rules! run_each {
    ($($test:expr;)*) => {$(
        $test;
        crate::ran(stringify!($test));
    )*};
}

/// What the scenarios cannot say about a page's dialogs in UIKit.
#[cfg(target_os = "ios")]
#[path = "support/ios_page_dialogs.rs"]
mod ios_page_dialogs;
/// Nor of what the app writes while the user's values are queued.
#[cfg(target_os = "ios")]
#[path = "support/ios_queued_values.rs"]
mod ios_queued_values;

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
    /// Win32 with the common controls.
    NativeControls,
    Headless,
    /// The UIKit backend in an iOS simulator, driven from this Mac.
    Simulator,
    /// The WinUI content on Windows.
    WinUi,
}

impl Mode {
    /// The platform whose list a run is judged by: none for the reference.
    fn platform(self) -> Option<&'static str> {
        match self {
            Mode::Native => conformance::current_platform(),
            Mode::NativeControls => Some(conformance::WINDOWS_NATIVE_CONTROLS),
            Mode::Headless => None,
            Mode::Simulator => Some("ios"),
            Mode::WinUi => Some(conformance::WINUI),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Mode::Native => "native",
            Mode::NativeControls => "native-controls",
            Mode::Headless => "headless",
            Mode::Simulator => "ios-simulator",
            Mode::WinUi => "winui",
        }
    }
}

/// The simulator that is used: its UDID or name. It must be booted.
const DEVICE_VAR: &str = "ALUMINIUM_IOS_DEVICE";
/// The installed test app's bundle identifier.
const BUNDLE_VAR: &str = "ALUMINIUM_IOS_BUNDLE";
/// The same app's without `UIApplicationSceneManifest` in its `Info.plist`.
const NO_MANIFEST_BUNDLE_VAR: &str = "ALUMINIUM_IOS_BUNDLE_WITHOUT_MANIFEST";

/// The command that runs a child in the simulator, and passes its output on
/// until it ends.
fn simulator_command(bundle_var: &str) -> Result<Command, String> {
    let mut command = simctl();
    command
        .args(["launch", "--console", "--terminate-running-process"])
        .args([simulator_var(DEVICE_VAR)?, simulator_var(bundle_var)?]);
    Ok(command)
}

fn simctl() -> Command {
    STAND_IN.with_borrow(|stand_in| match stand_in {
        Some((script, trouble)) => {
            let mut command = Command::new("sh");
            command.arg(script).arg(trouble);
            command
        }
        None => {
            let mut command = Command::new("xcrun");
            command.arg("simctl");
            command
        }
    })
}

fn simulator_var(name: &str) -> Result<String, String> {
    if STAND_IN.with_borrow(Option::is_some) {
        return Ok(name.to_string());
    }
    std::env::var(name).map_err(|_| format!("{name} is not set"))
}

/// What the harness sees of an app in the simulator without `simctl`.
enum Seen {
    NotStarted,
    Runs,
    Ended,
}

/// By the app's `report`, and by its process: that is one of the Mac's.
fn app(report: &Path) -> Seen {
    let text = std::fs::read(report).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let pid = text.lines().find_map(|l| l.strip_prefix(STARTED));
    match pid.and_then(|pid| pid.parse().ok()) {
        None => Seen::NotStarted,
        Some(pid) if runs(pid) && !text.lines().any(|l| l.starts_with(EXIT)) => Seen::Runs,
        Some(_) => Seen::Ended,
    }
}

#[cfg(unix)]
fn runs(pid: i32) -> bool {
    // SAFETY: signal 0 is none, it only asks.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[cfg(not(unix))]
fn runs(_: i32) -> bool {
    unreachable!("the simulator is on a Mac")
}

/// End the test app: it is not `simctl`'s child, so it outlives it.
fn terminate_in_simulator(bundle_var: &str) {
    let (Ok(device), Ok(bundle)) = (simulator_var(DEVICE_VAR), simulator_var(bundle_var)) else {
        return;
    };
    let child = simctl()
        .args(["terminate", &device, &bundle])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    // The simulator may hang as a whole.
    let Ok(mut child) = child else { return };
    let started = Instant::now();
    while let Ok(None) = child.try_wait() {
        if started.elapsed() > END_PATIENCE {
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// What the test app logged, and the system of starting it, for a hang
/// that leaves no output: the last lines, or why there are none. The simulator
/// may hang as a whole, so it is not waited for.
fn simulator_log() -> String {
    const LINES: usize = 60;
    let device = match simulator_var(DEVICE_VAR) {
        Ok(device) => device,
        Err(e) => return e,
    };
    let mut command = simctl();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let wanted = concat!(
            r#"process == "conformance" OR (process == "runningboardd" "#,
            r#"AND eventMessage CONTAINS "aluminium.conformance")"#
        );
        let output = command
            .args(["spawn", &device, "log", "show", "--last", "6m"])
            .args(["--style", "compact", "--predicate", wanted])
            .stdin(Stdio::null())
            .output();
        let _ = tx.send(output);
    });
    match rx.recv_timeout(Duration::from_secs(60)) {
        Ok(Ok(output)) => {
            let text = String::from_utf8_lossy(&output.stdout);
            let lines: Vec<String> = text
                .lines()
                .map(|line| line.chars().take(300).collect())
                .collect();
            if lines.is_empty() {
                return format!("none: {}", String::from_utf8_lossy(&output.stderr));
            }
            lines[lines.len().saturating_sub(LINES)..].join("\n")
        }
        Ok(Err(e)) => format!("none: {e}"),
        Err(_) => "none within 60 s".to_string(),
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
    if std::env::var("ALUMINIUM_CONFORMANCE").as_deref() == Ok("ios-simulator") {
        for var in [DEVICE_VAR, BUNDLE_VAR, NO_MANIFEST_BUNDLE_VAR] {
            if std::env::var_os(var).is_none() {
                return Err(format!(
                    "ALUMINIUM_CONFORMANCE=ios-simulator needs {var}; run \
                     tests/conformance/ios/run-simulator.sh"
                ));
            }
        }
        return Ok(Mode::Simulator);
    }
    if std::env::var("ALUMINIUM_CONFORMANCE").as_deref() == Ok(Mode::WinUi.name()) {
        return match cfg!(all(target_os = "windows", feature = "winui")) {
            true => Ok(Mode::WinUi),
            false => Err(
                "ALUMINIUM_CONFORMANCE=winui needs Windows, and a build with \
                 `--features winui`"
                    .into(),
            ),
        };
    }
    if std::env::var("ALUMINIUM_CONFORMANCE").as_deref() == Ok(Mode::NativeControls.name()) {
        return match cfg!(target_os = "windows") {
            true => Ok(Mode::NativeControls),
            false => Err("ALUMINIUM_CONFORMANCE=native-controls needs Windows".into()),
        };
    }
    if !aluminium_testkit::native::conformance_asked_for()? {
        if std::env::var_os("ALUMINIUM_CONFORMANCE").is_none() {
            println!(
                "note: conformance runs against the headless loopback driver; \
                 set ALUMINIUM_CONFORMANCE=native for the platform backend"
            );
        }
        return Ok(Mode::Headless);
    }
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
/// What the test app reports last, while it exits with this status: `simctl
/// launch` ends with 0 however the app ends.
const EXIT: &str = "@@conformance-exit ";
/// What the test app reports first, with its process id.
const STARTED: &str = "@@conformance-started ";
/// A line the test app reports for each test it ran besides its scenario, with
/// the test's name.
const RAN: &str = "@@conformance-ran ";
/// Set in the test app: the file on the Mac its report goes to, not stdout.
/// `simctl` stops reading an app's output in the middle of a long message, and
/// the app then waits for it for ever.
const REPORT_VAR: &str = "ALUMINIUM_CONFORMANCE_REPORT";

/// A child's outcome, line by line.
fn report(text: &str) {
    let Some(path) = std::env::var_os(REPORT_VAR) else {
        println!("{text}");
        return;
    };
    let file = std::fs::File::options()
        .create(true)
        .append(true)
        .open(path);
    // Without a report the parent sees a crash.
    if let Err(e) = file.and_then(|mut file| writeln!(file, "{text}")) {
        eprintln!("cannot write the report: {e}");
    }
}

/// Tell the parent that the test `name` has passed.
#[cfg(target_os = "ios")]
fn ran(name: &str) {
    report(&format!("{RAN}{name}"));
}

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
    if let Err(message) = self_test(mode) {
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
    // Only here: `cargo test <filter>` gives every test binary the filter,
    // and expects one it does not match to pass.
    if mode == Mode::Simulator {
        if let Some(filter) = filters
            .iter()
            .find(|f| !all_names.iter().any(|name| name.contains(**f)))
        {
            eprintln!("error: no scenario's name contains {filter:?}");
            return 1;
        }
    }

    println!(
        "\nrunning {} conformance scenarios ({}), each in its own process",
        selected.len(),
        match mode {
            Mode::Native => conformance::current_platform().unwrap_or("native"),
            Mode::NativeControls => conformance::WINDOWS_NATIVE_CONTROLS,
            Mode::Headless => "headless loopback",
            Mode::Simulator => "ios, in the simulator",
            Mode::WinUi => "winui",
        }
    );
    let mut outcomes = Vec::new();
    for scenario in selected {
        let on_this_desktop = matches!(mode, Mode::Native | Mode::NativeControls | Mode::WinUi);
        if on_this_desktop && scenario.composes() && !may_compose() {
            println!(
                "{} ... skipped: a composition makes Windows write to the user's registry; \
                 set ALUMINIUM_TEST_COMPOSITION=1 to compose",
                scenario.name
            );
            continue;
        }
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
        for note in NOTES.take() {
            println!("    {note}");
        }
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
        Mode::Native | Mode::NativeControls | Mode::Simulator | Mode::WinUi => {
            let platform = mode.platform().expect("a native mode has a platform");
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

/// Whether scenarios may compose natively: on Windows in CI, or where
/// `ALUMINIUM_TEST_COMPOSITION=1` asks for it.
fn may_compose() -> bool {
    !cfg!(target_os = "windows")
        || std::env::var_os("CI").is_some()
        || std::env::var("ALUMINIUM_TEST_COMPOSITION").as_deref() == Ok("1")
}

fn timeout(simulator: bool) -> Duration {
    std::env::var("ALUMINIUM_CONFORMANCE_TIMEOUT_MS")
        .ok()
        .and_then(|ms| ms.parse().ok())
        .map(Duration::from_millis)
        .unwrap_or(if simulator {
            SIMULATOR_TIMEOUT
        } else {
            SCENARIO_TIMEOUT
        })
}

/// Run one scenario in a child process, so a panic (which can leave the
/// core's reactive runtime unusable), a crash or a hang affects only that
/// scenario. `fault` makes a self-test child fail on purpose.
///
/// An app that the simulator has not started is launched once more, and a note
/// says so: nothing of the scenario has run. Any other trouble is the outcome.
fn spawn(name: &str, mode: Mode, fault: Option<(&str, Duration)>) -> Outcome {
    let started = Instant::now();
    if let Some(outcome) = launch(name, mode, fault) {
        return outcome;
    }
    let lost = started.elapsed();
    LOST.set(lost);
    note(format!(
        "the simulator had not started the app after {:.1}s: launched once more",
        lost.as_secs_f32()
    ));
    launch(name, mode, fault).unwrap_or_else(|| {
        Outcome::Failed(Failure::process(
            "did not start (launched twice)",
            format!("the simulator's log:\n{}", simulator_log()),
        ))
    })
}

fn note(text: String) {
    NOTES.with_borrow_mut(|notes| notes.push(text));
}

/// How a child came to its end.
enum End {
    /// Its process told (in the simulator, `simctl`'s).
    Exited(ExitStatus),
    /// The app in the simulator is gone, and `simctl` has not told.
    Gone,
    Hung,
}

/// `None`: the simulator has not started the app.
fn launch(name: &str, mode: Mode, fault: Option<(&str, Duration)>) -> Option<Outcome> {
    let process = |what: String, message: String| Outcome::Failed(Failure::process(what, message));
    let simulator = mode == Mode::Simulator;
    // Which app of the simulator's: the one without a manifest is a case of
    // the self-test.
    let bundle_var = match fault {
        Some((NO_MANIFEST, _)) => NO_MANIFEST_BUNDLE_VAR,
        _ => BUNDLE_VAR,
    };
    let command = if simulator {
        simulator_command(bundle_var)
    } else {
        std::env::current_exe()
            .map(Command::new)
            .map_err(|e| e.to_string())
    };
    let mut command = match command {
        Ok(command) => command,
        Err(e) => return Some(process("no test binary".into(), e)),
    };
    // `simctl` gives the app the variables with this prefix.
    let var = |name: &str| match simulator {
        true => format!("SIMCTL_CHILD_{name}"),
        false => name.to_string(),
    };
    command
        .env(var(CHILD_VAR), name)
        .env(
            var("ALUMINIUM_CONFORMANCE"),
            // The app is on its own platform.
            if simulator { "native" } else { mode.name() },
        )
        .env_remove(var(FAULT_VAR))
        .env_remove(REPORT_VAR)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if cfg!(target_os = "macos") && !simulator {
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
    // A file for each launch: what an app that would not end writes late is
    // never read as the next one's.
    static LAUNCH: AtomicU32 = AtomicU32::new(0);
    let report = std::env::temp_dir().join(format!(
        "aluminium-conformance-{}-{}",
        std::process::id(),
        LAUNCH.fetch_add(1, Ordering::Relaxed)
    ));
    if simulator {
        let _ = std::fs::remove_file(&report);
        command.env(var(REPORT_VAR), &report);
    }
    group::prepare(&mut command);
    let limit = match fault {
        Some((fault, limit)) => {
            command.env(var(FAULT_VAR), fault);
            limit
        }
        None => timeout(simulator),
    };
    let mut child: Child = match command.spawn() {
        Ok(child) => child,
        Err(e) => return Some(process("could not start".into(), e.to_string())),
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
    let kill = |child: &mut Child| {
        group.kill();
        let _ = child.kill();
        let _ = child.wait();
    };
    // Since when the app is gone, by the harness's own look at it.
    let mut gone: Option<Instant> = None;
    let mut looked = started;
    let end = loop {
        match child.try_wait() {
            Ok(Some(status)) => break End::Exited(status),
            Ok(None) => {}
            Err(e) => {
                group.kill();
                return Some(process("lost".into(), e.to_string()));
            }
        }
        let over = started.elapsed() > limit;
        if simulator && (over || looked.elapsed() > Duration::from_millis(200)) {
            looked = Instant::now();
            match app(&report) {
                Seen::NotStarted if over || started.elapsed() > START_LIMIT => {
                    kill(&mut child);
                    terminate_in_simulator(bundle_var);
                    return None;
                }
                Seen::Ended if gone.get_or_insert(looked).elapsed() > limit.min(END_PATIENCE) => {
                    kill(&mut child);
                    note("simctl had not said that the app ended: its report counts".into());
                    break End::Gone;
                }
                _ => {}
            }
        }
        // One that is gone has ended in time.
        if gone.is_none() && over {
            kill(&mut child);
            break End::Hung;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    // The child is done; nothing it started may outlive it.
    group.kill();
    let mut log = String::new();
    if simulator && matches!(end, End::Hung) {
        // One that hangs on purpose has nothing to explain.
        if !matches!(fault, Some(("hang", _))) {
            log = format!("\nthe simulator's log:\n{}", simulator_log());
        }
        terminate_in_simulator(bundle_var);
    }
    let deadline = Instant::now() + PIPE_DEADLINE;
    let collect = |rx: mpsc::Receiver<String>| {
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap_or_default()
    };
    let stdout = collect(stdout);
    let stderr = collect(stderr);
    NOTES.with_borrow_mut(|notes| {
        let own = stderr.lines().filter(|l| l.starts_with("testkit: "));
        notes.extend(own.map(str::to_owned));
    });
    let tail = |text: &str| -> String {
        let lines: Vec<&str> = text.lines().collect();
        lines[lines.len().saturating_sub(20)..].join("\n")
    };
    // In the simulator `simctl`'s own status says nothing of the app's.
    let status = match end {
        End::Hung => {
            return Some(process(
                format!("hung (killed after {:.1}s)", limit.as_secs_f32()),
                format!("stderr:\n{}{log}", tail(&stderr)),
            ));
        }
        End::Exited(status) if !simulator => Some(status),
        End::Exited(_) | End::Gone => None,
    };
    let ended = match status {
        Some(status) => status.to_string(),
        None => "no exit status".to_string(),
    };
    let stdout = if simulator {
        let text = std::fs::read(&report).unwrap_or_default();
        let _ = std::fs::remove_file(&report);
        String::from_utf8_lossy(&text).into_owned()
    } else {
        stdout
    };
    NOTES.with_borrow_mut(|notes| {
        let ran = stdout.lines().filter_map(|l| l.strip_prefix(RAN));
        notes.extend(ran.map(|name| format!("ran {name}")));
    });
    // The app's own exit status: none if it ended in any other way.
    let (stdout, code) = match stdout.rsplit_once(EXIT) {
        Some((before, after)) if simulator => (
            before,
            after.lines().next().and_then(|code| code.parse().ok()),
        ),
        _ => (stdout.as_str(), status.and_then(|status| status.code())),
    };
    let reported = stdout
        .split_once(&format!("{OUTCOME}\n"))
        .map(|(_, rest)| rest.split_once('\n').unwrap_or((rest, "")));
    Some(match (reported, code) {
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
            format!("exited with {ended} after reporting {head:?}"),
            format!("stderr:\n{}", tail(&stderr)),
        ),
        (None, _) => process(
            format!("crashed: exited with {ended} without an outcome"),
            format!("stderr:\n{}", tail(&stderr)),
        ),
    })
}

/// A child's failure line: `step <n> <kind>`, `start` or `process <what>`.
fn parse_failure(head: &str, message: &str) -> Option<Failure> {
    if head == "start" {
        return Some(Failure::start(message));
    }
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
            report(&format!("{OUTCOME}\nprocess bad mode\n{message}"));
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
    #[cfg(target_os = "ios")]
    if fault.as_deref() == Some(EXIT_CRASH) {
        app_exit::crash_at_exit();
    }
    if fault.as_deref() == Some("hang") {
        loop {
            std::thread::sleep(Duration::from_secs(3600));
        }
    }
    let scenario = if name == SELF_TEST || name == SELF_TEST_START {
        Some(self_test_scenario())
    } else if name == SELF_TEST_WIDGETS {
        Some(self_test_widgets_scenario())
    } else if name == SELF_TEST_BUTTON {
        Some(self_test_button_scenario(
            fault.as_deref() == Some(BROKEN_SCENARIO),
        ))
    } else {
        conformance::scenarios()
            .into_iter()
            .find(|s| s.name == name)
    };
    let Some(scenario) = scenario else {
        report(&format!(
            "{OUTCOME}\nprocess unknown scenario\nno scenario named {name:?}"
        ));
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
        // The backend itself, not the faulty driver.
        Some(_) if name == SELF_TEST_BUTTON => run_native(&scenario, mode),
        Some(fault) => run_self_test_child(&scenario, &fault),
        None => run_one(&scenario, mode),
    }));
    match outcome {
        Ok(Ok(())) => {
            report(&format!("{OUTCOME}\npassed"));
            0
        }
        Ok(Err(failure)) => {
            let head = match &failure.cause {
                Cause::Step { step, kind } => format!("step {step} {kind}"),
                Cause::Start(_) => "start".to_string(),
                Cause::Process(what) => format!("process {what}"),
            };
            report(&format!("{OUTCOME}\n{head}\n{}", failure.message));
            1
        }
        Err(_) => {
            let message = PANIC
                .with(|p| p.borrow_mut().take())
                .unwrap_or_else(|| "panicked".to_string());
            report(&format!("{OUTCOME}\nprocess panicked\n{message}"));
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
        // A child in the simulator is told `native`.
        Mode::Native | Mode::NativeControls | Mode::Simulator => run_native(scenario, mode),
        Mode::WinUi => run_winui(scenario),
    }
}

#[cfg(all(target_os = "windows", feature = "winui"))]
fn run_winui(scenario: &Scenario) -> Result<(), Failure> {
    let driver = aluminium_testkit::native::winui::launch(scenario.app());
    let mut target = DriverTarget::new(driver.map_err(Failure::start)?, scenario.app());
    target.settle = NATIVE_SETTLE;
    let result = run(scenario, &mut target);
    result.map(drop).map_err(|e| Failure::of_error(&e))
}

#[cfg(not(all(target_os = "windows", feature = "winui")))]
fn run_winui(_: &Scenario) -> Result<(), Failure> {
    Err(Failure::process("no backend", "this build has no WinUI"))
}

#[cfg(target_os = "windows")]
fn launch_native(app: App, mode: Mode) -> Result<aluminium_testkit::native::NativeDriver, String> {
    use aluminium_testkit::native::{launch_with_metrics, Controls};
    let controls = match mode {
        Mode::NativeControls => Controls::Native,
        _ => Controls::Auto,
    };
    launch_with_metrics(app, controls)
}

#[cfg(target_os = "linux")]
fn launch_native(app: App, _: Mode) -> Result<aluminium_testkit::native::NativeDriver, String> {
    aluminium_testkit::native::launch_with_metrics(app)
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn launch_native(app: App, _: Mode) -> Result<aluminium_testkit::native::NativeDriver, String> {
    aluminium_testkit::native::launch(app)
}

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "ios"
))]
fn run_native(scenario: &Scenario, mode: Mode) -> Result<(), Failure> {
    let driver = launch_native(scenario.app(), mode).map_err(Failure::start)?;
    #[cfg(target_os = "ios")]
    let mut driver = driver;
    #[cfg(target_os = "ios")]
    if scenario.name == "wake" {
        // The Post button joins its worker before the click batch ends.
        // Also post while idle, so only the installed waker can drain it.
        let handle = driver.driver.core().handle();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            handle.run_on_ui(move || tx.send(std::thread::current().id()).unwrap())
        })
        .join()
        .unwrap()
        .unwrap();
        let mut thread = None;
        driver.driver.pump_until(Duration::from_secs(10), |_| {
            thread = rx.try_recv().ok();
            thread.is_some()
        });
        if thread != Some(std::thread::current().id()) {
            return Err(Failure::process(
                "idle wake",
                "worker post did not run on the UI thread",
            ));
        }
        ran("idle wake");
    }
    let mut target = DriverTarget::new(driver, scenario.app());
    target.settle = NATIVE_SETTLE;
    let result = run(scenario, &mut target);
    #[cfg(target_os = "ios")]
    if scenario.name == "key-down" && result.is_ok() {
        use aluminium_core::inspect::BackendTestDriver;
        let driver = &mut target.driver.driver;
        // The scenario has sent two single presses already.
        let counter = driver
            .widget_ids()
            .into_iter()
            .find(|&id| {
                driver
                    .snapshot(id)
                    .is_some_and(|w| w.text.as_deref() == Some("presses 2"))
            })
            .unwrap();
        driver.hold_key(aluminium_core::Key::ArrowDown, Duration::from_secs(1));
        let after = driver.snapshot(counter).unwrap().text.unwrap();
        let count: u32 = after.strip_prefix("presses ").unwrap().parse().unwrap();
        assert!(count > 3, "key did not repeat: {after}");
        // A single pump returns after two quiet slices, less than one
        // repeat interval. Check for several intervals after release.
        let until = Instant::now() + Duration::from_millis(200);
        while Instant::now() < until {
            driver.pump(Duration::from_millis(50));
        }
        assert_eq!(
            driver.snapshot(counter).unwrap().text,
            Some(after),
            "key repeated after release"
        );
        ran("a held key repeats until its release");
    }
    #[cfg(target_os = "ios")]
    if scenario.name == "window-focus" && result.is_ok() {
        use aluminium_core::inspect::{BackendTestDriver, NativeAction};
        let driver = &mut target.driver.driver;
        assert_eq!(driver.key_window_title().as_deref(), Some("Details"));
        let button = driver
            .widget_ids()
            .into_iter()
            .find(|&id| {
                driver
                    .snapshot(id)
                    .is_some_and(|w| w.text.as_deref() == Some("Show details"))
            })
            .unwrap();
        driver.try_perform(button, NativeAction::Focus).unwrap();
        assert_eq!(driver.key_window_title().as_deref(), Some("Focus"));
        ran("a focus in a window behind makes it the key window");
    }
    drop(target);
    #[cfg(target_os = "ios")]
    if scenario.name == "window-focus" && result.is_ok() {
        ios_page_dialogs::run_windows();
        ios_queued_values::run();
    }
    #[cfg(target_os = "ios")]
    if scenario.name == "web-view" && result.is_ok() {
        ios_page_dialogs::run();
    }
    #[cfg(target_os = "ios")]
    if scenario.name == "web-view-failure" && result.is_ok() {
        ios_page_dialogs::run_who_asks();
    }
    #[cfg(target_os = "ios")]
    if scenario.name == "web-view-new-url" && result.is_ok() {
        ios_page_dialogs::run_focus();
    }
    result.map(drop).map_err(|e| Failure::of_error(&e))
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "ios"
)))]
fn run_native(_: &Scenario, _: Mode) -> Result<(), Failure> {
    Err(Failure::process(
        "no backend",
        "this platform has no native backend",
    ))
}

// ---- the self-test --------------------------------------------------------

const SELF_TEST: &str = "self-test";
const SELF_TEST_WIDGETS: &str = "self-test-widgets";
/// Its app is listed as refused.
const SELF_TEST_START: &str = "self-test-start";
/// Only in the simulator, on the UIKit backend.
const SELF_TEST_BUTTON: &str = "self-test-button";
/// Its fault: it expects what the app does not show.
const BROKEN_SCENARIO: &str = "broken-scenario";
/// Its fault: it passes, and the app crashes while it exits.
const EXIT_CRASH: &str = "exit-crash";
/// No fault: it runs from the app without `UIApplicationSceneManifest`.
const NO_MANIFEST: &str = "no-scene-manifest";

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

/// A press that must arrive, or, `broken`, an expectation that is wrong.
fn self_test_button_scenario(broken: bool) -> Scenario {
    Scenario::new(SELF_TEST_BUTTON, || {
        App::new().window(Window::new("Self-test", || {
            let count = signal(0);
            Column::new()
                .padding(16.0)
                .child(Button::new("Add").on_click(move || count.update(|c| *c += 1)))
                .child(Text::dynamic(move || format!("count {}", count.get())))
                .into()
        }))
    })
    .expect_shown("count 0")
    .click("Add")
    .expect_shown(if broken { "count 2" } else { "count 1" })
}

/// The first launch in a simulator that has only just started took over 30 s on
/// a CI runner, and seconds from then on. So it is no case of the self-test,
/// whose limits are short: it has the time of a scenario, and has to pass.
fn first_launch() -> Result<(), String> {
    let started = Instant::now();
    let outcome = spawn(SELF_TEST, Mode::Simulator, Some(("pass", timeout(true))));
    let took = started.elapsed().as_secs_f32();
    // Its own, not the first case's.
    LOST.take();
    for note in NOTES.take() {
        println!("the app's first launch: {note}");
    }
    match outcome {
        Outcome::Passed => {
            println!("the app's first launch took {took:.1}s");
            Ok(())
        }
        Outcome::Failed(failure) => Err(format!(
            "the app's first launch failed after {took:.1}s: {}\n{}",
            failure.cause, failure.message
        )),
    }
}

/// The list the self-test judges against.
const SELF_TEST_LIST: &str = "\
self-test: step 1 missing-hook a11y_tree — the self-test's listed failure (owner WS-7)
self-test-widgets: step 0 mismatch #1.text — the self-test's listed mismatch (owner WS-7)
self-test-start: start \"no tree yet\" — the self-test's listed refusal (owner WS-7)
";

/// Each scenario and fault, and the judgement the verdict must give.
const SELF_TEST_CASES: [(&str, &str, &str); 18] = [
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
    // An app that the backend is listed to refuse: in these words only, and
    // only as long as it does.
    (SELF_TEST_START, "refused", "expected failure"),
    (SELF_TEST_START, "refused-otherwise", "failed"),
    (SELF_TEST_START, "pass", "unexpected pass"),
    (SELF_TEST_START, "crash", "failed"),
    (SELF_TEST_START, "hang", "failed"),
    // A refusal is no failure of the step that is listed.
    (SELF_TEST, "refused", "failed"),
];

/// The cases in the simulator, where a launch takes a second or more.
const SIMULATOR_CASES: [(&str, &str, &str); 10] = [
    (SELF_TEST, "listed", "expected failure"),
    (SELF_TEST, "pass", "unexpected pass"),
    (SELF_TEST, "crash", "failed"),
    (SELF_TEST, "other-cause", "failed"),
    (SELF_TEST, "panic", "failed"),
    (SELF_TEST, "hang", "failed"),
    (SELF_TEST_WIDGETS, "second-label", "failed"),
    (SELF_TEST_BUTTON, BROKEN_SCENARIO, "failed"),
    (SELF_TEST_BUTTON, EXIT_CRASH, "failed"),
    (SELF_TEST_BUTTON, NO_MANIFEST, "passed"),
];

/// How long the hanging child may last in the simulator's self-test, how long
/// the others may, and how long a case may take in all.
const SIMULATOR_HANG_LIMIT: Duration = Duration::from_secs(5);
const SIMULATOR_CHILD_LIMIT: Duration = Duration::from_secs(30);
const SIMULATOR_CASE_LIMIT: Duration = Duration::from_secs(40);

/// How long one self-test case may take, the helper cases included: the
/// hang limit with room to spare, but less than the pipe deadline, so a
/// helper left alive (holding the pipes until the deadline) fails the case.
const SELF_TEST_CASE_LIMIT: Duration = Duration::from_millis(4_500);

/// Stands in for `simctl`: `sh <this> <trouble> launch ...`. The app is this
/// test itself, and says that it starts and ends as the one in the simulator.
const SIMCTL_STAND_IN: &str = r#"
trouble=$1 command=$2
[ "$command" = launch ] || { echo "stand-in: $command"; exit 0; }
eval "$(env | sed -n 's/^SIMCTL_CHILD_\([A-Z_]*\)=.*/export \1="$SIMCTL_CHILD_\1"/p')"
export ALUMINIUM_CONFORMANCE=headless
echo launch >>"$0.launches"
case $trouble in
never) exec sleep 60 ;;
late) [ "$(wc -l <"$0.launches")" -gt 1 ] || exec sleep 60 ;;
esac
sh -c 'echo "@@conformance-started $$" >>"$ALUMINIUM_CONFORMANCE_REPORT"
    [ "$1" != killed ] || kill -KILL $$
    exec "$0"' "$APP" "$trouble"
code=$?
[ "$trouble" = killed ] || echo "@@conformance-exit $code" >>"$ALUMINIUM_CONFORMANCE_REPORT"
exec sleep 60
"#;

/// What goes wrong with the simulator, the fault of the app in it, how that
/// must be judged, and how often the app must have been launched.
const SIMCTL_CASES: [(&str, &str, &str, usize); 5] = [
    // `simctl` never returns, although the app has ended.
    ("silent", "listed", "step 1 missing-hook a11y_tree", 1),
    ("silent", "hang", "hung (killed after 3.0s)", 1),
    (
        "killed",
        "listed",
        "crashed: exited with no exit status without an outcome",
        1,
    ),
    // The first launch starts nothing, or every one.
    ("late", "listed", "step 1 missing-hook a11y_tree", 2),
    ("never", "listed", "did not start (launched twice)", 2),
];

/// The launches in a simulator that gives trouble, with a stand-in for it.
/// Returns what is wrong.
fn simctl_self_test() -> Vec<String> {
    let case = |(trouble, fault, want, launches): (&'static str, &str, &str, usize)| {
        let script = std::env::temp_dir().join(format!(
            "aluminium-simctl-{}-{trouble}-{fault}",
            std::process::id()
        ));
        let counted = PathBuf::from(format!("{}.launches", script.display()));
        let app = std::env::current_exe().map_err(|e| e.to_string())?;
        let text = format!("APP='{}'\n{SIMCTL_STAND_IN}", app.display());
        std::fs::write(&script, text).map_err(|e| e.to_string())?;
        STAND_IN.set(Some((script.clone(), trouble)));
        let limit = Duration::from_secs(3);
        let outcome = spawn(SELF_TEST, Mode::Simulator, Some((fault, limit)));
        let count = std::fs::read_to_string(&counted).unwrap_or_default();
        let _ = std::fs::remove_file(&script);
        let _ = std::fs::remove_file(&counted);
        let have = match &outcome {
            Outcome::Passed => "passed".to_string(),
            Outcome::Failed(failure) => failure.cause.to_string().replace("process failure: ", ""),
        };
        let count = count.lines().count();
        let noted = NOTES
            .take()
            .iter()
            .any(|n| n.contains("launched once more"));
        if have == want && count == launches && noted == (launches > 1) {
            return Ok(());
        }
        Err(format!(
            "judged {have:?} after {count} launches (said: {noted}), \
             expected {want:?} after {launches}"
        ))
    };
    std::thread::scope(|scope| {
        let cases = SIMCTL_CASES.map(|c| (c, scope.spawn(move || case(c))));
        let judged = cases.into_iter().map(|((trouble, fault, ..), run)| {
            let result = run.join().unwrap_or_else(|_| Err("panicked".into()));
            result.map_err(|e| format!("self-test, simctl {trouble:?}, app {fault:?}: {e}"))
        });
        judged.filter_map(Result::err).collect()
    })
}

/// Run each self-test case's child and check the verdict on it.
fn self_test(mode: Mode) -> Result<(), String> {
    if mode == Mode::Simulator {
        first_launch()?;
    }
    let list = ExpectedFailures::parse_with_starts(SELF_TEST_LIST)?;
    let names = [
        SELF_TEST,
        SELF_TEST_WIDGETS,
        SELF_TEST_START,
        SELF_TEST_BUTTON,
    ]
    .map(String::from);
    let (cases, mode, hang_limit, case_limit): (&[_], _, _, _) = match mode {
        Mode::Simulator => (
            &SIMULATOR_CASES,
            mode,
            SIMULATOR_HANG_LIMIT,
            SIMULATOR_CASE_LIMIT,
        ),
        _ => (
            &SELF_TEST_CASES,
            Mode::Headless,
            Duration::from_millis(1_500),
            SELF_TEST_CASE_LIMIT,
        ),
    };
    let mut problems = Vec::new();
    let mut checked = 0;
    for &(scenario, fault, want) in cases {
        if fault == NO_MANIFEST {
            let runtime = std::env::var("ALUMINIUM_IOS_RUNTIME")
                .map_err(|_| "missing simulator runtime version")?;
            let major = runtime
                .split('.')
                .next()
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|&n| n > 0)
                .ok_or_else(|| format!("invalid simulator runtime version {runtime:?}"))?;
            if major < 27 {
                println!(
                    "self-test: skipped {NO_MANIFEST} on iOS {runtime}. Before iOS 27, \
                     UIApplicationSceneManifest opts the app into scenes."
                );
                continue;
            }
        }
        checked += 1;
        let started = Instant::now();
        let limit = match (mode, fault) {
            (Mode::Simulator, "hang") | (Mode::Headless, _) => hang_limit,
            _ => SIMULATOR_CHILD_LIMIT,
        };
        let outcome = spawn(scenario, mode, Some((fault, limit)));
        for note in NOTES.take() {
            println!("self-test {scenario} {fault:?}: {note}");
        }
        let took = started.elapsed().saturating_sub(LOST.take());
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
        if took > case_limit {
            problems.push(format!(
                "self-test {scenario} {fault:?}: took {:.1}s, more than {}s",
                took.as_secs_f32(),
                case_limit.as_secs()
            ));
        }
    }
    if cfg!(unix) && mode != Mode::Simulator {
        problems.extend(simctl_self_test());
    }
    if problems.is_empty() {
        println!("self-test: the verdict accepts only the listed failures ({checked} cases)");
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
    match fault {
        "refused" => return Err(Failure::start("no tree yet")),
        "refused-otherwise" => return Err(Failure::start("no tree yet; no label")),
        _ => {}
    }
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
