//! # aluminium-capi
//!
//! The C ABI of [Aluminium](https://github.com/eliotlim/aluminium): the
//! tree-ops seam (`docs/BINDINGS.md`) over opaque handles and byte
//! buffers, for hosts that are not Rust: Bun through `bun:ffi`, Node
//! through an N-API adapter, or anything that can call C.
//!
//! A host creates an app ([`alu_app_new`]), installs an event callback
//! ([`alu_app_set_event_callback`]), sends op batches ([`alu_app_apply`]
//! on the UI thread, [`alu_handle_post`] from any thread) and hands the
//! main thread to a backend ([`alu_app_run`]). Batches are byte buffers in
//! one of two encodings, chosen per app:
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
//! # Threads
//!
//! An [`AluApp`] belongs to the thread that created it, which must be the
//! thread that later calls [`alu_app_run`] (on macOS, the main thread).
//! Every `alu_app_*` call from another thread fails with
//! [`AluStatus::WrongThread`]. An [`AluHandle`] is the only thread-safe
//! object: post op batches through it from a worker.
//!
//! The event callback runs on the UI thread after each batch's mutations
//! are computed. [`alu_app_apply`] called from inside it does not touch
//! the core (which is finishing a batch): the batch is posted instead, and
//! applied in the core's next drain, the one the backend's waker asks for.
//!
//! # Errors
//!
//! Every function returns an [`AluStatus`]. A failure's message is kept
//! per thread and read with [`alu_last_error`]. A Rust panic never crosses
//! the ABI: it becomes [`AluStatus::Panic`].
//!
//! The C header is generated (`include/aluminium.h`); a test regenerates
//! it with cbindgen and fails when it is stale.

#![allow(clippy::missing_safety_doc)] // each function documents its contract

pub mod platform;
pub mod schema;

use aluminium_core::tree::{wire, AppEvent, Op, OpError};
use aluminium_core::{UiCore, UiHandle};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_void};
use std::panic::{catch_unwind, AssertUnwindSafe};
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

/// A thread-safe handle that posts op batches to an app's UI thread.
pub struct AluHandle {
    handle: UiHandle,
    format: u32,
}

/// Receives each event batch, encoded in the app's format, on the UI
/// thread. `bytes` is valid only for the duration of the call.
pub type AluEventCallback =
    Option<unsafe extern "C" fn(user_data: *mut c_void, bytes: *const u8, len: usize)>;

thread_local! {
    static LAST_ERROR: RefCell<String> = const { RefCell::new(String::new()) };
    /// True while an event callback runs on this thread.
    static IN_CALLBACK: Cell<bool> = const { Cell::new(false) };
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

/// Decode an op batch in `format`.
pub fn decode_ops(format: u32, bytes: &[u8]) -> Result<Vec<Op>, String> {
    match format {
        ALU_FORMAT_WIRE => wire::decode(bytes).map_err(|e| e.to_string()),
        _ => serde_json::from_slice(bytes).map_err(|e| format!("invalid op batch JSON: {e}")),
    }
}

/// Encode an event batch in `format`.
pub fn encode_events(format: u32, events: &[AppEvent]) -> Vec<u8> {
    match format {
        ALU_FORMAT_WIRE => wire::encode(events).expect("events encode"),
        _ => serde_json::to_vec(events).expect("events serialise"),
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
        let app = Box::new(AluApp {
            core: UiCore::new(aluminium_core::App::new()),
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
        drop(unsafe { Box::from_raw(app) });
        Ok(())
    })
}

/// Deliver every event batch to `callback(user_data, bytes, len)`, on the
/// UI thread, encoded in the app's format (null removes the callback).
/// Without a callback, events are dropped.
///
/// # Safety
/// `app` is a live app pointer. `callback` and `user_data` stay valid
/// while the app lives.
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
        match callback {
            None => app.core.set_app_event_sink(|_| {}),
            Some(callback) => app.core.set_app_event_sink(move |events| {
                let bytes = encode_events(format, &events);
                let previous = IN_CALLBACK.with(|c| c.replace(true));
                // SAFETY: the caller's contract for `callback`.
                unsafe { callback(user_data, bytes.as_ptr(), bytes.len()) };
                IN_CALLBACK.with(|c| c.set(previous));
            }),
        }
        Ok(())
    })
}

/// Apply an op batch on the UI thread. Before [`alu_app_run`], the ops
/// shape the first batch the backend shows. Inside the event callback the
/// batch is posted instead (see the crate docs) and its failure, if any,
/// arrives as a `Rejected` event.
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
        if IN_CALLBACK.with(Cell::get) {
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
        let json = serde_json::to_string(&app.core.capabilities()).expect("serialise");
        let bytes = json.as_bytes();
        if !buf.is_null() && cap > 0 {
            let n = bytes.len().min(cap - 1);
            // SAFETY: `buf` is valid for `cap > n` bytes.
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf.cast::<u8>(), n);
                *buf.add(n) = 0;
            }
        }
        // SAFETY: checked non-null.
        unsafe { *out_len = bytes.len() };
        Ok(())
    })
}

/// A thread-safe handle to `app`, for posting from other threads. Free it
/// with [`alu_handle_free`]; it may outlive the app (posts then fail with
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

/// Run the app on a backend ([`ALU_BACKEND_PLATFORM`] or
/// [`ALU_BACKEND_HEADLESS`]) until it quits. Takes the app: the pointer is
/// freed, whatever the result. Blocks the calling thread, which must be
/// the app's own (on macOS, the main thread).
///
/// # Safety
/// `app` is a live app pointer, not used again.
#[no_mangle]
pub unsafe extern "C" fn alu_app_run(app: *mut AluApp, backend: u32) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract; the thread is checked first.
        unsafe { app_ref(app)? };
        let app = unsafe { Box::from_raw(app) };
        let result = match backend {
            ALU_BACKEND_PLATFORM => platform::run(app.core),
            ALU_BACKEND_HEADLESS => platform::run_headless(app.core),
            other => {
                return Err(Failure(
                    AluStatus::InvalidArgument,
                    format!("unknown backend {other}"),
                ))
            }
        };
        result.map_err(|e| Failure(AluStatus::Backend, e.to_string()))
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
