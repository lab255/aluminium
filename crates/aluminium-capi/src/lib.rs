//! # aluminium-capi
//!
//! The C ABI of [Aluminium](https://github.com/eliotlim/aluminium): the
//! tree-ops seam (`docs/BINDINGS.md`) over opaque handles and byte
//! buffers, for hosts that are not Rust: Bun through `bun:ffi`, Node
//! through an N-API adapter, or anything that can call C.
//!
//! A host creates an app ([`alu_app_new`]), takes a handle to it
//! ([`alu_app_handle`]), installs an event callback
//! ([`alu_app_set_event_callback`]), sends its first op batches
//! ([`alu_app_apply`]) and hands the thread to a backend ([`alu_app_run`]),
//! which consumes the app. From then on the host reaches the app only
//! through the handle: [`alu_handle_apply`] on the UI thread (in the
//! callback), [`alu_handle_post`] from any thread. Batches are byte buffers
//! in one of two encodings, chosen per app:
//!
//! * [`ALU_FORMAT_WIRE`]: the core's binary wire encoding
//!   (`aluminium_core::tree::wire`), the protocol version then postcard.
//! * [`ALU_FORMAT_JSON`]: UTF-8 JSON of the same types, enums externally
//!   tagged (`{"SetProp":{"id":1,"prop":{"Text":"hi"}}}`). This is what
//!   JavaScript hosts send: `JSON.stringify` and `JSON.parse` are the
//!   fastest codec a JS engine has, and the types are generated
//!   (`packages/aluminium-ts/wire.d.ts`) from the [`schema`] the core
//!   exports ([`alu_schema`]).
//!
//! The tree logic (layout, reconciliation of native widgets, echo
//! suppression) stays in the core; the reconciler of JS views lives in the
//! shared JS package. A host adapter is only this ABI plus its event loop
//! integration, so QuickJS (`aluminium-js`), Bun and Node share both.
//!
//! # Ownership
//!
//! * An [`AluApp`] is created by [`alu_app_new`] and ends in exactly one of
//!   [`alu_app_free`] or [`alu_app_run`]. `alu_app_run` consumes it: from
//!   the moment it is called (during the run, inside callbacks, and after it
//!   returns) the app pointer is invalid and must not be passed to any
//!   function. The one exception: called from a thread other than the
//!   app's, it returns [`AluStatus::WrongThread`] without consuming the
//!   app, which is still the caller's to run from its own thread or free
//!   there.
//! * An [`AluHandle`] is created by [`alu_app_handle`] (take it *before*
//!   `alu_app_run`) and freed by [`alu_handle_free`]. It may outlive the
//!   app: once the app is freed or has finished running, its calls fail
//!   with [`AluStatus::Closed`].
//! * Buffers passed in are borrowed for the call. The event batch handed to
//!   the callback is valid only during the call. [`alu_schema`] and
//!   [`alu_version`] return memory valid for the life of the process.
//!
//! # Threads
//!
//! An app belongs to the thread that created it, which must be the thread
//! that later calls [`alu_app_run`] (on macOS, the main thread). Every
//! `alu_app_*` call, [`alu_handle_apply`] and [`alu_handle_capabilities`]
//! from another thread fail with [`AluStatus::WrongThread`].
//! [`alu_handle_post`], [`alu_handle_quit`], [`alu_handle_is_open`] and
//! [`alu_handle_free`] work from any thread.
//!
//! # Callbacks
//!
//! The event callback runs on the UI thread after each batch's mutations
//! are computed, while the core is finishing that batch. Inside it, answer
//! through the app's handle: [`alu_handle_apply`] defers the batch to the
//! core's next drain (the one the backend's waker asks for), and a batch
//! that fails there comes back as a `Rejected` event. That deferral is
//! scoped to the app delivering the callback: a call for another app made
//! from the callback behaves as it would outside it.
//! [`alu_handle_capabilities`] reads the backend's capabilities live.
//!
//! # Dev mode
//!
//! With the Cargo feature `dev` (on by default) a host can have an app's own
//! code replaced while it runs: [`dev`] and the `alu_dev_*` functions. Without
//! a call of [`dev::ffi::alu_dev_new`] none of it does anything.
//!
//! # Headless driving
//!
//! A host's own tests run the app on the headless reference backend with
//! [`alu_app_drive_headless`] instead of [`alu_app_run`]: it consumes the
//! app the same way but returns at once with an [`AluDriver`], whose
//! [`alu_driver_command`] takes JSON commands (click, type, resize, `dump`
//! the widgets, `flush` posted work; see [`driver`]) and returns JSON. The
//! handle and the callback behave as during a run. [`alu_driver_free`]
//! ends the app. A driver belongs to the app's thread.
//!
//! # Errors and panics
//!
//! Every function returns an [`AluStatus`]. A failure's message is kept
//! per thread and read with [`alu_last_error`]. A Rust panic never crosses
//! the ABI: it becomes [`AluStatus::Panic`] (or [`AluStatus::Backend`] when
//! the app panicked while it ran). The callback must not unwind into the
//! library either: a host whose language has exceptions catches them
//! inside the callback.
//!
//! The C header is generated (`include/aluminium.h`); a test regenerates
//! it with cbindgen and fails when it is stale.

#![allow(clippy::missing_safety_doc)] // each function documents its contract

