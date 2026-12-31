//! GTK 4 backend for Aluminium.
//!
//! Maps the Aluminium backend protocol (see `docs/BACKEND_CONTRACT.md`) onto
//! real GTK 4 widgets:
//!
//! | Protocol kind | GTK widget                                       |
//! |---------------|--------------------------------------------------|
//! | `Label`       | `GtkLabel`                                       |
//! | `Button`      | `GtkButton` with a `GtkLabel` child              |
//! | `TextInput`   | `GtkEntry`                                       |
//! | `SecureInput` | `GtkPasswordEntry`                               |
//! | `Checkbox`    | `GtkCheckButton` with a `GtkLabel` child         |
//! | `Slider`      | `GtkScale` (horizontal)                          |
//! | `Scroll`      | `GtkScrolledWindow` + canvas                     |
//! | `TextArea`    | `GtkTextView` in a `GtkScrolledWindow`           |
//! | `Image`       | `GtkPicture`                                     |
//! | `ProgressBar` | `GtkProgressBar`                                 |
//! | `Select`      | `GtkDropDown` + `GtkStringList`                  |
//! | `Switch`      | `GtkSwitch`, natural size, centred in its frame  |
//! | `RadioGroup`  | grouped `GtkCheckButton`s in a canvas            |
//! | `NumberInput` | `GtkSpinButton`                                  |
//! | `Divider`     | `GtkSeparator`                                   |
//! | `Surface`     | canvas painting background, border and clip      |
//! | `Shape`       | `AluminiumShape`, a path drawn with cairo        |
//!
//! Every native parent is a *canvas*, a small custom container that
//! allocates each child exactly the frame the core computed and clips
//! whatever the child draws outside it. Text is measured with Pango using
//! the same absolute pixel font sizes the widgets render with, so layout
//! matches rendering.
//!
//! Beyond layout, the backend implements the interaction vocabulary:
//!
//! * **Order and visibility.** Native child order is document order
//!   (`Create { before }`, `Reorder`), and Tab follows it, not geometry.
//!   `Hidden` hides the native widget, keeping its state.
//! * **Focus.** `Focus` requests move GTK's focus; every change is reported
//!   with `FocusChanged` (loss before gain). GTK's own initial focus is
//!   taken back: a window opens with nothing focused unless the app asks.
//! * **Keyboard.** A capture-phase key controller on each window runs the
//!   contract's dispatch: the input method's keys while it composes, the
//!   focused control's own keys, then key equivalents, then Return and
//!   Escape for the `Default` and `Cancel` buttons (Return commits a typed
//!   number first). A focusable surface reports `KeyDown`.
//! * **Input methods.** Preedit text is reported as it changes
//!   (`TextEdited` with `composing`), a programmatic `Text` is held while
//!   it exists, and the end of a composition is one report, marked
//!   `cancelled` when the input method cancelled it.
//! * **Accessibility.** Labels, help, identifiers (the widget name), roles,
//!   values and hidden state go to GTK's accessible objects, so AT-SPI sees
//!   them; a clickable surface offers a press action.
//! * **Styles.** `ButtonStyle`, the `Default` role and `ControlSize` are CSS
//!   classes (`suggested-action`, `flat`, `alu-size-small`, ...); tooltips,
//!   truncation, line limits and selectable labels map to GTK directly.
//! * **Metrics.** The core's `PlatformMetrics` are measured from prototype
//!   GTK widgets at start-up, per kind and control size, so the core never
//!   sizes a control below GTK's minimum for it.
//! * **Scale.** The window's surface scale is reported with
//!   `WindowScaleChanged`; layout stays in logical points.
//!
//! And the presentation and app-level vocabulary:
//!
//! * **Menus.** The app's menu bar is a `GMenu` shown by a
//!   `GtkPopoverMenuBar` above every window's content, with each item a
//!   window action (enabled and check state from `SetMenuItemState`) and
//!   its shortcut an accelerator handled in the key dispatch. Role items
//!   GTK can perform (Copy, Paste, Close Window, Quit, ...) are performed
//!   natively. Context menus are `GtkPopoverMenu`s at the pointer, asked
//!   for by a secondary click, a long press, the Menu key or Shift-F10.
//! * **Alerts** are `GtkAlertDialog`s, one at a time per window, buttons in
//!   GNOME's order. File dialogs choose several files or folders.
//! * **Pointer.** Surfaces and shapes with a pointer mask report press,
//!   drag (with an implicit capture) and hover, with GTK's click count;
//!   cursors are GTK's named cursors.
//! * **Drawing.** Shapes are filled and stroked with cairo; surfaces draw
//!   per-corner radii, an outset shadow (painted by the parent, outside the
//!   frame) and group opacity.
//! * **Transactions.** Frame and animatable prop changes in a batch after
//!   `Transaction` run on the widget's frame clock (tick callbacks) with
//!   the requested curve.
//! * **Threads.** The waker posts to the GLib main context, so a
//!   `UiHandle` post from any thread reaches the core as `Event::Wake`.
//! * **Lifecycle.** The application is held while the core runs, so an app
//!   that keeps running with no windows keeps its timers firing and can
//!   open windows again.
//! * **Environment.** Reduced motion, contrast, the accent colour and the
//!   text scale come from GTK's settings and the desktop portal, followed
//!   live (`EnvironmentChanged`). System colours are the theme's named
//!   colours, light or dark as the windows render.
//!
//! libadwaita is not used yet. The design adopts it in WS-6 Phase D (wave
//! 4, decision D1): windows built as `AdwApplicationWindow`, the system
//! appearance from `AdwStyleManager`, and the metrics re-measured against
//! its stylesheet (the prototypes in `metrics` pick that up unchanged).
//!
//! The real implementation only compiles on Linux (the `gtk4` dependency is
//! target-gated); on other platforms [`GtkBackend::run`] returns an
//! [`AluError::Backend`] error so the crate still builds everywhere.
//!
//! A panic in app code is contained by the core, which quits; `run` then
//! returns the panic's message as its error.
//!
//! On Linux the crate also exports `GtkTestDriver`, a
//! [`BackendTestDriver`](aluminium_core::inspect::BackendTestDriver) for
//! native tests.

