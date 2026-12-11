//! Win32 backend for Aluminium: native Windows windows and common controls.
//!
//! This crate implements the [`Backend`] side of the Aluminium protocol
//! (`docs/BACKEND_CONTRACT.md`) on top of raw Win32:
//!
//! * Top-level windows use a registered window class (`WS_OVERLAPPEDWINDOW`
//!   with `WS_CLIPCHILDREN`); widgets are child HWNDs of the common controls
//!   (`STATIC`, `BUTTON`, `EDIT`, `COMBOBOX`, `msctls_trackbar32`, ...)
//!   positioned by the core's layout, moved together per batch with
//!   `BeginDeferWindowPos`.
//! * Controls use **comctl32 version 6** (visual styles). The backend
//!   creates and activates its own activation context for the comctl32 v6
//!   assembly (once per thread, shared by every session on it), so
//!   applications need no manifest. An application may still embed one
//!   (see the crate README); the backend then uses that.
//! * Keyboard navigation follows dialog conventions: the message loop runs
//!   `IsDialogMessageW`, containers are `WS_EX_CONTROLPARENT`, and a
//!   window restores its focused control when it is reactivated.
//! * `Scroll` widgets are child windows of a second registered class with
//!   `WS_VSCROLL`, scrolling their children via `ScrollWindowEx`.
//! * The process is per-monitor DPI aware (PER_MONITOR_AWARE_V2); all
//!   protocol geometry is logical points, converted with `dpi / 96` at the
//!   window's current DPI and re-converted on `WM_DPICHANGED`. Font sizes
//!   are points of 1/96 inch, the same unit, so a 13pt font is 13 px tall at
//!   96 DPI.
//! * Text is measured with `DrawTextW(DT_CALCRECT)` at the DPI of the most
//!   recently created or rescaled window and converted back to points.
//! * Several sessions (a [`Backend::run`] and test drivers) can share a
//!   thread. A session posts `WM_QUIT` only while its own message loop
//!   ([`Backend::run`]) is the innermost one, tagged with the session's id
//!   as the exit code, and removes it if no loop retrieved it; it never
//!   removes any other message from the thread's queue. A `WM_QUIT` the
//!   loop did not post (the host's) ends it too and is posted again with
//!   its exit code. Dropping a `Win32TestDriver` closes its windows through
//!   the core, so app cleanups run and native resources are freed.
//! * A panic in an event handler (or anywhere in a window procedure) is
//!   caught at the procedure boundary and charged to the session owning
//!   the window; that session stops and [`Backend::run`] (or the driver's
//!   `take_error`) returns an error. Other sessions carry on.
//!
//! Unsupported protocol features are reported through the core's
//! `Capabilities`; only `timers` is set.
//!
//! On Windows, `Win32TestDriver` implements the core's `BackendTestDriver`
//! for conformance tests.
//!
//! The real implementation only compiles on Windows (the `windows` crate is
//! target-gated); on other platforms [`Backend::run`] returns an error so the
//! crate still type-checks in cross-platform workspaces.

#[cfg(any(target_os = "windows", test))]
mod logic;
#[cfg(any(target_os = "windows", test))]
mod skipped;
#[cfg(target_os = "windows")]
mod win32;

#[cfg(target_os = "windows")]
pub use win32::driver::Win32TestDriver;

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