#[cfg(feature = "dev")]
pub mod dev;
pub mod driver;
pub mod platform;
pub mod schema;
pub mod ui;

use aluminium_core::tree::{wire, AppEvent, NodeId, Op, OpError};
use aluminium_core::{AluError, UiCore, UiHandle, WindowId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::thread::ThreadId;

/// Batches are the core's binary wire encoding.
pub const ALU_FORMAT_WIRE: u32 = 0;
/// Batches are UTF-8 JSON of the same types.
pub const ALU_FORMAT_JSON: u32 = 1;

/// Run on the platform's native backend, or the headless one when the
/// `ALUMINIUM_HEADLESS` environment variable is set.
pub const ALU_BACKEND_PLATFORM: u32 = 0;
/// Run on the headless backend: build the first batch, validate it and
/// return (a smoke test).
pub const ALU_BACKEND_HEADLESS: u32 = 1;
/// `backend` argument of [`alu_app_run`]: WinUI, on Windows only and after
/// [`alu_winui_prepare`].
pub const ALU_BACKEND_WINUI: u32 = 2;

/// The result of every call. Anything but `Ok` leaves a message for
/// [`alu_last_error`].
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AluStatus {
    Ok = 0,
    /// A required pointer was null.
    NullPointer = 1,
    /// An argument is out of range (an unknown format or backend).
    InvalidArgument = 2,
    /// A batch could not be decoded (malformed bytes or JSON, another
    /// protocol version).
    Decode = 3,
    /// An op failed: it and the rest of its batch were not applied.
    Op = 4,
    /// The app has quit (or its core is gone): nothing more is accepted.
    Closed = 5,
    /// An app call came from a thread other than the app's own.
    WrongThread = 6,
    /// The backend failed, or the app panicked while it ran.
    Backend = 7,
    /// A Rust panic was caught at the boundary.
    Panic = 8,
}

/// An app: the core and what the host installed on it. Owned by the
/// thread that created it.
pub struct AluApp {
    id: u64,
    core: UiCore,
    format: u32,
    thread: ThreadId,
}

impl AluApp {
    /// The app's core, for Rust hosts and tests that drive it themselves
    /// (wrapping it in a headless driver, say). Not part of the C ABI.
    pub fn core(&self) -> &UiCore {
        &self.core
    }
}

/// A handle to an app: posts op batches to its UI thread from any thread,
/// and applies them and reads capabilities on the UI thread, during the
/// run included.
pub struct AluHandle {
    app: u64,
    thread: ThreadId,
    handle: UiHandle,
    format: u32,
}

/// Receives each event batch, encoded in the app's format, on the UI
/// thread. `bytes` is valid only for the duration of the call.
pub type AluEventCallback =
    Option<unsafe extern "C" fn(user_data: *mut c_void, bytes: *const u8, len: usize)>;

/// Source of app ids.
static NEXT_APP: AtomicU64 = AtomicU64::new(1);

/// An app known to its thread: its core, and whether a backend runs it.
struct Live {
    core: UiCore,
    running: bool,
    /// Where its events go, for what dev mode says to the script.
    #[cfg(feature = "dev")]
    callback: Option<(
        unsafe extern "C" fn(*mut c_void, *const u8, usize),
        *mut c_void,
    )>,
}

/// Hand `bytes` to the event callback of `app`, on its thread.
#[cfg(feature = "dev")]
fn deliver_message(app: u64, bytes: &[u8]) {
    let callback = LIVE.with(|live| live.borrow().get(&app).and_then(|l| l.callback));
    if let Some((callback, user_data)) = callback {
        DELIVERING.with(|d| d.borrow_mut().push(app));
        let _delivering = Delivering;
        // SAFETY: the contract of `alu_app_set_event_callback`; the app is
        // live.
        unsafe { callback(user_data, bytes.as_ptr(), bytes.len()) };
    }
}

thread_local! {
    static LAST_ERROR: RefCell<String> = const { RefCell::new(String::new()) };
    /// The apps of this thread that are prepared or running, by id: what a
    /// handle reaches on the UI thread once the app pointer is gone.
    static LIVE: RefCell<HashMap<u64, Live>> = RefCell::new(HashMap::new());
    /// The apps whose event callback is running on this thread, innermost
    /// last.
    static DELIVERING: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

fn delivering(app: u64) -> bool {
    DELIVERING.with(|d| d.borrow().contains(&app))
}

/// Pops [`DELIVERING`] even if the callback unwinds.
struct Delivering;

impl Drop for Delivering {
    fn drop(&mut self) {
        DELIVERING.with(|d| d.borrow_mut().pop());
    }
}

fn closed() -> Failure {
    Failure(
        AluStatus::Closed,
        "the app was freed or has finished running".into(),
    )
}

/// A failure to report: a status and its message.
struct Failure(AluStatus, String);

impl From<OpError> for Failure {
    fn from(error: OpError) -> Self {
        match error {
            OpError::Quitting => Failure(AluStatus::Closed, error.to_string()),
            error => Failure(AluStatus::Op, error.to_string()),
        }
    }
}

/// Run `f` at the boundary: record its failure, and turn a panic into
/// [`AluStatus::Panic`].
fn guard(f: impl FnOnce() -> Result<(), Failure>) -> AluStatus {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => AluStatus::Ok,
        Ok(Err(Failure(status, message))) => {
            set_error(message);
            status
        }
        Err(payload) => {
            let message = payload
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "a panic with a non-string payload".into());
            set_error(format!("panic: {message}"));
            AluStatus::Panic
        }
    }
}

