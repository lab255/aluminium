//! An app on QuickJS and the headless backend, driven by another process:
//! what the React tests (`packages/aluminium-react/test/quickjs.mjs`) run
//! their apps in. Not for apps.
//!
//! ```text
//! test_host <entry> [<dev options, JSON> | development]
//! ```
//!
//! `development`: with React's development build, and no dev mode. Requests
//! come on fd 3, answers go to fd 4.
//!
//! A request is one line of JSON, and so is its answer: `{ ok }` or
//! `{ error }`, with `errors` (how many the app reported) and `said` (what
//! came for the dev clients since the last answer, as `[client, json]`).
//! The first line comes unasked, when the app has started or failed to.

use aluminium_js::{load_app, ScriptApp, ScriptRuntime, ScriptUi};
use serde_json::{json, Value};
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let mut args = std::env::args_os().skip(1);
    let entry = PathBuf::from(args.next().expect("the app's entry"));
    let options = args.next().map(|o| o.into_string().expect("UTF-8"));
    let requests = OpenOptions::new().read(true).open("/dev/fd/3");
    let answers = OpenOptions::new().write(true).open("/dev/fd/4");
    let mut requests = BufReader::new(requests.expect("fd 3")).lines();
    let mut answers = answers.expect("fd 4");

    let mut dev = dev::Clients::new(options.as_deref());
    // Before the app loads, so that they hear what happens then.
    let mut app = None;
    let mut answer = Ok(Value::Null);
    loop {
        let line = json!({
            "ok": answer.as_ref().ok(),
            "error": answer.as_ref().err(),
            "errors": app.as_ref().map_or(0, |a: &App| a.errors.count()),
            "said": dev.said(),
        });
        // Whoever asked may have gone.
        if writeln!(answers, "{line}").is_err() {
            return;
        }
        let Some(Ok(line)) = requests.next() else {
            return;
        };
        let request: Value = serde_json::from_str(&line).expect("a request is JSON");
        answer = match request["do"].as_str() {
            Some("load") => match dev.load(&entry).map(App::new) {
                Ok(started) => {
                    app = Some(started);
                    Ok(Value::Null)
                }
                Err(e) => Err(e.to_string()),
            },
            Some("client" | "send" | "leave") => dev.answer(&request),
            _ => match &mut app {
                Some(app) => app.answer(&request),
                None => Err("there is no app".into()),
            },
        };
    }
}

struct App {
    ui: Option<ScriptUi>,
    errors: aluminium_js::ErrorLog,
    runtime: ScriptRuntime,
    /// Until when its timers ran.
    clock: Instant,
}

impl App {
    fn new(script: ScriptApp) -> App {
        App {
            ui: Some(script.app.headless()),
            errors: script.errors,
            runtime: script.runtime,
            clock: Instant::now(),
        }
    }

    fn answer(&mut self, request: &Value) -> Result<Value, String> {
        let text = |name: &str| request[name].as_str().unwrap_or_default().to_owned();
        match request["do"].as_str() {
            // The app answers in the same thread: what a command makes it do is
            // done or posted when this returns.
            Some("command") => {
                let ui = self.ui.as_mut().ok_or("the app has ended")?;
                aluminium_capi::driver::command(ui.driver(), &request["command"])
            }
            // What is posted runs.
            Some("drain") => {
                if let Some(ui) = &mut self.ui {
                    ui.settle();
                }
                Ok(Value::Null)
            }
            // The same, once the time since the last one has passed for the
            // core, whose timers the app's are.
            Some("settle") => {
                if let Some(ui) = &mut self.ui {
                    let passed = self.clock.elapsed().as_millis() as u64;
                    if passed > 0 {
                        self.clock = Instant::now();
                        ui.advance_timers(passed);
                    }
                    ui.settle();
                }
                Ok(Value::Null)
            }
            Some("eval") => self.runtime.eval(&text("source")).map(Value::String),
            // `Bytes in use after a collection.`
            Some("collect") => Ok(self.runtime.collected_bytes().into()),
            Some("stop") => {
                self.ui.take();
                Ok(Value::Null)
            }
            other => Err(format!("no such request: {other:?}")),
        }
    }
}

#[cfg(feature = "dev")]
mod dev {
    use super::*;
    use aluminium_capi::dev::{rights_of, DevClient, DevOptions, DevSession};
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    type Said = Arc<Mutex<Vec<(u64, String)>>>;

    /// The dev session, if the app has one, and who drives it.
    pub struct Clients {
        /// With React's development build.
        #[cfg_attr(not(feature = "react"), allow(dead_code))]
        development: bool,
        session: Option<DevSession>,
        clients: BTreeMap<u64, DevClient>,
        said: Said,
    }

    impl Clients {
        pub fn new(options: Option<&str>) -> Clients {
            let development = options == Some("development");
            let options = options
                .filter(|_| !development)
                .map(|o| DevOptions::from_json(o).expect("dev options"));
            Clients {
                development,
                session: options.map(DevSession::new),
                clients: BTreeMap::new(),
                said: Said::default(),
            }
        }

        pub fn load(&self, entry: &Path) -> Result<ScriptApp, aluminium_core::AluError> {
            match &self.session {
                Some(session) => aluminium_js::load_app_dev(entry, session),
                #[cfg(feature = "react")]
                None if self.development => aluminium_js::load_app_with_development_react(entry),
                None => load_app(entry),
            }
        }

        pub fn said(&mut self) -> Vec<(u64, String)> {
            std::mem::take(&mut self.said.lock().unwrap())
        }

        pub fn answer(&mut self, request: &Value) -> Result<Value, String> {
            let id = request["client"].as_u64().ok_or("which client?")?;
            let session = self.session.as_ref().ok_or("there is no dev session")?;
            match request["do"].as_str() {
                Some("client") => {
                    let rights: Vec<String> =
                        serde_json::from_value(request["rights"].clone()).unwrap_or_default();
                    let client = session.client(rights_of(&rights)?);
                    let said = self.said.clone();
                    client.on_event(move |event| {
                        let event = serde_json::to_string(event).expect("an event is JSON");
                        said.lock().unwrap().push((id, event));
                    });
                    self.clients.insert(id, client);
                }
                Some("send") => {
                    let client = self.clients.get(&id).ok_or("no such client")?;
                    let said = self.said.clone();
                    client.start_json(
                        request["message"].as_str().unwrap_or_default(),
                        Box::new(move |answer| said.lock().unwrap().push((id, answer))),
                    );
                }
                _ => drop(self.clients.remove(&id)),
            }
            Ok(Value::Null)
        }
    }
}

#[cfg(not(feature = "dev"))]
mod dev {
    use super::*;

    pub struct Clients;

    impl Clients {
        pub fn new(options: Option<&str>) -> Clients {
            assert!(options.is_none(), "this build has no dev mode");
            Clients
        }
        pub fn load(&self, entry: &std::path::Path) -> Result<ScriptApp, aluminium_core::AluError> {
            load_app(entry)
        }
        pub fn said(&mut self) -> Vec<(u64, String)> {
            Vec::new()
        }
        pub fn answer(&mut self, _: &Value) -> Result<Value, String> {
            Err("this build has no dev mode".into())
        }
    }
}
