//! `alu dev`: run an app, and show what is saved in the windows that are
//! open. It is three clients of the app's dev session (`aluminium_capi::dev`)
//! and has nothing that another program could not do: a watcher, which sends
//! the files that were saved, a printer, and `--bench`.

use crate::watch::{Timing, Watcher};
use aluminium_capi::dev::{
    text_digest, ChangeSet, DevClient, DevEvent, DevOptions, DevSession, Outcome, Rights,
};
use aluminium_js::ScriptApp;
use clap::Args;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once, PoisonError};
use std::time::{Duration, Instant};

#[derive(Args)]
pub struct DevArgs {
    /// The app's entry file (.ts, .js, .tsx or .jsx).
    file: PathBuf,
    /// The directory of the files that are reloaded [default: the entry
    /// file's]. A change outside of it is not seen.
    #[arg(long, value_name = "DIR")]
    root: Option<PathBuf>,
    /// Load the modules that match only once ('src/terminal/**', from the
    /// root; may be repeated). What they made goes on over reloads, and a
    /// change to one restarts the app.
    #[arg(long, value_name = "GLOB")]
    pin: Vec<String>,
    /// Go back at once from a version that reports an error while it draws,
    /// instead of showing it with its errors.
    #[arg(long)]
    strict: bool,
    /// How often to look at the files, in milliseconds.
    #[arg(long, value_name = "MS", default_value_t = 100)]
    poll: u64,
    /// How long nothing may change before a save counts, in milliseconds, so
    /// that "save all" is one change.
    #[arg(long, value_name = "MS", default_value_t = 30)]
    debounce: u64,
    /// How long a version may take to load, in milliseconds, before it is
    /// given up.
    #[arg(long, value_name = "MS", default_value_t = 5000)]
    load_timeout: u64,
    /// How long one event may keep the app's code busy, in milliseconds,
    /// before the code is ended; 0 for no limit.
    #[arg(long, value_name = "MS", default_value_t = 10000)]
    turn_timeout: u64,
    /// Print what happens as JSON, one object for each line of stdout.
    #[arg(long)]
    json: bool,
    /// Run on the in-memory headless backend, without a window.
    #[arg(long)]
    headless: bool,
    /// Reload the app this many times, as if its entry file was saved, print
    /// how long each part took, and quit. No file of the app is written.
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    bench: Option<u32>,
}

/// What ends the process so that it can start again with the same arguments.
static RESTART: AtomicBool = AtomicBool::new(false);
static START: Once = Once::new();

pub fn run(args: DevArgs) -> Result<ExitCode, aluminium::AluError> {
    let quit: Arc<Mutex<Option<DevClient>>> = Arc::default();
    let mut options = DevOptions::default();
    options.root = args.root.clone();
    options.pinned = args.pin.clone();
    options.load_timeout = Duration::from_millis(args.load_timeout);
    options.turn_timeout =
        (args.turn_timeout > 0).then(|| Duration::from_millis(args.turn_timeout));
    let client = quit.clone();
    options.on_restart = Some(Box::new(move |_| {
        RESTART.store(true, Ordering::SeqCst);
        if let Some(client) = &*client.lock().unwrap_or_else(PoisonError::into_inner) {
            client.start("stop", json!({}), Box::new(|_| {}));
        }
        // The app ends its own way, if it still can.
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(3));
            restart_once(&START, start_again);
        });
    }));
    let session = DevSession::new(options);
    *quit.lock().unwrap_or_else(PoisonError::into_inner) = Some(session.client(Rights::ALL));

    // The session's own: where the entry file is, not a link to it.
    let entry = args.file.canonicalize().unwrap_or(args.file.clone());
    let dir = match &args.root {
        Some(root) => root.canonicalize().unwrap_or(root.clone()),
        None => entry.parent().map(Into::into).unwrap_or_default(),
    };
    let printer = session.client(Rights::READ);
    if args.bench.is_none() {
        let started = AtomicBool::new(false);
        let (dir, json) = (dir.clone(), args.json);
        printer.on_event(move |event| match json {
            true => println!("{}", json!(event)),
            false => print(event, &dir, &started),
        });
    }

    let timing = Timing {
        poll: Duration::from_millis(args.poll.max(1)),
        quiet: Duration::from_millis(args.debounce),
        ..Timing::default()
    };
    let script = loop {
        match aluminium_js::load_app_dev(&args.file, &session) {
            Ok(script) => break script,
            // The session has it, and with it the files to wait for.
            Err(_) if session.failure().is_some() && args.bench.is_none() => {
                wait_for_a_save(&session, &dir, timing);
            }
            Err(e) => return Err(e),
        }
    };
    let strict = args.strict;
    let saves = session.clone();
    match args.bench {
        None => drop(std::thread::spawn(move || {
            follow(&saves, &dir, timing, strict)
        })),
        Some(n) => drop(std::thread::spawn(move || {
            bench(&saves, timing, n);
            saves
                .client(Rights::ALL)
                .start("stop", json!({}), Box::new(|_| {}));
        })),
    }
    if args.headless {
        headless(script);
    } else {
        script.app.run()?;
    }
    if RESTART.load(Ordering::SeqCst) {
        restart_once(&START, start_again);
    }
    Ok(ExitCode::SUCCESS)
}

