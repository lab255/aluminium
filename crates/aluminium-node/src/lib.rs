//! # aluminium-node
//!
//! The Node.js adapter for [Aluminium](https://github.com/eliotlim/aluminium),
//! on napi-rs: a thin layer over the tree-ops seam (`docs/BINDINGS.md`),
//! the same seam the C ABI (`aluminium-capi`) gives Bun and QuickJS.
//!
//! # The worker model
//!
//! AppKit needs the process's main thread, and Node runs JavaScript on it.
//! So the main thread becomes the UI thread: it creates the app
//! ([`create_app`]), applies the first op batch ([`apply_ops`]) and calls
//! the blocking [`run`]. The app's JavaScript runs in a `worker_threads`
//! Worker with an event loop of its own. From there it posts op batches
//! ([`post`], from any thread; they wake the native loop) and receives the
//! core's event batches through a thread-safe function ([`listen`]), so
//! the UI stays responsive however busy the app's JavaScript is. The JS
//! side of this (`packages/aluminium-node`) is shared with Bun's host.
//!
//! Batches are UTF-8 JSON of the core's `Op[]` and `AppEvent[]`
//! (`packages/aluminium-ts/wire.d.ts`), decoded and encoded by
//! `aluminium-capi`.
//!
//! # Ids
//!
//! JavaScript holds plain numbers, never native objects, so they can cross
//! to a worker in a message: an app id (valid on the main thread, until
//! the app runs or is freed) and a handle id of the same value (valid on
//! every thread, for the life of the process; once the app is over its
//! posts return `false`).
//!
//! A panic never unwinds into Node: every function catches it and throws a
//! JavaScript error instead.

#![deny(clippy::all)]

use aluminium_capi::driver::Driver;
use aluminium_capi::{decode_ops, encode_events, ALU_FORMAT_JSON};
use aluminium_core::tree::AppEvent;
use aluminium_core::{App, UiCore, UiHandle};
use napi::bindgen_prelude::Unknown;
use napi::threadsafe_function::{ThreadsafeFunction, ThreadsafeFunctionCallMode};
use napi::{Error, Result, Status};
use napi_derive::napi;
use std::cell::RefCell;
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

#[cfg(feature = "dev")]
pub mod dev;
#[cfg(all(
    feature = "native-driver",
    any(target_os = "macos", target_os = "linux", target_os = "windows")
))]
mod native_driver;
mod probe;

/// The callback a worker registers with [`listen`]: one JSON event batch
/// per call, queued onto the worker's event loop.
type Listener = ThreadsafeFunction<String, Unknown<'static>, String, Status, false>;

/// What every thread can reach of an app, by handle id.
struct Entry {
    handle: UiHandle,
    listener: Option<Arc<Listener>>,
    /// Event batches handed to the listener so far.
    delivered: u64,
    /// The last resize probe's result (see [`probe`]).
    probe: Option<String>,
}

fn registry() -> std::sync::MutexGuard<'static, HashMap<u32, Entry>> {
    static REGISTRY: OnceLock<Mutex<HashMap<u32, Entry>>> = OnceLock::new();
    REGISTRY
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

static NEXT_ID: AtomicU32 = AtomicU32::new(1);

thread_local! {
    /// Apps created on this thread that have not run yet, by id.
    static APPS: RefCell<HashMap<u32, UiCore>> = RefCell::new(HashMap::new());
    /// Headless drivers on this thread, by id.
    static DRIVERS: RefCell<HashMap<u32, Driver>> = RefCell::new(HashMap::new());
}

/// Run `f`, turning a panic into a JavaScript error.
fn guard<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|payload| {
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic with a non-string payload".into());
        Err(Error::new(
            Status::GenericFailure,
            format!("aluminium: panic: {message}"),
        ))
    })
}

fn failure(message: impl Into<String>) -> Error {
    Error::new(Status::GenericFailure, message.into())
}

