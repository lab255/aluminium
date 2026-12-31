//! Dev mode on QuickJS: the sessions of `packages/aluminium-ts/test/dev`,
//! which `dev-sessions.mjs` there plays on Node and Bun and explains, and
//! what only this host does.
#![cfg(feature = "dev")]

use aluminium_capi::dev::{DevClient, DevOptions, DevRefusal, DevSession, Rights};
use aluminium_capi::driver::command;
use aluminium_core::{NavigationKind, WidgetId};
use aluminium_js::{load_app_dev, ScriptApp, ScriptUi};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../packages/aluminium-ts/test/dev")
}

/// A directory of a test's own, removed at its end.
struct Project(PathBuf);

impl Project {
    fn new(files: &[(&str, &str)]) -> Project {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // Spaces and parentheses, as in many a path.
        let root = std::env::temp_dir().join(format!("alu dev ({}) {n}", std::process::id()));
        std::fs::create_dir_all(&root).expect("a directory");
        let project = Project(root.canonicalize().expect("its path"));
        for (path, text) in files {
            project.write(path, text);
        }
        project
    }
    fn write(&self, path: &str, text: &str) {
        let file = self.0.join(path);
        std::fs::create_dir_all(file.parent().expect("a parent")).expect("a directory");
        std::fs::write(file, text).expect("a file");
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a directory");
    for entry in std::fs::read_dir(from).expect("the app") {
        let entry = entry.expect("an entry");
        let to = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), to).expect("a file");
        }
    }
}

struct App {
    ui: ScriptUi,
    client: DevClient,
    session: DevSession,
    events: Arc<Mutex<HashMap<&'static str, Value>>>,
    project: Project,
}

impl App {
    fn open(project: Project, options: DevOptions) -> App {
        let session = DevSession::new(options);
        let client = session.client(Rights::ALL);
        let events: Arc<Mutex<HashMap<&'static str, Value>>> = Arc::default();
        let to = events.clone();
        client.on_event(move |e| {
            to.lock().unwrap().insert(e.event, e.data.clone());
        });
        let ScriptApp { app, .. } =
            load_app_dev(&project.0.join("app.ts"), &session).expect("the app loads");
        App {
            ui: app.headless(),
            client,
            session,
            events,
            project,
        }
    }

    /// Send a request, and run the app until it is answered.
    fn request(&mut self, method: &str, params: Value) -> Result<Value, DevRefusal> {
        let (tell, told) = channel();
        self.client.start(
            method,
            params,
            Box::new(move |answer| {
                let _ = tell.send(answer);
            }),
        );
        loop {
            self.ui.settle();
            if let Ok(answer) = told.recv_timeout(Duration::from_millis(1)) {
                self.ui.settle();
                return answer;
            }
        }
    }

    fn apply(&mut self, change: &Value) -> Value {
        self.events.lock().unwrap().clear();
        let mut files = change["files"].as_object().cloned().unwrap_or_default();
        for (path, changes) in change["edit"].as_object().into_iter().flatten() {
            let mut text = std::fs::read_to_string(self.project.0.join(path)).expect("the file");
            for change in changes.as_array().expect("changes") {
                let (from, to) = (change[0].as_str().unwrap(), change[1].as_str().unwrap());
                assert!(text.contains(from), "no {from:?} in {path}");
                text = text.replacen(from, to, 1);
            }
            files.insert(path.clone(), text.into());
        }
        let base = match change["base"].as_str() {
            Some(base) => base.to_string(),
            None => self.client.digest().expect("the right"),
        };
        let strict = change["strict"] == true;
        self.request(
            "apply",
            json!({ "id": "change", "base": base, "files": files, "strict": strict }),
        )
        .expect("a result")
    }

    fn command(&mut self, step: &Value) -> Result<Value, String> {
        let dump = command(self.ui.driver(), &json!({ "cmd": "dump" }))?;
        let widgets = dump["widgets"].as_array().expect("widgets");
        match step["cmd"].as_str() {
            Some("ids") => Ok(widgets
                .iter()
                .map(|w| json!([w["id"], w["kind"], w["parent"]]))
                .collect()),
            Some("widgets") => Ok(dump["widgets"].clone()),
            Some("texts") => Ok(widgets.iter().map(|w| w["text"].clone()).collect()),
            Some("value") => {
                let found = widgets.iter().find(|w| w["placeholder"] == step["label"]);
                Ok(found.expect("the input")["text"].clone())
            }
            _ => {
                let mut step = step.clone();
                if step["kind"].is_string() {
                    let found = widgets.iter().find(|w| w["kind"] == step["kind"]);
                    step["id"] = found.expect("a widget of this kind")["id"].clone();
                }
                let result = command(self.ui.driver(), &step);
                self.ui.settle();
                result
            }
        }
    }

