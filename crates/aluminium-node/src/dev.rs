//! Dev mode for Node (`aluminium_capi::dev`): the session, its app and its
//! clients, by number, on every thread of the process.

use super::{failure, guard, registry, send, APPS};
use aluminium_capi::dev::{AppLink, DevClient, DevOptions, DevSession, Rights};
use napi::bindgen_prelude::Unknown;
use napi::threadsafe_function::{ThreadsafeFunction, ThreadsafeFunctionCallMode};
use napi::{Result, Status};
use napi_derive::napi;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

/// Gets a client's answers and events. Weak: it does not keep the event loop
/// of its thread alive.
type Receiver = ThreadsafeFunction<String, Unknown<'static>, String, Status, false, true>;

#[derive(Default)]
struct Sessions {
    sessions: HashMap<u32, DevSession>,
    clients: HashMap<u32, (Arc<DevClient>, Arc<Receiver>)>,
}

fn sessions() -> MutexGuard<'static, Sessions> {
    static SESSIONS: OnceLock<Mutex<Sessions>> = OnceLock::new();
    let sessions = SESSIONS.get_or_init(Default::default);
    sessions.lock().unwrap_or_else(PoisonError::into_inner)
}

static NEXT: AtomicU32 = AtomicU32::new(1);

fn session(dev: u32) -> Result<DevSession> {
    let found = sessions().sessions.get(&dev).cloned();
    found.ok_or_else(|| failure(format!("aluminium: no dev session {dev}")))
}

/// Turn dev mode on for one app: `options` is JSON, see
/// `aluminium_capi::dev::DevOptions::from_json`. Returns its number.
#[napi]
pub fn dev_new(options: String) -> Result<u32> {
    guard(|| {
        let options = DevOptions::from_json(&options).map_err(failure)?;
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        sessions().sessions.insert(id, DevSession::new(options));
        Ok(id)
    })
}

/// Free a session, once its app is over. Unknown numbers do nothing.
#[napi]
pub fn dev_free(dev: u32) -> Result<()> {
    guard(|| {
        let session = sessions().sessions.remove(&dev);
        if let Some(session) = session {
            session.stopped();
        }
        Ok(())
    })
}

#[derive(serde::Deserialize)]
struct Link {
    entry: PathBuf,
    host: String,
    headless: bool,
}

/// Give `app` to the session, before it is run; on the app's thread. Its
/// messages to the script go to the app's listener. Returns `{ root, entry,
/// loadTimeoutMs }` as JSON.
#[napi]
pub fn dev_bind(dev: u32, app: u32, link: String) -> Result<String> {
    guard(|| {
        let link: Link = serde_json::from_str(&link).map_err(|e| failure(e.to_string()))?;
        let core = APPS.with(|apps| apps.borrow().get(&app).map(|core| core.handle()));
        let core =
            core.ok_or_else(|| failure(format!("aluminium: no app {app} on this thread")))?;
        let quit = core.clone();
        let session = session(dev)?;
        let load = session.timeouts().0.as_millis() as u64;
        let (root, entry) = session
            .bind(AppLink {
                host: link.host,
                headless: link.headless,
                entry: link.entry,
                send: Box::new(move |message| {
                    let runs = registry().get(&app).is_some_and(|e| e.listener.is_some());
                    if runs {
                        send(app, format!("{{\"dev\":{message}}}"));
                    }
                    runs
                }),
                quit: Box::new(move || {
                    let _ = quit.run_on_ui(aluminium_core::runtime::quit);
                }),
                settled: (!link.headless).then(|| {
                    Box::new(move |done| core.run_on_ui(done).is_ok())
                        as Box<aluminium_capi::dev::Settled>
                }),
            })
            .map_err(|e| failure(format!("aluminium: {e}")))?;
        Ok(serde_json::json!({ "root": root, "entry": entry, "loadTimeoutMs": load }).to_string())
    })
}

/// Answer what the script asks (JSON), at once. From any thread.
#[napi]
pub fn dev_ask(dev: u32, question: String) -> Result<String> {
    guard(|| Ok(session(dev)?.ask(&question)))
}

/// Take what the script says (JSON). From any thread.
#[napi]
pub fn dev_reply(dev: u32, reply: String) -> Result<()> {
    guard(|| session(dev)?.reply(&reply).map_err(failure))
}

/// The app ended.
#[napi]
pub fn dev_stopped(dev: u32) -> Result<()> {
    guard(|| {
        session(dev)?.stopped();
        Ok(())
    })
}

/// A client with those of `rights` (bits: read 1, replace 2, input 4) that
/// the session allows. Its answers and events, as JSON, go to `receive` on
/// the calling thread's event loop. Returns its number.
#[napi]
pub fn dev_client(dev: u32, rights: u32, receive: Receiver) -> Result<u32> {
    guard(|| {
        let client = session(dev)?.client(Rights::from_bits(rights));
        let receive = Arc::new(receive);
        let events = receive.clone();
        client.on_event(move |event| tell(&events, serde_json::json!(event).to_string()));
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        sessions().clients.insert(id, (Arc::new(client), receive));
        Ok(id)
    })
}

fn tell(receive: &Receiver, message: String) {
    // A thread that has gone away has nobody left to tell.
    let _ = receive.call(message, ThreadsafeFunctionCallMode::NonBlocking);
}

/// Send a request, `{ id, method, params }`, as JSON.
#[napi]
pub fn dev_client_send(client: u32, message: String) -> Result<()> {
    guard(|| {
        let found = sessions().clients.get(&client).cloned();
        let (client, receive) =
            found.ok_or_else(|| failure(format!("aluminium: no dev client {client}")))?;
        client.start_json(&message, Box::new(move |answer| tell(&receive, answer)));
        Ok(())
    })
}

/// Free a client. Unknown numbers do nothing.
#[napi]
pub fn dev_client_free(client: u32) -> Result<()> {
    guard(|| {
        // Outside the lock: it ends its listeners.
        let client = sessions().clients.remove(&client);
        drop(client);
        Ok(())
    })
}
