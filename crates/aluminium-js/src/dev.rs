//! Dev mode on QuickJS: the modules of each version come from the session
//! (`aluminium_capi::dev`), and a script that runs for too long is ended.
//!
//! The engine has a [`Dev`] only for an app that [`load_app_dev`] loaded.
//! Without one there is no interrupt handler, `aluminium/dev.js` is not
//! evaluated, and modules are loaded as ever.
//!
//! # Ending a script
//!
//! QuickJS calls the interrupt handler now and then while it runs a script.
//! Once the time is up the handler has the engine throw an error that no
//! `catch` sees and no `finally` runs for. So the package's own state may be
//! left in the middle of something: [`Dev::recover`] has dev.js put it right
//! before any other script runs, and hands out the events that were still to
//! be handled.

use crate::engine::{js_error_message, on_engine, Engine, ScriptApp};
use crate::sourcemap;
use crate::transpile::{is_compiled, transpile_for, transpile_source};
use aluminium_capi::dev::{AppLink, DevError, DevSession, ErrorKind, Place};
use aluminium_core::AluError;
use rquickjs::prelude::{Func, This};
use rquickjs::{Ctx, Error as JsError, Function, Module, Object, Persistent, Promise, Value};
use serde_json::{json, Value as Json};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// The modules an app in dev mode has beside the others.
pub(crate) const BUILTINS: [(&str, &str); 2] = [
    (
        "aluminium/dev.js",
        include_str!("../../../packages/aluminium-ts/dev.js"),
    ),
    ("aluminium/dev-host.js", include_str!("dev-host.js")),
];

/// Between the path of a module and its mark: the number of its version, and
/// how often that was loaded before, in thousand millions (dev.js).
const MARK: &str = "#g";
const LOADS: u64 = 1_000_000_000;

/// dev.js, as dev-host.js hands it over.
struct Calls {
    first: Persistent<Function<'static>>,
    command: Persistent<Function<'static>>,
    idle: Persistent<Function<'static>>,
    interrupted: Persistent<Function<'static>>,
    reported: Persistent<Function<'static>>,
}

/// An engine's dev mode.
pub(crate) struct Dev {
    session: DevSession,
    /// The root directory, with a separator at its end.
    root: String,
    /// The entry module, relative to it.
    entry: String,
    calls: RefCell<Option<Calls>>,
    /// Why a module was not loaded, for the error that the import throws.
    failure: RefCell<Option<DevError>>,
    /// When the script that runs has had its time, and what that was.
    deadline: Cell<Option<(Instant, Duration)>>,
    /// The script was ended, after this time.
    ended: Cell<Option<Duration>>,
    /// The session knows why it was ended, which its caller will hear as an
    /// error of its own.
    told: Cell<bool>,
    /// Where it was, if the engine said.
    stack: RefCell<Option<String>>,
}

/// Load an app in dev mode: as [`load_app`](crate::load_app), with
/// `session`'s versions of its files, which its clients replace while it
/// runs. The session gets the errors, and none is printed.
pub fn load_app_dev(entry: &Path, session: &DevSession) -> Result<ScriptApp, AluError> {
    crate::engine::load_app_with(entry, |core| {
        let engine = Arc::new(OnceLock::new());
        let [send, quit, settled] = [(); 3].map(|()| core.handle());
        let to = engine.clone();
        let link = AppLink {
            host: "quickjs".into(),
            headless: false,
            entry: entry.into(),
            send: Box::new(move |message| {
                let to = to.clone();
                send.run_on_ui(move || {
                    if let Some(id) = to.get() {
                        on_engine(*id, |engine| command(engine, message));
                    }
                })
                .is_ok()
            }),
            quit: Box::new(move || {
                let _ = quit.run_on_ui(aluminium_core::runtime::quit);
            }),
            settled: Some(Box::new(move |done| settled.run_on_ui(done).is_ok())),
        };
        let (root, name) = session.bind(link).map_err(AluError::Script)?;
        let dev = Rc::new(Dev {
            session: session.clone(),
            root: root.join("").to_string_lossy().into_owned(),
            entry: name,
            calls: RefCell::default(),
            failure: RefCell::default(),
            deadline: Cell::default(),
            ended: Cell::default(),
            told: Cell::default(),
            stack: RefCell::default(),
        });
        Ok((dev, engine))
    })
}

