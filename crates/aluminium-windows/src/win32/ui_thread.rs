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
//! The message carries only a job's number: the job waits in [`JOBS`],
//! which the process owns, and the UI thread runs the job of that number
//! that was meant for it, and nothing for any other message. A message's
//! arguments are never taken for a pointer: anybody may send it.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetWindowThreadProcessId, RegisterWindowMessageW, SendMessageTimeoutW, GA_ROOT,
    SMTO_NORMAL, WM_NULL,
};

use super::state::Shared;

/// How long a call from another thread waits for the UI thread.
pub(super) const UI_THREAD_WAIT: Duration = Duration::from_secs(5);

/// A session, as a value any thread may hold: its UI thread and its
/// number there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct SessionRef {
    token: u64,
}

thread_local! {
    /// The sessions of this thread that accessibility objects refer to.
    static SESSIONS: RefCell<Vec<(u64, Weak<Shared>)>> = const { RefCell::new(Vec::new()) };
}

/// `shared` as a [`SessionRef`] (on the UI thread).
pub(super) fn session_ref(shared: &Rc<Shared>) -> SessionRef {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    SESSIONS.with(|sessions| {
        let mut sessions = sessions.borrow_mut();
        sessions.retain(|(_, s)| s.strong_count() > 0);
        if let Some((token, _)) = sessions
            .iter()
            .find(|(_, s)| std::ptr::eq(s.as_ptr(), Rc::as_ptr(shared)))
        {
            return SessionRef { token: *token };
        }
        let token = NEXT.fetch_add(1, Ordering::Relaxed);
        sessions.push((token, Rc::downgrade(shared)));
        SessionRef { token }
    })
}

/// The session `session` refers to, on its UI thread.
fn session(session: SessionRef) -> Option<Rc<Shared>> {
    SESSIONS.with(|sessions| {
        sessions
            .borrow()
            .iter()
            .find(|(token, _)| *token == session.token)
            .and_then(|(_, s)| s.upgrade())
    })
}

/// The message that runs a job on the UI thread (`WPARAM`: its number in
/// [`JOBS`]).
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

/// A job sent to the UI thread. The sender takes it back if it gives up
/// waiting, so a late delivery runs nothing; it runs under the lock, so
/// once the sender holds the lock the job has run or never will.
type Job = Mutex<Option<Box<dyn FnOnce() + Send>>>;

/// The jobs waiting for a UI thread: their number, the thread meant to run
/// them, and the job.
static JOBS: Mutex<Vec<(u64, u32, Arc<Job>)>> = Mutex::new(Vec::new());

fn jobs() -> std::sync::MutexGuard<'static, Vec<(u64, u32, Arc<Job>)>> {
    JOBS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Take job `number` out of [`JOBS`], if it is there for `thread`.
fn take_job(number: u64, thread: u32) -> Option<Arc<Job>> {
    let mut jobs = jobs();
    let at = jobs
        .iter()
        .position(|(n, t, _)| *n == number && *t == thread)?;
    Some(jobs.swap_remove(at).2)
}

/// Run [`run_message`]'s job (from the top-level window's procedure). A
/// message that was not sent from another thread, or whose number names no
/// job waiting for this thread, runs nothing and gets 0.
pub(super) fn run(wparam: WPARAM) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{InSendMessageEx, ISMEX_SEND};
    // SAFETY: plain queries about this thread and the message it handles.
    let (sent, thread) = unsafe {
        (
            InSendMessageEx(None) & ISMEX_SEND != 0,
            GetCurrentThreadId(),
        )
    };
    let Some(job) = take_job(wparam.0 as u64, thread).filter(|_| sent) else {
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
pub(super) fn on_ui<T: Send + 'static>(
    session_ref: SessionRef,
    hwnd: HWND,
    work: impl FnOnce(&Rc<Shared>) -> T + Send + 'static,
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
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    jobs().push((number, owner, job.clone()));
    let mut answer = 0usize;
    // SAFETY: plain numbers in, a number out.
    let delivered = unsafe {
        SendMessageTimeoutW(
            root,
            run_message(),
            WPARAM(number as usize),
            LPARAM(0),
            SMTO_NORMAL,
            UI_THREAD_WAIT.as_millis() as u32,
            Some(&mut answer),
        )
    };
    // Not delivered, or timed out: it waits no more.
    let _ = take_job(number, owner);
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
