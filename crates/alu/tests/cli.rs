//! End-to-end tests of the `alu` binary: exit codes, stdout/stderr routing
//! and the TypeScript locations in reported errors.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The scratch directories of the test that this thread runs, which go when
/// the thread ends: after what the test loaded from them, and also when the
/// test fails.
struct Scratches(std::cell::RefCell<Vec<PathBuf>>);

impl Drop for Scratches {
    fn drop(&mut self) {
        for dir in self.0.take() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

thread_local! {
    static SCRATCHES: Scratches = const { Scratches(std::cell::RefCell::new(Vec::new())) };
}

/// A scratch directory of its own for each call. Tests run in parallel in
/// one process, and two of them may pick the same name: a directory named
/// only by the name and the process id would be shared, and one test could
/// load a script another is still writing.
fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let call = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("alu-cli-{name}-{}-{call}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    SCRATCHES.with(|s| s.0.borrow_mut().push(dir.clone()));
    dir
}

#[test]
fn each_call_gets_a_scratch_directory_of_its_own() {
    assert_ne!(scratch("same"), scratch("same"));
}

/// Write `source` to `<dir>/app.ts` and return the canonical path.
fn script(name: &str, source: &str) -> PathBuf {
    let path = scratch(name).join("app.ts");
    fs::write(&path, source).expect("write app.ts");
    path.canonicalize().expect("canonical path")
}

/// `alu run --headless <path>`, with the environment cleared of anything
/// that would change the backend or arm the smoke timer.
fn run_headless(path: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_alu"))
        .args(["run", "--headless"])
        .arg(path)
        .env_remove("ALUMINIUM_HEADLESS")
        .env_remove("ALUMINIUM_SMOKE_MS")
        .output()
        .expect("spawn alu")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// 1-based line of the first line of `source` containing `marker`.
fn line_of(source: &str, marker: &str) -> usize {
    source
        .lines()
        .position(|line| line.contains(marker))
        .expect("marker present")
        + 1
}

/// A script that recurses without end is an error with its place, not the
/// end of the process: the main thread has more stack than a script may use.
#[test]
fn endless_recursion_is_reported() {
    let path = script(
        "endless-recursion",
        "function deeper(n: number): number {\n  return deeper(n + 1) + 1;\n}\ndeeper(0);\n",
    );
    let out = run_headless(&path);
    let error = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{error}");
    assert!(
        error.contains("Maximum call stack size exceeded"),
        "{error}"
    );
    assert!(error.contains("app.ts:2"), "{error}");
}

#[test]
fn a_healthy_script_exits_zero() {
    let path = script(
        "healthy",
        r#"
import { Column, Text, run } from 'aluminium';
run({ title: 'Fine' }, () => Column(Text('hello')));
"#,
    );
    let out = run_headless(&path);
    assert!(out.status.success(), "stderr: {}", text(&out.stderr));
    assert_eq!(text(&out.stderr), "");
}

/// `announce()` at the top of a module, before anything runs, says that
/// nothing is read and leaves the app to start; in the root it is sent.
#[test]
fn announcing_before_run_does_not_stop_the_app() {
    let path = script(
        "announce-early",
        r#"
import { Column, Text, announce, run } from 'aluminium';
console.log('early', announce(''), announce('Too early'));
run({ title: 'Early' }, () => {
  console.log('root', announce(''), announce('Ready'));
  return Column(Text('hello'));
});
console.log('declared', announce(''), announce('Still too early'));
"#,
    );
    let out = run_headless(&path);
    assert_eq!(text(&out.stderr), "");
    assert_eq!(
        text(&out.stdout),
        "early false false\ndeclared false false\nroot false true\n"
    );
    assert!(out.status.success());
}

#[test]
fn a_throwing_root_exits_nonzero_and_names_the_typescript_line() {
    let source = r#"
import { Column, Text, run } from 'aluminium';

interface Settings {
  verbose: boolean;
}
type Unused = string;

run({ title: 'Broken root' }, () => {
  const settings: Settings = { verbose: true };
  if (settings.verbose) {
    throw new Error('root builder failed'); // THROW-HERE
  }
  return Column(Text('never'));
});
"#;
    let path = script("rootthrow", source);
    let out = run_headless(&path);
    let stderr = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "stderr: {stderr}");
    assert!(
        stderr.contains("aluminium: error while building the UI root: root builder failed"),
        "stderr: {stderr}"
    );
    let location = format!("{}:{}:", path.display(), line_of(source, "THROW-HERE"));
    assert!(
        stderr.contains(&location),
        "expected {location} in stderr: {stderr}"
    );
    assert!(
        stderr.contains("alu: script error: the app reported an uncaught error (see above)"),
        "stderr: {stderr}"
    );
}

#[test]
fn an_unknown_view_kind_exits_nonzero() {
    let path = script(
        "unknownkind",
        r#"
import { Column, run } from 'aluminium';
run({ title: 'Unknown' }, () => Column({ kind: 'marquee' } as any));
"#,
    );
    let out = run_headless(&path);
    let stderr = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "stderr: {stderr}");
    assert!(
        stderr.contains("unknown view kind 'marquee'"),
        "stderr: {stderr}"
    );
}

#[test]
fn an_unhandled_rejection_during_startup_exits_nonzero() {
    let path = script(
        "rejection",
        r#"
import { Column, run } from 'aluminium';
run({ title: 'Rejected' }, () => {
  Promise.reject(new Error('nobody caught this'));
  return Column();
});
"#,
    );
    let out = run_headless(&path);
    let stderr = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "stderr: {stderr}");
    assert!(
        stderr.contains("uncaught error in promise (async handler?): nobody caught this"),
        "stderr: {stderr}"
    );
}

