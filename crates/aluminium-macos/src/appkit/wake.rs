//! Work from other threads, and the app's life without windows.
//!
//! **The waker.** A [`UiHandle`](aluminium_core::UiHandle) posts work from
//! any thread and calls the waker the backend installed with
//! [`UiCore::set_waker`](aluminium_core::UiCore::set_waker). Here the waker
//! enqueues a block on the main run loop (`CFRunLoopPerformBlock`) in its
//! common modes: the default mode, event tracking (live resize, menus),
//! and modal panels and alerts. So posted work runs while a menu is open
//! or an alert is up, as timers do, including an alert that posted work
//! itself opened: the run loop's block list is serviced again by the
//! nested loop that `runModal` runs. (Not the main dispatch queue: it is
//! serial, so a later block waits until an earlier one, stuck in that
//! alert's `runModal`, returns.) The block finds
//! the controller through a per-thread registry keyed by a number, because
//! the controller itself is main-thread only and cannot travel in a `Send`
//! closure; a controller that has gone leaves the block nothing to do.
//!
//! On the main thread, the wake becomes [`Event::Wake`], dispatched like
//! any event. One that arrives while a batch is being applied (from a
//! nested run loop) is held and dispatched once the batch is done, never
//! dropped: the core asks again only when new work is posted.
//!
//! **No windows.** Zero windows is a running state (see "Lifecycle and
//! quit policy" in `docs/BACKEND_CONTRACT.md`). A quit request from the
//! platform is reported as `QuitRequested` ([`Shared::request_app_quit`]):
//! the core closes every window and quits unless one refuses, whatever
//! the app's policy for running without windows.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};

use aluminium_core::protocol::Event;
use block2::RcBlock;
use objc2_core_foundation::{kCFRunLoopCommonModes, CFRunLoop};

use super::app::Shared;

thread_local! {
    /// Live controllers on the main thread, by registration number.
    static LIVE: RefCell<HashMap<u64, Weak<Shared>>> = RefCell::new(HashMap::new());
}

/// Registration numbers, never reused within the process.
static NEXT: AtomicU64 = AtomicU64::new(1);

/// Register `shared` and install its waker in the core.
pub(super) fn install_waker(shared: &Rc<Shared>) {
    let key = NEXT.fetch_add(1, Ordering::Relaxed);
    LIVE.with(|live| live.borrow_mut().insert(key, Rc::downgrade(shared)));
    shared.wake_key.set(key);
    shared.core.set_waker(move || {
        let Some(main) = CFRunLoop::main() else {
            return;
        };
        let block = RcBlock::new(move || wake(key));
        // SAFETY: CFRunLoopPerformBlock and CFRunLoopWakeUp may be called
        // from any thread; the mode is CoreFoundation's immutable
        // common-modes constant, and the run loop copies the block.
        unsafe {
            main.perform_block(kCFRunLoopCommonModes.map(|m| m.as_ref()), Some(&block));
        }
        main.wake_up();
    });
}

/// Forget the controller registered as `key` (it is being dropped).
pub(super) fn unregister(key: u64) {
    // The thread's storage may already be gone when the controller drops
    // during thread teardown; there is nothing to forget then.
    let _ = LIVE.try_with(|live| live.borrow_mut().remove(&key));
}

/// The main-queue half of the waker.
fn wake(key: u64) {
    let shared = LIVE.with(|live| live.borrow().get(&key).and_then(Weak::upgrade));
    if let Some(shared) = shared {
        shared.wake();
    }
}

impl Shared {
    /// Run the work posted through `UiHandle`s, now or, while a batch is
    /// being applied, right after it.
    pub(super) fn wake(self: &Rc<Self>) {
        {
            let mut st = self.state.borrow_mut();
            if st.quit {
                return;
            }
            if st.applying {
                st.wake_pending = true;
                return;
            }
        }
        self.dispatch(Event::Wake);
    }

    /// A wake that arrived while the last batch was applied.
    pub(super) fn finish_wake(self: &Rc<Self>) {
        let pending = {
            let mut st = self.state.borrow_mut();
            std::mem::take(&mut st.wake_pending) && !st.quit && !st.applying
        };
        if pending {
            self.dispatch(Event::Wake);
        }
    }

    /// The platform asked the whole app to quit (the Quit item, Command-Q,
    /// `applicationShouldTerminate:`): report `QuitRequested`. The core
    /// asks every open window to close, in ascending id order, and ends
    /// the batch with `Quit` unless one refused, whether or not the app
    /// keeps running without windows. Windows of an ops client (a script)
    /// answer from posted work, so that work is drained once before the
    /// answer is read. Returns whether the app quit.
    pub(super) fn request_app_quit(self: &Rc<Self>) -> bool {
        if self.state.borrow().quit {
            return true;
        }
        self.dispatch(Event::QuitRequested);
        if !self.state.borrow().quit {
            self.dispatch(Event::Wake);
        }
        self.state.borrow().quit
    }
}
