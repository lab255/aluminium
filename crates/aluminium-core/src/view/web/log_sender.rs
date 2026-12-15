//! [`LogSender`]: appending to a [`LogView`](super::LogView) from any
//! thread (wave 5, Phase B1, for Appliance's console, build and PTY
//! output).
//!
//! A log's senders share one inbox, an `Arc<Mutex<..>>` of text not yet
//! delivered. The first append into an empty inbox posts one drain to the
//! UI thread through the [`UiHandle`] (the same queue and waker a
//! [`SignalSetter`](crate::SignalSetter) uses); appends that arrive before
//! that drain runs only add to the inbox. The drain takes everything and
//! appends it through the log's [`LogHandle`](super::LogHandle) in one
//! `AppendText`, so a worker that writes a line at a time costs the UI one
//! append per wake, not one per line.
//!
//! The drain finds the log by id in a registry on the UI thread, which
//! holds it weakly: a sender never keeps a log alive. The log lives while
//! a `LogHandle` clone or a built [`LogView`](super::LogView) (its scope)
//! holds it; when it goes, its inbox is emptied and closed, and senders do
//! nothing from then on.

use super::{trim_to_lines, LogHandle, LogState};
use crate::runtime::UiHandle;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::ThreadId;

/// Text the senders have appended and the UI thread has not yet taken.
#[derive(Default)]
struct Pending {
    /// A `clear` came first: empty the log before appending `text`.
    clear: bool,
    text: String,
    /// LFs in `text`, to trim it to the cap without rescanning it on
    /// every append.
    newlines: usize,
    /// A drain is posted and has not taken the text yet.
    scheduled: bool,
}

/// Shared by a log and its senders.
pub(super) struct Inbox {
    id: u64,
    pending: Mutex<Pending>,
    /// The log still exists. Cleared, and `pending` emptied, when it goes.
    alive: AtomicBool,
    /// The log's line cap (0: none), so a flood the UI has not drained yet
    /// is held to what the log would keep.
    cap: AtomicU32,
    /// The UI thread, which owns the log; a drain run anywhere else is
    /// dropped.
    thread: ThreadId,
}

impl Inbox {
    fn lock(&self) -> MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The log's line cap changed (a view was built).
    pub(super) fn set_cap(&self, cap: u32) {
        self.cap.store(cap, Ordering::Release);
    }

    /// Forget text not yet delivered (a clear on the UI thread).
    pub(super) fn discard(&self) {
        let mut pending = self.lock();
        pending.clear = false;
        pending.text = String::new();
        pending.newlines = 0;
    }

    /// The log is gone: drop what is queued and refuse more.
    pub(super) fn close(&self) {
        self.alive.store(false, Ordering::Release);
        self.discard();
        let _ = REGISTRY.try_with(|r| r.borrow_mut().remove(&self.id));
    }
}

thread_local! {
    /// The logs of this (UI) thread that have senders, by inbox id.
    static REGISTRY: RefCell<HashMap<u64, Weak<LogState>>> = RefCell::default();
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// The inbox of `state`, made and registered on first use.
pub(super) fn inbox(state: &Rc<LogState>) -> Arc<Inbox> {
    state
        .inbox
        .get_or_init(|| {
            let inbox = Arc::new(Inbox {
                id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                pending: Mutex::default(),
                alive: AtomicBool::new(true),
                cap: AtomicU32::new(state.cap.get()),
                thread: std::thread::current().id(),
            });
            REGISTRY.with(|r| r.borrow_mut().insert(inbox.id, Rc::downgrade(state)));
            inbox
        })
        .clone()
}

/// Appends to a [`LogView`](super::LogView) from any thread. Made on the UI
/// thread by [`LogHandle::sender`], then cloned and moved to workers.
///
/// `LogSender` is `Send + Sync + Clone`. Text sent is queued, and the UI
/// thread appends everything queued in one go the next time it drains its
/// work (a backend does this when the [`UiHandle`]'s waker fires), batched
/// like an event handler. Text from one sender arrives in the order it was
/// sent; text from different senders interleaves in the order the appends
/// were made. The log's line cap and follow-tail apply as to any append;
/// while the UI is behind, the queue keeps at most about twice the cap.
///
/// A sender never keeps its log alive. Once the log is gone (its view's
/// window closed or its `Dyn` rebuilt, with no [`LogHandle`] kept), sending
/// does nothing and [`is_alive`](Self::is_alive) turns false. While a
/// `LogHandle` clone is kept, the log outlives its view, as for
/// [`LogHandle::append`]: text is kept, up to the cap, for the next view.
///
/// ```
/// use aluminium_core::view::{LogHandle, LogView};
/// use aluminium_core::{App, UiCore, View, Window};
///
/// let log = LogHandle::new();
/// let view_log = log.clone();
/// let core = UiCore::new(App::new().window(Window::new("Build", move || {
///     View::from(LogView::new(&view_log).max_lines(5_000).wrap(false))
/// })));
/// core.init();
/// let sender = log.sender_for(&core.handle());
/// let worker = std::thread::spawn(move || {
///     for i in 0..3 {
///         sender.append_line(format!("step {i}"));
///     }
/// });
/// worker.join().unwrap();
/// core.flush(); // a backend does this when its waker fires
/// ```
#[derive(Clone)]
pub struct LogSender {
    handle: UiHandle,
    inbox: Arc<Inbox>,
}

impl fmt::Debug for LogSender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LogSender")
            .field("log", &self.inbox.id)
            .field("alive", &self.is_alive())
            .finish()
    }
}

