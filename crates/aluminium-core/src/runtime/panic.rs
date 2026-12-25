//! Panic containment for the core's entry points.

use super::UiCore;
use crate::protocol::Mutation;
use std::any::Any;
use std::panic::{catch_unwind, AssertUnwindSafe};

/// A panic payload's message.
pub(super) fn message(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_else(|| "panic with a non-string payload".to_string())
}

/// What the core's entry points ([`UiCore::init`], [`UiCore::handle_event`],
/// and [`UiCore::flush`]) do when app code they call (a
/// builder, handler, effect, timer callback or cleanup) panics.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub enum PanicPolicy {
    /// Let the panic unwind out of the entry point, for tests and embedders
    /// that catch panics themselves. Never choose this under a native
    /// event loop. A panic in a cleanup during the teardown at quit is
    /// re-raised once the whole teardown has run; dropping the last
    /// `UiCore` never unwinds.
    Unwind,
    /// Catch the panic, record its message for [`UiCore::take_panic`],
    /// tear the core down as at quit (every window's cleanups run), and
    /// return the batch `[Quit]` so the backend stops cleanly. The core has
    /// ended afterwards and every later call returns an empty batch.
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

    /// The message of the first panic the core contained, once; `None` if
    /// nothing panicked. That is a panic in app code under
    /// [`PanicPolicy::Quit`], or one in a cleanup or destructor during
    /// teardown, which is always contained (one window's panicking cleanup
    /// never skips another's, and dropping the last `UiCore` never panics).
    /// A backend that receives `Quit` should report it, for example as the
    /// error `Backend::run` returns.
    pub fn take_panic(&self) -> Option<String> {
        self.inner.borrow_mut().panic.take()
    }

    /// Run an entry point under the panic policy.
    pub(super) fn contain(&self, f: impl FnOnce() -> Vec<Mutation>) -> Vec<Mutation> {
        let batch = self.contained(f);
        if cfg!(debug_assertions) {
            crate::headless::detached::trace_batch(&batch);
        }
        batch
    }

    fn contained(&self, f: impl FnOnce() -> Vec<Mutation>) -> Vec<Mutation> {
        if self.inner.borrow().panic_policy == PanicPolicy::Unwind {
            return f();
        }
        match catch_unwind(AssertUnwindSafe(f)) {
            Ok(batch) => batch,
            Err(payload) => {
                self.inner
                    .borrow_mut()
                    .panic
                    .get_or_insert(message(&*payload));
                // The same ordered teardown as at quit; a panic inside it
                // is contained too (the first one is kept).
                if let Some(later) = super::teardown(&self.inner) {
                    self.inner
                        .borrow_mut()
                        .panic
                        .get_or_insert(message(&*later));
                }
                // The tree may be half-updated, so nothing pending is sent:
                // the backend only needs to stop.
                self.drop_pending_mutations();
                vec![Mutation::Quit]
            }
        }
    }
}
