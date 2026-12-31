//! Running an accessibility object's work on its window's thread.
//!
//! The session's state (`Rc`, `RefCell`) belongs to the UI thread. The
//! accessibility objects (`uia_provider.rs`, `uia_choice.rs`,
//! `surface_acc.rs`) are not agile, so in a single-threaded apartment COM
//! brings every call to that thread. A host thread that joined the
//! multithreaded apartment gets no such help: COM calls the objects on any
//! thread of the apartment. So the objects hold plain data only (the
//! window, a [`SessionRef`]) and do each call's work through [`on_ui`]:
//! inline on the UI thread, otherwise sent to the window's top-level
//! window ([`run_message`], `procs.rs`) and waited for, at most
//! [`UI_THREAD_WAIT`]. A window that is gone, a session that ended or a
//! UI thread that does not answer in time give `None`, which the objects
//! report as an element no longer available.
//!
//! The message carries only a job's number and the sending thread: the job
//! waits in [`JOBS`], which the process owns, under a [`Ticket`]. The UI
//! thread runs a job only for a delivery its ticket [`accepts`]: sent (not
//! posted) from the thread that registered it, a thread of this process,
//! to the window it was registered for, on the thread meant to run it.
//! Anything else runs nothing and leaves the job where it is, for the real
//! delivery. A message's arguments are never taken for a pointer: anybody
//! may send it.

use std::any::Any;
use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use super::state::Shared;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetWindowThreadProcessId, RegisterWindowMessageW, SendMessageTimeoutW, GA_ROOT,
    SMTO_NORMAL, WM_NULL,
};

/// How long a call from another thread waits for the UI thread.
pub(super) const UI_THREAD_WAIT: Duration = Duration::from_secs(5);

/// A session, as a value any thread may hold: its UI thread and its
/// number there.
/// `S`: what of the session the objects work with, the shell's `Shared` or
/// the content.
pub(super) struct SessionRef<S = Shared> {
    token: u64,
    of: PhantomData<fn() -> S>,
}

impl<S> Clone for SessionRef<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S> Copy for SessionRef<S> {}

thread_local! {
    /// The sessions of this thread that accessibility objects refer to.
    static SESSIONS: RefCell<Vec<(u64, Weak<dyn Any>)>> = const { RefCell::new(Vec::new()) };
}

/// `shared` as a [`SessionRef`] (on the UI thread).
pub(super) fn session_ref<S: 'static>(shared: &Rc<S>) -> SessionRef<S> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    SESSIONS.with(|sessions| {
        let mut sessions = sessions.borrow_mut();
        sessions.retain(|(_, s)| s.strong_count() > 0);
        if let Some((token, _)) = sessions
            .iter()
            .find(|(_, s)| std::ptr::addr_eq(s.as_ptr(), Rc::as_ptr(shared)))
        {
            return SessionRef {
                token: *token,
                of: PhantomData,
            };
        }
        let token = NEXT.fetch_add(1, Ordering::Relaxed);
        let session: Rc<dyn Any> = shared.clone();
        sessions.push((token, Rc::downgrade(&session)));
        SessionRef {
            token,
            of: PhantomData,
        }
    })
}

/// The session `session` refers to, on its UI thread.
fn session<S: 'static>(session: SessionRef<S>) -> Option<Rc<S>> {
    SESSIONS.with(|sessions| {
        sessions
            .borrow()
            .iter()
            .find(|(token, _)| *token == session.token)
            .and_then(|(_, s)| s.upgrade()?.downcast().ok())
    })
}

/// The message that runs a job on the UI thread (`WPARAM`: its number in
/// [`JOBS`]; `LPARAM`: the sending thread).
pub(super) fn run_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| {
        // SAFETY: a static NUL-terminated name.
        let id = unsafe { RegisterWindowMessageW(windows::core::w!("Aluminium.RunOnUiThread")) };
        if id == 0 {
            WM_NULL
        } else {
            id
        }
    })
}

/// What a private message sent from another thread of this process must
/// match: a [`Ticket`] names the request, the window it goes to, the thread
/// that runs it and the thread that sends it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Ticket {
    /// Not guessable from outside: see [`fresh_number`].
    pub(super) number: u64,
    /// The window the message must arrive at.
    pub(super) window: isize,
    /// The thread that handles it.
    pub(super) receiver: u32,
    /// The thread that sends it.
    pub(super) sender: u32,
}