impl LogSender {
    pub(super) fn new(handle: UiHandle, inbox: Arc<Inbox>) -> Self {
        LogSender { handle, inbox }
    }

    /// Append `text` as [`LogHandle::append`] does: raw text, include the
    /// `\n`s (a chunk read from a pipe or a PTY, say).
    pub fn append(&self, text: impl Into<String>) {
        let text = text.into();
        if !text.is_empty() {
            self.send(false, |buf| buf.push_str(&text));
        }
    }

    /// Append `line` and a `\n`.
    pub fn append_line(&self, line: impl AsRef<str>) {
        let line = line.as_ref();
        self.send(false, |buf| {
            buf.push_str(line);
            buf.push('\n');
        });
    }

    /// Append each of `lines`, each followed by a `\n`, in one go: no
    /// other sender's text lands between them.
    pub fn append_many<I>(&self, lines: I)
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        let mut text = String::new();
        for line in lines {
            text.push_str(line.as_ref());
            text.push('\n');
        }
        if !text.is_empty() {
            self.send(false, |buf| buf.push_str(&text));
        }
    }

    /// Empty the log. Text sent before this, by any sender, is not shown;
    /// text sent after it is.
    pub fn clear(&self) {
        self.send(true, |_| {});
    }

    /// Whether the log still exists and its UI still accepts work. A worker
    /// can stop producing output when this turns false.
    pub fn is_alive(&self) -> bool {
        self.inbox.alive.load(Ordering::Acquire) && self.handle.is_open()
    }

    /// Queue an edit; post a drain if none is pending.
    fn send(&self, clear: bool, write: impl FnOnce(&mut String)) {
        let inbox = &self.inbox;
        if !inbox.alive.load(Ordering::Acquire) {
            return;
        }
        let post = {
            let mut pending = inbox.lock();
            // Checked again under the lock: `close` empties the inbox
            // holding it, so nothing is left behind after it.
            if !inbox.alive.load(Ordering::Acquire) {
                return;
            }
            if clear {
                pending.clear = true;
                pending.text.clear();
                pending.newlines = 0;
            } else {
                let start = pending.text.len();
                write(&mut pending.text);
                let added = bytecount(&pending.text[start..]);
                pending.newlines += added;
                let cap = inbox.cap.load(Ordering::Acquire) as usize;
                if cap > 0 && pending.newlines > cap.saturating_mul(2) {
                    trim_to_lines(&mut pending.text, cap as u32);
                    pending.newlines = bytecount(&pending.text);
                }
            }
            !std::mem::replace(&mut pending.scheduled, true)
        };
        if post {
            let inbox = inbox.clone();
            if self.handle.run_on_ui(move || drain(&inbox)).is_err() {
                // The UI has quit: nothing will ever show this.
                self.inbox.discard();
            }
        }
    }
}

fn bytecount(text: &str) -> usize {
    text.bytes().filter(|b| *b == b'\n').count()
}

/// On the UI thread: append what the senders queued.
fn drain(inbox: &Inbox) {
    if std::thread::current().id() != inbox.thread {
        return;
    }
    let (clear, mut text) = {
        let mut pending = inbox.lock();
        pending.scheduled = false;
        pending.newlines = 0;
        (
            std::mem::take(&mut pending.clear),
            std::mem::take(&mut pending.text),
        )
    };
    let state = REGISTRY.with(|r| r.borrow().get(&inbox.id).and_then(Weak::upgrade));
    let Some(state) = state else {
        return;
    };
    trim_to_lines(&mut text, state.cap.get());
    let log = LogHandle(state);
    if clear {
        log.clear_shown();
    }
    if !text.is_empty() {
        log.append(text);
    }
}
