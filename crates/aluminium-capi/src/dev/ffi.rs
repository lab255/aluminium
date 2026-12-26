//! The C side of dev mode, for hosts that are not Rust (Bun's). Messages are
//! JSON text that ends with a NUL; what a function returns is freed with
//! [`alu_dev_string_free`].

use super::{AppLink, DevClient, DevOptions, DevSession, Rights};
use crate::{app_ref, guard, null, set_error, AluApp, AluStatus, Failure};
use serde::Deserialize;
use serde_json::json;
use std::ffi::{c_char, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// An app's dev mode: [`alu_dev_new`], [`alu_dev_free`]. Any thread.
pub struct AluDev {
    session: DevSession,
}

/// Who drives a dev session: [`alu_dev_client_new`],
/// [`alu_dev_client_free`]. Any thread, one at a time.
pub struct AluDevClient {
    client: DevClient,
    tell: Sender<String>,
    told: Mutex<Receiver<String>>,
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

/// Hand a string over. JSON escapes a NUL, so there is none in it.
fn give(text: String) -> *mut c_char {
    CString::new(text).unwrap_or_default().into_raw()
}

/// Run `f`; a failure is null, and [`alu_last_error`](crate::alu_last_error)
/// says why.
fn or_null<T>(f: impl FnOnce() -> Result<*mut T, Failure>) -> *mut T {
    let mut out = std::ptr::null_mut();
    guard(|| {
        out = f()?;
        Ok(())
    });
    out
}

/// Turn dev mode on for one app: its own code can be replaced while it runs
/// (docs/BINDINGS.md, "Dev mode"). `options_json` is `{ rights, root, pinned,
/// loadTimeoutMs, turnTimeoutMs, history }`, each optional. Null on an error,
/// which `alu_last_error` explains.
///
/// # Safety
/// `options_json` is a string that ends with a NUL.
#[no_mangle]
pub unsafe extern "C" fn alu_dev_new(options_json: *const c_char) -> *mut AluDev {
    or_null(|| {
        // SAFETY: the caller's contract.
        let json = unsafe { text(options_json, "options_json")? };
        let options =
            DevOptions::from_json(json).map_err(|e| Failure(AluStatus::InvalidArgument, e))?;
        Ok(Box::into_raw(Box::new(AluDev {
            session: DevSession::new(options),
        })))
    })
}

/// Free a dev session, once its app is over. Its clients answer
/// `notRunning` from then on. Null does nothing.
///
/// # Safety
/// `dev` is null or from [`alu_dev_new`], not used again.
#[no_mangle]
pub unsafe extern "C" fn alu_dev_free(dev: *mut AluDev) {
    if !dev.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: the caller's contract.
            let dev = unsafe { Box::from_raw(dev) };
            dev.session.stopped();
        }));
    }
}

#[derive(Deserialize)]
struct Link {
    entry: PathBuf,
    host: String,
    #[serde(default)]
    headless: bool,
}

/// Give `app` to the session, before it is run. `link_json` is `{ entry,
/// host, headless }`. The session's messages to the script come through the
/// app's event callback, as the object `{ "dev": … }` where a batch is an
/// array; `*out_json` gets `{ root, entry }`, whose modules the host loads
/// from the session ([`alu_dev_ask`]).
///
/// # Safety
/// `dev` and `app` are live; `link_json` ends with a NUL; `out_json` is valid
/// for writes.
#[no_mangle]
pub unsafe extern "C" fn alu_dev_bind(
    dev: *const AluDev,
    app: *const AluApp,
    link_json: *const c_char,
    out_json: *mut *mut c_char,
) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract.
        let dev = unsafe { dev.as_ref() }.ok_or_else(|| null("dev"))?;
        let app = unsafe { app_ref(app)? };
        let json = unsafe { text(link_json, "link_json")? };
        if out_json.is_null() {
            return Err(null("out_json"));
        }
        let invalid = |e: String| Failure(AluStatus::InvalidArgument, e);
        let link: Link =
            serde_json::from_str(json).map_err(|e| invalid(format!("link_json: {e}")))?;
        let id = app.id;
        let [send, quit, settled] = [(); 3].map(|()| app.core.handle());
        let (root, entry) = dev
            .session
            .bind(AppLink {
                host: link.host,
                headless: link.headless,
                entry: link.entry,
                send: Box::new(move |message| {
                    let message = format!("{{\"dev\":{message}}}");
                    send.run_on_ui(move || crate::deliver_message(id, message.as_bytes()))
                        .is_ok()
                }),
                quit: Box::new(move || {
                    let _ = quit.run_on_ui(aluminium_core::runtime::quit);
                }),
                settled: (!link.headless).then(|| {
                    Box::new(move |done| settled.run_on_ui(done).is_ok())
                        as Box<super::script::Settled>
                }),
            })
            .map_err(invalid)?;
        // SAFETY: checked non-null.
        unsafe { *out_json = give(json!({ "root": root, "entry": entry }).to_string()) };
        Ok(())
    })
}