fn set_error(message: String) {
    LAST_ERROR.with(|e| *e.borrow_mut() = message);
}

fn null(what: &str) -> Failure {
    Failure(AluStatus::NullPointer, format!("{what} is null"))
}

fn check_format(format: u32) -> Result<(), Failure> {
    match format {
        ALU_FORMAT_WIRE | ALU_FORMAT_JSON => Ok(()),
        other => Err(Failure(
            AluStatus::InvalidArgument,
            format!("unknown format {other}"),
        )),
    }
}

/// Decode an op batch in `format`. An error is about the batch as a whole:
/// nothing of it was applied, and the client has to hear of it.
///
/// In JSON, one op of a named batch that cannot be decoded is no such error:
/// it becomes an [`Op::Unreadable`] in its place, which the core refuses as it
/// does any other.
pub fn decode_ops(format: u32, bytes: &[u8]) -> Result<Vec<Op>, String> {
    if format == ALU_FORMAT_WIRE {
        return wire::decode(bytes).map_err(|e| e.to_string());
    }
    serde_json::from_slice(bytes)
        .or_else(|e| decode_each(bytes).ok_or_else(|| format!("invalid op batch JSON: {e}")))
}

/// The ops of a named batch in JSON, each by itself. `None` where that is no
/// list of values, or has no name.
fn decode_each(bytes: &[u8]) -> Option<Vec<Op>> {
    let items: Vec<serde_json::Value> = serde_json::from_slice(bytes).ok()?;
    let ops: Vec<Op> = items
        .into_iter()
        .map(|item| serde_json::from_value(item.clone()).unwrap_or_else(|e| unreadable(&item, &e)))
        .collect();
    matches!(ops.first(), Some(Op::Batch { .. })).then_some(ops)
}

/// What can be read of the op `item`, which is none.
fn unreadable(item: &serde_json::Value, error: &serde_json::Error) -> Op {
    let (op, fields) = match item {
        serde_json::Value::Object(map) if map.len() == 1 => {
            let (name, fields) = map.iter().next().expect("one entry");
            (name.as_str(), Some(fields))
        }
        item => (item.as_str().unwrap_or_default(), None),
    };
    let number = |name: &str| fields?.get(name)?.as_u64();
    let node = match op {
        // Theirs is the number of what they ask for.
        "ShowAlert" | "ShowFileDialog" | "ShowDialog" | "CloseDialog" => None,
        "StartTimer" | "StopTimer" | "Batch" => None,
        "InsertChild" | "InsertSlotChild" => number("child"),
        "AttachCell" => number("content"),
        _ => number("id"),
    };
    let request = match op {
        "ShowAlert" | "ShowFileDialog" | "ShowDialog" => number("id"),
        _ => None,
    };
    let prop = fields.and_then(|fields| fields.get("name")?.as_str());
    Op::Unreadable {
        op: op.to_string(),
        prop: prop.filter(|_| op == "SetCompositeProp").map(Into::into),
        node: node.map(NodeId),
        window: number("window")
            .and_then(|n| u32::try_from(n).ok())
            .map(WindowId),
        request,
        error: error.to_string(),
    }
}

/// Encode an event batch in `format`. Never panics and never drops the
/// batch: an event that cannot be encoded is delivered as an
/// [`AppEvent::Undeliverable`] naming it, and the others as they are.
pub fn encode_events(format: u32, events: &[AppEvent]) -> Vec<u8> {
    let encode = |events: &[AppEvent]| match format {
        ALU_FORMAT_WIRE => wire::encode(events).map_err(|e| e.to_string()),
        _ => serde_json::to_vec(events).map_err(|e| e.to_string()),
    };
    if let Ok(bytes) = encode(events) {
        return bytes;
    }
    let events = AppEvent::deliverable(events, |e| encode(std::slice::from_ref(e)).map(drop));
    match encode(&events) {
        Ok(bytes) => bytes,
        // Unreachable: each event that is left encodes on its own, and an
        // `Undeliverable` is two strings. Still, never panic across FFI.
        Err(error) => encode(&[AppEvent::Undeliverable {
            event: "batch".into(),
            error,
        }])
        .unwrap_or_default(),
    }
}

/// # Safety
/// `bytes` is null only with `len == 0`, else valid for `len` bytes.
unsafe fn slice<'a>(bytes: *const u8, len: usize) -> Result<&'a [u8], Failure> {
    if len == 0 {
        return Ok(&[]);
    }
    if bytes.is_null() {
        return Err(null("bytes"));
    }
    // SAFETY: the caller's contract.
    Ok(unsafe { std::slice::from_raw_parts(bytes, len) })
}

/// # Safety
/// `app` is null or a live pointer from [`alu_app_new`].
unsafe fn app_ref<'a>(app: *const AluApp) -> Result<&'a AluApp, Failure> {
    // SAFETY: the caller's contract.
    let app = unsafe { app.as_ref() }.ok_or_else(|| null("app"))?;
    if std::thread::current().id() != app.thread {
        return Err(Failure(
            AluStatus::WrongThread,
            "an AluApp is used only on the thread that created it; post from other threads \
             through an AluHandle"
                .into(),
        ));
    }
    Ok(app)
}