/// How the message being handled arrived, as far as Windows tells.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Delivery {
    /// The number it carries (`WPARAM`).
    pub(super) number: u64,
    /// Sent (not posted) from another thread: `InSendMessageEx` with
    /// `ISMEX_SEND`.
    pub(super) sent_from_another_thread: bool,
    /// The window it arrived at.
    pub(super) window: isize,
    /// The thread handling it.
    pub(super) receiver: u32,
    /// The thread it says sent it (`LPARAM`). Windows does not tell who
    /// sent a message, so this is the sender's word; it must be the
    /// ticket's sender, and a thread of this process.
    pub(super) sender: u32,
    /// The process of that thread, if it is a thread at all.
    pub(super) sender_process: Option<u32>,
}

impl Delivery {
    /// The message being handled at `window`, carrying `wparam` and
    /// `lparam`.
    pub(super) fn current(window: HWND, wparam: WPARAM, lparam: LPARAM) -> Delivery {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            GetProcessIdOfThread, OpenThread, THREAD_QUERY_LIMITED_INFORMATION,
        };
        use windows::Win32::UI::WindowsAndMessaging::{InSendMessageEx, ISMEX_SEND};
        let sender = lparam.0 as u32;
        // SAFETY: plain queries; a thread handle opened here is closed here.
        let (sent, receiver, sender_process) = unsafe {
            let sent = InSendMessageEx(None) & ISMEX_SEND != 0;
            let process = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, sender)
                .ok()
                .map(|thread| {
                    let process = GetProcessIdOfThread(thread);
                    let _ = CloseHandle(thread);
                    process
                })
                .filter(|&p| p != 0);
            (sent, GetCurrentThreadId(), process)
        };
        Delivery {
            number: wparam.0 as u64,
            sent_from_another_thread: sent,
            window: window.0 as isize,
            receiver,
            sender,
            sender_process,
        }
    }
}

/// Whether `delivery` is the one `ticket` waits for: its number, sent from
/// another thread, the ticket's sender, which is a thread of process
/// `own_process`, to the ticket's window on the ticket's thread.
pub(super) fn accepts(ticket: &Ticket, delivery: &Delivery, own_process: u32) -> bool {
    delivery.number == ticket.number
        && delivery.sent_from_another_thread
        && delivery.sender == ticket.sender
        && delivery.sender_process == Some(own_process)
        && delivery.window == ticket.window
        && delivery.receiver == ticket.receiver
}

/// This process's id.
pub(super) fn own_process() -> u32 {
    // SAFETY: a plain query.
    unsafe { windows::Win32::System::Threading::GetCurrentProcessId() }
}

/// A request's number: never 0, and not guessable from another process
/// (a counter, hashed with the process's random keys).
pub(super) fn fresh_number() -> u64 {
    use std::hash::BuildHasher;
    static NEXT: AtomicU64 = AtomicU64::new(1);
    static KEYS: OnceLock<std::collections::hash_map::RandomState> = OnceLock::new();
    let keys = KEYS.get_or_init(std::collections::hash_map::RandomState::new);
    keys.hash_one(NEXT.fetch_add(1, Ordering::Relaxed)).max(1)
}

#[cfg(test)]
/// Tests: how many private-message deliveries were turned away.
pub(super) static TURNED_AWAY: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Tests: count a delivery turned away.
pub(super) fn turned_away() {
    #[cfg(test)]
    TURNED_AWAY.fetch_add(1, Ordering::SeqCst);
}

#[cfg(test)]
type BeforeSend = Box<dyn FnOnce(Ticket) + Send>;

#[cfg(test)]
/// Tests: run on the sending thread once a job is registered, before it
/// is sent.
pub(super) static BEFORE_SEND: Mutex<Option<BeforeSend>> = Mutex::new(None);

/// A job sent to the UI thread. The sender takes it back if it gives up
/// waiting, so a late delivery runs nothing; it runs under the lock, so
/// once the sender holds the lock the job has run or never will.
type Job = Mutex<Option<Box<dyn FnOnce() + Send>>>;

/// The jobs waiting for a UI thread, each under its ticket.
static JOBS: Mutex<Vec<(Ticket, Arc<Job>)>> = Mutex::new(Vec::new());

