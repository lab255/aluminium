//! What the session and the app's script (dev.js of the `aluminium`
//! package) say to each other. Both sides are JSON; the host in between
//! passes it on unread.
//!
//! The script asks, and is answered at once ([`DevSession::ask`]):
//!
//! | `type` | Fields | Answer |
//! |---|---|---|
//! | `source` | `version`, `path` | `{ text }`, or `{}` |
//! | `resolve` | `version`, `from`, `specifier` | `{ path }` for a module of the version; `{ file }` for one the host loads itself; `{ error }` |
//! | `notFound` | `version`, `from`, `specifier` | `{ error }`, for a package the host did not find |
//! | `importOf` | `version`, `name` | `{ at }`, or `{}` |
//!
//! It tells ([`DevSession::reply`]): `started` with `windows`,
//! `runtimeErrors` and `notes`, or `failed` with `error`, `result` as in [`DevResult`](super::DevResult), `error`
//! with `error`, `windows` with `windows`. The session tells it, through
//! [`AppLink::send`], `{ cmd: "load", version, timeoutMs, state }`.

use super::session::{DevSession, Shared, State};
use super::versions::{self, Found};
use super::{DevError, Kept, Lost, Outcome, Reason, Times};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;

/// How the session reaches the app it belongs to.
pub struct AppLink {
    /// `quickjs`, `node` or `bun`.
    pub host: String,
    /// Without a window. See also [`DevSession::runs_headless`].
    pub headless: bool,
    /// The app's entry module.
    pub entry: PathBuf,
    /// Hands a message to dev.js, on the thread of the app's code, whenever
    /// that is free. Called on any thread; `false` once the app is over.
    pub send: Box<dyn Fn(String) -> bool + Send + Sync>,
    /// Ends the app without asking its windows. Called on any thread.
    pub quit: Box<dyn Fn() + Send + Sync>,
    /// Calls back once what the script sent before is in the core, or says
    /// `false` if nobody runs the app.
    pub settled: Option<Box<Settled>>,
}

/// See [`AppLink::settled`].
pub type Settled = dyn Fn(Box<dyn FnOnce() + Send>) -> bool + Send + Sync;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Question {
    Source {
        version: u64,
        path: String,
    },
    Resolve {
        version: u64,
        from: String,
        specifier: String,
    },
    NotFound {
        version: u64,
        from: String,
        specifier: String,
    },
    ImportOf {
        version: u64,
        name: String,
    },
}

/// What a load came to, from the script.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Loaded {
    pub version: u64,
    pub outcome: Outcome,
    #[serde(default)]
    pub reason: Option<Reason>,
    #[serde(default)]
    pub errors: Vec<DevError>,
    #[serde(default)]
    pub runtime_errors: Vec<DevError>,
    #[serde(default)]
    pub kept: Kept,
    #[serde(default)]
    pub lost: Lost,
    #[serde(default)]
    pub ignored: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub kept_changed: Vec<String>,
    #[serde(default)]
    pub ms: Times,
    #[serde(default)]
    pub windows: Option<Value>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Told {
    #[serde(rename_all = "camelCase")]
    Started {
        runtime_errors: Vec<DevError>,
        windows: Value,
        /// What the host cannot do as well as others, for people.
        #[serde(default)]
        notes: Vec<String>,
    },
    /// Version 0 did not start.
    Failed {
        error: DevError,
    },
    Result(Box<Loaded>),
    Error {
        error: DevError,
    },
    Windows {
        windows: Value,
    },
}

impl DevSession {
    /// Answer a question of the script's.
    pub fn ask(&self, json: &str) -> String {
        let answer = match serde_json::from_str(json) {
            Ok(question) => self.shared.answer(question),
            Err(e) => {
                json!({ "error": format!("the script asked what the session does not know: {e}") })
            }
        };
        answer.to_string()
    }

    /// Take what the script says.
    pub fn reply(&self, json: &str) -> Result<(), String> {
        let told = serde_json::from_str(json).map_err(|e| format!("invalid reply: {e}"))?;
        match told {
            Told::Started {
                runtime_errors,
                windows,
                notes,
            } => self.shared.started(runtime_errors, windows, notes),
            Told::Failed { error } => self.did_not_start(error),
            Told::Result(loaded) => self.shared.loaded(*loaded),
            Told::Error { error } => self.shared.runtime_error(error),
            Told::Windows { windows } => self.shared.inner().windows = windows,
        }
        Ok(())
    }
}

impl Shared {
    fn answer(&self, question: Question) -> Value {
        let mut inner = self.inner();
        let root = inner.root.clone();
        let host = inner
            .link
            .as_ref()
            .map_or(String::new(), |link| link.host.clone());
        let number = match &question {
            Question::Source { version, .. }
            | Question::Resolve { version, .. }
            | Question::NotFound { version, .. }
            | Question::ImportOf { version, .. } => *version,
        };
        // A version that is long over has code that still runs, after an
        // `await` say: it finds nothing any more.
        let mut none = versions::Version::default();
        let version = inner.version_mut(number).unwrap_or(&mut none);
        match question {
            Question::Source { path, .. } => match root.read(version, &path) {
                Some(text) => json!({ "text": &*text }),
                None => json!({}),
            },
            Question::Resolve {
                from, specifier, ..
            } => match root.resolve(version, &from, &specifier, &host) {
                Found::Module(path) => json!({ "path": path }),
                Found::File(file) => json!({ "file": file }),
                Found::Nothing(tried) => {
                    let near = root.nearby(version, &from, &specifier);
                    json!({ "error": versions::not_found(number, version, &from, &specifier, tried, near.as_deref()) })
                }
            },
            Question::NotFound {
                from, specifier, ..
            } => {
                json!({ "error": versions::not_found(number, version, &from, &specifier, Vec::new(), None) })
            }
            Question::ImportOf { name, .. } => match versions::import_of(version, &name) {
                Some(at) => json!({ "at": at }),
                None => json!({}),
            },
        }
    }

    fn started(&self, runtime_errors: Vec<DevError>, windows: Value, notes: Vec<String>) {
        {
            let mut inner = self.inner();
            if inner.state != State::Starting {
                return;
            }
            inner.windows = windows;
            inner.notes = notes;
            inner.start_over(0, String::new());
            inner.errors = runtime_errors.clone();
            inner.mark_errors();
        }
        self.changed.notify_all();
        for error in runtime_errors {
            self.tell("error", json!(error));
        }
        self.tell_status();
    }

    fn loaded(&self, loaded: Loaded) {
        {
            let mut inner = self.inner();
            // Too late: it was given up on.
            if inner.waiting != Some(loaded.version) {
                return;
            }
            inner.waiting = None;
            inner.answer = Some(loaded);
        }
        self.changed.notify_all();
    }

    fn runtime_error(&self, error: DevError) {
        {
            let mut inner = self.inner();
            inner.errors.push(error.clone());
            inner.mark_errors();
        }
        self.tell("error", json!(error));
        self.tell_status();
    }
}
