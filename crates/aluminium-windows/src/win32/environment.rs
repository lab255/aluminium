//! `Event::EnvironmentChanged`: the user's motion, contrast, accent and
//! text-size settings.
//!
//! * `reduce_motion` — `SPI_GETCLIENTAREAANIMATION` off ("Animation
//!   effects" in Settings).
//! * `increase_contrast` — `SPI_GETHIGHCONTRAST` on (a contrast theme).
//! * `accent` — `AccentColor` under `HKCU\Software\Microsoft\Windows\DWM`.
//! * `text_scale` — `TextScaleFactor` (a percentage, 100 to 225) under
//!   `HKCU\Software\Microsoft\Accessibility` ("Text size"), 1.0 without
//!   one.
//!
//! The session reports it after the initial batch if it differs from the
//! defaults, then re-reads it whenever a setting changes: Windows
//! broadcasts `WM_SETTINGCHANGE` and `WM_DWMCOLORIZATIONCOLORCHANGED` to
//! top-level windows, which the hidden broadcast window
//! (`lifecycle.rs`) receives even with no app window open. Only a
//! different environment is reported.

use std::rc::Rc;

use aluminium_core::protocol::{Environment, Event};

use super::appearance::{high_contrast, registry_dword, user_accent};
use super::dispatch::dispatch_event;
use super::state::Shared;

use windows::core::{w, BOOL};
use windows::Win32::Foundation::LPARAM;
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

/// `WM_DWMCOLORIZATIONCOLORCHANGED`: the accent (colorization) colour
/// changed.
pub(super) const WM_DWMCOLORIZATIONCOLORCHANGED: u32 = 0x0320;

/// The environment as the system has it now (or as a test driver set it).
pub(super) fn read(shared: &Shared) -> Environment {
    if let Some(environment) = shared.environment_override.get() {
        return environment;
    }
    let mut animation = BOOL(1);
    // SAFETY: animation is valid for writes.
    let animation_known = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut animation as *mut BOOL as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    let text_scale = registry_dword(
        w!("Software\\Microsoft\\Accessibility"),
        w!("TextScaleFactor"),
    )
    .filter(|percent| (100..=500).contains(percent))
    .map_or(1.0, |percent| percent as f32 / 100.0);
    let mut environment = Environment::default();
    environment.reduce_motion = animation_known && !animation.as_bool();
    environment.increase_contrast = high_contrast();
    environment.accent = user_accent();
    environment.text_scale = text_scale;
    environment
}

/// After the initial batch: report the environment if it is not the
/// default one the core assumes.
pub(super) fn report_initial(shared: &Rc<Shared>) {
    let environment = read(shared);
    shared.environment.set(Environment::default());
    if environment != Environment::default() {
        report(shared, environment);
    }
}

/// A setting may have changed: re-read, and report a different
/// environment, or the same one after a change to the user's Region
/// settings (`region`): the core then reads `calendar_locale` again if a
/// date picker uses it. The locale is not read here: an app without a
/// picker never reads it.
pub(super) fn refresh(shared: &Rc<Shared>, region: bool) {
    let environment = read(shared);
    if region || environment != shared.environment.get() {
        report(shared, environment);
    }
}

/// Whether a `WM_SETTINGCHANGE` with `lparam` tells of a change to the
/// Region settings: Windows names the area `intl`.
pub(super) fn is_region(lparam: LPARAM) -> bool {
    if lparam.0 == 0 {
        return false;
    }
    // SAFETY: Windows passes a NUL-terminated string, or none, with this
    // message.
    let area = unsafe { windows::core::PCWSTR(lparam.0 as *const u16).to_string() };
    area.is_ok_and(|area| area.eq_ignore_ascii_case("intl"))
}

fn report(shared: &Rc<Shared>, environment: Environment) {
    shared.environment.set(environment);
    dispatch_event(shared, Event::EnvironmentChanged(environment));
}
