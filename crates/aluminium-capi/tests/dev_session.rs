//! The dev session with an app that is not there: a stand-in that loads the
//! modules of a version as a host does, and says what the text of its entry
//! module tells it to say. What a real app does is tested by its hosts.
#![cfg(feature = "dev")]

use aluminium_capi::dev::{
    AppLink, ChangeSet, DevClient, DevError, DevOptions, DevResult, DevSession, ErrorKind, Outcome,
    Reason, Rights,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("alu session {} {n}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory");
        Dir(dir.canonicalize().expect("its path"))
    }
    fn write(&self, path: &str, text: &str) -> &Dir {
        let file = self.0.join(path);
        std::fs::create_dir_all(file.parent().expect("a parent")).expect("a directory");
        std::fs::write(file, text).expect("a file");
        self
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct App {
    session: DevSession,
    client: DevClient,
    restarts: Arc<Mutex<Vec<Value>>>,
}

fn ask(session: &DevSession, question: Value) -> Value {
    serde_json::from_str(&session.ask(&question.to_string())).expect("JSON")
}

/// Load `path` and what it imports (`import './x';`, one on a line).
fn load(session: &DevSession, version: u64, path: &str, seen: &mut BTreeSet<String>) -> Value {
    if !seen.insert(path.into()) {
        return Value::Null;
    }
    let source = ask(
        session,
        json!({ "type": "source", "version": version, "path": path }),
    );
    for line in source["text"].as_str().unwrap_or_default().lines() {
        let name = line.strip_prefix("import '");
        let Some(name) = name.and_then(|l| l.strip_suffix("';")) else {
            continue;
        };
        let found = ask(
            session,
            json!({ "type": "resolve", "version": version, "from": path, "specifier": name }),
        );
        if !found["error"].is_null() {
            return found["error"].clone();
        }
        if let Some(path) = found["path"].as_str() {
            let error = load(session, version, path, seen);
            if !error.is_null() {
                return error;
            }
        }
    }
    Value::Null
}

impl App {
    fn open(entry: &Path, options: Value) -> App {
        let options = DevOptions::from_json(&options.to_string()).expect("options");
        let session = DevSession::new(options);
        let script = Arc::new(Mutex::new(None::<DevSession>));
        let of = script.clone();
        let link = AppLink {
            host: "test".into(),
            headless: true,
            entry: entry.into(),
            send: Box::new(move |message| {
                let message: Value = serde_json::from_str(&message).expect("JSON");
                let version = message["version"].as_u64().expect("a version");
                let session = of.lock().unwrap().clone().expect("the session");
                std::thread::spawn(move || answer(&session, version));
                true
            }),
            quit: Box::new(|| {}),
            settled: None,
        };
        *script.lock().unwrap() = Some(session.clone());
        let (_, name) = session.bind(link).expect("it is bound");
        let error = load(&session, 0, &name, &mut BTreeSet::new());
        assert!(error.is_null(), "{error}");
        let started = json!({ "type": "started", "runtimeErrors": [], "windows": [] });
        session.reply(&started.to_string()).expect("a reply");
        let client = session.client(Rights::ALL);
        let restarts = Arc::new(Mutex::new(Vec::new()));
        let to = restarts.clone();
        client.on_event(move |e| {
            if e.event == "restart" {
                to.lock().unwrap().push(e.data.clone());
            }
        });
        App {
            session,
            client,
            restarts,
        }
    }

    fn apply(&self, files: &[(&str, Option<&str>)]) -> DevResult {
        self.apply_with(files, false)
    }

    fn apply_with(&self, files: &[(&str, Option<&str>)], strict: bool) -> DevResult {
        let files = files
            .iter()
            .map(|(p, t)| (p.to_string(), t.map(Into::into)));
        self.client
            .apply(&ChangeSet {
                id: "change".into(),
                base: self.client.digest().expect("the right"),
                files: files.collect(),
                strict,
            })
            .expect("a result")
    }

    fn status(&self) -> Value {
        self.client.request("status", json!({})).expect("a status")
    }

    fn watched(&self) -> Vec<String> {
        self.session.watched().into_iter().collect()
    }

    fn text(&self, path: &str) -> String {
        self.session.source(path).unwrap_or_default()
    }
}

/// What the entry's text says: `throws` as it loads, `fails` as it draws, and
/// `once` (or, as it draws, `whole`) for the second time that it is loaded.
fn answer(session: &DevSession, version: u64) {
    let mut error = load(session, version, "app.ts", &mut BTreeSet::new());
    let source = ask(
        session,
        json!({ "type": "source", "version": version, "path": "app.ts" }),
    );
    let text = source["text"].as_str().unwrap_or_default().to_string();
    let said = |kind: &str, message: &str| {
        json!({ "kind": kind, "message": message, "version": version,
            "at": { "path": "app.ts", "line": 1, "column": 1 } })
    };
    if text.contains("throws") || (text.contains("once") && version > 0) {
        error = said("load", "it throws");
    }
    let reply = if error.is_null() {
        let errors = if text.contains("fails") || (text.contains("whole") && version > 0) {
            json!([said("runtime", "it fails")])
        } else {
            json!([])
        };
        json!({ "type": "result", "version": version, "outcome": "applied", "runtimeErrors": errors })
    } else {
        json!({ "type": "result", "version": version, "outcome": "failed", "reason": "load", "errors": [error] })
    };
    session.reply(&reply.to_string()).expect("a reply");
}

fn reason(result: &DevResult) -> (Outcome, Option<Reason>) {
    (result.outcome, result.reason)
}

// ---------------------------------------------------------------------------
// Which file a path is.

#[cfg(unix)]
#[test]
fn a_link_that_leads_out_of_the_root_is_pinned_in_every_way() {
    use std::os::unix::fs::symlink;
    let out = Dir::new();
    out.write("lib.ts", "out").write("more/x.ts", "out too");
    let dir = Dir::new();
    dir.write("app.ts", "import './lib.ts';\nimport './more/x.ts';\n");
    symlink(out.0.join("lib.ts"), dir.0.join("lib.ts")).unwrap();
    symlink(out.0.join("more"), dir.0.join("more")).unwrap();
    symlink(out.0.join("none.ts"), dir.0.join("none.ts")).unwrap();
    let app = App::open(&dir.0.join("app.ts"), json!({}));
    assert_eq!(app.watched(), ["app.ts", "lib.ts", "more/x.ts"]);
    // Its text, a new file behind the link, and a removal alike.
    for (path, text) in [
        ("lib.ts", Some("new")),
        ("./more/../lib.ts", Some("new")),
        ("more/x.ts", Some("new")),
        ("more/new.ts", Some("new")),
        ("none.ts", Some("new")),
        ("lib.ts", None),
    ] {
        let result = app.apply(&[(path, text)]);
        assert_eq!(
            reason(&result),
            (Outcome::NeedsRestart, Some(Reason::Pinned)),
            "{path}: {result:?}"
        );
        assert_eq!(result.version, 0);
    }
    assert_eq!(app.status()["modules"].as_array().unwrap().len(), 3);
}

#[cfg(unix)]
#[test]
fn a_link_inside_the_root_is_the_file_it_leads_to() {
    use std::os::unix::fs::symlink;
    let dir = Dir::new();
    dir.write("app.ts", "import './link.ts';\nimport './real/lib.ts';\n")
        .write("real/lib.ts", "one");
    symlink(dir.0.join("real/lib.ts"), dir.0.join("link.ts")).unwrap();
    symlink(dir.0.join("real"), dir.0.join("also")).unwrap();
    let app = App::open(&dir.0.join("app.ts"), json!({ "pinned": ["kept/**"] }));
    assert_eq!(app.watched(), ["app.ts", "real/lib.ts"]);
    for (path, text) in [("link.ts", "two"), ("also/lib.ts", "three")] {
        assert_eq!(app.apply(&[(path, Some(text))]).outcome, Outcome::Applied);
        assert_eq!(app.text("real/lib.ts"), text);
    }
    // A new file is named by the directory that is there.
    let result = app.apply(&[
        ("also/new.ts", Some("new")),
        ("app.ts", Some("import './real/new.ts';\n")),
    ]);
    assert_eq!(result.outcome, Outcome::Applied, "{result:?}");
    assert_eq!(app.text("real/new.ts"), "new");
    // The glob is asked about the file, and not about the link to it.
    dir.write("kept/k.ts", "kept");
    symlink(dir.0.join("kept/k.ts"), dir.0.join("k.ts")).unwrap();
    let result = app.apply(&[("k.ts", Some("new"))]);
    assert_eq!(result.reason, Some(Reason::Pinned), "{result:?}");
}

/// Where `App.ts` and `app.ts` are one file, they are one module.
#[test]
fn the_case_of_a_name_is_that_of_the_disk() {
    let dir = Dir::new();
    dir.write("app.ts", "import './Lib.ts';\nimport './lib.ts';\n")
        .write("Lib.ts", "one")
        .write("Kept.ts", "kept");
    if !dir.0.join("lib.ts").exists() {
        return; // Two files, here.
    }
    let app = App::open(&dir.0.join("app.ts"), json!({ "pinned": ["Kept.ts"] }));
    assert_eq!(app.watched(), ["Lib.ts", "app.ts"]);
    assert_eq!(
        app.apply(&[("lib.TS", Some("two"))]).outcome,
        Outcome::Applied
    );
    assert_eq!(app.text("Lib.ts"), "two");
    assert_eq!(
        app.apply(&[("kept.ts", Some("new"))]).reason,
        Some(Reason::Pinned)
    );
    // One that only the version knows.
    app.apply(&[
        ("New.ts", Some("new")),
        ("app.ts", Some("import './new.ts';\nimport './Lib.ts';\n")),
    ]);
    app.apply(&[("NEW.ts", Some("newer"))]);
    assert_eq!(app.text("New.ts"), "newer");
    // Twice in one change: the same text is no matter, two texts are.
    let same = app.apply(&[("LIB.ts", Some("x")), ("lib.ts", Some("x"))]);
    assert_eq!(same.outcome, Outcome::Applied, "{same:?}");
    let two = app.apply(&[("LIB.ts", Some("x")), ("lib.ts", Some("y"))]);
    assert_eq!(
        reason(&two),
        (Outcome::Failed, Some(Reason::Load)),
        "{two:?}"
    );
    assert!(two.errors[0].message.contains("LIB.ts"), "{two:?}");
}

// ---------------------------------------------------------------------------
// What is watched.

#[test]
fn a_file_that_is_no_longer_imported_is_no_longer_watched() {
    let dir = Dir::new();
    dir.write("app.ts", "import './unused.ts';\nimport './lib.ts';\n")
        .write("unused.ts", "u")
        .write("lib.ts", "l");
    let app = App::open(&dir.0.join("app.ts"), json!({}));
    assert_eq!(app.watched(), ["app.ts", "lib.ts", "unused.ts"]);
    // Also one that a client gave a text, which stays for an `import()`.
    app.apply(&[("lib.ts", Some("l2"))]);
    let result = app.apply(&[("app.ts", Some("nothing"))]);
    assert_eq!(result.outcome, Outcome::Applied, "{result:?}");
    assert_eq!(app.watched(), ["app.ts"]);
    assert_eq!(app.text("lib.ts"), "l2");
    assert_eq!(app.text("unused.ts"), "");
    // Imported again it is as it was given, or as it is on the disk.
    app.apply(&[(
        "app.ts",
        Some("import './unused.ts';\nimport './lib.ts';\n"),
    )]);
    assert_eq!(app.watched(), ["app.ts", "lib.ts", "unused.ts"]);
    assert_eq!(
        (app.text("lib.ts"), app.text("unused.ts")),
        ("l2".into(), "u".into())
    );
    // A removed file that something still imports may come back.
    let result = app.apply(&[("lib.ts", None)]);
    assert_eq!(result.outcome, Outcome::Failed, "{result:?}");
    assert!(app.watched().contains(&"lib.ts".into()));
}

// ---------------------------------------------------------------------------
// `strict`.

/// The host gives up on a version that says it started, but whose first frame
/// never comes: then none has started, and the next try is a first one again.
#[test]
fn a_version_that_started_and_was_given_up_on_did_not_start() {
    let dir = Dir::new();
    dir.write("app.ts", "import './a.ts';").write("a.ts", "one");
    let app = App::open(&dir.0.join("app.ts"), json!({}));
    assert!(app.status()["digest"].is_string());
    app.session
        .did_not_start(DevError::new(ErrorKind::Timeout, "it does not answer", 0));
    let status = app.status();
    assert!(status["digest"].is_null(), "{status}");
    assert_eq!(status["failed"]["version"], 0);
    // What is waited for, and what it was.
    assert_eq!(app.watched(), ["a.ts", "app.ts"]);
    assert_eq!(status["failed"]["modules"][0]["path"], "a.ts");
    assert!(app.session.failure().is_some());

    app.session
        .bind(AppLink {
            host: "test".into(),
            headless: true,
            entry: dir.0.join("app.ts"),
            send: Box::new(|_| false),
            quit: Box::new(|| {}),
            settled: None,
        })
        .expect("another try");
    let status = app.status();
    assert!(
        status["failed"].is_null(),
        "that was the try before: {status}"
    );
}

#[test]
fn strict_goes_back_and_says_so_only_when_it_did() {
    let dir = Dir::new();
    dir.write("app.ts", "good");
    let app = App::open(&dir.0.join("app.ts"), json!({}));
    let digest = app.client.digest().unwrap();
    let result = app.apply_with(&[("app.ts", Some("fails"))], true);
    assert_eq!(
        reason(&result),
        (Outcome::Failed, Some(Reason::RevertedAfterErrors))
    );
    assert_eq!(result.digest, digest);
    assert_eq!(app.status()["state"], "running");
}

#[test]
fn strict_says_when_the_version_before_did_not_start_again() {
    the_one_before_does_not_come_back("once", 1, "it throws");
}

/// It starts, but the window shows what the version with the errors drew where
/// it did not.
#[test]
fn strict_says_when_the_version_before_did_not_draw_again() {
    the_one_before_does_not_come_back("whole", 2, "it fails");
}

fn the_one_before_does_not_come_back(text: &str, runs: u64, message: &str) {
    let dir = Dir::new();
    dir.write("app.ts", text);
    let app = App::open(&dir.0.join("app.ts"), json!({}));
    let before = app.client.digest().unwrap();
    let result = app.apply_with(&[("app.ts", Some("fails"))], true);
    assert_eq!(
        reason(&result),
        (Outcome::NeedsRestart, Some(Reason::RestoreFailed)),
        "{result:?}"
    );
    let messages: Vec<_> = result.errors.iter().map(|e| e.message.as_str()).collect();
    assert_eq!(messages, ["it fails", message]);
    assert_eq!(result.runtime_errors.len(), 0);
    // The one that is in the windows, whole or not.
    assert_eq!(result.digest == before, runs == 2);
    assert_eq!(result.version, runs);
    let status = app.status();
    assert_eq!(
        (&status["state"], &status["version"]),
        (&json!("broken"), &json!(runs))
    );
    assert_eq!(
        *app.restarts.lock().unwrap(),
        [json!({ "reason": "commitFailed" })]
    );
    // Nothing is loaded from here on.
    let more = app.apply(&[("app.ts", Some("good"))]);
    assert_eq!(more.reason, Some(Reason::CommitFailed), "{more:?}");
}

// ---------------------------------------------------------------------------
// The numbers of the C side.

mod numbers {
    use aluminium_capi::dev::ffi::*;
    use aluminium_capi::AluStatus;
    use std::ffi::{c_char, CStr};

    fn take(text: *mut c_char) -> Option<String> {
        if text.is_null() {
            return None;
        }
        // SAFETY: from one of the functions, and freed once.
        unsafe {
            let taken = CStr::from_ptr(text).to_str().unwrap().to_string();
            alu_dev_string_free(text);
            Some(taken)
        }
    }

    #[test]
    fn a_number_of_what_was_freed_is_an_error_on_every_thread() {
        // SAFETY: the texts end with a NUL.
        unsafe {
            let dev = alu_dev_new(c"{}".as_ptr());
            let client = alu_dev_client_new(dev, 7);
            assert!(dev != 0 && client != 0 && client != dev);
            let status = c"{\"id\":1,\"method\":\"status\"}";
            assert_eq!(alu_dev_client_send(client, status.as_ptr()), AluStatus::Ok);
            assert!(take(alu_dev_client_receive(client, 1000)).is_some());
            // Each twice, and a client in the place of a session.
            alu_dev_free(client);
            alu_dev_client_free(dev);
            alu_dev_free(dev);
            alu_dev_free(dev);
            std::thread::spawn(move || {
                assert_eq!(alu_dev_client_new(dev, 7), 0);
                assert_eq!(alu_dev_stopped(dev), AluStatus::InvalidArgument);
                assert_eq!(take(alu_dev_ask(dev, c"{}".as_ptr())), None);
                assert_eq!(
                    alu_dev_reply(dev, c"{}".as_ptr()),
                    AluStatus::InvalidArgument
                );
            })
            .join()
            .unwrap();
            // The client was there first, and is told.
            while take(alu_dev_client_receive(client, 0)).is_some() {}
            assert_eq!(alu_dev_client_send(client, status.as_ptr()), AluStatus::Ok);
            let answer = take(alu_dev_client_receive(client, 1000)).unwrap();
            assert!(answer.contains("stopped"), "{answer}");
            alu_dev_client_free(client);
            alu_dev_client_free(client);
            assert_eq!(
                alu_dev_client_send(client, status.as_ptr()),
                AluStatus::InvalidArgument
            );
            assert_eq!(take(alu_dev_client_receive(client, 0)), None);
        }
    }

    /// What is freed while another thread is in it lives until that is done.
    #[test]
    fn freeing_from_many_threads_at_once_is_safe() {
        for _ in 0..200 {
            // SAFETY: the texts end with a NUL.
            let dev = unsafe { alu_dev_new(c"{}".as_ptr()) };
            let client = alu_dev_client_new(dev, 7);
            let threads: Vec<_> = (0..4)
                .map(|i| {
                    std::thread::spawn(move || {
                        // SAFETY: as above.
                        let _ = unsafe {
                            alu_dev_client_send(client, c"{\"id\":1,\"method\":\"hello\"}".as_ptr())
                        };
                        take(alu_dev_client_receive(client, 1));
                        if i % 2 == 0 {
                            alu_dev_client_free(client);
                        }
                        alu_dev_free(dev);
                    })
                })
                .collect();
            for thread in threads {
                thread.join().unwrap();
            }
        }
    }
}
