//! [`LogSender`]: appending to a [`LogView`](super::LogView) from any
//! thread (wave 5, Phase B1, for Appliance's console, build and PTY
//! output).
//!
//! A log's senders share one [`Inbox`], text not yet delivered. The first
//! append into an idle inbox posts one drain to the UI thread through the
//! mounting core's [`UiHandle`] (the queue and waker a
//! [`SignalSetter`](crate::SignalSetter) uses); appends that arrive before
//! that drain runs only add to the inbox. A drain appends at most
//! [`DRAIN_BYTES`]; a timer of the core's, one per log, appends the rest at
//! one batch per frame, so input and redraw get their turns.
//!
//! **Who owns what.** The [`Receiver`] is the UI side. The log's
//! [`FocusHandle`] holds it, and the mounted widget holds that handle, so
//! the widget keeps its receiver however the view was built. Binding the
//! handle to a widget opens the inbox, and the widget's destruction closes
//! it ([`MountObserver`]). Each mount has a new `epoch`, and a drain
//! belongs to the epoch it was posted in: a drain left over from an earlier
//! mount does nothing, and one its core drops unrun closes the inbox.

use super::trim_to_lines;
use crate::protocol::{Mutation, Prop};
use crate::reactive::{flush_queued, Signal};
use crate::runtime::{
    register_timer, with_current_host, FocusHandle, MountObserver, TimerRegistration, UiHandle,
    WeakFocusHandle,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The most text one log takes at a time. A native text view lays this out
/// in a few milliseconds.
const DRAIN_BYTES: usize = 256 * 1024;

/// How often a log with a backlog takes a batch: about once per frame.
const FRAME_MS: u64 = 16;

/// The most memory text takes for a log that has not been mounted yet.
/// Text beyond it leaves the newest half, so that dropping old text costs
/// little per append.
const HELD_BYTES: usize = 1024 * 1024;

/// Whether a log's widget can take text.
#[derive(Default)]
enum Phase {
    /// Never mounted: hold the newest text, in [`HELD_BYTES`].
    #[default]
    Waiting,
    /// Mounted in this core: queue, and post drains to it.
    Mounted(UiHandle),
    /// The widget, its core or the log itself is gone: drop what is sent.
    Gone,
}

#[derive(Default)]
struct Pending {
    phase: Phase,
    /// Counts mounts; see the module docs.
    epoch: u64,
    /// This epoch's drain is posted, or its timer runs.
    scheduled: bool,
    /// A `clear` came first: empty the log before appending the text.
    clear: bool,
    /// Text was dropped from the front, so the rest does not continue the
    /// log's last line.
    cut: bool,
    text: String,
    /// How much of `text` is delivered already. Dropped from the front
    /// only once it is half of it, so a long backlog costs linear time.
    taken: usize,
    /// LFs after `taken`, to apply the cap without rescanning per append.
    newlines: usize,
    /// The log's line cap (0: none).
    cap: u32,
}

impl Pending {
    /// Forget the text, and free it.
    fn empty(&mut self) {
        self.clear = false;
        self.cut = false;
        self.text = String::new();
        self.taken = 0;
        self.newlines = 0;
    }

    /// Forget what was already delivered.
    fn compact(&mut self) {
        self.text.drain(..self.taken);
        self.taken = 0;
    }

    /// Hold the text to the line cap, dropping the oldest lines.
    fn trim_lines(&mut self) {
        // At most one more line than LFs: skip the scan when under the cap.
        if self.cap == 0 || self.newlines < self.cap as usize {
            return;
        }
        self.compact();
        if trim_to_lines(&mut self.text, self.cap) {
            self.cut = true;
            self.newlines = newlines(&self.text);
        }
    }

    /// Add `parts` within [`HELD_BYTES`] of storage, dropping the oldest
    /// text, to the start of a line if there is one.
    fn hold(&mut self, parts: &[&str]) {
        let len = self.text.len();
        let total = len + parts.iter().map(|p| p.len()).sum::<usize>();
        if total <= HELD_BYTES {
            if total > self.text.capacity() {
                let grown = total.max(2 * len).min(HELD_BYTES);
                self.text.reserve_exact(grown - len);
            }
            for part in parts {
                self.text.push_str(part);
                self.newlines += newlines(part);
            }
        } else {
            // Copied, never trimmed in place: that would keep the storage.
            let old = std::mem::take(&mut self.text);
            let mut skip = total - HELD_BYTES / 2;
            let mut at_line_start = false;
            self.text = String::with_capacity(HELD_BYTES / 2);
            for piece in std::iter::once(old.as_str()).chain(parts.iter().copied()) {
                let from = (skip.min(piece.len())..)
                    .find(|&i| piece.is_char_boundary(i))
                    .unwrap_or(piece.len());
                if from > 0 {
                    at_line_start = piece[..from].ends_with('\n');
                }
                self.text.push_str(&piece[from..]);
                skip = skip.saturating_sub(piece.len());
            }
            if !at_line_start {
                if let Some(lf) = self.text.find('\n') {
                    if lf + 1 < self.text.len() {
                        self.text.drain(..=lf);
                    }
                }
            }
            self.cut = true;
            self.newlines = newlines(&self.text);
        }
    }

    /// Take up to [`DRAIN_BYTES`], ending after a line if one ends there.
    fn take_chunk(&mut self) -> String {
        let rest = &self.text[self.taken..];
        let mut end = rest.len();
        if end > DRAIN_BYTES {
            end = DRAIN_BYTES;
            while !rest.is_char_boundary(end) {
                end -= 1;
            }
            end = match rest[..end].rfind('\n') {
                Some(lf) => lf + 1,
                // Keep a CR LF together.
                None if rest[..end].ends_with('\r') => end - 1,
                None => end,
            };
        }
        let chunk = rest[..end].to_owned();
        self.taken += end;
        self.newlines -= newlines(&chunk);
        if self.taken == self.text.len() {
            self.text = String::new();
            self.taken = 0;
        } else if self.taken >= self.text.len() / 2 {
            self.compact();
        }
        chunk
    }

    /// Work a drain would do.
    fn has_work(&self) -> bool {
        self.clear || self.taken < self.text.len()
    }
}

fn newlines(text: &str) -> usize {
    text.bytes().filter(|b| *b == b'\n').count()
}

/// Shared by a log and its senders.
struct Inbox {
    /// The log's key in the UI thread's [`RECEIVERS`].
    id: u64,
    pending: Mutex<Pending>,
}

impl Inbox {
    fn lock(&self) -> MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Drop what is queued, and what is sent from now on.
    fn close(&self) {
        let mut pending = self.lock();
        pending.phase = Phase::Gone;
        pending.empty();
    }

    /// If there is work and no drain is coming, say which to post. Post it
    /// with the lock released: a refused drain takes the lock.
    fn schedule(self: &Arc<Self>, pending: &mut Pending) -> Option<(UiHandle, Drain)> {
        let Phase::Mounted(ui) = &pending.phase else {
            return None;
        };
        if pending.scheduled || !pending.has_work() {
            return None;
        }
        let ui = ui.clone();
        pending.scheduled = true;
        let drain = Drain {
            inbox: self.clone(),
            epoch: pending.epoch,
            done: false,
        };
        Some((ui, drain))
    }
}

fn post(drain: Option<(UiHandle, Drain)>) {
    if let Some((ui, drain)) = drain {
        // Refused by a core that has quit: dropping it closes the inbox.
        let _ = ui.run_on_ui(move || drain.run());
    }
}

/// A posted drain, then owned by the timer that finishes it. Dropped before
/// it is done (its core refused it, or ended), it closes the inbox it
/// belongs to: that mount will never show anything again.
struct Drain {
    inbox: Arc<Inbox>,
    epoch: u64,
    done: bool,
}

impl Drop for Drain {
    fn drop(&mut self) {
        if !self.done {
            let mut pending = self.inbox.lock();
            if pending.epoch == self.epoch {
                pending.scheduled = false;
                pending.phase = Phase::Gone;
                pending.empty();
            }
        }
    }
}

impl Drain {
    /// On the UI thread, posted: append what the senders queued, or the
    /// first batch of it, leaving the rest to a timer.
    fn run(mut self) {
        if !self.step() {
            self.done = true;
            return;
        }
        if !with_current_host(|host, _, _| host.capabilities().timers).unwrap_or(false) {
            while self.step() {}
            self.done = true;
            return;
        }
        let Some((_, receiver)) = target(&self.inbox) else {
            return;
        };
        let ui = match &self.inbox.lock().phase {
            Phase::Mounted(ui) => Some(ui.clone()),
            _ => None,
        };
        let owner = Rc::downgrade(&receiver);
        let timer = register_timer(FRAME_MS, move || {
            if !self.done && !self.step() {
                self.done = true;
                if let Some(receiver) = owner.upgrade() {
                    receiver.stop_timer();
                }
            }
        });
        // Refused by a core that is quitting: that dropped the drain.
        if let Ok(timer) = timer {
            *receiver.timer.borrow_mut() = Some(timer);
            // The timer starts with this batch's mutations. If a panic
            // discards the batch, this wakes the backend to send them.
            if let Some(ui) = ui {
                let _ = ui.run_on_ui(|| {});
            }
        }
    }

    /// Append one batch. Returns whether there is more.
    fn step(&self) -> bool {
        // Effects already queued run first, as before any append: they may
        // unmount or clear the log.
        flush_queued();
        let (clear, cut, text, more) = {
            let mut pending = self.inbox.lock();
            if pending.epoch != self.epoch {
                return false;
            }
            pending.trim_lines();
            let clear = std::mem::take(&mut pending.clear);
            let cut = std::mem::take(&mut pending.cut);
            let text = pending.take_chunk();
            pending.scheduled = pending.has_work();
            (clear, cut, text, pending.scheduled)
        };
        if let Some((focus, receiver)) = target(&self.inbox) {
            if clear {
                receiver.clear_shown(&focus);
            }
            if !text.is_empty() {
                receiver.deliver(&focus, cut, text);
            }
        }
        more
    }
}

/// The mounted log `inbox` delivers to, on its UI thread.
fn target(inbox: &Inbox) -> Option<(FocusHandle, Rc<Receiver>)> {
    RECEIVERS.with(|r| {
        let receivers = r.borrow();
        let (focus, receiver) = receivers.get(&inbox.id)?;
        Some((focus.upgrade()?, receiver.upgrade()?))
    })
}

thread_local! {
    /// This (UI) thread's mounted logs, by inbox id. Weak: the widget owns
    /// its receiver.
    static RECEIVERS: RefCell<HashMap<u64, (WeakFocusHandle, Weak<Receiver>)>> =
        RefCell::default();
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// The UI side of a log: what [`LogHandle`](super::LogHandle) and the
/// senders' drains append through.
pub(super) struct Receiver {
    me: Weak<Receiver>,
    inbox: Arc<Inbox>,
    /// The composed fallback's text, on a backend without log views.
    fallback: RefCell<Option<(Signal<String>, u32)>>,
    /// The line cap of the last view built, applied to kept text too, so a
    /// handle that outlives its view does not grow without bound.
    cap: Cell<u32>,
    /// The log's last line has no LF yet.
    open: Cell<bool>,
    /// The same, for the text the last view was built with, if any.
    built_open: Cell<Option<bool>>,
    /// Text the handle appended while no view was mounted: the next one
    /// built, or mounted, has it.
    kept: RefCell<String>,
    /// Appends a backlog (see [`Drain::run`]).
    timer: RefCell<Option<TimerRegistration>>,
}

fn is_open(text: &str) -> bool {
    !text.is_empty() && !text.ends_with('\n')
}

impl Receiver {
    pub(super) fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Receiver {
            me: me.clone(),
            inbox: Arc::new(Inbox {
                id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                pending: Mutex::default(),
            }),
            fallback: RefCell::default(),
            cap: Cell::new(0),
            open: Cell::new(false),
            built_open: Cell::new(None),
            kept: RefCell::default(),
            timer: RefCell::default(),
        })
    }

    pub(super) fn sender(&self) -> LogSender {
        LogSender {
            inbox: self.inbox.clone(),
        }
    }

    /// Keep `text` for the next view.
    pub(super) fn keep(&self, text: &str) {
        let mut kept = self.kept.borrow_mut();
        kept.push_str(text);
        trim_to_lines(&mut kept, self.cap.get());
    }

    pub(super) fn take_kept(&self) -> String {
        self.kept.take()
    }

    /// A view was built, holding `initial` and capped at `cap` lines.
    pub(super) fn built(&self, cap: u32, initial: &str) {
        self.cap.set(cap);
        self.inbox.lock().cap = cap;
        self.built_open
            .set((!initial.is_empty()).then(|| is_open(initial)));
        // A rebuild that keeps the widget appends `initial` to it.
        if !initial.is_empty() {
            self.open.set(is_open(initial));
        }
    }

    fn stop_timer(&self) {
        let timer = self.timer.borrow_mut().take();
        if let Some(timer) = timer {
            timer.cancel();
        }
    }

    pub(super) fn set_fallback(&self, text: Signal<String>, cap: u32) {
        *self.fallback.borrow_mut() = Some((text, cap));
    }

    /// Forget text the senders queued, and text kept for the next view.
    pub(super) fn discard(&self) {
        self.kept.take();
        self.inbox.lock().empty();
    }

    /// Append `text` to the mounted log, or hand it back if there is none.
    pub(super) fn show(&self, focus: &FocusHandle, text: String) -> Result<(), String> {
        if text.is_empty() {
            return Ok(());
        }
        let open = is_open(&text);
        let fallback = *self.fallback.borrow();
        if let Some((sig, max)) = fallback {
            let shown = sig.try_update(|all| {
                all.push_str(&text);
                trim_to_lines(all, max);
            });
            if shown.is_ok() {
                self.open.set(open);
                return Ok(());
            }
            // The fallback view is gone.
            *self.fallback.borrow_mut() = None;
        }
        let mut text = Some(text);
        let append = |id| Mutation::AppendText {
            id,
            text: text.take().unwrap_or_default(),
        };
        focus.emit_now(|_| true, append);
        match text {
            Some(text) => Err(text),
            None => {
                self.open.set(open);
                Ok(())
            }
        }
    }

    /// Append senders' text. `cut`: text before it was dropped, so it
    /// starts a line of its own, whatever the log ends with.
    fn deliver(&self, focus: &FocusHandle, cut: bool, mut text: String) {
        if cut && self.open.get() {
            text.insert(0, '\n');
        }
        // No widget: what senders send is not kept.
        let _ = self.show(focus, text);
    }

    /// Empty what the log shows.
    pub(super) fn clear_shown(&self, focus: &FocusHandle) {
        self.open.set(false);
        let fallback = *self.fallback.borrow();
        if let Some((sig, _)) = fallback {
            if sig.try_set(String::new()).is_ok() {
                return;
            }
            *self.fallback.borrow_mut() = None;
        }
        focus.emit(|id| Mutation::SetProp {
            id,
            prop: Prop::Text(String::new()),
        });
    }
}

