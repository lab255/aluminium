//! The one door into the UI thread from other threads.
//!
//! A [`UiCore`](crate::UiCore) and everything reactive live on the UI
//! thread: signals, memos and the core itself are `!Send`. Work from other
//! threads reaches it through a [`UiHandle`], the only `Send` type here:
//!
//! - [`UiHandle::post_ops`] queues tree [`Op`]s for an ops client (a
//!   language binding, say) that runs on its own thread.
//! - [`UiHandle::run_on_ui`] queues a closure to run on the UI thread, where
//!   it may use signals and every builder API.
//!
//! Posting calls the backend's waker (see
//! [`UiCore::set_waker`](crate::UiCore::set_waker)), which must arrange for
//! [`UiCore::wake`](crate::UiCore::wake) to run on the UI thread soon,
//! typically by posting a no-op event to the platform's event loop. `wake`
//! drains the queue in order and returns the mutation batch; so does
//! [`UiCore::flush`](crate::UiCore::flush), which is how headless tests
//! drain it.
//!
//! [`spawn_local`] runs `!Send` futures on the UI thread, woken through the
//! same queue.
//!
//! A [`SignalSetter`] is the typed shortcut for the commonest post: a
//! worker thread writing one signal. Get one with [`UiHandle::setter`] or
//! [`Signal::setter`].

use super::tree::Op;
use crate::reactive::{Signal, SignalKey};
use std::collections::VecDeque;
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Wake, Waker};

/// Work queued for the UI thread.
pub(crate) enum Message {
    Ops(Vec<Op>),
    Run(Box<dyn FnOnce() + Send>),
    /// Poll the local task with this id.
    Poll(u64),
}

type WakerFn = Arc<dyn Fn() + Send + Sync>;

/// The queue, and whether it still accepts work. One lock covers both, so
/// a post cannot slip in after `close` and be stranded.
struct Queue {
    items: VecDeque<Message>,
    closed: bool,
}

/// State shared between the core and its handles.
pub(crate) struct Shared {
    queue: Mutex<Queue>,
    waker: Mutex<Option<WakerFn>>,
    /// The newest generation of the ops client that a batch was posted for
    /// ([`Op::Batch`]).
    generation: AtomicU64,
    /// The UI thread: the one that created the core (a core is `!Send`, so
    /// it never leaves it).
    ui_thread: std::thread::ThreadId,
}

impl Shared {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Shared {
            queue: Mutex::new(Queue {
                items: VecDeque::new(),
                closed: false,
            }),
            waker: Mutex::new(None),
            generation: AtomicU64::new(0),
            ui_thread: std::thread::current().id(),
        })
    }

    fn queue(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn set_waker(&self, waker: Option<WakerFn>) {
        *self.waker.lock().unwrap_or_else(PoisonError::into_inner) = waker;
    }

    /// Ask the backend for another turn of its loop (see
    /// [`UiCore::set_waker`](crate::UiCore::set_waker)).
    pub(crate) fn rewake(&self) {
        let waker = self
            .waker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(waker) = waker {
            waker();
        }
    }

    /// Queue a message and wake the UI thread. A panicking waker or a
    /// poisoned lock never takes the sender down with it.
    fn post(&self, message: Message) -> Result<(), UiClosed> {
        {
            let mut queue = self.queue();
            if queue.closed {
                return Err(UiClosed);
            }
            if let Message::Ops(ops) = &message {
                if let Some(id) = super::batches::name(ops) {
                    // Known at once: what is ahead of it in the queue may be
                    // of the generation before.
                    self.generation.fetch_max(id.generation, Ordering::SeqCst);
                }
            }
            queue.items.push_back(message);
        }
        self.rewake();
        Ok(())
    }

    /// Take the next queued message. One at a time, so work queued while
    /// draining (a task waking itself, a closure posting ops) runs in the
    /// same drain, in order.
    pub(crate) fn pop(&self) -> Option<Message> {
        self.queue().items.pop_front()
    }

    /// The newest generation of the ops client so far.
    pub(crate) fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub(crate) fn has_pending(&self) -> bool {
        !self.queue().items.is_empty()
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.queue().closed
    }

    /// Refuse later posts; what is queued stays until [`Shared::close`].
    pub(crate) fn refuse_posts(&self) {
        self.queue().closed = true;
    }

    /// Refuse later posts and hand back what is queued, for the caller to
    /// drop outside the lock and outside any borrow of the core: a dropped
    /// closure or future may run any code.
    pub(crate) fn close(&self) -> VecDeque<Message> {
        let queued = {
            let mut queue = self.queue();
            queue.closed = true;
            std::mem::take(&mut queue.items)
        };
        self.set_waker(None);
        queued
    }
}