/// Run on the headless backend, in real time.
fn headless(script: ScriptApp) {
    let mut ui = script.app.headless();
    let mut last = Instant::now();
    while !ui.is_quit() {
        std::thread::sleep(Duration::from_millis(2));
        let passed = last.elapsed().as_millis() as u64;
        last += Duration::from_millis(passed);
        ui.advance_timers(passed);
        ui.settle();
    }
}

/// The normal exit and its timeout can both get here. On Windows the
/// parent stays alive waiting for the child, even after a timely exit.
fn restart_once(once: &Once, start: impl FnOnce()) {
    once.call_once(start);
}

#[test]
fn exit_and_timeout_start_one_replacement() {
    let once = Once::new();
    let mut starts = 0;
    restart_once(&once, || starts += 1);
    restart_once(&once, || starts += 1);
    assert_eq!(starts, 1);
}

fn start_again() {
    let mut args = std::env::args_os();
    let program =
        std::env::current_exe().unwrap_or_else(|_| args.next().unwrap_or_default().into());
    let mut again = std::process::Command::new(program);
    again.args(std::env::args_os().skip(1));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let error = again.exec();
        eprintln!("alu dev: cannot start again: {error}");
        std::process::exit(1);
    }
    #[cfg(not(unix))]
    match again.status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(error) => {
            eprintln!("alu dev: cannot start again: {error}");
            std::process::exit(1);
        }
    }
}

// ---------------------------------------------------------------------------
// The watcher.

/// The answer to a request that needs no reload.
fn ask(client: &DevClient, method: &str) -> Value {
    let (tell, told) = std::sync::mpsc::channel();
    client.start(
        method,
        json!({}),
        Box::new(move |answer| drop(tell.send(answer))),
    );
    told.recv().ok().and_then(Result::ok).unwrap_or_default()
}

/// Return once a file of the version that failed to start is another than
/// the one that failed.
fn wait_for_a_save(session: &DevSession, dir: &Path, timing: Timing) {
    let status = ask(&session.client(Rights::READ), "status");
    let modules = status["failed"]["modules"].as_array().into_iter().flatten();
    let failed: BTreeMap<&str, &str> = modules
        .filter_map(|m| Some((m["path"].as_str()?, m["digest"].as_str()?)))
        .collect();
    let paths = session.watched();
    let mut watcher = Watcher::new(dir.into(), timing);
    loop {
        if let Some(changed) = watcher.look(&paths, Instant::now()) {
            let now = |path: &String| {
                std::fs::read_to_string(dir.join(path))
                    .ok()
                    .map(|t| text_digest(&t))
            };
            let news = changed
                .iter()
                .any(|path| now(path).as_deref() != failed.get(path.as_str()).copied());
            if news && watcher.unchanged(&changed) {
                return;
            }
        }
        std::thread::sleep(watcher.pause());
    }
}

