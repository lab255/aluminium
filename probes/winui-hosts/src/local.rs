//! Handlers that stay on their thread.
//!
//! The bindings ask for handlers that are `Send` and `Sync`, because WinRT
//! may call one from any thread. XAML calls the handlers of its objects on
//! the thread that owns them, so [`on_thread`] checks that and lets a
//! handler hold what the UI thread owns.

use std::cell::{Cell, RefCell};
use std::panic::{catch_unwind, AssertUnwindSafe};

use windows::Win32::System::Threading::GetCurrentThreadId;

/// Asked of Windows: XAML lets go of what it still has when the program ends,
/// from the main thread but after Rust's own record of it is gone.
fn this_thread() -> u32 {
    // SAFETY: a plain query.
    unsafe { GetCurrentThreadId() }
}

/// A value of one thread. Used elsewhere it panics; dropped elsewhere it
/// leaks.
pub struct OneThread<T> {
    thread: u32,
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

    pub fn get(&self) -> &T {
        assert_eq!(this_thread(), self.thread, "XAML called off its thread");
        self.value.as_ref().expect("held until the drop")
    }
}

impl<T> Drop for OneThread<T> {
    fn drop(&mut self) {
        if this_thread() != self.thread {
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

fn inside(f: impl FnOnce()) {
    INSIDE.set(INSIDE.get() + 1);
    contain(f);
    INSIDE.set(INSIDE.get() - 1);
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
        PANIC.with(|p| {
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

/// An event's handler: `handler!(move || ..)`, or with the event's arguments
/// `handler!(move |args: ItsEventArgs| ..)`, where `args` is a reference.
#[macro_export]
macro_rules! handler {
    (move || $body:expr) => {{
        let handler = $crate::local::on_thread(move || $body);
        move |_, _| handler.run()
    }};
    (move |$args:ident: $type:ty| $body:expr) => {{
        let handler = $crate::local::on_thread(move |$args: &$type| $body);
        move |_, args| {
            if let Ok(args) = args.ok() {
                handler.with(args);
            }
        }
    }};
}