/// The UI thread is gone (its core was dropped) or has quit; nothing posted
/// now would run.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct UiClosed;

impl fmt::Display for UiClosed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the UI thread is no longer accepting work")
    }
}

impl std::error::Error for UiClosed {}

/// A `Send + Sync` handle to a [`UiCore`](crate::UiCore), for other
/// threads. Get one with [`UiCore::handle`](crate::UiCore::handle) or, while
/// building or handling an event, [`ui_handle`](crate::runtime::ui_handle).
///
/// Everything posted runs on the UI thread, in posting order, the next time
/// the core drains its queue (see the [module docs](self)).
#[derive(Clone)]
pub struct UiHandle {
    pub(crate) shared: Arc<Shared>,
}

impl UiHandle {
    /// Queue ops for the tree. They apply in order; if one fails, the rest
    /// of this batch is dropped and the client hears an
    /// [`AppEvent::Rejected`](super::tree::AppEvent::Rejected). Of a batch
    /// that starts with an [`Op::Batch`] only the one that fails is.
    pub fn post_ops(&self, ops: Vec<Op>) -> Result<(), UiClosed> {
        self.shared.post(Message::Ops(ops))
    }

    /// Queue `f` to run on the UI thread, batched like an event handler:
    /// signal writes in it update the UI once, when the drain finishes.
    pub fn run_on_ui(&self, f: impl FnOnce() + Send + 'static) -> Result<(), UiClosed> {
        self.shared.post(Message::Run(Box::new(f)))
    }

    /// Whether the core still accepts work.
    /// Ask the app to quit from any thread, as
    /// [`request_quit`](crate::runtime::request_quit) does on the UI
    /// thread: windows may veto it. Replaces `run_on_ui(quit)`, which could
    /// not be vetoed.
    pub fn request_quit(&self) -> Result<(), UiClosed> {
        self.run_on_ui(crate::runtime::request_quit)
    }

    pub fn is_open(&self) -> bool {
        !self.shared.is_closed()
    }

    /// A `Send` writer for `signal`, for worker threads: each
    /// [`set`](SignalSetter::set) or [`update`](SignalSetter::update) posts
    /// the write to the UI thread, like [`UiHandle::run_on_ui`].
    ///
    /// A setter for a signal that is already disposed is valid but does
    /// nothing.
    ///
    /// # Panics
    ///
    /// If called on any thread but the UI thread. A signal belongs to the
    /// thread that created it, and the handle's core only ever runs writes
    /// on its own thread, so a setter made elsewhere could never write
    /// anything; the mistake is reported here, where it is made, rather
    /// than by writes that silently go nowhere.
    pub fn setter<T: 'static>(&self, signal: &Signal<T>) -> SignalSetter<T> {
        assert!(
            std::thread::current().id() == self.shared.ui_thread,
            "UiHandle::setter must be called on the UI thread, with a signal created there; \
             make the setter on the UI thread and move it to the worker"
        );
        SignalSetter {
            handle: self.clone(),
            key: signal.key(),
            alive: signal
                .liveness()
                .unwrap_or_else(|| Arc::new(AtomicBool::new(false))),
            thread: std::thread::current().id(),
            _value: PhantomData,
        }
    }
}

impl fmt::Debug for UiHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UiHandle")
            .field("open", &self.is_open())
            .finish()
    }
}

/// A future [`spawn_local`] runs.
pub(crate) type LocalTask = Pin<Box<dyn Future<Output = ()>>>;