    /// The id, title, width and height of each window.
    fn windows(&mut self) -> Value {
        let dump = command(self.ui.driver(), &json!({ "cmd": "dump" })).expect("a dump");
        let windows = dump["windows"].as_array().expect("windows").iter();
        windows
            .map(|w| json!([w["id"], w["title"], w["width"], w["height"]]))
            .collect()
    }

    fn texts(&self) -> Vec<String> {
        self.ui.texts()
    }
}

/// `value`, cut down to what `is` names.
fn named(value: &Value, is: &Value) -> Value {
    match (value, is) {
        (Value::Object(fields), Value::Object(is)) => Value::Object(
            is.iter()
                .map(|(name, is)| {
                    let mut value = fields.get(name).cloned().unwrap_or(Value::Null);
                    // A list of rows is checked as far as `is` goes.
                    if let ("rows", Value::Array(rows), Some(is)) =
                        (name.as_str(), &mut value, is.as_array())
                    {
                        rows.truncate(is.len());
                    }
                    (name.clone(), named(&value, is))
                })
                .collect(),
        ),
        (Value::Array(values), Value::Array(is)) => values
            .iter()
            .enumerate()
            .map(|(i, v)| is.get(i).map_or_else(|| v.clone(), |is| named(v, is)))
            .collect(),
        (value, _) => value.clone(),
    }
}

fn placed(error: &Value) {
    let line = |name: &str| error["at"][name].as_u64().unwrap_or(0);
    assert!(
        line("line") >= 1 && line("column") >= 1,
        "an error without a place: {error}"
    );
    assert!(!error.to_string().contains("#g"), "a mark in {error}");
}

fn checked(what: &Value, value: &Value, is: Option<&Value>) {
    for errors in ["errors", "runtimeErrors"] {
        value[errors]
            .as_array()
            .into_iter()
            .flatten()
            .for_each(placed);
    }
    if let Some(is) = is {
        // Numbers of the two sides may be written as `2` and `2.0`.
        let plain = |v: &Value| v.to_string().replace(".0,", ",").replace(".0}", "}");
        let found = named(value, is);
        let same = found == *is
            || plain(&found) == plain(is)
            || found.as_f64().is_some_and(|f| Some(f) == is.as_f64());
        assert!(same, "{what}\n  is: {value}");
    }
}

/// What `until` and `log` wait for: as in `dev-sessions.mjs`, in the time of the timers.
fn until(app: &mut App, step: &Value) {
    let log = step["log"].as_str();
    let label = log.map(|_| "Log").or(step["click"].as_str());
    let mut said: Vec<String> = Vec::new();
    for _ in 0..2000 {
        if let Some(label) = label {
            app.command(&json!({ "cmd": "click", "label": label }))
                .expect("a click");
        }
        let texts = app.texts();
        if let Some(log) = log {
            said.extend(texts.into_iter().take(1).filter(|t| t != "nothing"));
            let now = said.join("; ");
            if now == log {
                return;
            }
            let begins = now.is_empty() || log.starts_with(&format!("{now}; "));
            assert!(begins, "{step}: the log is {now:?}");
        } else if texts.iter().any(|t| step["until"] == t.as_str()) {
            return;
        }
        app.command(&json!({ "cmd": "timers", "ms": 5 }))
            .expect("time");
    }
    panic!("{step}: it did not come: {said:?} {:?}", app.texts());
}

type Memory = HashMap<String, (Value, Vec<Value>)>;

