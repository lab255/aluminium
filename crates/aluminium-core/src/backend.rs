//! The backend trait implemented by each platform crate.

use crate::error::AluError;
use crate::runtime::UiCore;

/// A platform backend: owns the native event loop and applies mutation
/// batches from the [`UiCore`]. See `docs/BACKEND_CONTRACT.md`.
pub trait Backend {
    /// Take over the current thread, drive the UI until quit.
    ///
    /// Implementations must, in order:
    /// 1. call [`UiCore::set_measurer`] with a platform text measurer,
    /// 2. call [`UiCore::init`] and apply the returned mutations,
    /// 3. show the created window(s),
    /// 4. run the native event loop, translating user interactions into
    ///    [`crate::protocol::Event`]s, feeding each to
    ///    [`UiCore::handle_event`], and applying the returned mutations —
    ///    until a `Mutation::Quit` is applied.
    fn run(self, core: UiCore) -> Result<(), AluError>;
}
