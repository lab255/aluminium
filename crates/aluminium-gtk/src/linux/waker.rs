//! The core's waker (`UiCore::set_waker`): how work posted through a
//! `UiHandle` from another thread reaches the UI thread.
//!
//! The waker runs on whatever thread posted. It adds a one-shot source to
//! GLib's default main context, which is thread-safe and always deferred
//! (never run inside the caller, even when the caller is the UI thread in
//! the middle of a batch), and wakes the loop if it is blocked in `poll`.
//! The source runs on the thread that iterates the default context, the
//! UI thread, and delivers `Event::Wake` there.
//!
//! The source cannot carry the backend's state (it is `!Send`), so it
//! carries a plain instance id, which a thread-local registry on the UI
//! thread maps back to the live backend. A source that outlives its backend
//! finds nothing and does nothing.
//!
//! A burst of posts schedules one source: a flag set by the waker and
//! cleared just before the source delivers, so work posted while the core
//! drains (or a drain that spent its budget and rewakes) schedules the next.
//!
//! Wakes run ahead of redraw, so posts are not starved by a window that
//! draws all the time. A producer that always has more to say (a
//! `LogSender`, a `SignalSetter` set in a loop) would then starve the
//! redraw, so every [`WAKES_AHEAD_OF_REDRAW`]th wake waits its turn behind
//! it.

use super::{dispatch, Shared};
use aluminium_core::protocol::Event;
use gtk4::glib;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

/// How many wakes in a row run ahead of redraw before one lets a frame that
/// is due be drawn (and GTK's other idle work run) first.
///
/// Not a setting: whatever its value, a lone wake is delayed by no more
/// than one frame's drawing, and a busy producer loses none of its posts.
/// What an app would tune is how much work one wake does, which is its
/// own (the core bounds how many posts a wake drains).
const WAKES_AHEAD_OF_REDRAW: u32 = 4;

/// Behind GDK's layout and redraw, level with GTK's and GLib's idle work,
/// so neither shuts the other out.
const BEHIND_REDRAW: glib::Priority = glib::Priority::DEFAULT_IDLE;

thread_local! {
    /// Live backends on this (the UI) thread, by instance id.
    static TARGETS: RefCell<HashMap<u64, Weak<Shared>>> = RefCell::new(HashMap::new());
    static NEXT_ID: Cell<u64> = const { Cell::new(1) };
}

/// Install the waker for `shared`'s core. Returns the registration id,
/// which [`unregister`] takes when the backend goes away.
pub(super) fn install(shared: &Rc<Shared>) -> u64 {
    let id = NEXT_ID.with(|next| {
        let id = next.get();
        next.set(id + 1);
        id
    });
    TARGETS.with(|targets| targets.borrow_mut().insert(id, Rc::downgrade(shared)));
    let scheduled = Arc::new(AtomicBool::new(false));
    let wakes = AtomicU32::new(0);
    shared.core.set_waker(move || {
        if scheduled.swap(true, Ordering::AcqRel) {
            return;
        }
        let scheduled = scheduled.clone();
        let turn = wakes.fetch_add(1, Ordering::Relaxed) % WAKES_AHEAD_OF_REDRAW;
        let priority = if turn == WAKES_AHEAD_OF_REDRAW - 1 {
            BEHIND_REDRAW
        } else {
            glib::Priority::DEFAULT
        };
        // `idle_add_full` (unlike its `_local` form) is `Send`: it may be
        // called from any thread and attaches to the default main context.
        glib::idle_add_full(priority, move || {
            scheduled.store(false, Ordering::Release);
            fire(id);
            glib::ControlFlow::Break
        });
    });
    id
}

/// Forget the backend registered as `id` (it is being dropped).
pub(super) fn unregister(id: u64) {
    // `try_with`: the thread-local may already be gone at thread exit.
    let _ = TARGETS.try_with(|targets| targets.borrow_mut().remove(&id));
}

/// On the UI thread: run the posted work of backend `id`, if it is alive.
fn fire(id: u64) {
    let shared = TARGETS.with(|targets| targets.borrow().get(&id).and_then(Weak::upgrade));
    let Some(shared) = shared else {
        return;
    };
    if shared.quit.get() {
        return;
    }
    if shared.suppress.get() {
        // Never inside a batch (GLib does not run sources there, but a
        // modal loop could): try again from the loop.
        glib::idle_add_local_once(move || fire(id));
        return;
    }
    dispatch(&shared, Event::Wake);
}
