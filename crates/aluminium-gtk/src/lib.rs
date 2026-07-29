//! GTK 4 backend for Aluminium.
//!
//! Maps the Aluminium backend protocol (see `docs/BACKEND_CONTRACT.md`) onto
//! real GTK 4 widgets:
//!
//! | Protocol kind | GTK widget                                |
//! |---------------|-------------------------------------------|
//! | `Label`       | `GtkLabel`                                |
//! | `Button`      | `GtkButton`                               |
//! | `TextInput`   | `GtkEntry`                                |
//! | `Checkbox`    | `GtkCheckButton`                          |
//! | `Slider`      | `GtkScale` (horizontal)                   |
//! | `Scroll`      | `GtkScrolledWindow` + `GtkFixed`          |
//! | `TextArea`    | `GtkTextView` in a `GtkScrolledWindow`    |
//! | `Image`       | `GtkPicture`                              |
//! | `ProgressBar` | `GtkProgressBar`                          |
//! | `Select`      | `GtkDropDown` + `GtkStringList`           |
//! | `Switch`      | `GtkSwitch`                               |
//! | `RadioGroup`  | grouped `GtkCheckButton`s in a `GtkFixed` |
//! | `NumberInput` | `GtkSpinButton`                           |
//! | `Divider`     | `GtkSeparator`                            |
//!
//! Each window hosts a `GtkFixed` as its coordinate container; the core
//! computes every frame and the backend just `put`s/`move`s widgets. Text is
//! measured with Pango so layout matches rendering exactly.
//!
//! The real implementation only compiles on Linux (the `gtk4` dependency is
//! target-gated); on other platforms [`GtkBackend::run`] returns a
//! [`AluError::Backend`] error so the crate still builds everywhere.

use aluminium_core::{AluError, Backend, UiCore};

#[cfg(target_os = "linux")]
mod linux;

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
/// app.run_with(GtkBackend::new()).unwrap();
/// ```
pub struct GtkBackend {
    _priv: (),
}

impl GtkBackend {
    /// Creates a GTK backend. Cheap; GTK itself is initialized inside
    /// [`Backend::run`] (via `gtk4::Application`), not here.
    pub fn new() -> Self {
        GtkBackend { _priv: () }
    }
}

impl Default for GtkBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl Backend for GtkBackend {
    fn run(self, core: UiCore) -> Result<(), AluError> {
        #[cfg(target_os = "linux")]
        return linux::run(core);
        #[cfg(not(target_os = "linux"))]
        {
            let _ = core;
            Err(AluError::Backend(
                "the GTK backend is only available on Linux".into(),
            ))
        }
    }
}