/// Wakes a local task by queueing a poll of it.
struct TaskWaker {
    id: u64,
    shared: Arc<Shared>,
    /// Set while a poll is queued, so a burst of wakes polls once.
    queued: AtomicBool,
}

impl Wake for TaskWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        if !self.queued.swap(true, Ordering::AcqRel) {
            // A closed core drops its tasks; nothing to do.
            let _ = self.shared.post(Message::Poll(self.id));
        }
    }
}

/// A local task and its waker.
pub(crate) struct TaskSlot {
    future: LocalTask,
    waker: Arc<TaskWaker>,
}

impl TaskSlot {
    pub(crate) fn new(id: u64, future: LocalTask, shared: &Arc<Shared>) -> Self {
        TaskSlot {
            future,
            waker: Arc::new(TaskWaker {
                id,
                shared: shared.clone(),
                queued: AtomicBool::new(false),
            }),
        }
    }

    /// A waker for the task; waking it queues a poll.
    pub(crate) fn waker(&self) -> Waker {
        Waker::from(self.waker.clone())
    }

    /// Poll once; true when the task finished.
    pub(crate) fn poll(&mut self) -> bool {
        self.waker.queued.store(false, Ordering::Release);
        let waker = Waker::from(self.waker.clone());
        let mut cx = Context::from_waker(&waker);
        matches!(self.future.as_mut().poll(&mut cx), Poll::Ready(()))
    }
}

/// Run a `!Send` future on the UI thread. It is polled when the core next
/// drains its queue, and again each time its waker is woken (from any
/// thread). Each poll is batched like an event handler.
///
/// The task belongs to the core current on this thread (call it while
/// building or handling an event, or from [`UiHandle::run_on_ui`]) and is
/// dropped unfinished when that core quits or its last clone is dropped.
///
/// # Errors
///
/// [`SpawnError`] when no core is current on this thread, or that core is
/// quitting or has quit (from a cleanup or destructor during teardown,
/// say). The future is dropped unpolled.
pub fn spawn_local(future: impl Future<Output = ()> + 'static) -> Result<(), SpawnError> {
    super::context::spawn_task(Box::pin(future)).ok_or(SpawnError)
}

/// [`spawn_local`] found no running core current on this thread.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SpawnError;

impl fmt::Display for SpawnError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            "spawn_local called outside a window build or event handler, or after the app quit",
        )
    }
}

impl std::error::Error for SpawnError {}

/// Writes one [`Signal`] from any thread. Made by [`UiHandle::setter`] or
/// [`Signal::setter`] on the UI thread, then cloned and moved to workers.
///
/// `SignalSetter<T>` is `Send + Sync + Clone` when `T: Send`. Each write is
/// posted to the UI thread and applied the next time the core drains its
/// queue, batched like an event handler. Writes from one thread apply in
/// the order they were made; writes from different threads interleave in
/// the order they reached the queue.
///
/// The signal is looked up when the write runs, so a setter never keeps a
/// signal alive: once the signal's scope is disposed (its window closed,
/// its `Dyn` rebuilt), writes do nothing, and the `try_` forms report
/// [`SetterError::Disposed`].
///
/// ```
/// use aluminium_core::{signal, App, UiCore};
///
/// let core = UiCore::new(App::new());
/// core.init();
/// let status = signal(String::from("loading"));
/// let set_status = core.handle().setter(&status);
/// std::thread::spawn(move || set_status.set("ready".into()))
///     .join()
///     .unwrap();
/// core.flush(); // a backend does this when its waker fires
/// assert_eq!(status.get(), "ready");
/// ```
///
/// The signal itself still cannot cross threads; the setter is the way:
///
/// ```compile_fail
/// let status = aluminium_core::signal(0);
/// std::thread::spawn(move || status.set(1));
/// ```
pub struct SignalSetter<T> {
    handle: UiHandle,
    key: SignalKey,
    /// Shared with the signal's runtime entry; cleared when it is disposed.
    alive: Arc<AtomicBool>,
    /// The thread that owns the signal. Signal keys index that thread's
    /// runtime only, so a write drained anywhere else is dropped.
    thread: std::thread::ThreadId,
    /// `Send + Sync` exactly when `T: Send`: a write moves a `T` (or a
    /// closure over one) to the UI thread.
    _value: PhantomData<Mutex<T>>,
}