/// The version of the op and event vocabulary and of its wire encoding
/// (`PROTOCOL_VERSION`). A host built against another version must not
/// talk to this library.
#[no_mangle]
pub extern "C" fn alu_protocol_version() -> u32 {
    aluminium_core::tree::PROTOCOL_VERSION
}

/// This library's version, as a NUL-terminated string valid for the life
/// of the process.
#[no_mangle]
pub extern "C" fn alu_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast()
}

/// Copy the calling thread's last error message into `buf` (at most
/// `cap` bytes, NUL-terminated and truncated when it does not fit) and
/// return its full length in bytes, without the NUL. With `buf` null or
/// `cap` 0 nothing is written: call that way to size the buffer.
///
/// # Safety
/// `buf` is null or valid for `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn alu_last_error(buf: *mut c_char, cap: usize) -> usize {
    LAST_ERROR.with(|e| {
        let message = e.borrow();
        let bytes = message.as_bytes();
        if !buf.is_null() && cap > 0 {
            let n = bytes.len().min(cap - 1);
            // SAFETY: `buf` is valid for `cap > n` bytes.
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf.cast::<u8>(), n);
                *buf.add(n) = 0;
            }
        }
        bytes.len()
    })
}

/// The schema of the op and event vocabulary as UTF-8 JSON (see the
/// [`schema`] module). `*out` is set to a buffer of `*out_len` bytes that
/// stays valid for the life of the process.
///
/// # Safety
/// `out` and `out_len` are valid for writes.
#[no_mangle]
pub unsafe extern "C" fn alu_schema(out: *mut *const u8, out_len: *mut usize) -> AluStatus {
    guard(|| {
        if out.is_null() || out_len.is_null() {
            return Err(null("out"));
        }
        static SCHEMA: OnceLock<String> = OnceLock::new();
        let json = SCHEMA.get_or_init(schema::schema_json);
        // SAFETY: checked non-null; the caller's contract.
        unsafe {
            *out = json.as_ptr();
            *out_len = json.len();
        }
        Ok(())
    })
}

/// Create an app with no windows, speaking `format`
/// ([`ALU_FORMAT_WIRE`] or [`ALU_FORMAT_JSON`]). It belongs to the calling
/// thread. Free it with [`alu_app_free`], or hand it to [`alu_app_run`].
///
/// # Safety
/// `out` is valid for writes.
#[no_mangle]
pub unsafe extern "C" fn alu_app_new(format: u32, out: *mut *mut AluApp) -> AluStatus {
    guard(|| {
        if out.is_null() {
            return Err(null("out"));
        }
        check_format(format)?;
        let id = NEXT_APP.fetch_add(1, Ordering::Relaxed);
        let core = UiCore::new(aluminium_core::App::new());
        LIVE.with(|live| {
            live.borrow_mut().insert(
                id,
                Live {
                    core: core.clone(),
                    running: false,
                    #[cfg(feature = "dev")]
                    callback: None,
                },
            )
        });
        let app = Box::new(AluApp {
            id,
            core,
            format,
            thread: std::thread::current().id(),
        });
        // SAFETY: checked non-null.
        unsafe { *out = Box::into_raw(app) };
        Ok(())
    })
}

/// Free an app that was not run, tearing its core down. Null does
/// nothing.
///
/// # Safety
/// `app` is null or a live pointer from [`alu_app_new`], not used again.
#[no_mangle]
pub unsafe extern "C" fn alu_app_free(app: *mut AluApp) -> AluStatus {
    guard(|| {
        if app.is_null() {
            return Ok(());
        }
        // SAFETY: the caller's contract; the thread is checked first.
        unsafe { app_ref(app)? };
        let app = unsafe { Box::from_raw(app) };
        LIVE.with(|live| live.borrow_mut().remove(&app.id));
        drop(app);
        Ok(())
    })
}

/// Deliver every event batch to `callback(user_data, bytes, len)`, on the
/// UI thread, encoded in the app's format (null removes the callback).
/// Without a callback, events are dropped. Set it before [`alu_app_run`].
/// Inside the callback the app pointer is invalid: answer through a handle
/// taken before the run ([`alu_handle_apply`]). The callback must not
/// unwind.
///
/// # Safety
/// `app` is a live app pointer. `callback` and `user_data` stay valid
/// while the app lives (until it is freed or its run returns).
#[no_mangle]
pub unsafe extern "C" fn alu_app_set_event_callback(
    app: *mut AluApp,
    callback: AluEventCallback,
    user_data: *mut c_void,
) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract.
        let app = unsafe { app_ref(app)? };
        let format = app.format;
        let id = app.id;
        #[cfg(feature = "dev")]
        LIVE.with(|live| {
            if let Some(l) = live.borrow_mut().get_mut(&id) {
                l.callback = callback.map(|c| (c, user_data));
            }
        });
        match callback {
            None => app.core.set_app_event_sink(|_| {}),
            Some(callback) => app.core.set_app_event_sink(move |events| {
                let bytes = encode_events(format, &events);
                DELIVERING.with(|d| d.borrow_mut().push(id));
                let _delivering = Delivering;
                // SAFETY: the caller's contract for `callback`.
                unsafe { callback(user_data, bytes.as_ptr(), bytes.len()) };
            }),
        }
        Ok(())
    })
}

