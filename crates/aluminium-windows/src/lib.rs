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
//!   DPI change the backend reports `WindowScaleChanged`, and the core
//!   forgets the window's text measurements and lays it out again, even
//!   when its logical size is unchanged; the backend re-applies every frame
//!   and font at the new DPI.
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
//!   stopped, does not report the panic, still delivers its events to its
//!   core, and its UI keeps updating (the core restores its reactive state
//!   when a handler unwinds).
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
//!   identifier) through `IAccPropServices`. Windows drops every annotation
//!   of a process whose first one comes after its first WebView2. The backend
//!   takes care of that for its own web views. A program that makes a WebView2
//!   itself **before** it starts Aluminium has to set one annotation first
//!   (`IAccPropServices::SetHwndPropStr` on any window of its own, which may
//!   be destroyed at once), or make its web view after Aluminium has shown a
//!   window. Otherwise assistive technology reads its Aluminium windows
//!   without the names, roles and states that the app gives; the backend says
//!   so on stderr, and nothing can bring them back in that process.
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
mod alert_layout;
mod capabilities;
#[cfg(any(target_os = "windows", test))]
mod command_bar_logic;
#[cfg(any(target_os = "windows", test))]
mod date_patterns;
#[cfg(any(target_os = "windows", test))]
mod drawn_menu_logic;
#[cfg(test)]
mod line_guard;
#[cfg(any(target_os = "windows", test))]
mod logic;
#[cfg(any(target_os = "windows", test))]
mod menu_bar_logic;
#[cfg(any(target_os = "windows", test))]
mod menu_logic;
#[cfg(any(target_os = "windows", test))]
mod skipped;
// The drawn scroll indicator (W6-F), in the Win32 module's own directory,
// compiled on every host so it is tested there.
#[cfg(any(target_os = "windows", test))]
#[path = "win32/table/indicator.rs"]
mod scroll_indicator;
/// As `table_rules`.
#[doc(hidden)]
pub mod table_reading;
/// For a backend that puts its own content in this one's windows; not for
/// apps.
#[doc(hidden)]
pub mod table_rules;
/// As `table_rules`.
#[doc(hidden)]
pub mod text_ranges;
#[cfg(target_os = "windows")]
mod win32;

#[cfg(target_os = "windows")]
pub use win32::driver::Win32TestDriver;
#[cfg(target_os = "windows")]
pub use win32::driver_session::StatusItemReadback;
#[cfg(target_os = "windows")]
pub use win32::driver_toolbar::{ToolbarFocus, ToolbarItemReadback};
#[cfg(target_os = "windows")]
pub use win32::log_view::LogStats;
/// For a backend that puts its own content in this one's windows; not for
/// apps.
#[cfg(target_os = "windows")]
#[doc(hidden)]
pub use win32::{cell_places, cell_rows, line, run_with, typed, web_view};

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

    /// The capabilities the backend declares for an app built as the
    /// templates build it (comctl32 6.0 and a Windows 8 manifest), on any
    /// host: the headless reference uses them to resolve what a Windows
    /// run does (for example the `ControlStyle::Auto` tier). A running
    /// backend probes the two manifest-dependent ones, `alerts` and
    /// `surface_opacity`, and `web_view`, which needs the system's
    /// WebView2 runtime (part of Windows 11).
    pub fn capabilities() -> aluminium_core::Capabilities {
        capabilities::declared(true, true, true)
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

#[cfg(test)]
mod capability_tests {
    #[test]
    fn the_declared_capabilities_include_phase_d() {
        let c = super::WindowsBackend::capabilities();
        assert!(c.window_insets && c.font_weights && c.line_height && c.surface_button_roles);
    }

    /// Phase 5b-6: the toolbar is the backend's own command bar, so the
    /// core no longer composes it from widgets on Windows.
    #[test]
    fn the_toolbar_is_a_native_command_bar() {
        let c = super::WindowsBackend::capabilities();
        assert!(c.toolbars && c.toolbar_search_control);
    }

    /// WS-5D3, after WS-2C (#47): themed surfaces take a shortcut and
    /// report a control's state, so `Auto` draws the stateful controls and
    /// buttons with a shortcut themed on Windows too, rather than keeping
    /// them native for keyboard or accessibility's sake.
    #[test]
    fn auto_themes_stateful_controls_and_shortcut_buttons() {
        use aluminium_core::controls::{resolve_tier_for, ControlKind, ControlNeeds, Tier};
        use aluminium_core::ControlStyle;
        let c = super::WindowsBackend::capabilities();
        assert!(c.surface_key_equivalents && c.surface_accessibility_state);
        let auto = |kind, needs| resolve_tier_for(kind, needs, None, ControlStyle::Auto, &c);
        for kind in [
            ControlKind::Checkbox,
            ControlKind::Switch,
            ControlKind::Slider,
            ControlKind::ProgressBar,
            ControlKind::Select,
        ] {
            assert_eq!(
                auto(kind, ControlNeeds::default()),
                Tier::Themed,
                "{kind:?}"
            );
        }
        let shortcut = ControlNeeds {
            shortcut: true,
            default_or_cancel_role: true,
        };
        assert_eq!(auto(ControlKind::Button, shortcut), Tier::Themed);
    }

    /// WS-5E: the Appliance kinds. Web views are declared for a system
    /// with the WebView2 runtime (a running backend probes it); reopen
    /// stays off, as Windows has no Dock.
    #[test]
    fn the_declared_capabilities_include_the_appliance_kinds() {
        let c = super::WindowsBackend::capabilities();
        assert!(c.web_view && c.log_view && c.status_items && c.activation_policy);
        assert!(c.clipboard_write && c.open_url && c.quit_requests);
        assert!(!c.reopen);
    }
}