#[test]
fn several_errors_are_counted() {
    let path = script(
        "several",
        r#"
import { Column, Dyn, run } from 'aluminium';
run({ title: 'Several' }, () =>
  Column(
    Dyn(() => { throw new Error('first'); }),
    Dyn(() => { throw new Error('second'); }),
  ),
);
"#,
    );
    let out = run_headless(&path);
    let stderr = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "stderr: {stderr}");
    assert!(
        stderr.contains("alu: script error: the app reported 2 uncaught errors (see above)"),
        "stderr: {stderr}"
    );
}

#[test]
fn a_throwing_module_body_is_reported_once() {
    let path = script(
        "modulethrow",
        r#"
throw new Error('top-level failure');
"#,
    );
    let out = run_headless(&path);
    let stderr = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "stderr: {stderr}");
    assert_eq!(
        stderr.matches("top-level failure").count(),
        1,
        "reported exactly once: {stderr}"
    );
}

#[test]
fn console_writes_to_stdout_and_stderr() {
    let source = r#"
import { Column, run } from 'aluminium';

console.log('log', 1, true, null, undefined, [1, 'two'], { a: { b: 1 } });
console.info('%s has %d items costing %f', 'cart', 3, 1.5);
console.warn('careful');
console.error(new Error('shown, not thrown')); // ERROR-LINE
console.group('group');
console.log('indented');
console.groupEnd();
console.count();
console.count();
console.assert(1 + 1 === 2, 'never printed');
console.assert(false, 'printed');

run({ title: 'Console' }, () => Column());
"#;
    let path = script("console", source);
    let out = run_headless(&path);
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert!(
        out.status.success(),
        "console output is not an error: {stderr}"
    );
    assert_eq!(
        stdout,
        "log 1 true null undefined [ 1, 'two' ] { a: { b: 1 } }\n\
         cart has 3 items costing 1.5\n\
         group\n  indented\n\
         default: 1\n\
         default: 2\n"
    );
    assert!(
        stderr.starts_with("careful\nError: shown, not thrown\n"),
        "{stderr}"
    );
    let location = format!("{}:{}:", path.display(), line_of(source, "ERROR-LINE"));
    assert!(
        stderr.contains(&location),
        "error stacks are source-mapped ({location}): {stderr}"
    );
    assert!(stderr.ends_with("Assertion failed: printed\n"), "{stderr}");
}

#[test]
fn build_still_prints_javascript() {
    let path = script(
        "build",
        "const n: number = 1;\nexport const doubled = n * 2;\n",
    );
    let out = Command::new(env!("CARGO_BIN_EXE_alu"))
        .arg("build")
        .arg(&path)
        .output()
        .expect("spawn alu");
    assert!(out.status.success(), "stderr: {}", text(&out.stderr));
    let js = text(&out.stdout);
    assert!(js.contains("const n = 1;"), "{js}");
    assert!(!js.contains(": number"), "{js}");
}

/// Regression: an unrelated *handled* rejection must not erase a genuine
/// unhandled one. QuickJS frees the first promise after the tracker records
/// it and reuses the address for the second, so keying pending rejections by
/// a raw address let the second promise's "handled" notification remove the
/// first's entry, and the run exited 0. Repeated so the reuse is exercised.
#[test]
fn a_handled_rejection_never_erases_an_unhandled_one() {
    let path = script(
        "tworejections",
        r#"
import { Column, run } from 'aluminium';
Promise.reject('unhandled');
Promise.reject('handled').catch(() => {});
run({ title: 'Two rejections' }, () => Column());
"#,
    );
    for attempt in 1..=50 {
        let out = run_headless(&path);
        let stderr = text(&out.stderr);
        assert_eq!(
            out.status.code(),
            Some(1),
            "attempt {attempt}: the unhandled rejection was lost; stderr: {stderr}"
        );
        assert!(
            stderr.contains("uncaught error in promise (async handler?): exception: unhandled"),
            "attempt {attempt}: stderr: {stderr}"
        );
        assert!(!stderr.contains("handled'"), "attempt {attempt}: {stderr}");
        assert_eq!(
            stderr.matches("uncaught error in promise").count(),
            1,
            "attempt {attempt}: only the unhandled one is reported: {stderr}"
        );
    }
}

/// `alu winui stage` fetches nothing before Microsoft's licence is accepted,
/// and off Windows it says at once that it cannot work there.
#[test]
fn winui_stage_says_what_it_needs_before_it_fetches() {
    let dir = scratch("winui-stage");
    let output = Command::new(env!("CARGO_BIN_EXE_alu"))
        .args(["winui", "stage"])
        .arg(dir.join("app"))
        .env("ALUMINIUM_WINUI_CACHE", dir.join("cache"))
        .output()
        .expect("spawn alu");
    let error = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{error}");
    let expected = if cfg!(windows) {
        "--accept-microsoft-licence"
    } else {
        "on Windows only"
    };
    assert!(error.contains(expected), "{error}");
    assert_eq!(fs::read_dir(&dir).expect("the scratch dir").count(), 0);
}

/// This alu has no runtime beside it.
#[test]
fn winui_check_names_what_is_missing() {
    let output = Command::new(env!("CARGO_BIN_EXE_alu"))
        .args(["winui", "check"])
        .output()
        .expect("spawn alu");
    let error = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{error}");
    let expected = if cfg!(windows) {
        // The stage's list, which is looked for first.
        "winui-files.txt is missing"
    } else {
        "WinUI runs on Windows only"
    };
    assert!(error.contains(expected), "{error}");
}