impl MountObserver for Receiver {
    fn mounted(&self, handle: &FocusHandle, ui: UiHandle, previous: Option<Rc<dyn MountObserver>>) {
        // A reused widget keeps its text, and has the view's added.
        let shown = previous.is_some_and(|previous| previous.ends_mid_line());
        self.open.set(self.built_open.get().unwrap_or(shown));
        RECEIVERS.with(|r| {
            r.borrow_mut()
                .insert(self.inbox.id, (handle.downgrade(), self.me.clone()))
        });
        let drain = {
            let mut pending = self.inbox.lock();
            if !matches!(pending.phase, Phase::Waiting) {
                // Sent to the view before this one.
                pending.empty();
            }
            pending.phase = Phase::Mounted(ui);
            pending.epoch += 1;
            pending.scheduled = false;
            self.inbox.schedule(&mut pending)
        };
        // Of a mount this one replaced, perhaps in another core.
        self.stop_timer();
        // Appended after the view was built.
        if let Err(text) = self.show(handle, self.take_kept()) {
            self.keep(&text);
        }
        post(drain);
    }

    fn unmounted(&self) -> Option<u64> {
        let _ = RECEIVERS.try_with(|r| r.borrow_mut().remove(&self.inbox.id));
        self.inbox.close();
        self.timer.borrow_mut().take().map(|timer| timer.id)
    }