/// Apply an op batch to an app that is not running yet: the ops shape the
/// first batch the backend shows, and a failing op is reported here
/// ([`AluStatus::Op`]). C hosts cannot call this during the run (the app
/// pointer is consumed); a Rust host driving the core itself that calls it
/// from this app's own callback gets the callback deferral of
/// [`alu_handle_apply`].
///
/// # Safety
/// `app` is a live app pointer; `bytes` is valid for `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn alu_app_apply(
    app: *mut AluApp,
    bytes: *const u8,
    len: usize,
) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract.
        let app = unsafe { app_ref(app)? };
        let bytes = unsafe { slice(bytes, len)? };
        let ops = decode_ops(app.format, bytes).map_err(|e| Failure(AluStatus::Decode, e))?;
        if delivering(app.id) {
            return app
                .core
                .handle()
                .post_ops(ops)
                .map_err(|e| Failure(AluStatus::Closed, e.to_string()));
        }
        app.core.apply_ops(&ops).map_err(Failure::from)
    })
}

/// The capabilities the backend declared, as JSON (`Capabilities` from
/// the core), written like [`alu_last_error`]: up to `cap` bytes into
/// `buf`, NUL-terminated; `*out_len` is set to the full length. All false
/// until a backend runs the app.
///
/// # Safety
/// `app` is a live app pointer; `buf` is null or valid for `cap` bytes;
/// `out_len` is valid for writes.
#[no_mangle]
pub unsafe extern "C" fn alu_app_capabilities(
    app: *mut AluApp,
    buf: *mut c_char,
    cap: usize,
    out_len: *mut usize,
) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract.
        let app = unsafe { app_ref(app)? };
        if out_len.is_null() {
            return Err(null("out_len"));
        }
        // SAFETY: the caller's contract.
        unsafe { write_capabilities(&app.core.capabilities(), buf, cap, out_len) };
        Ok(())
    })
}

/// The capabilities the backend `backend` ([`ALU_BACKEND_PLATFORM`],
/// [`ALU_BACKEND_HEADLESS`] or [`ALU_BACKEND_WINUI`]) will declare, as JSON, known before any app
/// runs: for a host that builds its first frame before the run. Written like
/// [`alu_app_capabilities`]. From any thread.
///
/// # Safety
/// `buf` is null or valid for `cap` bytes; `out_len` is valid for writes.
#[no_mangle]
pub unsafe extern "C" fn alu_backend_capabilities(
    backend: u32,
    buf: *mut c_char,
    cap: usize,
    out_len: *mut usize,
) -> AluStatus {
    guard(|| {
        let capabilities = match backend {
            ALU_BACKEND_PLATFORM => platform::capabilities(),
            ALU_BACKEND_HEADLESS => aluminium_core::headless::headless_capabilities(),
            ALU_BACKEND_WINUI => platform::winui::capabilities(),
            other => {
                return Err(Failure(
                    AluStatus::InvalidArgument,
                    format!("unknown backend {other}"),
                ))
            }
        };
        if out_len.is_null() {
            return Err(null("out_len"));
        }
        // SAFETY: the caller's contract.
        unsafe { write_capabilities(&capabilities, buf, cap, out_len) };
        Ok(())
    })
}

/// Write `capabilities` as JSON, like [`alu_last_error`].
///
/// # Safety
/// `buf` is null or valid for `cap` bytes; `out_len` is valid for writes.
unsafe fn write_capabilities(
    capabilities: &aluminium_core::Capabilities,
    buf: *mut c_char,
    cap: usize,
    out_len: *mut usize,
) {
    let json = platform::capabilities_json(capabilities);
    let bytes = json.as_bytes();
    if !buf.is_null() && cap > 0 {
        let n = bytes.len().min(cap - 1);
        // SAFETY: `buf` is valid for `cap > n` bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf.cast::<u8>(), n);
            *buf.add(n) = 0;
        }
    }
    // SAFETY: the caller's contract.
    unsafe { *out_len = bytes.len() };
}

/// A handle to `app`. Take it before [`alu_app_run`]: during the run it is
/// how the callback and other threads reach the app. Free it with
/// [`alu_handle_free`]; it may outlive the app (its calls then fail with
/// [`AluStatus::Closed`]).
///
/// # Safety
/// `app` is a live app pointer; `out` is valid for writes.
#[no_mangle]
pub unsafe extern "C" fn alu_app_handle(app: *mut AluApp, out: *mut *mut AluHandle) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract.
        let app = unsafe { app_ref(app)? };
        if out.is_null() {
            return Err(null("out"));
        }
        let handle = Box::new(AluHandle {
            app: app.id,
            thread: app.thread,
            handle: app.core.handle(),
            format: app.format,
        });
        // SAFETY: checked non-null.
        unsafe { *out = Box::into_raw(handle) };
        Ok(())
    })
}

