//! Handlers that stay on their thread.
//!
//! The bindings ask for handlers that are `Send` and `Sync`, because WinRT
//! may call one from any thread. XAML calls the handlers of its objects on
//! the thread that owns them, so [`on_thread`] checks that and lets a
//! handler hold what the UI thread owns.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::num::NonZeroU64;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use windows_core::Interface;

use crate::bindings::{DispatcherQueue, DispatcherQueueHandler, IDispatcherQueue};

/// The thread that asks: a number that no other thread of the process has or
/// gets later. Windows gives the number it has for a thread that ended to the
/// next one. `None` when the thread is so far in its end that it has none any
/// more; XAML lets go of things that late.
fn this_thread() -> Option<NonZeroU64> {
    static LAST: AtomicU64 = AtomicU64::new(0);
    thread_local! {
        static MINE: Cell<Option<NonZeroU64>> = const { Cell::new(None) };
    }
    let known = MINE.try_with(Cell::get).ok()?;
    known.or_else(|| {
        let new = NonZeroU64::new(LAST.fetch_add(1, Ordering::Relaxed) + 1);
        MINE.try_with(|mine| mine.set(new)).ok()?;
        new
    })
}

/// A value of one thread. Used elsewhere it panics; dropped elsewhere it
/// leaks.
pub struct OneThread<T> {
    /// `None`: nobody's, not even that of the thread that made it.
    thread: Option<NonZeroU64>,
    value: Option<T>,
}

// SAFETY: `get` refuses every thread but the one the value was made on, and
// `drop` leaves the value alone elsewhere.
unsafe impl<T> Send for OneThread<T> {}
// SAFETY: as above.
unsafe impl<T> Sync for OneThread<T> {}

impl<T> OneThread<T> {
    pub fn new(value: T) -> Self {
        Self {
            thread: this_thread(),
            value: Some(value),
        }
    }

    fn is_ours(&self) -> bool {
        self.thread.is_some() && this_thread() == self.thread
    }

    pub fn get(&self) -> &T {
        assert!(self.is_ours(), "XAML called off its thread");
        self.value.as_ref().expect("held until the drop")
    }
}

impl<T> Drop for OneThread<T> {
    fn drop(&mut self) {
        if !self.is_ours() {
            std::mem::forget(self.value.take());
        }
    }
}

thread_local! {
    /// The first panic a handler ended in.
    static PANIC: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The panic a handler ended in since the last call, if any.
pub fn take_panic() -> Option<String> {
    PANIC.with(|p| p.borrow_mut().take())
}

thread_local! {
    /// How many handlers are running.
    static INSIDE: Cell<u32> = const { Cell::new(0) };
}

/// Whether one of XAML's calls into our handlers is on the stack.
pub fn in_handler() -> bool {
    INSIDE.get() > 0
}

/// Makes what lives while a handler runs.
type Around = Rc<dyn Fn() -> Box<dyn Any>>;

thread_local! {
    static AROUND: RefCell<Option<Around>> = const { RefCell::new(None) };
}

/// Have `make` called before each handler that runs in no other, and what it
/// gives dropped after it, also when the handler panicked.
pub(crate) fn around(make: Option<Around>) {
    let _ = AROUND.try_with(|a| a.replace(make));
}

fn inside(f: impl FnOnce()) {
    let make = match in_handler() {
        true => None,
        // At the end of the thread there may be none any more.
        false => AROUND.try_with(|a| a.borrow().clone()).ok().flatten(),
    };
    let kept = make.map(|make| make());
    INSIDE.set(INSIDE.get() + 1);
    contain(f);
    INSIDE.set(INSIDE.get() - 1);
    drop(kept);
}

/// Run `f`; a panic stops here and waits for [`take_panic`]. Nothing may
/// unwind into XAML's frames.
pub fn contain(f: impl FnOnce()) {
    if let Err(payload) = catch_unwind(AssertUnwindSafe(f)) {
        let text = payload
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic without a message".into());
        // Nobody is left to hear of it when the thread has none any more.
        let _ = PANIC.try_with(|p| {
            p.borrow_mut().get_or_insert(text);
        });
    }
}

/// `f` for this thread alone, in a closure WinRT accepts.
pub struct Handler<F>(OneThread<F>);

pub fn on_thread<F>(f: F) -> Handler<F> {
    Handler(OneThread::new(f))
}

impl<F> Handler<F> {
    pub fn run(&self)
    where
        F: Fn(),
    {
        inside(|| self.0.get()());
    }

    pub fn with<A>(&self, args: &A)
    where
        F: Fn(&A),
    {
        inside(|| self.0.get()(args));
    }
}

/// Call `f` in a later turn of this thread, not inside what runs now. `false`:
/// that will not be.
pub(crate) fn later(f: impl Fn() + 'static) -> bool {
    let f = on_thread(f);
    let f = DispatcherQueueHandler::new(move || f.run());
    let queued = DispatcherQueue::GetForCurrentThread()
        .and_then(|queue| queue.cast::<IDispatcherQueue>()?.TryEnqueue(&f));
    queued == Ok(true)
}

/// An event's handler: `handler!(move || ..)`, or with the event's arguments
/// `handler!(move |args: ItsEventArgs| ..)`, where `args` is a reference.
#[macro_export]
macro_rules! handler {
    (move || $body:expr) => {{
        let handler = $crate::xaml::local::on_thread(move || $body);
        move |_, _| handler.run()
    }};
    (move |$args:ident: $type:ty| $body:expr) => {{
        let handler = $crate::xaml::local::on_thread(move |$args: &$type| $body);
        move |_, args| {
            if let Ok(args) = args.ok() {
                handler.with(args);
            }
        }
    }};
}

#[cfg(test)]
mod tests {
    use std::panic::catch_unwind;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::thread;

    use windows::Win32::System::Threading::GetCurrentThreadId;

    use super::OneThread;

    static ENDED: AtomicU32 = AtomicU32::new(0);

    struct Ends;

    impl Drop for Ends {
        fn drop(&mut self) {
            ENDED.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn windows_number() -> u32 {
        // SAFETY: a plain query.
        unsafe { GetCurrentThreadId() }
    }

    /// Windows gives a later thread the number of one that ended. What the
    /// first one owned is not the later one's: neither to use nor to drop.
    #[test]
    fn what_a_thread_owned_is_nobodys_after_its_end() {
        let made = thread::spawn(|| (windows_number(), OneThread::new(Ends)));
        let (number, mut held) = made.join().unwrap();
        for _ in 0..100_000 {
            let next = thread::spawn(move || {
                if windows_number() != number {
                    return Some(held);
                }
                let used = catch_unwind(std::panic::AssertUnwindSafe(|| {
                    held.get();
                }));
                assert!(used.is_err(), "used by another thread");
                drop(held);
                assert_eq!(ENDED.load(Ordering::SeqCst), 0, "dropped by another thread");
                None
            });
            match next.join().unwrap() {
                Some(back) => held = back,
                None => return,
            }
        }
        panic!("Windows did not use the number again: nothing was shown");
    }

    #[test]
    fn its_own_thread_uses_and_drops_it() {
        static DROPPED: AtomicU32 = AtomicU32::new(0);
        struct Own;
        impl Drop for Own {
            fn drop(&mut self) {
                DROPPED.fetch_add(1, Ordering::SeqCst);
            }
        }
        let held = OneThread::new(Own);
        held.get();
        drop(held);
        assert_eq!(DROPPED.load(Ordering::SeqCst), 1);
    }
}
