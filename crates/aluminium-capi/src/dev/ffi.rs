//! The C side of dev mode, for hosts that are not Rust (Bun's). Messages are
//! JSON text that ends with a NUL; what a function returns is freed with
//! [`alu_dev_string_free`].
//!
//! Sessions and clients are numbers, and not pointers: a program hands them
//! from thread to thread, some of which outlive them. A number is never used
//! again, so one of a session that was freed is an error and nothing worse.

use super::{AppLink, DevClient, DevOptions, DevSession, Rights};
use crate::{app_ref, guard, null, set_error, AluApp, AluStatus, Failure};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::ffi::{c_char, CStr, CString};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

struct Client {
    client: DevClient,
    tell: Sender<String>,
    told: Mutex<Receiver<String>>,
}

/// What the numbers stand for.
#[derive(Default)]
struct Registry {
    last: u32,
    sessions: HashMap<u32, DevSession>,
    clients: HashMap<u32, Arc<Client>>,
}

impl Registry {
    fn next(&mut self) -> Result<u32, Failure> {
        self.last = self.last.checked_add(1).ok_or_else(|| {
            Failure(
                AluStatus::InvalidArgument,
                "too many dev sessions and clients".into(),
            )
        })?;
        Ok(self.last)
    }
}

fn registry() -> MutexGuard<'static, Registry> {
    static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(Mutex::default);
    REGISTRY.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What `id` stands for: a clone, so nothing is done under the lock, and what
/// is freed meanwhile lives until the call is over.
fn session(id: u32) -> Result<DevSession, Failure> {
    let found = registry().sessions.get(&id).cloned();
    found.ok_or_else(|| gone("session", id))
}

fn client(id: u32) -> Result<Arc<Client>, Failure> {
    let found = registry().clients.get(&id).cloned();
    found.ok_or_else(|| gone("client", id))
}

fn gone(what: &str, id: u32) -> Failure {
    Failure(
        AluStatus::InvalidArgument,
        format!("there is no dev {what} {id} (any more)"),
    )
}

/// Run `f`; a failure is 0, and [`alu_last_error`](crate::alu_last_error)
/// says why.
fn or_zero(f: impl FnOnce() -> Result<u32, Failure>) -> u32 {
    let mut out = 0;
    guard(|| {
        out = f()?;
        Ok(())
    });
    out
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
/// loadTimeoutMs, turnTimeoutMs, history, state }`, each optional. Returns the
/// number of the session, for any thread; 0 on an error, which
/// `alu_last_error` explains.
///
/// # Safety
/// `options_json` is a string that ends with a NUL.
#[no_mangle]
pub unsafe extern "C" fn alu_dev_new(options_json: *const c_char) -> u32 {
    or_zero(|| {
        // SAFETY: the caller's contract.
        let json = unsafe { text(options_json, "options_json")? };
        let options =
            DevOptions::from_json(json).map_err(|e| Failure(AluStatus::InvalidArgument, e))?;
        let session = DevSession::new(options);
        let mut registry = registry();
        let id = registry.next()?;
        registry.sessions.insert(id, session);
        Ok(id)
    })
}

/// Free a dev session, once its app is over. Its clients answer
/// `notRunning` from then on. A number that is no session's does nothing.
#[no_mangle]
pub extern "C" fn alu_dev_free(dev: u32) {
    guard(|| {
        let session = registry().sessions.remove(&dev);
        if let Some(session) = session {
            session.stopped();
        }
        Ok(())
    });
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
/// array; `*out_json` gets `{ root, entry, loadTimeoutMs }`, whose modules the host loads
/// from the session ([`alu_dev_ask`]).
///
/// # Safety
/// `app` is live; `link_json` ends with a NUL; `out_json` is valid
/// for writes.
#[no_mangle]
pub unsafe extern "C" fn alu_dev_bind(
    dev: u32,
    app: *const AluApp,
    link_json: *const c_char,
    out_json: *mut *mut c_char,
) -> AluStatus {
    guard(|| {
        let session = session(dev)?;
        // SAFETY: the caller's contract.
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
        let load = session.timeouts().0.as_millis() as u64;
        let (root, entry) = session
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
        unsafe {
            *out_json =
                give(json!({ "root": root, "entry": entry, "loadTimeoutMs": load }).to_string())
        };
        Ok(())
    })
}

/// Answer what the script asks, at once: the text of a module, what an
/// import leads to. Null on an error.
///
/// # Safety
/// `json` ends with a NUL.
#[no_mangle]
pub unsafe extern "C" fn alu_dev_ask(dev: u32, json: *const c_char) -> *mut c_char {
    or_null(|| {
        let session = session(dev)?;
        // SAFETY: the caller's contract.
        Ok(give(session.ask(unsafe { text(json, "json")? })))
    })
}

/// Take what the script says: that it started, what became of a load, an
/// error.
///
/// # Safety
/// `json` ends with a NUL.
#[no_mangle]
pub unsafe extern "C" fn alu_dev_reply(dev: u32, json: *const c_char) -> AluStatus {
    guard(|| {
        let session = session(dev)?;
        // SAFETY: the caller's contract.
        let json = unsafe { text(json, "json")? };
        session
            .reply(json)
            .map_err(|e| Failure(AluStatus::Decode, e))
    })
}

/// Say that the app ended, once its run has returned.
#[no_mangle]
pub extern "C" fn alu_dev_stopped(dev: u32) -> AluStatus {
    guard(|| {
        session(dev)?.stopped();
        Ok(())
    })
}

/// A client of the session with those of `rights` (bits: read 1, replace 2,
/// input 4) that the session allows. Returns its number, for any thread; 0 on
/// an error.
#[no_mangle]
pub extern "C" fn alu_dev_client_new(dev: u32, rights: u32) -> u32 {
    or_zero(|| {
        let client = session(dev)?.client(Rights::from_bits(rights));
        let (tell, told) = channel();
        let events = Mutex::new(tell.clone());
        client.on_event(move |event| {
            let events = events.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = events.send(json!(event).to_string());
        });
        let client = Arc::new(Client {
            client,
            tell,
            told: Mutex::new(told),
        });
        let mut registry = registry();
        let id = registry.next()?;
        registry.clients.insert(id, client);
        Ok(id)
    })
}

/// Send a request, `{ id, method, params }`, and do not wait. The answer
/// comes from [`alu_dev_client_receive`].
///
/// # Safety
/// `json` ends with a NUL.
#[no_mangle]
pub unsafe extern "C" fn alu_dev_client_send(client: u32, json: *const c_char) -> AluStatus {
    guard(|| {
        let client = self::client(client)?;
        // SAFETY: the caller's contract.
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
#[no_mangle]
pub extern "C" fn alu_dev_client_receive(client: u32, wait_ms: u32) -> *mut c_char {
    or_null(|| {
        let client = self::client(client)?;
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

/// Free a client. A number that is no client's does nothing.
#[no_mangle]
pub extern "C" fn alu_dev_client_free(client: u32) {
    guard(|| {
        // Outside the lock: it ends its listeners.
        let client = registry().clients.remove(&client);
        drop(client);
        Ok(())
    });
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
