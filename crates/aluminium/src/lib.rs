//! # Aluminium
//!
//! Cross-platform UI with **real native widgets**: a reactive Rust core maps
//! a platform-agnostic view tree onto AppKit (macOS), GTK 4 (Linux), and
//! Win32 (Windows). TypeScript is a first-class app language via the `alu`
//! runner; Rust apps use this crate directly.
//!
//! ```no_run
//! use aluminium::prelude::*;
//!
//! fn main() -> Result<(), aluminium::AluError> {
//!     App::new()
//!         .window(Window::new("Counter", || {
//!             let count = signal(0);
//!             Column::new()
//!                 .padding(16.0)
//!                 .gap(12.0)
//!                 .child(Text::dynamic(move || format!("Count: {}", count.get())).font_size(24.0))
//!                 .child(Button::new("Increment").on_click(move || count.update(|c| *c += 1)))
//!                 .into()
//!         }))
//!         .run()
//! }
//! ```
//!
//! [`AppExt::run`] selects the native backend for the current platform; set
//! `ALUMINIUM_HEADLESS=1` to run the headless backend instead (build the UI,
//! validate it, exit — useful in CI).

pub use aluminium_core::*;

/// Extends [`App`] with automatic platform-backend selection.
pub trait AppExt {
    /// Run using the native backend for the current platform.
    fn run(self) -> Result<(), AluError>;
}

impl AppExt for App {
    fn run(self) -> Result<(), AluError> {
        if std::env::var_os("ALUMINIUM_HEADLESS").is_some() {
            return self.run_with(aluminium_core::headless::HeadlessBackend);
        }
        #[cfg(target_os = "macos")]
        {
            self.run_with(aluminium_macos::MacosBackend::new())
        }
        #[cfg(target_os = "linux")]
        {
            self.run_with(aluminium_gtk::GtkBackend::new())
        }
        #[cfg(target_os = "windows")]
        {
            self.run_with(aluminium_windows::WindowsBackend::new())
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        {
            Err(AluError::Backend(
                "no native backend for this platform; set ALUMINIUM_HEADLESS=1".into(),
            ))
        }
    }
}

/// Everything an app typically needs, including [`AppExt`].
pub mod prelude {
    pub use crate::AppExt;
    pub use aluminium_core::prelude::*;
}