/// One step of a session.
fn perform(app: &mut App, memory: &mut Memory, step: &Value) {
    if let Some(n) = step["repeat"].as_u64() {
        for _ in 0..n {
            for inner in step["do"].as_array().expect("steps") {
                perform(app, memory, inner);
            }
        }
        return;
    }
    let is = step.get("is");
    if !step["apply"].is_null() {
        let result = app.apply(&step["apply"]);
        checked(step, &result, is);
    } else if !step["revert"].is_null() {
        app.events.lock().unwrap().clear();
        let result = app
            .request("revert", json!({ "to": step["revert"] }))
            .expect("a result");
        checked(step, &result, is);
    } else if step["until"].is_string() || step["log"].is_string() {
        until(app, step);
    } else if !step["wait"].is_null() {
        app.command(&json!({ "cmd": "timers", "ms": step["wait"] }))
            .expect("time");
    } else if let Some(method) = step["request"].as_str() {
        let result = app.request(method, json!({})).expect("a result");
        checked(step, &result, is);
    } else if let Some(event) = step["event"].as_str() {
        let found = app.events.lock().unwrap().remove(event);
        if step["none"] == true {
            assert_eq!(found, None);
        } else {
            let found = found.unwrap_or_else(|| panic!("no event: {step}"));
            if event == "error" {
                placed(&found);
            }
            checked(step, &found, is);
        }
    } else if let Some(name) = step["remember"].as_str() {
        let of = step["of"].as_array().expect("commands");
        let results = of
            .iter()
            .map(|c| app.command(c).expect("a result"))
            .collect();
        memory.insert(name.into(), (step["of"].clone(), results));
    } else if let Some(check) = step["check"].as_str() {
        let texts = app.texts();
        let has = |is: Option<&Value>| {
            texts
                .iter()
                .any(|t| Some(t.as_str()) == is.and_then(Value::as_str))
        };
        match check {
            "same" => {
                let (of, results) = &memory[step["as"].as_str().unwrap()];
                for (c, result) in of.as_array().unwrap().iter().zip(results) {
                    assert_eq!(app.command(c).as_ref(), Ok(result), "{c} is not as it was");
                }
            }
            "windows" => assert_eq!(
                app.windows().to_string().replace(".0", ""),
                step["is"].to_string()
            ),
            "titles" => {
                let windows = app.windows();
                let titles = windows.as_array().expect("windows").iter();
                let titles: Value = titles.map(|w| w[1].clone()).collect();
                assert_eq!(Some(&titles), is);
            }
            "text" => assert!(has(is), "no {is:?} in {texts:?}"),
            "noText" => assert!(!has(is), "{is:?} is there"),
            other => panic!("unknown check {other}"),
        }
    } else {
        let result = app.command(step);
        assert_eq!(
            result.is_err(),
            step["refused"] == true,
            "{step}: {result:?}"
        );
        if let Ok(result) = result {
            checked(step, &result, is);
        }
    }
}

fn play(name: &str) {
    let script = std::fs::read_to_string(dir().join(format!("{name}.json"))).expect("the script");
    let script: Value = serde_json::from_str(&script).expect("JSON");
    let (mut options, parts) = match &script {
        Value::Array(_) => (json!({}), script.clone()),
        _ => (script["options"].clone(), script["parts"].clone()),
    };
    if options["loadTimeoutMs"].is_null() {
        options["loadTimeoutMs"] = json!(1000);
    }
    let project = Project::new(&[]);
    copy(&dir().join(name), &project.0);
    let mut app = App::open(
        project,
        DevOptions::from_json(&options.to_string()).expect("options"),
    );
    let mut memory = Memory::new();
    for part in parts.as_array().expect("parts") {
        println!("{}", part["name"]);
        for step in part["do"].as_array().expect("steps") {
            perform(&mut app, &mut memory, step);
        }
    }
    drop(app.ui);
    let status = app.client.request("status", json!({})).expect("a status");
    assert_eq!(status["state"], "stopped");
    drop(app.session);
}

