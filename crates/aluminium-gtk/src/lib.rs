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
//! The real implementation only compiles on Linux (the `gtk4` dependency is
//! target-gated); on other platforms [`GtkBackend::run`] returns an
//! [`AluError::Backend`] error so the crate still builds everywhere.
//!
//! On Linux the crate also exports [`GtkTestDriver`], a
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
