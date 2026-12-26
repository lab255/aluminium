//! AppKit backend for Aluminium.
//!
//! Maps the Aluminium [backend contract](https://github.com/eliotlim/aluminium)
//! onto real AppKit widgets: `NSWindow` + a flipped `NSView` content view for
//! frame-based y-down layout, `NSTextField`/`NSButton`/`NSSlider`/
//! `NSScrollView` for the widget kinds, and `NSString` drawing APIs for text
//! measurement. See `docs/BACKEND_CONTRACT.md` in the repository for the
//! normative behavior this crate implements.
//!
//! The crate compiles on every platform: on non-macOS targets the backend is
//! a stub whose [`Backend::run`](aluminium_core::Backend::run) returns an
//! error, so the umbrella crate can depend on it unconditionally.

#[cfg(target_os = "macos")]
mod appkit;
#[cfg(target_os = "macos")]
mod fonts;
#[cfg(target_os = "macos")]
mod measure;

#[cfg(target_os = "macos")]
pub use appkit::{LogStats, MacosBackend, MacosTestDriver};
#[cfg(target_os = "macos")]
pub use measure::MacTextMeasurer;

#[cfg(not(target_os = "macos"))]
mod stub {
    use aluminium_core::{AluError, Backend, UiCore};

    /// The macOS (AppKit) backend.
    ///
    /// On this (non-macOS) target the type exists only so that dependents can
    /// compile; [`Backend::run`] always returns [`AluError::Backend`].
    pub struct MacosBackend {
        _private: (),
    }

    impl MacosBackend {
        /// Create the backend. On non-macOS targets this is a stub.
        pub fn new() -> Self {
            Self { _private: () }
        }

        /// The capabilities the backend declares when it starts: none here.
        pub fn capabilities() -> aluminium_core::Capabilities {
            aluminium_core::Capabilities::default()
        }
    }

    impl Default for MacosBackend {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Backend for MacosBackend {
        fn run(self, _core: UiCore) -> Result<(), AluError> {
            Err(AluError::Backend(
                "the AppKit backend is only available on macOS".into(),
            ))
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub use stub::MacosBackend;