/// Post an op batch from any thread. It is applied on the UI thread, in
/// posting order, when the backend's waker runs the core's queue; a batch
/// that fails there is reported as a `Rejected` event. Fails with
/// [`AluStatus::Closed`] once the app has quit.
///
/// # Safety
/// `handle` is a live handle pointer; `bytes` is valid for `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn alu_handle_post(
    handle: *const AluHandle,
    bytes: *const u8,
    len: usize,
) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract.
        let handle = unsafe { handle.as_ref() }.ok_or_else(|| null("handle"))?;
        let bytes = unsafe { slice(bytes, len)? };
        let ops = decode_ops(handle.format, bytes).map_err(|e| Failure(AluStatus::Decode, e))?;
        handle
            .handle
            .post_ops(ops)
            .map_err(|e| Failure(AluStatus::Closed, e.to_string()))
    })
}

/// Apply an op batch through a handle, on the app's UI thread.
///
/// * Before the run, it is [`alu_app_apply`]: applied at once, and a
///   failing op is reported here ([`AluStatus::Op`]).
/// * During the run (in the event callback, typically) the batch is
///   deferred to the core's next drain, the one the backend's waker asks
///   for, and a batch that fails there comes back as a `Rejected` event.
///   This deferral is scoped to this app: from another app's callback, a
///   handle of an app that is not running applies at once.
/// * Once the app is freed or its run has returned: [`AluStatus::Closed`].
///
/// A malformed batch fails with [`AluStatus::Decode`] in every case.
///
/// # Safety
/// `handle` is a live handle pointer; `bytes` is valid for `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn alu_handle_apply(
    handle: *const AluHandle,
    bytes: *const u8,
    len: usize,
) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract.
        let handle = unsafe { handle_ref(handle)? };
        let bytes = unsafe { slice(bytes, len)? };
        let ops = decode_ops(handle.format, bytes).map_err(|e| Failure(AluStatus::Decode, e))?;
        let core = LIVE.with(|live| {
            live.borrow()
                .get(&handle.app)
                .map(|l| (l.core.clone(), l.running))
        });
        let Some((core, running)) = core else {
            return Err(closed());
        };
        if running || delivering(handle.app) {
            return handle
                .handle
                .post_ops(ops)
                .map_err(|e| Failure(AluStatus::Closed, e.to_string()));
        }
        core.apply_ops(&ops).map_err(Failure::from)
    })
}

/// The capabilities the backend declared, as JSON, read live through a
/// handle on the app's UI thread (during the run included); written like
/// [`alu_app_capabilities`]. [`AluStatus::Closed`] once the app is freed or
/// its run has returned.
///
/// # Safety
/// `handle` is a live handle pointer; `buf` is null or valid for `cap`
/// bytes; `out_len` is valid for writes.
#[no_mangle]
pub unsafe extern "C" fn alu_handle_capabilities(
    handle: *const AluHandle,
    buf: *mut c_char,
    cap: usize,
    out_len: *mut usize,
) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract.
        let handle = unsafe { handle_ref(handle)? };
        if out_len.is_null() {
            return Err(null("out_len"));
        }
        let core = LIVE.with(|live| live.borrow().get(&handle.app).map(|l| l.core.clone()));
        let core = core.ok_or_else(closed)?;
        // SAFETY: the caller's contract.
        unsafe { write_capabilities(&core.capabilities(), buf, cap, out_len) };
        Ok(())
    })
}

/// # Safety
/// `handle` is null or a live handle pointer.
unsafe fn handle_ref<'a>(handle: *const AluHandle) -> Result<&'a AluHandle, Failure> {
    // SAFETY: the caller's contract.
    let handle = unsafe { handle.as_ref() }.ok_or_else(|| null("handle"))?;
    if std::thread::current().id() != handle.thread {
        return Err(Failure(
            AluStatus::WrongThread,
            "alu_handle_apply and alu_handle_capabilities run on the app's own thread; post \
             from other threads with alu_handle_post"
                .into(),
        ));
    }
    Ok(handle)
}

/// Whether the app behind `handle` still accepts posts (false once it has
/// quit or been freed, and for a null handle).
///
/// # Safety
/// `handle` is null or a live handle pointer.
#[no_mangle]
pub unsafe extern "C" fn alu_handle_is_open(handle: *const AluHandle) -> bool {
    // SAFETY: the caller's contract.
    catch_unwind(AssertUnwindSafe(|| {
        unsafe { handle.as_ref() }.is_some_and(|h| h.handle.is_open())
    }))
    .unwrap_or(false)
}

/// End the app from any thread: when the core next drains, its batch ends
/// with `Quit`, and the backend's run returns. The windows are not asked
/// (no `on_close_requested` veto): this is for a host whose app side can no
/// longer answer, such as a worker that died. [`AluStatus::Closed`] once
/// the app is over.
///
/// # Safety
/// `handle` is a live handle pointer.
#[no_mangle]
pub unsafe extern "C" fn alu_handle_quit(handle: *const AluHandle) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract.
        let h = unsafe { handle.as_ref() }.ok_or_else(|| null("handle"))?;
        h.handle
            .run_on_ui(aluminium_core::runtime::quit)
            .map_err(|_| Failure(AluStatus::Closed, "the app is over".into()))
    })
}

/// Free a handle. Null does nothing. Any thread.
///
/// # Safety
/// `handle` is null or a live handle pointer, not used again.
#[no_mangle]
pub unsafe extern "C" fn alu_handle_free(handle: *mut AluHandle) -> AluStatus {
    guard(|| {
        if !handle.is_null() {
            // SAFETY: the caller's contract.
            drop(unsafe { Box::from_raw(handle) });
        }
        Ok(())
    })
}

