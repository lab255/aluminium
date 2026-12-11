//! Panic containment for the core's entry points.

use super::UiCore;
use crate::protocol::Mutation;
use std::panic::{catch_unwind, AssertUnwindSafe};

/// What the core's entry points ([`UiCore::init`], [`UiCore::handle_event`],
/// and [`UiCore::flush`]) do when app code they call (a
/// builder, handler, effect, timer callback or cleanup) panics.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub enum PanicPolicy {
    /// Let the panic unwind out of the entry point, for tests and embedders
    /// that catch panics themselves. Never choose this under a native
    /// event loop.
    Unwind,
    /// Catch the panic, record its message for [`UiCore::take_panic`], and
    /// return the batch `[Quit]` so the backend stops cleanly. The core is
    /// quitting afterwards and every later call returns an empty batch.
    ///
    /// The default: native event callbacks are often `extern "C"` frames,
    /// which a panic must not unwind through.
    #[default]
    Quit,
}

impl UiCore {
    /// Choose what happens when app code panics inside an entry point (see
    /// [`PanicPolicy`]). Call before [`UiCore::init`].
    pub fn set_panic_policy(&self, policy: PanicPolicy) {
        self.inner.borrow_mut().panic_policy = policy;
    }

    /// The message of the panic that stopped the core under
    /// [`PanicPolicy::Quit`], once; `None` if nothing panicked. A backend
    /// that receives the `[Quit]` batch should report it, for example as
    /// the error `Backend::run` returns.
    pub fn take_panic(&self) -> Option<String> {
        self.inner.borrow_mut().panic.take()
    }

    /// Run an entry point under the panic policy.
    pub(super) fn contain(&self, f: impl FnOnce() -> Vec<Mutation>) -> Vec<Mutation> {
        if self.inner.borrow().panic_policy == PanicPolicy::Unwind {
            return f();
        }
        match catch_unwind(AssertUnwindSafe(f)) {
            Ok(batch) => batch,
            Err(payload) => {
                let message = payload
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_else(|| "panic with a non-string payload".to_string());
                // The tree may be half-updated, so nothing pending is sent:
                // the backend only needs to stop.
                let mut inner = self.inner.borrow_mut();
                inner.panic.get_or_insert(message);
                inner.quitting = true;
                inner.quit_sent = true;
                inner.shared.close();
                inner.tree.mutations.clear();
                inner.tree.pending_creates.clear();
                inner.tree.pending_focus.clear();
                vec![Mutation::Quit]
            }
        }
    }
}
