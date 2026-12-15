//! Lets [`Win32TestDriver`](super::driver::Win32TestDriver)'s `pump` return
//! while a native modal loop it entered still runs.
//!
//! A task dialog that blocks runs its own message loop inside the call that
//! shows it, so `pump`, which dispatched the message that opened it, cannot
//! return before it closes. To leave one up for the test's next steps, the
//! pump runs on a fiber: a second stack of the *same* thread, so every
//! window, hook and thread-local is the one the backend uses. When the
//! dialog is up and has nothing to do, its own callback calls
//! [`yield_to_test`], which switches back to the test with the modal loop
//! suspended where it is. The next `pump` switches in again
//! ([`PumpFiber::resume`]) and the dialog's own loop goes on.
//!
//! The switches nest as calls do: the test's side always runs its window
//! messages to the end before it switches in again, so whatever Windows
//! keeps per thread for a message being handled unwinds in order.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::null_mut;

use windows::Win32::System::Threading::{
    ConvertFiberToThread, ConvertThreadToFiberEx, CreateFiberEx, DeleteFiber, SwitchToFiber,
};

/// `FIBER_FLAG_FLOAT_SWITCH`: the floating-point state is switched too.
const FLOAT_SWITCH: u32 = 1;

/// As much stack as a thread of Rust's gets and more: the app's event
/// handlers run on it. Reserved, not committed.
const STACK: usize = 8 << 20;

thread_local! {
    /// The task whose fiber runs now; null on the test's own stack.
    static RUNNING: Cell<*const Task> = const { Cell::new(null_mut()) };
    /// This thread as a fiber, and how many [`PumpFiber`]s need it as one.
    static MAIN: Cell<(*mut c_void, usize)> = const { Cell::new((null_mut(), 0)) };
}

struct Task {
    body: RefCell<Option<Box<dyn FnOnce()>>>,
    done: Cell<bool>,
    panic: RefCell<Option<Box<dyn Any + Send>>>,
}

/// A pump that can be left and entered again.
pub(super) struct PumpFiber {
    fiber: *mut c_void,
    task: Box<Task>,
}

impl PumpFiber {
    /// `body`, to run on a stack of its own from the first
    /// [`resume`](Self::resume). `None` if Windows makes no fiber.
    pub(super) fn new(body: impl FnOnce() + 'static) -> Option<PumpFiber> {
        let (main, users) = MAIN.get();
        let main = if users == 0 {
            // SAFETY: makes this thread a fiber, undone with the last user.
            unsafe { ConvertThreadToFiberEx(None, FLOAT_SWITCH) }
        } else {
            main
        };
        if main.is_null() {
            return None;
        }
        MAIN.set((main, users + 1));
        let task = Box::new(Task {
            body: RefCell::new(Some(Box::new(body))),
            done: Cell::new(false),
            panic: RefCell::new(None),
        });
        // SAFETY: `task` is boxed, so it stays put, and outlives the fiber
        // (`Drop`).
        let fiber = unsafe {
            CreateFiberEx(
                0,
                STACK,
                FLOAT_SWITCH,
                Some(entry),
                Some(&*task as *const Task as *const c_void),
            )
        };
        if fiber.is_null() {
            release_main();
            return None;
        }
        Some(PumpFiber { fiber, task })
    }

    /// Run it until it ends (`Ok(true)`) or yields (`Ok(false)`); `Err` is
    /// what it panicked with.
    pub(super) fn resume(&self) -> Result<bool, Box<dyn Any + Send>> {
        assert!(RUNNING.get().is_null(), "the pump resumed from inside");
        if !self.task.done.get() {
            RUNNING.set(&*self.task);
            // SAFETY: a live fiber of this thread, which is one itself; it
            // switches back here when it yields or ends.
            unsafe { SwitchToFiber(self.fiber) };
            RUNNING.set(null_mut());
        }
        match self.task.panic.take() {
            Some(panic) => Err(panic),
            None => Ok(self.task.done.get()),
        }
    }
}

impl Drop for PumpFiber {
    fn drop(&mut self) {
        if !self.task.done.get() {
            // Its stack has live frames, which deleting it would not
            // unwind: leave it, and the thread a fiber.
            let body = Task {
                body: RefCell::new(None),
                done: Cell::new(true),
                panic: RefCell::new(None),
            };
            std::mem::forget(std::mem::replace(&mut self.task, Box::new(body)));
            return;
        }
        // SAFETY: it ended, and is not running.
        unsafe { DeleteFiber(self.fiber) };
        release_main();
    }
}

/// One [`PumpFiber`] fewer needs this thread as a fiber.
fn release_main() {
    let (main, users) = MAIN.get();
    if users > 1 {
        MAIN.set((main, users - 1));
        return;
    }
    MAIN.set((null_mut(), 0));
    // SAFETY: undoes `ConvertThreadToFiberEx`; called on the test's stack.
    unsafe {
        let _ = ConvertFiberToThread();
    }
}

unsafe extern "system" fn entry(task: *mut c_void) {
    {
        // SAFETY: the Task that `new` passed, alive until the fiber is
        // deleted.
        let task = unsafe { &*(task as *const Task) };
        let body = task.body.take();
        let result = catch_unwind(AssertUnwindSafe(|| {
            // Activation contexts are per fiber: without the thread's, a
            // dialog made here has no comctl32 6.0.
            let _styles = super::comctl::on_this_fiber();
            if let Some(body) = body {
                body()
            }
        }));
        *task.panic.borrow_mut() = result.err();
        task.done.set(true);
    }
    // A fiber that returns ends its thread, so it never does.
    loop {
        // SAFETY: the test's side, which resumed this.
        unsafe { SwitchToFiber(MAIN.get().0) };
    }
}

/// Switch back to the test, until its next `pump`. `false`, at once, where
/// no [`PumpFiber`] runs: the caller is in a loop the test cannot leave.
pub(super) fn yield_to_test() -> bool {
    if RUNNING.get().is_null() {
        return false;
    }
    // SAFETY: the test's side, which resumed this fiber and waits.
    unsafe { SwitchToFiber(MAIN.get().0) };
    true
}

/// Whether the caller runs on a [`PumpFiber`].
pub(super) fn can_yield() -> bool {
    !RUNNING.get().is_null()
}