impl<T> Clone for SignalSetter<T> {
    fn clone(&self) -> Self {
        SignalSetter {
            handle: self.handle.clone(),
            key: self.key,
            alive: self.alive.clone(),
            thread: self.thread,
            _value: PhantomData,
        }
    }
}

impl<T> fmt::Debug for SignalSetter<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignalSetter")
            .field("signal", &self.key)
            .field("alive", &self.is_alive())
            .field("open", &self.handle.is_open())
            .finish()
    }
}

impl<T> SignalSetter<T> {
    /// Whether the signal still exists and its core still accepts work. A
    /// worker polling an API can stop when this turns false.
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire) && self.handle.is_open()
    }
}

impl<T: Send + 'static> SignalSetter<T> {
    /// Post `value` as the signal's new value. Does nothing if the signal
    /// is disposed or the UI has quit; see [`SignalSetter::try_set`].
    pub fn set(&self, value: T) {
        let _ = self.try_set(value);
    }

    /// Post `f` to mutate the signal's value in place on the UI thread.
    /// Does nothing if the signal is disposed or the UI has quit; see
    /// [`SignalSetter::try_update`].
    pub fn update(&self, f: impl FnOnce(&mut T) + Send + 'static) {
        let _ = self.try_update(f);
    }

    /// [`SignalSetter::set`], reporting a write that cannot happen.
    ///
    /// # Errors
    ///
    /// [`SetterError::Disposed`] if the signal was already disposed when
    /// this was called; [`SetterError::Closed`] if the UI has quit. A write
    /// that is posted and then overtaken by the disposal is dropped
    /// silently when it runs.
    pub fn try_set(&self, value: T) -> Result<(), SetterError> {
        self.try_update(move |v| *v = value)
    }

    /// [`SignalSetter::update`], reporting a write that cannot happen.
    ///
    /// # Errors
    ///
    /// As [`SignalSetter::try_set`]. `f` is dropped unrun on error.
    pub fn try_update(&self, f: impl FnOnce(&mut T) + Send + 'static) -> Result<(), SetterError> {
        if !self.alive.load(Ordering::Acquire) {
            return Err(SetterError::Disposed);
        }
        let (key, alive, thread) = (self.key, self.alive.clone(), self.thread);
        self.handle
            .run_on_ui(move || {
                // Resolved by id now, on the UI thread: the signal may have
                // gone since the post.
                if alive.load(Ordering::Acquire) && std::thread::current().id() == thread {
                    let _ = Signal::<T>::from_key(key).try_update(f);
                }
            })
            .map_err(|UiClosed| SetterError::Closed)
    }
}

impl<T: Send + 'static> Signal<T> {
    /// A [`SignalSetter`] for this signal, through the core current on this
    /// thread (call it while building a window or handling an event).
    ///
    /// # Panics
    ///
    /// If no core is current; [`Signal::try_setter`] returns `None` instead,
    /// and [`UiHandle::setter`] works anywhere on the UI thread.
    pub fn setter(&self) -> SignalSetter<T> {
        self.try_setter().expect(
            "Signal::setter() needs a current core: call it while building a window or \
             handling an event, or use UiHandle::setter",
        )
    }

    /// [`Signal::setter`], or `None` when no core is current on this thread.
    pub fn try_setter(&self) -> Option<SignalSetter<T>> {
        super::context::ui_handle().map(|handle| handle.setter(self))
    }
}

/// Why a [`SignalSetter`] write could not be posted.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum SetterError {
    /// The signal's scope was disposed.
    Disposed,
    /// The UI thread is gone or has quit (see [`UiClosed`]).
    Closed,
}

impl fmt::Display for SetterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SetterError::Disposed => "the signal was disposed",
            SetterError::Closed => "the UI thread is no longer accepting work",
        })
    }
}

impl std::error::Error for SetterError {}