fn take_app(app: u32) -> Result<UiCore> {
    APPS.with(|apps| apps.borrow_mut().remove(&app)).ok_or_else(|| {
        failure(format!(
            "aluminium: no app {app} on this thread (it ran, was freed, or belongs to another thread)"
        ))
    })
}

/// Hand an event batch to the app's listener, if a worker registered one.
fn deliver(id: u32, events: &[AppEvent]) {
    let json = encode_events(ALU_FORMAT_JSON, events);
    // The core's encoder writes JSON, which is UTF-8.
    send(id, String::from_utf8(json).unwrap_or_default());
}

/// Hand `json` to the app's listener: an event batch (an array), or what
/// the host itself says (an object, see `host/worker.js`).
fn send(id: u32, json: String) {
    let listener = {
        let mut registry = registry();
        let Some(entry) = registry.get_mut(&id) else {
            return;
        };
        let Some(listener) = entry.listener.clone() else {
            return;
        };
        entry.delivered += 1;
        listener
    };
    // Non-blocking: the UI thread never waits for JavaScript. A worker that
    // has gone away (`Closing`) has nobody left to tell.
    let _ = listener.call(json, ThreadsafeFunctionCallMode::NonBlocking);
}

/// The version of the op and event vocabulary (`PROTOCOL_VERSION`).
#[napi]
pub fn protocol_version() -> u32 {
    aluminium_core::tree::PROTOCOL_VERSION
}

/// This addon's version.
#[napi]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// The schema of the op and event vocabulary, as JSON.
#[napi]
pub fn schema() -> String {
    aluminium_capi::schema::schema_json()
}

/// What the backend of a run (the headless one with `headless`, WinUI with
/// `winui`) will declare, as JSON: for the first frame, which is built before the run.
#[napi]
pub fn capabilities(headless: bool, winui: Option<bool>) -> String {
    let capabilities = if headless {
        aluminium_core::headless::headless_capabilities()
    } else if winui == Some(true) {
        aluminium_capi::platform::winui::capabilities()
    } else {
        aluminium_capi::platform::capabilities()
    };
    aluminium_capi::platform::capabilities_json(&capabilities)
}

/// Create an app with no windows on the calling thread (which must later
/// call [`run`]: on macOS, the main thread) and return its id, which is
/// also its handle id.
#[napi]
pub fn create_app() -> Result<u32> {
    guard(|| {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let core = UiCore::new(App::new());
        core.set_app_event_sink(move |events| deliver(id, &events));
        registry().insert(
            id,
            Entry {
                handle: core.handle(),
                listener: None,
                delivered: 0,
                probe: None,
            },
        );
        APPS.with(|apps| apps.borrow_mut().insert(id, core));
        Ok(id)
    })
}

/// Apply an op batch (JSON) to an app that has not run yet, on its own
/// thread: these ops shape the first frame. Throws if an op fails.
#[napi]
pub fn apply_ops(app: u32, batch: String) -> Result<()> {
    guard(|| {
        let ops = decode_ops(ALU_FORMAT_JSON, batch.as_bytes()).map_err(failure)?;
        let core = APPS
            .with(|apps| apps.borrow().get(&app).cloned())
            .ok_or_else(|| failure(format!("aluminium: no app {app} on this thread")))?;
        core.apply_ops(&ops)
            .map_err(|e| failure(format!("aluminium: {e}")))
    })
}

/// Post an op batch (JSON) from any thread. It is applied on the UI thread
/// in posting order; a batch that fails there comes back as a `Rejected`
/// event. Returns `false` once the app is over. Throws on malformed JSON.
#[napi]
pub fn post(handle: u32, batch: String) -> Result<bool> {
    guard(|| {
        let ops = decode_ops(ALU_FORMAT_JSON, batch.as_bytes()).map_err(failure)?;
        let handle = registry().get(&handle).map(|e| e.handle.clone());
        Ok(handle.is_some_and(|h| h.post_ops(ops).is_ok()))
    })
}

