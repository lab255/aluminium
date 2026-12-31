//! The modal surfaces (`Prop::Modal`) that came, so that what the user did
//! before one is not done after it, though it is gone again by then. For a
//! content that asks for it the alerts and file dialogs count too
//! ([`Shell::count_dialogs`](super::line::Shell::count_dialogs)).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use aluminium_core::protocol::{ModalToolbar, WindowId};

use super::state::Shared;

/// The modal surfaces that came, counted.
#[derive(Default)]
pub(super) struct Came {
    count: Cell<u64>,
    /// By window, the count as the last one came there.
    last: RefCell<HashMap<u32, u64>>,
    /// The same of those that leave the toolbar nothing (`Prop::ModalToolbar`).
    last_over_bar: RefCell<HashMap<u32, u64>>,
    /// The alerts and file dialogs count too.
    pub(super) with_dialogs: Cell<bool>,
}

impl Came {
    /// One came to `window`, which leaves `toolbar` of its toolbar.
    pub(super) fn note(&self, window: WindowId, toolbar: ModalToolbar) {
        self.count.set(self.count.get() + 1);
        let came = (window.0, self.count.get());
        self.last.borrow_mut().extend([came]);
        if !ModalToolbar::lets_through(Some(toolbar), false) {
            self.last_over_bar.borrow_mut().extend([came]);
        }
    }
}

/// The app asks for an alert or a file dialog that blocks `window`, or all
/// windows. It comes on the screen when the queue is empty, so it counts from
/// here on: what is in the queue now is from before it.
pub(super) fn dialog_asked(shared: &Shared, window: Option<WindowId>) {
    if !shared.came.with_dialogs.get() {
        return;
    }
    let blocked = match window {
        Some(window) => vec![window],
        None => {
            let st = shared.state.borrow();
            st.shell.windows.keys().copied().map(WindowId).collect()
        }
    };
    for window in blocked {
        shared.came.note(window, ModalToolbar::Blocked);
    }
}

/// When an input began: how many modal surfaces had come by then.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Began(u64);

impl Began {
    pub(super) fn now(shared: &Shared) -> Self {
        Began(shared.came.count.get())
    }

    /// Whether a modal surface came to `window` since.
    pub(super) fn is_over(self, shared: &Shared, window: WindowId) -> bool {
        let last = shared.came.last.borrow();
        last.get(&window.0).is_some_and(|at| *at > self.0)
    }

    /// Whether one that leaves the toolbar nothing came to `window` since.
    pub(super) fn is_over_bar(self, shared: &Shared, window: WindowId) -> bool {
        let last = shared.came.last_over_bar.borrow();
        last.get(&window.0).is_some_and(|at| *at > self.0)
    }
}