/// Run the app on a backend ([`ALU_BACKEND_PLATFORM`],
/// [`ALU_BACKEND_HEADLESS`] or [`ALU_BACKEND_WINUI`]) until it quits. Blocks the calling thread,
/// which must be the app's own (on macOS, the main thread).
///
/// Consumes the app: the pointer is invalid from this call on (inside
/// callbacks too), whatever the result, including an unknown backend; use
/// a handle taken before. The exception is a call from another thread: it
/// returns [`AluStatus::WrongThread`] before taking the app, which stays
/// the caller's, to run from its own thread or free there.
///
/// # Safety
/// `app` is a live app pointer, not used again unless the call returned
/// [`AluStatus::WrongThread`].
#[no_mangle]
pub unsafe extern "C" fn alu_app_run(app: *mut AluApp, backend: u32) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract; the thread is checked first.
        unsafe { app_ref(app)? };
        let app = unsafe { Box::from_raw(app) };
        let AluApp { id, core, .. } = *app;
        // Whatever happens, the app is over when this returns.
        struct Over(u64);
        impl Drop for Over {
            fn drop(&mut self) {
                LIVE.with(|live| live.borrow_mut().remove(&self.0));
            }
        }
        let _over = Over(id);
        let run = match backend {
            ALU_BACKEND_PLATFORM => platform::run,
            ALU_BACKEND_HEADLESS => platform::run_headless,
            ALU_BACKEND_WINUI => platform::winui::run,
            _ => {
                return Err(Failure(
                    AluStatus::InvalidArgument,
                    format!("unknown backend {backend}"),
                ))
            }
        };
        LIVE.with(|live| {
            if let Some(l) = live.borrow_mut().get_mut(&id) {
                l.running = true;
            }
        });
        run(core).map_err(|e| Failure(AluStatus::Backend, e.to_string()))
    })
}

/// # Safety
/// `text` is null, or a string that ends with a NUL and lives for the call.
unsafe fn text<'a>(text: *const c_char, what: &str) -> Result<&'a str, Failure> {
    if text.is_null() {
        return Err(null(what));
    }
    // SAFETY: the caller's contract.
    unsafe { CStr::from_ptr(text) }
        .to_str()
        .map_err(|e| Failure(AluStatus::Decode, format!("{what} is not UTF-8: {e}")))
}

/// Fill a folder with the WinUI runtime that this library is made for, fetched
/// from nuget.org if this computer has not got it: for a command that the user
/// gives, never at an app's start. `options_json` is `{ folder, arch ("x64" or
/// "arm64"), languages (names such as "de-DE"; all, if left out),
/// acceptMicrosoftLicence }`. Progress goes to stderr, and what the folder has
/// then to stdout. On Windows only.
///
/// # Safety
/// `options_json` is a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn alu_winui_stage(options_json: *const c_char) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract.
        let options = unsafe { text(options_json, "options_json")? };
        platform::winui::stage(options).map_err(|why| Failure(AluStatus::Backend, why))
    })
}

/// Whether `folder` (UTF-8) has the whole WinUI runtime that this library is
/// made for. [`AluStatus::Backend`] if not, and the last error says what is
/// wrong with it. Loads nothing. From any thread.
///
/// # Safety
/// `folder` is a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn alu_winui_check(folder: *const c_char) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract.
        let folder = unsafe { text(folder, "folder")? };
        platform::winui::check(Path::new(folder)).map_err(|why| Failure(AluStatus::Backend, why))
    })
}

/// Bring WinUI up on this thread from `folder` (UTF-8), for a program whose
/// manifest and folder are not the host's to change. Then [`alu_app_run`]
/// takes [`ALU_BACKEND_WINUI`] on this thread, for one app after the other.
/// The second time, with the same folder, it does nothing.
///
/// The host calls [`alu_winui_end`] before the process ends, or WinUI ends it
/// with an exit code of its own.
///
/// # Safety
/// `folder` is a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn alu_winui_prepare(folder: *const c_char) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract.
        let folder = unsafe { text(folder, "folder")? };
        let failure = |e: AluError| Failure(AluStatus::Backend, e.to_string());
        platform::winui::prepare(Path::new(folder)).map_err(failure)
    })
}

/// End WinUI, as the last thing of a process that ends with `exit_code`; on
/// the thread of [`alu_winui_prepare`], with no app running there. Without
/// WinUI, and the second time, it does nothing. If the end takes longer than
/// five seconds, the process is ended with `exit_code` all the same.
#[no_mangle]
pub extern "C" fn alu_winui_end(exit_code: i32) -> AluStatus {
    guard(|| {
        let failure = |e: AluError| Failure(AluStatus::Backend, e.to_string());
        platform::winui::end(exit_code).map_err(failure)
    })
}

/// An app running on the headless backend under a host's test
/// ([`alu_app_drive_headless`]), driven by JSON commands
/// ([`alu_driver_command`]; the commands are listed in [`driver`]).
pub struct AluDriver {
    id: u64,
    thread: ThreadId,
    driver: driver::Driver,
    /// The last command's result, valid until the next command.
    result: Vec<u8>,
}