/// Deliver the app's event batches (JSON) to `callback` on the calling
/// thread's event loop, typically a worker's. Replaces an earlier
/// listener. The listener keeps that loop alive until [`unlisten`].
#[napi]
pub fn listen(handle: u32, callback: Listener) -> Result<()> {
    guard(|| {
        let mut registry = registry();
        let entry = registry
            .get_mut(&handle)
            .ok_or_else(|| failure(format!("aluminium: no app handle {handle}")))?;
        entry.listener = Some(Arc::new(callback));
        Ok(())
    })
}

/// Stop delivering events, releasing the listener (and the loop it kept
/// alive).
#[napi]
pub fn unlisten(handle: u32) -> Result<()> {
    guard(|| {
        let listener = registry().get_mut(&handle).and_then(|e| e.listener.take());
        drop(listener);
        Ok(())
    })
}

/// How many event batches the app has handed to its listener.
#[napi]
pub fn delivered(handle: u32) -> Result<f64> {
    guard(|| Ok(registry().get(&handle).map_or(0, |e| e.delivered) as f64))
}

/// End the app from any thread, without asking its windows: the core's
/// next drain ends with `Quit` and `run` returns. For a worker that is
/// exiting while the app still runs. Returns `false` once the app is over.
#[napi]
pub fn quit(handle: u32) -> Result<bool> {
    guard(|| {
        let handle = registry().get(&handle).map(|e| e.handle.clone());
        Ok(handle.is_some_and(|h| h.run_on_ui(aluminium_core::runtime::quit).is_ok()))
    })
}

/// Test hook: how many apps (and so handles) the addon still holds, in
/// any state. A host's lifecycle tests check it returns to where it was.
#[doc(hidden)]
#[napi(js_name = "__liveApps")]
pub fn live_apps() -> u32 {
    registry().len() as u32
}

/// Test hook: hand the app's worker `batch`, as a run hands it an event
/// batch, or what the backend declares once it has started.
#[doc(hidden)]
#[napi(js_name = "__send")]
pub fn send_to_worker(app: u32, batch: String) {
    send(app, batch);
}

/// Whether the app still accepts posts.
#[napi]
pub fn is_open(handle: u32) -> Result<bool> {
    guard(|| Ok(registry().get(&handle).is_some_and(|e| e.handle.is_open())))
}

/// Run the app until it quits, blocking the calling thread (the app's
/// own: on macOS, the main thread). `headless` runs the headless backend
/// instead (validate the first frame and return, a smoke test). Without
/// it, the platform's backend runs, or the headless one when
/// `ALUMINIUM_HEADLESS` is set; or WinUI with `winui`, after
/// [`winui_prepare`]. Consumes the app; throws if the backend
/// fails or the app panicked while it ran.
#[napi]
pub fn run(app: u32, headless: bool, winui: Option<bool>) -> Result<()> {
    guard(|| {
        let core = take_app(app)?;
        let result = if headless {
            aluminium_capi::platform::run_headless(core)
        } else {
            use aluminium_capi::platform::{self, capabilities_json, when_started};
            let (known, run): (_, fn(_) -> _) = match winui {
                Some(true) => (platform::winui::capabilities(), platform::winui::run),
                _ => (platform::capabilities(), platform::run),
            };
            let watch = when_started(&core, move |now| {
                if now != known {
                    let json = capabilities_json(&now);
                    send(app, format!("{{\"capabilities\":{json}}}"));
                }
            });
            let result = run(core);
            drop(watch);
            result
        };
        let over = registry().remove(&app);
        drop(over);
        result.map_err(|e| failure(format!("aluminium: {e}")))
    })
}

/// What is wrong with the WinUI runtime in `folder`, or null. Loads nothing.
#[napi]
pub fn winui_check(folder: String) -> Option<String> {
    aluminium_capi::platform::winui::check(folder.as_ref()).err()
}

/// Fill a folder with the WinUI runtime (`alu_winui_stage` has the options).
/// Throws with what is wrong.
#[napi]
pub fn winui_stage(options_json: String) -> Result<()> {
    guard(|| aluminium_capi::platform::winui::stage(&options_json).map_err(failure))
}