/// Carry out a message of the session's.
fn command(engine: &Rc<Engine>, message: String) {
    let Some(dev) = engine.dev() else { return };
    let calls = |f: fn(&Calls) -> &Persistent<Function<'static>>| {
        dev.calls.borrow().as_ref().map(|c| f(c).clone())
    };
    let (Some(call), Some(idle)) = (calls(|c| &c.command), calls(|c| &c.idle)) else {
        return;
    };
    // For what it does until it waits, or is done.
    dev.start(Some(dev.session.timeouts().0));
    let started = engine.call_js::<(String,), Unread>(&call, (message,));
    if let Err(message) = started {
        dev.tell(engine, "dev mode", &message);
    }
    // Every job has run: what is not loaded by now waits for something that
    // the app's own code holds up.
    if let Err(message) = engine.call_js::<(), ()>(&idle, ()) {
        dev.tell(engine, "dev mode", &message);
    }
}

/// A result that nobody looks at.
struct Unread;

impl<'js> rquickjs::FromJs<'js> for Unread {
    fn from_js(_: &Ctx<'js>, _: Value<'js>) -> rquickjs::Result<Self> {
        Ok(Unread)
    }
}

impl Dev {
    // -- Time ---------------------------------------------------------------

    /// The interrupt handler: whether to end the script.
    pub fn interrupt(&self) -> bool {
        let Some((at, limit)) = self.deadline.get() else {
            return false;
        };
        if Instant::now() < at {
            return false;
        }
        // Once: what puts things right runs with the time of its own.
        self.deadline.set(None);
        self.ended.set(Some(limit));
        true
    }

    /// The script that is about to run has `limit`, or the time of an event;
    /// unless one has begun already.
    pub fn start(&self, limit: Option<Duration>) {
        if self.deadline.get().is_none() {
            self.told.set(false);
            let limit = limit.or(self.session.timeouts().1);
            self.deadline.set(limit.map(|l| (Instant::now() + l, l)));
        }
    }

    /// Nothing runs any more.
    pub fn stop(&self) {
        self.deadline.set(None);
    }

    /// An error reached the host: if it is the one that ended the script,
    /// it says where that was.
    pub fn threw(&self, error: &Value<'_>) {
        if self.ended.get().is_some() {
            let stack = error
                .as_object()
                .and_then(|e| e.get::<_, String>("stack").ok());
            if let Some(stack) = stack {
                *self.stack.borrow_mut() = Some(stack);
            }
        }
    }

    pub fn was_ended(&self) -> bool {
        self.ended.get().is_some()
    }

    /// If the script was ended: have the package go on from there.
    pub fn recover(&self, engine: &Engine, ctx: &Ctx<'_>) {
        while let Some(limit) = self.ended.take() {
            let stack = self.stack.take().unwrap_or_default();
            // Whatever is pending is the end of the script.
            let _ = ctx.catch();
            self.start(None);
            let call = self.calls.borrow().as_ref().map(|c| c.interrupted.clone());
            let Some(call) = call else { return };
            self.told.set(true);
            let ms = limit.as_millis() as f64;
            let left = engine
                .call_js::<(String, f64), String>(&call, (stack, ms))
                .unwrap_or_else(|_| "[]".into());
            if left != "[]" && !self.was_ended() {
                engine.dispatch_json(left);
            }
        }
    }

    // -- Errors -------------------------------------------------------------