/// Send each save of a file of the app, until the app ends.
fn follow(session: &DevSession, dir: &Path, timing: Timing, strict: bool) {
    let client = session.client(Rights::READ | Rights::REPLACE);
    let mut watcher = Watcher::new(dir.into(), timing);
    // What was saved since the version that runs was made.
    let mut saved = BTreeSet::new();
    // The change that failed, if the last one did.
    let mut failed: Option<BTreeMap<String, Option<String>>> = None;
    loop {
        std::thread::sleep(watcher.pause());
        let Some(changed) = watcher.look(&session.watched(), Instant::now()) else {
            continue;
        };
        saved.extend(changed);
        let base = match client.digest() {
            Ok(base) if !base.is_empty() => base,
            _ => continue,
        };
        let mut change = match ChangeSet::from_files(dir, &saved, "save", base) {
            Ok(change) => change,
            Err(e) => {
                eprintln!("alu dev: {e}");
                continue;
            }
        };
        if !watcher.unchanged(&saved) {
            continue;
        }
        change.strict = strict;
        let modules = session.modules();
        change.files.retain(|path, text| match modules.get(path) {
            Some((digest, _)) => text.as_deref().map(text_digest).as_ref() != Some(digest),
            None => text.is_some(),
        });
        let news = match &failed {
            Some(before) => *before != change.files,
            None => !change.files.is_empty(),
        };
        if !news {
            continue;
        }
        let files = change.files.clone();
        match client.apply(&change) {
            Ok(result) if result.outcome == Outcome::Applied => {
                failed = None;
                saved.clear();
            }
            // The next save belongs to the new process. Retrying it here
            // would also submit the pinned change again.
            Ok(result) if result.outcome == Outcome::NeedsRestart => return,
            Ok(_) => failed = Some(files),
            // It started, but not whole: an error in its first version.
            Err(_) => {
                client.start("restart", json!({}), Box::new(|_| {}));
                return;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The printer.

fn print(event: &DevEvent, dir: &Path, started: &AtomicBool) {
    let data = &event.data;
    let list = |name: &str| data[name].as_array().cloned().unwrap_or_default();
    match event.event {
        "status" if data["state"] == "running" || data["state"] == "error" => {
            if !started.swap(true, Ordering::Relaxed) {
                eprintln!("alu dev: running; what you save shows at once");
            }
        }
        "error" => eprintln!("{}", error_text(data, dir)),
        "restart" => eprintln!("alu dev: starting again ({})", restart_reason(data)),
        "result" => {
            let ms = &data["ms"];
            let total = ms["applied"].as_f64().unwrap_or_else(|| {
                ["load", "build", "commit"]
                    .iter()
                    .filter_map(|n| ms[n].as_f64())
                    .sum()
            });
            match data["outcome"].as_str() {
                Some("applied") => {
                    eprintln!("alu dev: version {} in {total:.0} ms", data["version"])
                }
                Some("needsRestart") if data["reason"] == "restoreFailed" => {
                    eprintln!(
                        "alu dev: the new version reported errors, and the one before did not come back whole"
                    );
                }
                Some("needsRestart") => {}
                _ if data["reason"] == "revertedAfterErrors" => {
                    eprintln!(
                        "alu dev: went back to the version before, as the new one reported errors"
                    );
                }
                _ => eprintln!("alu dev: not applied; the version before runs on"),
            }
            for error in list("errors").iter().chain(&list("runtimeErrors")) {
                eprintln!("{}", error_text(error, dir));
            }
            for note in notes(data) {
                eprintln!("  {note}");
            }
        }
        _ => {}
    }
}

fn restart_reason(data: &Value) -> &'static str {
    match data["reason"].as_str() {
        Some("pinned") => "a pinned file changed",
        Some("commitFailed") => "the change was applied only in part",
        Some("unresponsive") => "the app does not answer",
        _ => "asked to",
    }
}

/// What a reload did not keep, or worked around.
fn notes(result: &Value) -> Vec<String> {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let mut notes = Vec::new();
    for signal in list(&result["lost"]["signals"]) {
        let why = match signal["reason"].as_str() {
            Some("shape") => "its first value is of another kind now",
            Some("notPlainData") => "it holds more than plain data",
            Some("tooLarge") => "it holds too much",
            Some("version") => "its key has another version now, and no `migrate`",
            Some("ambiguous") => signal["advice"].as_str().unwrap_or("it is one of several"),
            // Its line was edited: that is what one does.
            _ => continue,
        };
        let at = signal["at"].as_str().unwrap_or("?");
        notes.push(match signal["count"].as_u64() {
            Some(count) => format!("the {count} signals of {at} start anew: {why}"),
            None => format!("the signal of {at} starts anew: {why}"),
        });
    }
    for what in list(&result["lost"]["remounted"]) {
        notes.push(format!("{} was made anew", what.as_str().unwrap_or("?")));
    }
    for what in list(&result["ignored"]) {
        notes.push(format!(
            "{}: an open window does not follow this",
            what.as_str().unwrap_or("?")
        ));
    }
    notes.extend(
        list(&result["warnings"])
            .iter()
            .filter_map(|w| w.as_str().map(Into::into)),
    );
    notes
}

/// `path:line:column: message`, and the lines around it.
fn error_text(error: &Value, dir: &Path) -> String {
    let message = error["message"].as_str().unwrap_or_default();
    let Some(path) = error["at"]["path"].as_str() else {
        return message.into();
    };
    let number = |name: &str| error["at"][name].as_u64().unwrap_or(1) as usize;
    let (line, column) = (number("line"), number("column"));
    let mut text = format!("{path}:{line}:{column}: {message}");
    if let Some(context) = error["context"].as_str() {
        text += &format!(" (in: {context})");
    }
    let source = std::fs::read_to_string(dir.join(path)).unwrap_or_default();
    let first = line.saturating_sub(1).max(1);
    for (i, code) in source
        .lines()
        .enumerate()
        .skip(first - 1)
        .take(line + 2 - first)
    {
        let mark = if i + 1 == line { '>' } else { ' ' };
        text += &format!("\n{mark} {:>4} | {code}", i + 1);
    }
    text
}

// ---------------------------------------------------------------------------
// `--bench`.

/// Publish a complete save in the bench copy. Truncating the watched
/// entry in place can look like a save of an empty module if the writer
/// is descheduled for longer than the watcher's quiet period.
fn save_bench_entry(entry: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;

    let staged = entry.with_added_extension("alu-save");
    std::fs::File::create_new(&staged)?.write_all(text.as_bytes())?;
    std::fs::rename(staged, entry)
}

/// Save the entry file `n` times, in a copy that the watcher looks at.
fn bench(session: &DevSession, timing: Timing, n: u32) {
    let client = session.client(Rights::READ | Rights::REPLACE);
    let results = client.events();
    // The app starts.
    let entry = loop {
        std::thread::sleep(Duration::from_millis(10));
        if client.digest().is_ok_and(|d| !d.is_empty()) {
            break ask(&client, "hello")["app"]
                .as_str()
                .unwrap_or_default()
                .to_string();
        }
    };
    let dir = std::env::temp_dir().join(format!("alu-dev-bench-{}", std::process::id()));
    let write = |path: &str, text: &str| -> std::io::Result<()> {
        let file = dir.join(path);
        std::fs::create_dir_all(file.parent().unwrap_or(&dir))?;
        std::fs::write(file, text)
    };
    let mut entry_text = String::new();
    for path in session.modules().keys() {
        let text = session.source(path).unwrap_or_default();
        if let Err(e) = write(path, &text) {
            eprintln!("alu dev: --bench: {e}");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        if *path == entry {
            entry_text = text;
        }
    }
    let entry = dir.join(entry);
    let (watched, looked_at) = (session.clone(), dir.clone());
    std::thread::spawn(move || follow(&watched, &looked_at, timing, false));
    std::thread::sleep(timing.poll * 3);

    let names = [
        "save to apply",
        "load",
        "build",
        "commit",
        "apply to ops in the core",
        "save to ops in the core",
    ];
    let mut spans = vec![Vec::new(); names.len()];
    for i in 0..n {
        // Not in step with the poll.
        std::thread::sleep(timing.poll.mul_f64(f64::from(i * 37 % 100) / 100.0));
        let saved = Instant::now();
        if let Err(e) = save_bench_entry(&entry, &format!("{entry_text}\n// {i}\n")) {
            eprintln!("alu dev: --bench: {e}");
            break;
        }
        let answer = loop {
            match results.recv_timeout(Duration::from_secs(20)) {
                Ok(event) if event.event == "result" => break event.data,
                Ok(_) => {}
                Err(_) => {
                    eprintln!("alu dev: --bench: no answer");
                    let _ = std::fs::remove_dir_all(&dir);
                    return;
                }
            }
        };
        let total = saved.elapsed().as_secs_f64() * 1000.0;
        if answer["outcome"] != "applied" {
            eprintln!("alu dev: --bench: {answer}");
            break;
        }
        let ms = |name: &str| answer["ms"][name].as_f64().unwrap_or_default();
        let all = [
            total - ms("applied"),
            ms("load"),
            ms("build"),
            ms("commit"),
            ms("applied"),
            total,
        ];
        for (span, ms) in spans.iter_mut().zip(all) {
            span.push(ms);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    println!(
        "{:<26} {:>8} {:>8}   ({} reloads, ms)",
        "",
        "p50",
        "p95",
        spans[0].len()
    );
    for (name, mut span) in names.into_iter().zip(spans) {
        span.sort_by(f64::total_cmp);
        let at = |p: f64| {
            span.get(((span.len() as f64 * p).ceil() as usize).max(1) - 1)
                .copied()
                .unwrap_or(f64::NAN)
        };
        println!("{name:<26} {:>8.1} {:>8.1}", at(0.5), at(0.95));
    }
}

/// Keep a second name for the file the watcher was reading. A save
/// that truncated that file in place would change both names.
#[test]
fn a_bench_save_replaces_the_file_in_one_step() {
    let dir = std::env::temp_dir().join(format!("alu bench save {}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("app.ts");
    let previous = dir.join("previous");
    std::fs::write(&entry, "first").unwrap();
    std::fs::hard_link(&entry, &previous).unwrap();
    save_bench_entry(&entry, "second").unwrap();
    let before = std::fs::read_to_string(previous).unwrap();
    let after = std::fs::read_to_string(entry).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(before, "first");
    assert_eq!(after, "second");
}

/// On Windows the old process stays alive waiting for the new one. Its
/// watcher must have finished even though the process hasn't.
#[test]
fn a_pinned_change_ends_the_watcher() {
    use std::sync::mpsc::channel;

    let dir = std::env::temp_dir().join(format!("alu pinned {}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("app.ts");
    let pinned = dir.join("p.ts");
    std::fs::write(
        &entry,
        "import { run, ui } from 'aluminium'; import './p'; run({ title: 'Test' }, () => ui.Text({ text: 'x' }));",
    )
    .unwrap();
    std::fs::write(&pinned, "export const p = 1;").unwrap();
    let mut options = DevOptions::default();
    options.pinned.push("p.ts".into());
    let (restart, requested) = channel();
    options.on_restart = Some(Box::new(move |reason| restart.send(reason).unwrap()));
    let session = DevSession::new(options);
    let _ui = aluminium_js::load_app_dev(&entry, &session)
        .unwrap()
        .app
        .headless();
    std::fs::write(pinned, "export const p = 2;").unwrap();
    let (done, finished) = channel();
    let root = dir.clone();
    std::thread::spawn(move || {
        follow(&session, &root, Timing::default(), false);
        done.send(()).unwrap();
    });
    let reason = requested.recv_timeout(Duration::from_secs(10));
    let ended = finished.recv_timeout(Duration::from_secs(3));
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(reason.unwrap(), aluminium_capi::dev::RestartReason::Pinned);
    ended.expect("the old watcher must leave subsequent saves to the new app");
}