/// Answer what the script asks, at once: the text of a module, what an
/// import leads to. Null on an error.
///
/// # Safety
/// `dev` is live; `json` ends with a NUL.
#[no_mangle]
pub unsafe extern "C" fn alu_dev_ask(dev: *const AluDev, json: *const c_char) -> *mut c_char {
    or_null(|| {
        // SAFETY: the caller's contract.
        let dev = unsafe { dev.as_ref() }.ok_or_else(|| null("dev"))?;
        Ok(give(dev.session.ask(unsafe { text(json, "json")? })))
    })
}

/// Take what the script says: that it started, what became of a load, an
/// error.
///
/// # Safety
/// `dev` is live; `json` ends with a NUL.
#[no_mangle]
pub unsafe extern "C" fn alu_dev_reply(dev: *const AluDev, json: *const c_char) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract.
        let dev = unsafe { dev.as_ref() }.ok_or_else(|| null("dev"))?;
        let json = unsafe { text(json, "json")? };
        dev.session
            .reply(json)
            .map_err(|e| Failure(AluStatus::Decode, e))
    })
}

/// Say that the app ended, once its run has returned.
///
/// # Safety
/// `dev` is live.
#[no_mangle]
pub unsafe extern "C" fn alu_dev_stopped(dev: *const AluDev) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract.
        let dev = unsafe { dev.as_ref() }.ok_or_else(|| null("dev"))?;
        dev.session.stopped();
        Ok(())
    })
}

/// A client of the session with those of `rights` (bits: read 1, replace 2,
/// input 4) that the session allows. Null on an error.
///
/// # Safety
/// `dev` is live.
#[no_mangle]
pub unsafe extern "C" fn alu_dev_client_new(dev: *const AluDev, rights: u32) -> *mut AluDevClient {
    or_null(|| {
        // SAFETY: the caller's contract.
        let dev = unsafe { dev.as_ref() }.ok_or_else(|| null("dev"))?;
        let client = dev.session.client(Rights::from_bits(rights));
        let (tell, told) = channel();
        let events = Mutex::new(tell.clone());
        client.on_event(move |event| {
            let events = events.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = events.send(json!(event).to_string());
        });
        Ok(Box::into_raw(Box::new(AluDevClient {
            client,
            tell,
            told: Mutex::new(told),
        })))
    })
}

/// Send a request, `{ id, method, params }`, and do not wait. The answer
/// comes from [`alu_dev_client_receive`].
///
/// # Safety
/// `client` is live; `json` ends with a NUL.
#[no_mangle]
pub unsafe extern "C" fn alu_dev_client_send(
    client: *const AluDevClient,
    json: *const c_char,
) -> AluStatus {
    guard(|| {
        // SAFETY: the caller's contract.
        let client = unsafe { client.as_ref() }.ok_or_else(|| null("client"))?;
        let json = unsafe { text(json, "json")? };
        let tell = client.tell.clone();
        client.client.start_json(
            json,
            Box::new(move |answer| {
                let _ = tell.send(answer);
            }),
        );
        Ok(())
    })
}

/// The next answer, `{ id, result }` or `{ id, error }`, or event, `{ event,
/// data }`; it waits up to `wait_ms` milliseconds for one. Null if there is
/// none.
///
/// # Safety
/// `client` is live.
#[no_mangle]
pub unsafe extern "C" fn alu_dev_client_receive(
    client: *const AluDevClient,
    wait_ms: u32,
) -> *mut c_char {
    or_null(|| {
        // SAFETY: the caller's contract.
        let client = unsafe { client.as_ref() }.ok_or_else(|| null("client"))?;
        let told = client.told.lock().unwrap_or_else(PoisonError::into_inner);
        let message = match wait_ms {
            0 => told.try_recv().ok(),
            ms => told.recv_timeout(Duration::from_millis(ms.into())).ok(),
        };
        if message.is_none() {
            set_error(String::new());
        }
        Ok(message.map_or(std::ptr::null_mut(), give))
    })
}

/// Free a client. Null does nothing.
///
/// # Safety
/// `client` is null or from [`alu_dev_client_new`], not used again.
#[no_mangle]
pub unsafe extern "C" fn alu_dev_client_free(client: *mut AluDevClient) {
    if !client.is_null() {
        // SAFETY: the caller's contract.
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(client) })));
    }
}

/// Free a string that one of these functions returned. Null does nothing.
///
/// # Safety
/// `text` is null or from one of these functions, not used again.
#[no_mangle]
pub unsafe extern "C" fn alu_dev_string_free(text: *mut c_char) {
    if !text.is_null() {
        // SAFETY: the caller's contract.
        drop(unsafe { CString::from_raw(text) });
    }
}