    /// Tell the session about an error that the package did not see.
    pub fn reported<'js>(&self, engine: &Engine, ctx: &Ctx<'js>, context: &str, error: Value<'js>) {
        self.threw(&error);
        if self.was_ended() {
            return;
        }
        let call = self.calls.borrow().as_ref().map(|c| c.reported.clone());
        if let Some(call) = call.and_then(|c| c.restore(ctx).ok()) {
            if let Err(e) = call.call::<_, ()>((context, error)) {
                engine.record("dev mode", &js_error_message(ctx, e));
            }
        }
    }

    /// The same, for one that is only a message.
    pub fn tell(&self, engine: &Engine, context: &str, message: &str) {
        if self.was_ended() || self.told.take() {
            return;
        }
        engine.with_js(|ctx| {
            if let Ok(text) = rquickjs::String::from_str(ctx.clone(), message) {
                self.reported(engine, ctx, context, text.into_value());
            }
        });
    }

    // -- Modules ------------------------------------------------------------

    /// The path of module `name`, relative to the root, and its mark.
    fn module(&self, name: &str) -> Option<(String, u64)> {
        let (file, mark) = name.rsplit_once(MARK)?;
        let path = file.strip_prefix(&self.root)?;
        let path = path.replace(std::path::MAIN_SEPARATOR, "/");
        Some((path, mark.parse().ok()?))
    }

    /// Whether `name` is a module of a version, which has a mark.
    #[cfg(feature = "react")]
    pub fn is_of_version(&self, name: &str) -> bool {
        self.module(name).is_some()
    }

    /// The name of the module `name` in the module `base`; `None` if that is
    /// not a module of a version.
    pub fn resolve(&self, base: &str, name: &str) -> Option<rquickjs::Result<String>> {
        if self.module(name).is_some() {
            return Some(Ok(name.into()));
        }
        let (from, mark) = self.module(base)?;
        let version = mark % LOADS;
        let relative = name.starts_with("./") || name.starts_with("../");
        if !relative && Path::new(name).is_absolute() {
            return None;
        }
        let kind = if relative { "resolve" } else { "notFound" };
        let found = self.ask(json!({
            "type": kind, "version": version, "from": from, "specifier": name
        }));
        Some(if let Some(path) = found["path"].as_str() {
            let file = path.replace('/', std::path::MAIN_SEPARATOR_STR);
            Ok(format!("{}{file}{MARK}{mark}", self.root))
        } else if let Some(file) = found["file"].as_str() {
            Ok(file.into())
        } else {
            let mut error: DevError = serde_json::from_value(found["error"].clone())
                .unwrap_or_else(|e| DevError::new(ErrorKind::Engine, e.to_string(), version));
            if !relative {
                error.message = format!(
                    "cannot find the package '{name}': on QuickJS an app imports {} and files of its own",
                    crate::engine::packages()
                );
            }
            let message = error.message.clone();
            *self.failure.borrow_mut() = Some(error);
            Err(JsError::new_resolving_message(base, name, message))
        })
    }

    fn ask(&self, question: Json) -> Json {
        serde_json::from_str(&self.session.ask(&question.to_string())).unwrap_or_default()
    }

    /// The code of the module `name`, if it is one of a version.
    pub fn load(&self, owner: usize, name: &str) -> Option<rquickjs::Result<String>> {
        let (path, mark) = self.module(name)?;
        let version = mark % LOADS;
        let found = self.ask(json!({ "type": "source", "version": version, "path": path }));
        let source = found["text"].as_str().unwrap_or_default();
        let file = Path::new(&path);
        // JavaScript runs as it is written, but is read here first: this
        // says better what is wrong with it.
        #[cfg(feature = "react")]
        let refresh = crate::react::refresh(&path, mark, source);
        #[cfg(not(feature = "react"))]
        let refresh = None;
        let code = if is_compiled(file) || refresh.is_some() {
            transpile_for(source, file, refresh.as_ref()).map(|(code, map)| {
                sourcemap::register(owner, name, map);
                code
            })
        } else {
            transpile_source(source, file).map(|_| source.to_string())
        };
        Some(code.map_err(|e| {
            let text = match e {
                AluError::Script(text) => text,
                other => other.to_string(),
            };
            let error = syntax_error(&path, &text, version);
            let message = error.message.clone();
            *self.failure.borrow_mut() = Some(error);
            JsError::new_loading_message(name, message)
        }))
    }
}

/// The error that `transpile_source` wrote as `path:line:column: message`,
/// the first of them.
fn syntax_error(path: &str, text: &str, version: u64) -> DevError {
    let first = text.lines().next().unwrap_or_default();
    let rest = first.strip_prefix(path).and_then(|r| r.strip_prefix(':'));
    let mut parts = rest.unwrap_or(first).splitn(3, ':');
    let place = parts
        .next()
        .and_then(|l| l.parse().ok())
        .zip(parts.next().and_then(|c| c.parse().ok()));
    let (message, (line, column)) = match (place, parts.next()) {
        (Some(place), Some(message)) => (message.trim(), place),
        _ => (rest.unwrap_or(first).trim(), (1, 1)),
    };
    let mut error = DevError::new(ErrorKind::Syntax, message, version);
    error.at = Some(Place {
        path: path.into(),
        line,
        column,
    });
    error
}

/// An error for people, on one line.
fn shown(error: &DevError) -> String {
    match &error.at {
        Some(at) => format!("{}:{}:{}: {}", at.path, at.line, at.column, error.message),
        None => error.message.clone(),
    }
}

