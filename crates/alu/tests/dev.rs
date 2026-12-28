//! `alu dev` end to end, on the headless backend: files are saved, and what
//! it prints is read.
#![cfg(feature = "dev")]

use serde_json::Value;
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

const APP: &str = "import { run, ui } from 'aluminium';
import { label } from './label';
run({ title: 'Dev' }, () => ui.Text({ text: label }));
";

/// An app that `alu dev` runs, ended with the test.
struct Dev {
    dir: PathBuf,
    child: Child,
    lines: Receiver<String>,
    /// What was read of them, for a line that does not come.
    read: RefCell<Vec<String>>,
}

impl Dev {
    fn start(label: &str, args: &[&str]) -> Dev {
        Dev::start_with(label, args, |dir| dir.join("app.ts"))
    }

    /// `entry` makes and names the file that is started, in the directory.
    fn start_with(label: &str, args: &[&str], entry: impl Fn(&Path) -> PathBuf) -> Dev {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("alu dev test {} {n}", std::process::id()));
        std::fs::create_dir_all(dir.join("pinned")).expect("a directory");
        std::fs::write(dir.join("app.ts"), APP).expect("a file");
        std::fs::write(dir.join("label.ts"), label).expect("a file");
        std::fs::write(dir.join("pinned/p.ts"), "export const p = 1;").expect("a file");
        let mut child = Command::new(env!("CARGO_BIN_EXE_alu"))
            .args(["dev", "--headless", "--poll", "20"])
            .args(args)
            .arg(entry(&dir))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("alu starts");
        let (tell, lines) = channel();
        let read = |from: Box<dyn Read + Send>| {
            let tell = tell.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(from).lines().map_while(Result::ok) {
                    let _ = tell.send(line);
                }
            });
        };
        read(Box::new(child.stdout.take().expect("piped")));
        read(Box::new(child.stderr.take().expect("piped")));
        Dev {
            dir,
            child,
            lines,
            read: RefCell::default(),
        }
    }

    fn save(&self, path: &str, text: &str) {
        std::fs::write(self.dir.join(path), text).expect("a file");
    }

    fn line(&self) -> String {
        let line = self.lines.recv_timeout(Duration::from_secs(20));
        let line = line.unwrap_or_else(|e| {
            let read = self.read.borrow().join("\n");
            panic!("no line in time ({e}), after:\n{read}")
        });
        self.read.borrow_mut().push(line.clone());
        line
    }

    /// Read until a line has `text`, and return all of them.
    fn until(&self, text: &str) -> String {
        let mut all = String::new();
        while !all.contains(text) {
            all += &self.line();
            all.push('\n');
        }
        all
    }

    /// The next event of this name (`--json`).
    fn event(&self, name: &str) -> Value {
        loop {
            let line = self.line();
            let event: Value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("{line}"));
            if event["event"] == name {
                return event["data"].clone();
            }
        }
    }
}