macro_rules! sessions {
    ($($name:ident)*) => { $(#[test] fn $name() { play(stringify!($name)); })* };
}

sessions! { state failures signals keep requests windows session handles identity ends restore mixed ambiguous columns owners claims pinned rights leaks names outside handover tsx }

fn failures_app(options: Value) -> App {
    let project = Project::new(&[]);
    copy(&dir().join("failures"), &project.0);
    App::open(
        project,
        DevOptions::from_json(&options.to_string()).expect("options"),
    )
}

fn event(app: &App, name: &str) -> Option<Value> {
    app.events.lock().unwrap().remove(name)
}

/// The script is ended, and the version before runs on.
#[test]
fn an_endless_loop_while_a_version_loads_is_ended() {
    for place in ["// top level", "// root"] {
        for code in [
            "while (true) { log.includes('x'); }",
            "try { while (true) { log.includes('x'); } } catch {} finally { log.push('finally'); }",
        ] {
            let mut app = failures_app(json!({ "loadTimeoutMs": 200 }));
            app.ui.click("Add");
            let result = app.apply(&json!({ "edit": { "app.ts": [[place, code]] } }));
            placed(&result["errors"][0]);
            assert_eq!(
                named(&result, &json!({ "outcome": 0, "reason": 0, "version": 0 })),
                json!({ "outcome": "failed", "reason": "timeout", "version": 0 }),
                "{result}"
            );
            assert_eq!(result["errors"][0]["kind"], "timeout");
            assert_eq!(result["errors"][0]["at"]["path"], "app.ts", "{result}");
            // QuickJS knows the last call before the loop, or one in it.
            let line = result["errors"][0]["at"]["line"].as_u64().unwrap();
            let lines = if place == "// root" { 12..=13 } else { 8..=10 };
            assert!(lines.contains(&line), "{result}");
            app.ui.click("Add");
            assert!(app.texts().contains(&"n 2".into()), "{:?}", app.texts());
            let result =
                app.apply(&json!({ "files": { "lib.ts": "export const label = 'next';" } }));
            assert_eq!(result["outcome"], "applied", "{result}");
            assert!(app.texts().contains(&"next 2".into()), "{:?}", app.texts());
        }
    }
}

#[test]
fn an_endless_loop_in_a_handler_is_ended_and_the_app_goes_on() {
    let mut app = failures_app(json!({ "turnTimeoutMs": 200 }));
    let result = app.apply(&json!({ "edit": { "app.ts": [
        ["count.set(count.get() + 1)", "{ count.set(count.get() + 1); while (count.get() === 1) { log.includes('x'); } }"]] } }));
    assert_eq!(result["outcome"], "applied", "{result}");
    app.ui.click("Add");
    let error = event(&app, "error").expect("the error");
    placed(&error);
    assert_eq!(
        (&error["kind"], &error["at"]["line"]),
        (&json!("timeout"), &json!(18)),
        "{error}"
    );
    app.ui.click("Add");
    assert!(app.texts().contains(&"n 2".into()), "{:?}", app.texts());
    let result = app.apply(&json!({ "files": { "lib.ts": "export const label = 'next';" } }));
    assert_eq!(result["outcome"], "applied", "{result}");
    assert!(app.texts().contains(&"next 2".into()), "{:?}", app.texts());
}

#[test]
fn an_endless_loop_in_the_first_version_is_ended() {
    let project = Project::new(&[(
        "app.ts",
        "import { run } from 'aluminium';\nwhile (true) {}\n",
    )]);
    let session =
        DevSession::new(DevOptions::from_json(r#"{"loadTimeoutMs":200}"#).expect("options"));
    let error = load_app_dev(&project.0.join("app.ts"), &session)
        .err()
        .expect("an error")
        .to_string();
    assert!(error.contains("app.ts:2:"), "{error}");
}

/// The page the user went to is still there: nothing loads again.
#[test]
fn a_web_view_keeps_its_page() {
    let project = Project::new(&[]);
    copy(&dir().join("state"), &project.0);
    let mut app = App::open(project, DevOptions::default());
    let widgets = app.command(&json!({ "cmd": "widgets" })).unwrap();
    let mut widgets = widgets.as_array().unwrap().iter();
    let web = widgets.find(|w| w["kind"] == "WebView").expect("the view");
    let web = WidgetId(web["id"].as_u64().unwrap());
    let followed = app.ui.driver().navigate(
        web,
        "https://example.com/two",
        NavigationKind::LinkActivated,
        false,
    );
    assert!(followed);
    let result = app.apply(&json!({ "files": { "label.ts": "export const label = 'next';" } }));
    assert_eq!(result["outcome"], "applied", "{result}");
    assert!(app.texts().contains(&"next 0".into()), "{:?}", app.texts());
    let page = &app.ui.driver().widget(web).chrome;
    assert_eq!(page.current_url, "https://example.com/two");
}

/// The first frame after a reload is that of a fresh start, and nothing is
/// built again.
#[test]
fn every_example_is_reloaded_in_place() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut played = 0;
    for entry in std::fs::read_dir(&examples).expect("the examples") {
        let path = entry.expect("an entry").path();
        if path.extension().is_none_or(|e| e != "ts") {
            continue;
        }
        let name = path.file_name().unwrap().to_str().unwrap();
        println!("{name}");
        let text = std::fs::read_to_string(&path).expect("the example");
        let options = DevOptions::from_json(r#"{"loadTimeoutMs":20000}"#).expect("options");
        let session = DevSession::new(options);
        let client = session.client(Rights::ALL);
        let ScriptApp { app, .. } = load_app_dev(&path, &session).expect("the example loads");
        let mut app = App {
            ui: app.headless(),
            client,
            session,
            events: Arc::default(),
            project: Project::new(&[]),
        };
        app.ui.settle();
        let status = app.request("status", json!({})).expect("a status");
        assert_eq!(status["state"], "running", "{status}");
        let before = command(app.ui.driver(), &json!({ "cmd": "dump" }));
        for added in ["// more\n", "// yet more\n"] {
            let result = app.apply(&json!({ "files": { name: format!("{added}{text}") } }));
            assert_eq!(
                (
                    &result["outcome"],
                    &result["runtimeErrors"],
                    &result["lost"]["remounted"]
                ),
                (&json!("applied"), &json!([]), &json!([])),
                "{result}"
            );
            assert_eq!(command(app.ui.driver(), &json!({ "cmd": "dump" })), before);
        }
        played += 1;
    }
    assert!(played > 5);
}