use aluminium_core::{AluError, Backend, UiCore};

#[cfg(target_os = "linux")]
mod linux;

#[cfg(all(target_os = "linux", feature = "libadwaita"))]
pub use linux::LayoutSources;
#[cfg(target_os = "linux")]
pub use linux::{
    AllocationMismatch, AtspiNode, Capture, CellsAtspiClient, GtkTestDriver, LogCounters,
    ScriptedIm, ShapeColors, SplitFrames, StatusPopoverPlacement, SurfacePaint, TableTextColumn,
    TouchStep, WmRequest, CHECK_FRAMES_ENV,
};

/// The Linux (GTK 4) backend.
///
/// Owns the `gtk4::Application` event loop and a flat `WidgetId → GTK widget`
/// map; all layout and reactivity live in [`aluminium_core`]. Construct one
/// with [`GtkBackend::new`] and hand it to the core:
///
/// ```no_run
/// use aluminium_core::{App, Text, Window};
/// use aluminium_gtk::GtkBackend;
///
/// let app = App::new().window(Window::new("Hello", || Text::new("Hi").into()));
/// app.run_with(GtkBackend::new().application_id("org.example.Hello"))
///     .unwrap();
/// ```
#[derive(Clone, Debug, Default)]
pub struct GtkBackend {
    application_id: Option<String>,
}

impl GtkBackend {
    /// Creates a GTK backend with no application id. Cheap; GTK itself is
    /// initialized inside [`Backend::run`], not here.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the `GApplication` id, a reverse-DNS name such as
    /// `"org.example.Notes"`. It should match the app's `.desktop` file
    /// name, which is how the desktop finds the app's icon and groups its
    /// windows, and it is the app's identity for portals.
    ///
    /// The application stays non-unique: launching it twice starts two
    /// independent processes, each with its own windows. An invalid id makes
    /// [`Backend::run`] fail with [`AluError::Setup`].
    pub fn application_id(mut self, id: impl Into<String>) -> Self {
        self.application_id = Some(id.into());
        self
    }

    /// The capabilities the backend declares when it starts, for a host
    /// that needs them before.
    ///
    /// `status_items` is only known once the app runs: it depends on what
    /// the desktop answers then, and is always off here.
    /// `window_activation` depends on the display, and is off until GTK has
    /// one. A host that hands the set on sends it again when the backend
    /// has started (`UiCore::capabilities`).
    pub fn capabilities() -> aluminium_core::Capabilities {
        #[cfg(target_os = "linux")]
        return linux::capabilities();
        #[cfg(not(target_os = "linux"))]
        aluminium_core::Capabilities::default()
    }
}

impl Backend for GtkBackend {
    fn run(self, core: UiCore) -> Result<(), AluError> {
        #[cfg(target_os = "linux")]
        return linux::run(core, self.application_id.as_deref());
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (core, self.application_id);
            Err(AluError::Backend(
                "the GTK backend is only available on Linux".into(),
            ))
        }
    }
}
