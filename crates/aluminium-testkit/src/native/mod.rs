//! The native backends' test drivers as scenario drivers.
//!
//! Each backend crate has a `BackendTestDriver` (`MacosTestDriver`,
//! `Win32TestDriver`, `GtkTestDriver`, `IosTestDriver`). [`NativeDriver`] wraps the one for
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

/// Tell a freshly started driver the system appearance is Light, through
/// its `simulate_system_appearance` hook if it has one, so a dark desktop
/// does not make it disagree with the headless shadow (which starts
/// Light). Without the hook nothing happens; AppKit is also forced Light
/// in its `launch`. A macro so that the driver's inherent method is found.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
macro_rules! start_light {
    ($driver:ident) => {{
        #[allow(unused_imports)]
        use $crate::native::hooks::DriverHooks as _;
        use $crate::native::hooks::HookOutput as _;
        let _: Result<(), String> = $driver
            .simulate_system_appearance(Some(aluminium_core::Appearance::Light))
            .into_hook();
    }};
}
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub(crate) use start_light;

#[cfg(any(target_os = "ios", target_os = "macos"))]
mod apple_web;
#[cfg(target_os = "linux")]
mod gtk;
#[cfg(target_os = "ios")]
mod ios;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;
/// The WinUI content, the other backend for Windows. It needs Microsoft's
/// files beside the program, so only a build that asks for it has it.
#[cfg(all(target_os = "windows", feature = "winui"))]
pub mod winui;

#[cfg(target_os = "linux")]
pub use gtk::{launch, launch_for_capture, launch_production, launch_with_metrics, NativeDriver};
#[cfg(target_os = "ios")]
pub use ios::{launch, NativeDriver};
#[cfg(target_os = "macos")]
pub use macos::{launch, launch_for_capture, launch_production, NativeDriver};
#[cfg(target_os = "windows")]
pub use windows::{
    launch, launch_for_capture, launch_production, launch_with_metrics, Controls, NativeDriver,
};

/// The environment a visual capture holds: reduced motion, no accent
/// override, normal contrast, text at 1x.
pub fn steady_environment() -> aluminium_core::Environment {
    let mut environment = aluminium_core::Environment::default();
    environment.reduce_motion = true;
    environment
}

/// The line a visual capture records about the platform's accent colour
/// (`None`: the backend cannot read it, or the platform reports none).
pub fn accent_line(accent: Option<aluminium_core::Rgba>) -> String {
    match accent {
        Some(c) => format!("platform accent #{:02X}{:02X}{:02X}", c.r, c.g, c.b),
        None => "platform accent not reported".to_string(),
    }
}

/// Whether this build has a native backend to run conformance against.
pub const AVAILABLE: bool = cfg!(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "ios"
));

/// Whether a test target runs on the native backend, by the `value` of
/// `ALUMINIUM_CONFORMANCE`: only if asked, as such a run opens windows and
/// takes the pointer and the keyboard. An error for a value that is neither
/// `native` nor `headless`.
pub fn asked_for(value: Option<&str>) -> Result<bool, String> {
    match value {
        Some("native") => Ok(true),
        None | Some("headless") => Ok(false),
        Some(other) => Err(format!(
            "ALUMINIUM_CONFORMANCE={other:?}: expected `native` or `headless`"
        )),
    }
}

/// [`asked_for`], of `ALUMINIUM_CONFORMANCE` in the environment.
pub fn conformance_asked_for() -> Result<bool, String> {
    let value = std::env::var_os("ALUMINIUM_CONFORMANCE");
    asked_for(value.map(|v| v.to_string_lossy().into_owned()).as_deref())
}

/// How long a driver gets to settle after it starts, before the first step.
#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "ios"
))]
pub(crate) const STARTUP: std::time::Duration = std::time::Duration::from_millis(300);
