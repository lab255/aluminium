//! Running a prepared [`UiCore`] on a backend.
//!
//! A host prepares the core itself (its app-event sink, its first ops)
//! before any backend sees it, so it cannot go through
//! `aluminium::AppExt::run`, which builds the core from an `App`. These do
//! the same platform selection for a core.

use aluminium_core::headless::HeadlessBackend;
use aluminium_core::{AluError, Backend, UiCore};

/// Run `core` on the platform's native backend until it quits, or on the
/// headless backend when `ALUMINIUM_HEADLESS` is set (as
/// `aluminium::AppExt::run` does for an `App`).
pub fn run(core: UiCore) -> Result<(), AluError> {
    if std::env::var_os("ALUMINIUM_HEADLESS").is_some() {
        return run_headless(core);
    }
    #[cfg(target_os = "macos")]
    {
        aluminium_macos::MacosBackend::new().run(core)
    }
    #[cfg(target_os = "linux")]
    {
        aluminium_gtk::GtkBackend::new().run(core)
    }
    #[cfg(target_os = "windows")]
    {
        aluminium_windows::WindowsBackend::new().run(core)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = core;
        Err(AluError::Backend(
            "no native backend for this platform; set ALUMINIUM_HEADLESS=1".into(),
        ))
    }
}

/// Run `core` on the headless backend: build and validate the first batch,
/// then return.
pub fn run_headless(core: UiCore) -> Result<(), AluError> {
    HeadlessBackend.run(core)
}
