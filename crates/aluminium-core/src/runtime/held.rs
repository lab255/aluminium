//! Commands given through a view's handle while a scope is built early.
//!
//! A rebuild builds the lazy scopes of a list of siblings before it matches
//! them, as only then it knows their keys
//! ([`reconcile_children`](super::reconcile)). The siblings in front of such
//! a scope are not mounted yet: a handle is bound to nothing, or still to a
//! widget that is about to go. So what the builder asks of a handle is held,
//! and done when the scope's turn comes, with the widget the handle has by
//! then. There is one queue for all handles, so their commands keep the
//! order they were given in, those of the scopes inside the scope included.
//!
//! The queue lives as long as the builder runs, and then goes with the view
//! that was built: if that is never mounted, its commands are dropped.

use std::cell::RefCell;

type Command = Box<dyn FnOnce()>;

/// What a builder asked for, in order.
#[derive(Default)]
pub(super) struct Held(Vec<Command>);

impl Held {
    /// Do what was asked for: the scope's turn has come.
    pub fn send(self) {
        self.0.into_iter().for_each(|command| command());
    }
}

thread_local! {
    /// The queue of the builder that runs early now, if one does.
    static QUEUE: RefCell<Option<Held>> = const { RefCell::new(None) };
}

/// Puts the queue of the builder around this one back, also on unwind.
pub(super) struct Restore(Option<Held>);

impl Drop for Restore {
    fn drop(&mut self) {
        let outer = self.0.take();
        // Dropped after the slot is released: a command owns handles.
        let own = QUEUE.try_with(|queue| queue.replace(outer));
        drop(own);
    }
}

/// Nothing is held until this is dropped, whatever builder runs around it.
/// What has a root of its own (a window, an overlay, a table's cell) is
/// mounted there and then, also when a scope that is built early opens it, so
/// its commands have their turns in it, and stay if that builder panics.
/// [`BuildContextGuard`](super::context::BuildContextGuard) has one, so
/// nothing is built with a root of its own without.
pub(super) fn apart() -> Restore {
    Restore(QUEUE.with(|queue| queue.replace(None)))
}

/// Run `build` before its turn. Returns what it asked of handles, too.
pub(super) fn during<R>(build: impl FnOnce() -> R) -> (R, Held) {
    let restore = Restore(QUEUE.with(|queue| queue.replace(Some(Held::default()))));
    let built = build();
    let held = QUEUE.with(|queue| queue.take()).unwrap_or_default();
    drop(restore);
    (built, held)
}

/// Whether a builder runs before its turn: a command has to be
/// held ([`hold`]).
pub(crate) fn early() -> bool {
    QUEUE.with(|queue| queue.borrow().is_some())
}

/// Do `command` when the turn of the builder that runs now has come.
pub(crate) fn hold(command: impl FnOnce() + 'static) {
    QUEUE.with(|queue| {
        if let Some(held) = queue.borrow_mut().as_mut() {
            held.0.push(Box::new(command));
        }
    });
}