/// Bring WinUI up on this thread from `folder`, for the apps that then run
/// with `winui`. Throws if it does not start. The process has to call
/// [`winui_end`] before its end.
#[napi]
pub fn winui_prepare(folder: String) -> Result<()> {
    guard(|| {
        let prepared = aluminium_capi::platform::winui::prepare(folder.as_ref());
        prepared.map_err(|e| failure(format!("aluminium: {e}")))
    })
}

/// End WinUI, as the last thing of a process that ends with `exit_code`. It
/// never waits longer than a few seconds: the process then ends all the same.
#[napi]
pub fn winui_end(exit_code: i32) -> Result<()> {
    guard(|| {
        let ended = aluminium_capi::platform::winui::end(exit_code);
        ended.map_err(|e| failure(format!("aluminium: {e}")))
    })
}

/// Free an app that did not run. Unknown ids do nothing.
#[napi]
pub fn free_app(app: u32) -> Result<()> {
    guard(|| {
        let core = APPS.with(|apps| apps.borrow_mut().remove(&app));
        drop(core);
        let over = registry().remove(&app);
        drop(over);
        Ok(())
    })
}

/// Run the app on the headless backend for the host's tests and return a
/// driver id (on this thread); see `aluminium_capi::driver` for the
/// commands. The app runs until [`free_driver`]. Consumes the app.
#[napi]
pub fn drive_headless(app: u32) -> Result<u32> {
    guard(|| {
        let core = take_app(app)?;
        let driver = Driver::new(core);
        DRIVERS.with(|d| d.borrow_mut().insert(app, driver));
        Ok(app)
    })
}

/// Run one driver command (JSON) and return its result (JSON). Throws if
/// the headless backend refuses it.
#[napi]
pub fn driver_command(driver: u32, command: String) -> Result<String> {
    guard(|| {
        DRIVERS.with(|d| {
            let mut drivers = d.borrow_mut();
            let driver = drivers
                .get_mut(&driver)
                .ok_or_else(|| failure(format!("aluminium: no driver {driver} on this thread")))?;
            driver
                .command(&command)
                .map_err(|e| failure(format!("aluminium: {e}")))
        })
    })
}

/// End a headless run. Unknown ids do nothing.
#[napi]
pub fn free_driver(driver: u32) -> Result<()> {
    guard(|| {
        let d = DRIVERS.with(|d| d.borrow_mut().remove(&driver));
        drop(d);
        let over = registry().remove(&driver);
        drop(over);
        Ok(())
    })
}

/// Test hook (not part of the API): queue, from the calling thread, a
/// closure that grows the content of
/// the window titled `title` by `width` × `height` points on the UI
/// thread (relative, so a frame the backend restored does not matter;
/// negative sizes shrink it), recording when the resize was queued,
/// when it started and when it finished. Read the record with
/// [`resize_probe_result`]. macOS only.
#[napi(js_name = "__resizeProbe")]
pub fn resize_probe(
    handle: u32,
    title: String,
    width: f64,
    height: f64,
    marker: String,
) -> Result<()> {
    guard(|| {
        let ui = registry()
            .get(&handle)
            .map(|e| e.handle.clone())
            .ok_or_else(|| failure(format!("aluminium: no app handle {handle}")))?;
        probe::start(handle, ui, title, width, height, marker).map_err(failure)
    })
}

/// The resize probe's record as JSON, or `null` until it has run.
#[napi(js_name = "__resizeProbeResult")]
pub fn resize_probe_result(handle: u32) -> Result<Option<String>> {
    guard(|| Ok(registry().get(&handle).and_then(|e| e.probe.clone())))
}

/// Store a probe's record for [`resize_probe_result`].
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn store_probe(handle: u32, record: String) {
    if let Some(entry) = registry().get_mut(&handle) {
        entry.probe = Some(record);
    }
}
