//! Win32 backend for Aluminium: native Windows windows and common controls.
//!
//! This crate implements the [`Backend`] side of the Aluminium protocol
//! (`docs/BACKEND_CONTRACT.md`) on top of raw Win32:
//!
//! * Top-level windows use a registered window class (`WS_OVERLAPPEDWINDOW`);
//!   widgets are child HWNDs of the classic common controls (`STATIC`,
//!   `BUTTON`, `EDIT`, `msctls_trackbar32`) positioned by the core's layout.
//! * `Scroll` widgets are child windows of a second registered class with
//!   `WS_VSCROLL`, scrolling their children via `ScrollWindowEx`.
//! * The process is per-monitor DPI aware (PER_MONITOR_AWARE_V2); all
//!   protocol geometry is logical points, converted with `dpi / 96` at the
//!   window's current DPI and re-converted on `WM_DPICHANGED`.
//! * Text is measured with `DrawTextW(DT_CALCRECT)` against a 96-dpi
//!   reference DC, so measured pixels are already logical points.
//!
//! The real implementation only compiles on Windows (the `windows` crate is
//! target-gated); on other platforms [`Backend::run`] returns an error so the
//! crate still type-checks in cross-platform workspaces.

#[cfg(any(target_os = "windows", test))]
mod skipped;
#[cfg(target_os = "windows")]
mod win32;

use aluminium_core::{AluError, Backend, UiCore};

/// The Windows (Win32) backend.
///
/// Owns the Win32 message loop and translates the core's mutation batches
/// into native windows and common controls. Construct with
/// [`WindowsBackend::new`] and hand it to the core via [`Backend::run`]
/// (usually through the umbrella crate's `App::run`).
pub struct WindowsBackend {
    _priv: (),
}

impl WindowsBackend {
    /// Create a new Windows backend.
    ///
    /// Cheap: all platform setup (DPI awareness, window classes, common
    /// controls) happens inside [`Backend::run`].
    pub fn new() -> Self {
        Self { _priv: () }
    }
}

impl Default for WindowsBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl Backend for WindowsBackend {
    #[cfg(target_os = "windows")]
    fn run(self, core: UiCore) -> Result<(), AluError> {
        win32::run(core)
    }

    #[cfg(not(target_os = "windows"))]
    fn run(self, _core: UiCore) -> Result<(), AluError> {
        Err(AluError::Backend(
            "the aluminium-windows backend only runs on Windows".into(),
        ))
    }
}