fn jobs() -> std::sync::MutexGuard<'static, Vec<(Ticket, Arc<Job>)>> {
    JOBS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Take the job of `ticket` back out of [`JOBS`] (its sender, done
/// waiting).
fn withdraw(ticket: &Ticket) -> Option<Arc<Job>> {
    let mut jobs = jobs();
    let at = jobs.iter().position(|(t, _)| t == ticket)?;
    Some(jobs.swap_remove(at).1)
}

/// Run [`run_message`]'s job (from the procedure of `window`). Only a
/// delivery a waiting job's ticket [`accepts`] takes that job out and runs
/// it; any other runs nothing, gets 0 and leaves every job in place.
pub(super) fn run(window: HWND, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let delivery = Delivery::current(window, wparam, lparam);
    let own = own_process();
    let job = {
        let mut jobs = jobs();
        jobs.iter()
            .position(|(ticket, _)| accepts(ticket, &delivery, own))
            .map(|at| jobs.swap_remove(at).1)
    };
    let Some(job) = job else {
        turned_away();
        return LRESULT(0);
    };
    let mut slot = job.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(work) = slot.take() {
        work();
    }
    LRESULT(1)
}

/// Run `work` with `session`'s state on the thread of `hwnd` (one of the
/// session's windows); `None` if the window, the session or the thread
/// is not there for it.
pub(super) fn on_ui<S: 'static, T: Send + 'static>(
    session_ref: SessionRef<S>,
    hwnd: HWND,
    work: impl FnOnce(&Rc<S>) -> T + Send + 'static,
) -> Option<T> {
    // SAFETY: plain queries; a stale handle gives thread 0.
    let (owner, current) = unsafe { (GetWindowThreadProcessId(hwnd, None), GetCurrentThreadId()) };
    if owner == 0 {
        return None;
    }
    if owner == current {
        return session(session_ref).map(|shared| work(&shared));
    }
    let result: Arc<Mutex<Option<T>>> = Arc::new(Mutex::new(None));
    let out = result.clone();
    let job: Arc<Job> = Arc::new(Mutex::new(Some(Box::new(move || {
        let value = session(session_ref).map(|shared| work(&shared));
        *out.lock().unwrap_or_else(|e| e.into_inner()) = value;
    }))));
    // SAFETY: plain query.
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    let ticket = Ticket {
        number: fresh_number(),
        window: root.0 as isize,
        receiver: owner,
        sender: current,
    };
    jobs().push((ticket, job.clone()));
    #[cfg(test)]
    if let Some(before) = BEFORE_SEND.lock().unwrap_or_else(|e| e.into_inner()).take() {
        before(ticket);
    }
    let mut answer = 0usize;
    // SAFETY: plain numbers in, a number out.
    let delivered = unsafe {
        SendMessageTimeoutW(
            root,
            run_message(),
            WPARAM(ticket.number as usize),
            LPARAM(current as isize),
            SMTO_NORMAL,
            UI_THREAD_WAIT.as_millis() as u32,
            Some(&mut answer),
        )
    };
    // Not delivered, or timed out: it waits no more.
    let _ = withdraw(&ticket);
    // Whatever happened, the job does not run after this.
    let not_run = job
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .is_some();
    if delivered.0 == 0 || not_run {
        eprintln!(
            "aluminium-windows: an accessibility call from another thread got no answer \
             from the UI thread"
        );
        return None;
    }
    let value = result.lock().unwrap_or_else(|e| e.into_inner()).take();
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: u32 = 100;

    fn ticket() -> Ticket {
        Ticket {
            number: 0x5eed,
            window: 0x40,
            receiver: 7,
            sender: 9,
        }
    }

    fn delivery() -> Delivery {
        Delivery {
            number: 0x5eed,
            sent_from_another_thread: true,
            window: 0x40,
            receiver: 7,
            sender: 9,
            sender_process: Some(OWN),
        }
    }

    /// Round 2 of #127's review: a private message is taken only as it was
    /// registered. Each way it may differ is turned away, among them a send
    /// from another process, which the Windows runner cannot make: Windows
    /// does not tell who sent a message, so the sender's thread is the one
    /// the message names, which must be the registered one and a thread of
    /// this process (and the number is not guessable from outside).
    #[test]
    fn a_private_message_is_taken_only_as_it_was_registered() {
        assert!(accepts(&ticket(), &delivery(), OWN));
        type Change = fn(&mut Delivery);
        let ways: [(&str, Change); 7] = [
            ("another number", |d| d.number += 1),
            ("posted, or sent from the same thread", |d| {
                d.sent_from_another_thread = false
            }),
            ("another window", |d| d.window += 1),
            ("handled on another thread", |d| d.receiver += 1),
            ("from another thread", |d| d.sender += 1),
            ("from a thread of another process", |d| {
                d.sender_process = Some(OWN + 1)
            }),
            ("naming no thread", |d| d.sender_process = None),
        ];
        for (way, change) in ways {
            let mut d = delivery();
            change(&mut d);
            assert!(!accepts(&ticket(), &d, OWN), "{way}");
        }
    }

    /// The numbers are never 0 and do not repeat.
    #[test]
    fn fresh_numbers_differ() {
        let numbers: std::collections::HashSet<u64> = (0..1000).map(|_| fresh_number()).collect();
        assert_eq!(numbers.len(), 1000);
        assert!(!numbers.contains(&0));
    }
}