    fn ends_mid_line(&self) -> bool {
        self.open.get()
    }
}

/// Neither a handle nor a view of the log is left.
impl Drop for Receiver {
    fn drop(&mut self) {
        let _ = self.unmounted();
    }
}

/// Appends to a [`LogView`](super::LogView) from any thread. Made by
/// [`LogHandle::sender`](super::LogHandle::sender), then cloned and moved
/// to workers.
///
/// `LogSender` is `Send + Sync + Clone`. Text sent is queued, and the UI
/// thread appends what is queued the next time it drains its work (a
/// backend does this when its waker fires), batched like an event handler.
/// Many appends before a drain cost one wake and one append. A log takes at
/// most 256 KiB at a time and the rest at one such batch per frame, so a
/// backlog leaves the UI responsive. Text from one sender arrives in the
/// order it was sent; text from different senders interleaves in the order
/// the appends were made. The log's line cap and follow-tail apply as to
/// any append; under a cap, the queue keeps at most about twice the cap.
///
/// **What a sender's text needs is a mounted view:**
///
/// * Before the log's view is first mounted, text is held for it in at most
///   1 MiB of memory. Beyond that the oldest goes, down to the newest
///   512 KiB. The view's line cap applies too.
/// * While the view is mounted, text is delivered.
/// * Once the view is destroyed (its window closed, or a rebuild removed
///   it), text is dropped, queued text included, even if the app keeps the
///   [`LogHandle`](super::LogHandle). Nothing is replayed later.
/// * If the same handle is mounted in a new view, its senders deliver
///   again, from that point on.
///
/// Text appended with [`LogHandle::append`](super::LogHandle::append) is
/// kept between views instead.
///
/// ```
/// use aluminium_core::view::{LogHandle, LogView};
/// use aluminium_core::{App, UiCore, View, Window};
///
/// let log = LogHandle::new();
/// let sender = log.sender();
/// let core = UiCore::new(App::new().window(Window::new("Build", move || {
///     View::from(LogView::new(&log).max_lines(5_000).wrap(false))
/// })));
/// core.init();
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
    /// Append `text` as [`LogHandle::append`](super::LogHandle::append)
    /// does: raw text, include the `\n`s (a chunk read from a pipe or a
    /// PTY, say).
    pub fn append(&self, text: impl Into<String>) {
        self.send(&[&text.into()]);
    }

    /// Append `line` and a `\n`.
    pub fn append_line(&self, line: impl AsRef<str>) {
        self.send(&[line.as_ref(), "\n"]);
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
        self.send(&[&text]);
    }

    /// Empty the log. Text sent before this, by any sender, is not shown;
    /// text sent after it is.
    pub fn clear(&self) {
        let drain = {
            let mut pending = self.inbox.lock();
            if matches!(pending.phase, Phase::Gone) {
                return;
            }
            pending.empty();
            pending.clear = true;
            self.inbox.schedule(&mut pending)
        };
        post(drain);
    }

    /// Whether text sent now has somewhere to go: true until the log's
    /// view is first mounted (it is held) and while a view is mounted in a
    /// running app. False once the view is destroyed, the app has quit, or
    /// the log was dropped without ever being mounted. It turns true again
    /// if the app mounts the same handle in a new view, so a worker whose
    /// log may come back should keep going rather than stop on false.
    ///
    /// It is a snapshot to poll, not a shutdown signal: a worker blocked
    /// reading a silent pipe never gets to ask. Stop what the worker waits
    /// on from [`on_cleanup`](crate::on_cleanup) instead, as the
    /// [`LogView`](super::LogView) example does.
    pub fn is_alive(&self) -> bool {
        match &self.inbox.lock().phase {
            Phase::Waiting => true,
            Phase::Mounted(ui) => ui.is_open(),
            Phase::Gone => false,
        }
    }

    /// Queue `parts`, joined.
    fn send(&self, parts: &[&str]) {
        let drain = {
            let mut pending = self.inbox.lock();
            if matches!(pending.phase, Phase::Gone) {
                return;
            }
            if matches!(pending.phase, Phase::Waiting) {
                pending.hold(parts);
            } else {
                for part in parts {
                    pending.text.push_str(part);
                    pending.newlines += newlines(part);
                }
            }
            // Twice the limit before trimming, so it costs little per send.
            if pending.newlines / 2 > pending.cap as usize {
                pending.trim_lines();
            }
            self.inbox.schedule(&mut pending)
        };
        post(drain);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::{LogHandle, LogView};
    use crate::{App, UiCore, Window};

    /// A core showing `log`, which the test keeps.
    fn showing(log: &LogHandle) -> UiCore {
        let log = log.clone();
        let core =
            UiCore::new(App::new().window(Window::new("Log", move || LogView::new(&log).into())));
        core.init();
        core
    }

    /// Bytes the inbox holds on to, and whether it waits for a drain.
    fn held(sender: &LogSender) -> (usize, bool) {
        let pending = sender.inbox.lock();
        (pending.text.capacity(), pending.scheduled)
    }

    #[test]
    fn an_abandoned_drain_releases_the_text() {
        let log = LogHandle::new();
        let core = showing(&log);
        let sender = log.sender();
        sender.append("x".repeat(100_000));
        assert!(held(&sender).0 >= 100_000 && held(&sender).1);
        // The last `UiCore` goes with the drain queued.
        drop(core);
        assert_eq!(held(&sender), (0, false));
        sender.append("x".repeat(100_000));
        assert_eq!(held(&sender), (0, false), "nor does it gather again");
    }

    #[test]
    fn a_refused_drain_releases_the_text() {
        let log = LogHandle::new();
        let core = showing(&log);
        let sender = log.sender();
        // The queue refuses posts while the widget is still mounted.
        core.handle().shared.refuse_posts();
        sender.append("x".repeat(100_000));
        assert_eq!(held(&sender), (0, false));
        assert!(!sender.is_alive());
    }

    #[test]
    fn a_panic_between_batches_releases_the_backlog_when_the_core_ends() {
        let log = LogHandle::new();
        let core = showing(&log);
        core.set_capabilities(crate::headless::headless_capabilities());
        let sender = log.sender();
        sender.append("x".repeat(4 * DRAIN_BYTES));
        core.handle().run_on_ui(|| panic!("between")).unwrap();
        assert_eq!(core.flush(), [Mutation::Quit]);
        // The ended core is still held.
        assert_eq!(held(&sender), (0, false));
        sender.append("x".repeat(100_000));
        assert_eq!(held(&sender), (0, false));
        drop(core);
    }

    #[test]
    fn destroying_the_view_releases_the_text() {
        let log = LogHandle::new();
        let core = showing(&log);
        let sender = log.sender();
        sender.append("x".repeat(100_000));
        core.handle_event(crate::Event::WindowCloseRequested {
            window: crate::WindowId(1),
        });
        assert_eq!(held(&sender).0, 0);
    }

    #[test]
    fn a_drain_from_an_earlier_mount_does_nothing() {
        let log = LogHandle::new();
        let first = showing(&log);
        let sender = log.sender();
        sender.append("first");
        // Mounted elsewhere with the first core's drain still queued.
        let second = showing(&log);
        sender.append("second");
        drop(first);
        assert!(sender.is_alive(), "the old drain closed the new mount");
        second.flush();
        assert_eq!(held(&sender), (0, false), "delivered");
    }

    #[test]
    fn text_held_before_the_first_mount_takes_bounded_memory() {
        let bounded = |sender: &LogSender, at_least: usize| {
            let pending = sender.inbox.lock();
            let (len, capacity) = (pending.text.len(), pending.text.capacity());
            assert!(capacity <= HELD_BYTES, "{capacity} bytes of storage");
            assert!(len >= at_least, "{len} bytes held");
        };
        // One append past the bound, and one far past it.
        for size in [HELD_BYTES * 3 / 2, 32 * HELD_BYTES] {
            let log = LogHandle::new();
            let sender = log.sender();
            sender.append("é".repeat(size / 2) + "end");
            bounded(&sender, HELD_BYTES / 2 - 2);
            assert!(sender.inbox.lock().text.ends_with("end"));
        }
        // Many small ones, checked all along.
        let log = LogHandle::new();
        let sender = log.sender();
        for i in 0..40_000 {
            sender.append_line(format!("line {i:06} {}", "x".repeat(100)));
            bounded(&sender, if i > 10_000 { HELD_BYTES / 2 - 120 } else { 0 });
        }
        {
            let pending = sender.inbox.lock();
            assert_eq!(pending.newlines, newlines(&pending.text));
        }
        // Up to the bound, nothing is dropped.
        let log = LogHandle::new();
        let sender = log.sender();
        sender.append("a".repeat(HELD_BYTES - 1));
        sender.append("b");
        bounded(&sender, HELD_BYTES);
    }
}