impl Drop for AluDriver {
    fn drop(&mut self) {
        // The app is over: its handles fail with `Closed` from now on.
        LIVE.with(|live| live.borrow_mut().remove(&self.id));
    }
}

/// Run the app on the headless backend for a host's own tests: its first
/// batch is built, validated and applied, and `*out` is set to a driver
/// that performs user actions and reads the widgets back
/// ([`alu_driver_command`]). Unlike [`alu_app_run`] this returns at once;
/// the app runs until [`alu_driver_free`]. The handle and the event
/// callback behave as during a run: [`alu_handle_apply`] defers, events
/// arrive during driver commands.
///
/// Consumes the app as [`alu_app_run`] does (including when the call
/// fails), except from another thread ([`AluStatus::WrongThread`]).
///
/// # Safety
/// `app` is a live app pointer, not used again unless the call returned
/// [`AluStatus::WrongThread`]; `out` is valid for writes.
#[no_mangle]
pub unsafe extern "C" fn alu_app_drive_headless(
    app: *mut AluApp,
    out: *mut *mut AluDriver,
) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract; the thread is checked first.
        unsafe { app_ref(app)? };
        let app = unsafe { Box::from_raw(app) };
        let AluApp {
            id, core, thread, ..
        } = *app;
        if out.is_null() {
            LIVE.with(|live| live.borrow_mut().remove(&id));
            return Err(null("out"));
        }
        LIVE.with(|live| {
            if let Some(l) = live.borrow_mut().get_mut(&id) {
                l.running = true;
            }
        });
        let driver = Box::new(AluDriver {
            id,
            thread,
            driver: driver::Driver::new(core),
            result: Vec::new(),
        });
        // SAFETY: checked non-null.
        unsafe { *out = Box::into_raw(driver) };
        Ok(())
    })
}

/// Run one driver command (UTF-8 JSON, see [`driver`]) and set `*out` to
/// its result, `*out_len` bytes of UTF-8 JSON owned by the driver and
/// valid until its next command or [`alu_driver_free`]. A command the
/// headless backend refuses fails with [`AluStatus::InvalidArgument`] and
/// a message for [`alu_last_error`]. On the app's thread only.
///
/// # Safety
/// `driver` is a live driver pointer; `bytes` is valid for `len` bytes;
/// `out` and `out_len` are valid for writes.
#[no_mangle]
pub unsafe extern "C" fn alu_driver_command(
    driver: *mut AluDriver,
    bytes: *const u8,
    len: usize,
    out: *mut *const u8,
    out_len: *mut usize,
) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract.
        let driver = unsafe { driver.as_mut() }.ok_or_else(|| null("driver"))?;
        if std::thread::current().id() != driver.thread {
            return Err(Failure(
                AluStatus::WrongThread,
                "a driver is used only on its app's thread".into(),
            ));
        }
        if out.is_null() || out_len.is_null() {
            return Err(null("out"));
        }
        let bytes = unsafe { slice(bytes, len)? };
        let command = std::str::from_utf8(bytes)
            .map_err(|e| Failure(AluStatus::Decode, format!("the command is not UTF-8: {e}")))?;
        let result = driver
            .driver
            .command(command)
            .map_err(|e| Failure(AluStatus::InvalidArgument, e))?;
        driver.result = result.into_bytes();
        // SAFETY: checked non-null.
        unsafe {
            *out = driver.result.as_ptr();
            *out_len = driver.result.len();
        }
        Ok(())
    })
}

/// End a headless run and free its driver. Null does nothing. On the
/// app's thread only.
///
/// # Safety
/// `driver` is null or a live driver pointer, not used again.
#[no_mangle]
pub unsafe extern "C" fn alu_driver_free(driver: *mut AluDriver) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract.
        let Some(d) = (unsafe { driver.as_ref() }) else {
            return Ok(());
        };
        if std::thread::current().id() != d.thread {
            return Err(Failure(
                AluStatus::WrongThread,
                "a driver is freed on its app's thread".into(),
            ));
        }
        // SAFETY: the caller's contract.
        drop(unsafe { Box::from_raw(driver) });
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn last_error() -> String {
        // SAFETY: sizing call, then a buffer of that size plus the NUL.
        let len = unsafe { alu_last_error(std::ptr::null_mut(), 0) };
        let mut buf = vec![0u8; len + 1];
        unsafe { alu_last_error(buf.as_mut_ptr().cast(), buf.len()) };
        String::from_utf8(buf[..len].to_vec()).unwrap()
    }

    #[test]
    fn a_panic_becomes_a_status_and_a_message() {
        let status = guard(|| panic!("boom at the boundary"));
        assert_eq!(status, AluStatus::Panic);
        assert_eq!(last_error(), "panic: boom at the boundary");
        let status = guard(|| std::panic::panic_any(7_u8));
        assert_eq!(status, AluStatus::Panic);
        assert!(last_error().contains("non-string"));
    }

    #[test]
    fn last_error_truncates_and_terminates() {
        set_error("abcdef".into());
        let mut buf = [0xffu8; 4];
        // SAFETY: `buf` is valid for 4 bytes.
        let len = unsafe { alu_last_error(buf.as_mut_ptr().cast(), buf.len()) };
        assert_eq!(len, 6);
        assert_eq!(&buf, b"abc\0");
    }
}