/// Evaluate dev-host.js, which turns dev mode on in the package, then
/// version 0 of the app.
pub(crate) fn start(engine: &Rc<Engine>, dev: &Rc<Dev>) -> Result<(), AluError> {
    let entry = PathBuf::from(&dev.root).join(&dev.entry);
    engine.set_entry_dir(&entry);
    let script = |e: String| AluError::Script(e);
    engine.with_js(|ctx| {
        let run = || -> rquickjs::Result<()> {
            ctx.globals()
                .set("__alu_dev", functions(ctx, engine, dev)?)?;
            Module::import(ctx, "aluminium/dev-host.js")?.finish::<Object>()?;
            Ok(())
        };
        run().map_err(|e| script(js_error_message(ctx, e)))
    })?;
    let first = dev.calls.borrow().as_ref().map(|c| c.first.clone());
    let first = first.ok_or_else(|| script("dev-host.js did not start".into()))?;
    let failed = |mut error: DevError| {
        let at = error.at.take().unwrap_or_else(|| Place {
            path: dev.entry.clone(),
            line: 1,
            column: 1,
        });
        error.at = Some(at);
        let message = shown(&error);
        dev.session.did_not_start(error);
        script(message)
    };
    dev.start(Some(dev.session.timeouts().0));
    // The outer `Err`: it did not say itself what went wrong.
    let loaded = engine.with_js(|ctx| -> Result<Result<(), String>, String> {
        let call = first.restore(ctx).map_err(|e| e.to_string())?;
        let promise: Promise = call.call(()).map_err(|e| js_error_message(ctx, e))?;
        match promise.finish::<Value>() {
            Ok(_) => Ok(Ok(())),
            Err(e) if !e.is_exception() => {
                Err("the module did not finish loading: it waits, at its top level, for something that does not come".into())
            }
            Err(_) => {
                let thrown = ctx.catch();
                dev.threw(&thrown);
                engine.forget_rejection(&thrown);
                let error = thrown.as_object().map(|e| e.get::<_, String>("message"));
                match error {
                    Some(Ok(message)) if !dev.was_ended() => Ok(Err(message)),
                    _ => Err(String::new()),
                }
            }
        }
    });
    // It ran for too long.
    if let Some(error) = dev.session.failure().filter(|_| dev.told.take()) {
        return Err(script(shown(&error)));
    }
    match loaded {
        Ok(Ok(())) => Ok(()),
        Ok(Err(message)) => Err(script(message)),
        Err(message) => Err(failed(DevError::new(ErrorKind::Timeout, message, 0))),
    }
}

impl Dev {
    pub fn runs_headless(&self) {
        self.session.runs_headless();
    }

    /// The app is over.
    pub fn over(&self) {
        self.session.stopped();
    }
}

/// What dev-host.js finds as `globalThis.__alu_dev`, and removes.
fn functions<'js>(
    ctx: &Ctx<'js>,
    engine: &Rc<Engine>,
    dev: &Rc<Dev>,
) -> rquickjs::Result<Object<'js>> {
    let object = Object::new(ctx.clone())?;
    object.set("root", dev.root.as_str())?;
    object.set("entry", dev.entry.as_str())?;
    let session = dev.session.clone();
    object.set("ask", Func::from(move |json: String| session.ask(&json)))?;
    let session = dev.session.clone();
    let weak = Rc::downgrade(engine);
    object.set(
        "reply",
        Func::from(move |json: String| {
            if let (Err(e), Some(engine)) = (session.reply(&json), weak.upgrade()) {
                engine.record("dev mode", &e);
            }
        }),
    )?;
    let zero = Instant::now();
    object.set(
        "now",
        Func::from(move || zero.elapsed().as_secs_f64() * 1000.0),
    )?;
    object.set(
        "mapStack",
        Func::from(|ctx: Ctx<'js>, stack: String| {
            sourcemap::rewrite_stack(ctx.as_raw().as_ptr() as usize, &stack)
        }),
    )?;
    let of = Rc::downgrade(dev);
    object.set(
        "failure",
        Func::from(move || {
            let failure = of.upgrade().and_then(|dev| dev.failure.take());
            json!(failure).to_string()
        }),
    )?;
    let of = Rc::downgrade(dev);
    object.set(
        "attach",
        Func::from(
            move |ctx: Ctx<'js>,
                  _this: This<Value<'js>>,
                  first: Function<'js>,
                  command: Function<'js>,
                  idle: Function<'js>,
                  interrupted: Function<'js>,
                  reported: Function<'js>| {
                if let Some(dev) = of.upgrade() {
                    *dev.calls.borrow_mut() = Some(Calls {
                        first: Persistent::save(&ctx, first),
                        command: Persistent::save(&ctx, command),
                        idle: Persistent::save(&ctx, idle),
                        interrupted: Persistent::save(&ctx, interrupted),
                        reported: Persistent::save(&ctx, reported),
                    });
                }
            },
        ),
    )?;
    Ok(object)
}