impl Drop for Dev {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_save_is_shown_and_a_broken_one_changes_nothing() {
    let dev = Dev::start("export const label = 'one';", &[]);
    dev.until("what you save shows at once");
    dev.save("label.ts", "export const label = 'two';");
    dev.until("version 1 in ");
    dev.save("label.ts", "// here\nexport const label = ;\n// there");
    let text = dev.until("   3 | // there");
    assert!(
        text.starts_with("alu dev: not applied; the version before runs on\nlabel.ts:2:22: "),
        "{text}"
    );
    assert!(
        text.contains("\n     1 | // here\n>    2 | export const label = ;\n"),
        "{text}"
    );
    // Back to what runs: the error is over.
    dev.save("label.ts", "export const label = 'two';");
    dev.until("version 3 in ");
}

#[test]
fn a_file_that_is_missing_is_waited_for() {
    let dev = Dev::start("export * from './more';", &["--json"]);
    // It does not even start.
    let error = dev.event("error");
    assert_eq!(
        (&error["kind"], &error["at"]["path"]),
        (&"resolve".into(), &"label.ts".into()),
        "{error}"
    );
    dev.save("more.ts", "export const label = 'more';");
    while dev.event("status")["state"] != "running" {}
    dev.save("more.ts", "export * from './deep';");
    assert_eq!(dev.event("result")["reason"], "load");
    dev.save("deep.ts", "export const label = 'deep';");
    let result = dev.event("result");
    assert_eq!(result["outcome"], "applied", "{result}");
}

/// A save empties the file and then writes it. On a busy machine there may be
/// some time in between, and what is read then is no save.
#[test]
fn a_save_that_takes_its_time_is_one_save() {
    let dev = Dev::start("export const label = 'one';", &["--json"]);
    while dev.event("status")["state"] != "running" {}
    // What the watcher sees first is no save, and is over by then.
    std::thread::sleep(Duration::from_millis(300));
    dev.save("label.ts", "");
    std::thread::sleep(Duration::from_millis(200));
    dev.save("label.ts", "export const label = 'two';");
    let result = dev.event("result");
    assert_eq!(
        (&result["outcome"], &result["version"]),
        (&"applied".into(), &1.into()),
        "{result}"
    );
}

#[cfg(unix)]
#[test]
fn an_entry_that_is_a_link_has_its_files_beside_what_it_leads_to() {
    let dev = Dev::start_with("export const label = 'one';", &[], |dir| {
        std::fs::create_dir(dir.join("links")).expect("a directory");
        let link = dir.join("links/start.ts");
        std::os::unix::fs::symlink(dir.join("app.ts"), &link).expect("a link");
        link
    });
    dev.until("what you save shows at once");
    dev.save("label.ts", "export const label = ;");
    let text = dev.until(">    1 | ");
    assert!(text.contains(">    1 | export const label = ;"), "{text}");
    dev.save("label.ts", "export const label = 'two';");
    dev.until("version 2 in ");
}

#[test]
fn a_first_version_that_never_ends_is_given_up_and_waited_for() {
    let dev = Dev::start(
        "while (true) {} export const label = 1;",
        &["--json", "--load-timeout", "300"],
    );
    let error = dev.event("error");
    assert_eq!(error["kind"], "timeout", "{error}");
    dev.save("label.ts", "export const label = 'one';");
    while dev.event("status")["state"] != "running" {}
    dev.save("label.ts", "export const label = 'two';");
    assert_eq!(dev.event("result")["version"], 1);
}

#[test]
fn a_change_to_a_pinned_file_starts_the_app_again() {
    let dev = Dev::start(
        "export const label = 'one'; import './pinned/p';",
        &["--json", "--pin", "pinned/**"],
    );
    while dev.event("status")["state"] != "running" {}
    dev.save("pinned/p.ts", "export const p = 2;");
    assert_eq!(dev.event("restart")["reason"], "pinned");
    while dev.event("status")["state"] != "running" {}
    dev.save("label.ts", "export const label = 'two';");
    assert_eq!(dev.event("result")["version"], 1);
}

#[test]
fn strict_goes_back_from_a_version_with_errors() {
    let dev = Dev::start("export const label = 'one';", &["--strict"]);
    dev.until("what you save shows at once");
    dev.save(
        "label.ts",
        "export const label = () => { throw new Error('no such label'); };",
    );
    let text = dev.until("no such label");
    assert!(text.contains("went back to the version before"), "{text}");
}

#[test]
fn the_bench_prints_its_table_and_ends() {
    let mut dev = Dev::start("export const label = 'one';", &["--bench", "3"]);
    let text = dev.until("save to ops in the core ");
    assert!(text.contains("(3 reloads, ms)"), "{text}");
    assert!(dev.child.wait().expect("it ends").success());
}

/// A directory that goes with this, also when the test fails.
struct Scratch(std::path::PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A run that nobody asked to be in dev mode is not, whatever it is given.
#[test]
fn only_alu_dev_has_dev_mode() {
    let dir = std::env::temp_dir().join(format!("alu no dev {}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let dir = Scratch(dir);
    let app = dir.0.join("app.ts");
    // `keep` binds and the title is the app's own; nothing more is known.
    std::fs::write(&app, "import { run, ui } from 'aluminium'; run({ title: 'Plain' }, () => ui.Text({ text: 'x' }));").expect("a file");
    let mut run = Command::new(env!("CARGO_BIN_EXE_alu"));
    run.args(["run", "--headless", "--dump"]).arg(&app);
    let plain = run.output().expect("alu runs");
    for name in [
        "DEV", "DEV_MODE", "INSPECT", "RELOAD", "HOT", "WATCH", "DEBUG",
    ] {
        run.env(format!("ALUMINIUM_{name}"), "1")
            .env(name, "1")
            .env(format!("ALU_{name}"), "1");
    }
    let armed = run.output().expect("alu runs");
    assert_eq!(
        (&plain.stdout, &plain.stderr),
        (&armed.stdout, &armed.stderr)
    );
    assert!(String::from_utf8_lossy(&plain.stdout).contains("\"title\":\"Plain\""));
    for flag in ["--dev", "--inspect", "--reload", "--watch"] {
        let refused = Command::new(env!("CARGO_BIN_EXE_alu"))
            .args(["run", "--headless", flag])
            .arg(&app)
            .output();
        assert_eq!(refused.expect("alu runs").status.code(), Some(2), "{flag}");
    }
}
