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
//!   recently created or rescaled window and converted back to points. On a
//!   DPI change the backend re-applies every frame and font at the new DPI,
//!   but a change that keeps the window's logical size is not re-measured
//!   or laid out again until the core handles a `WindowScaleChanged` event
//!   (requested from WS-1/WS-3; see `win32/core_shim.rs`).
//! * The backend never posts `WM_QUIT`: it always belongs to the host. A
//!   session stops on its own flag and wakes its loop with a private
//!   registered message sent to a message-only window it owns. When
//!   [`Backend::run`] retrieves a `WM_QUIT`, it ends and posts it again with
//!   the same exit code, so the host's loop still sees it. The backend never
//!   removes any other message from the thread's queue. Several sessions
//!   (nested [`Backend::run`]s and test drivers) can share a thread.
//!   Dropping a `Win32TestDriver` closes its windows through the core, so
//!   app cleanups run and native resources are freed.
//! * A panic in an event handler (or anywhere in a window procedure) is
//!   caught at the procedure boundary and charged to the session owning
//!   the window: that session stops, and [`Backend::run`] (or the driver's
//!   `take_error`) returns the error. Another session on the thread is not
//!   stopped, does not report the panic, and still delivers its events to
//!   its core. **Limitation:** after a caught panic in any session, other
//!   sessions on the same thread may stop updating their UI. The core's
//!   thread-local reactive batch depth is not restored on unwind, so their
//!   effects can stay deferred. That fix is a core change (WS-3, wave 2).
//!
//! * Sizes and fonts come from the platform (`PlatformMetrics`): the body
//!   font is the system message font, and control chrome is measured from
//!   real controls (`BCM_GETIDEALSIZE`, a drop-down list's closed height).
//! * Appearance follows the system light/dark app mode (and high
//!   contrast), reported with `WindowAppearanceChanged`; a window can
//!   override it. Dark windows get the dark title bar (DWM), the dark
//!   control themes and dark `WM_CTLCOLOR*` brushes; `Glass` windows get
//!   Mica on Windows 11.
//! * Every widget is annotated for UI Automation (name, help, role, test
//!   identifier) through `IAccPropServices`.
//! * File dialogs are the shell's `IFileOpenDialog` / `IFileSaveDialog`,
//!   shown modally from the message loop.
//!
//! What the backend supports is declared in the core's `Capabilities`
//! (see `capabilities()` in `win32/mod.rs`); window chrome options,
//! materials, surface corner radii, button styles, control sizes and
//! selectable text are reported unsupported.
//!
//! On Windows, `Win32TestDriver` implements the core's `BackendTestDriver`
//! for conformance tests, plus the inputs and readbacks the shared
//! conformance suite calls by name (`key_press`, the IME composition
//! hooks, `simulate_scale`, `simulate_system_appearance`,
//! `respond_to_next_file_dialog`, `a11y_tree`, and the property
//! readbacks).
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
