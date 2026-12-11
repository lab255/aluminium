//! The native backends' test drivers as scenario drivers.
//!
//! Each backend crate has a `BackendTestDriver` (`MacosTestDriver`,
//! `Win32TestDriver`, `GtkTestDriver`). [`NativeDriver`] wraps the one for
//! the platform this build targets and implements the test kit's
//! [`TestDriverExt`](crate::TestDriverExt) for it: window actions and
//! readback through the native window, and the [`Input`](crate::Input)s
//! and accessibility dump through [`hooks`]. [`launch`] starts an app on
//! it, measuring text with the headless heuristic so native frames equal
//! headless ones.
//!
//! On a platform without a backend, `NativeDriver` and `launch` do not
//! exist; [`AVAILABLE`] says whether they do.

pub mod hooks;

#[cfg(target_os = "linux")]
mod gtk;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
pub use gtk::{launch, NativeDriver};
#[cfg(target_os = "macos")]
pub use macos::{launch, NativeDriver};
#[cfg(target_os = "windows")]
pub use windows::{launch, NativeDriver};

/// Whether this build has a native backend to run conformance against.
pub const AVAILABLE: bool = cfg!(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux"
));

/// How long a driver gets to settle after it starts, before the first step.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub(crate) const STARTUP: std::time::Duration = std::time::Duration::from_millis(300);
