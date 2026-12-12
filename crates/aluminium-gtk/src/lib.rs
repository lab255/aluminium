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
//! libadwaita is not used. Adopting it would be a cargo feature that builds
//! windows as `AdwApplicationWindow`, follows `AdwStyleManager` for the
//! system appearance, and re-measures the metrics against its stylesheet
//! (the prototypes in `metrics` would pick that up unchanged).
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

#[cfg(target_os = "linux")]
pub use linux::{AllocationMismatch, GtkTestDriver, CHECK_FRAMES_ENV};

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
