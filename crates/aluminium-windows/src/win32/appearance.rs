//! Light and dark appearance, high contrast, system colours and the window
//! backdrop.
//!
//! **Effective appearance.** A window's appearance is its override
//! (`CreateWindow`'s `appearance`, then `SetWindowAppearance`), or the
//! system's when the override is `System`. The system's is the
//! "default app mode" (`AppsUseLightTheme` under
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize`);
//! under high contrast it is whatever the contrast theme is (its window
//! colour's lightness), and overrides do not apply: high contrast always
//! wins. The test driver can stand in for the system setting
//! (`Shared::system_override`).
//!
//! The effective appearance is reported with `WindowAppearanceChanged`
//! once the window exists, and again whenever it changes: on
//! `SetWindowAppearance`, and on `WM_SETTINGCHANGE` for
//! `"ImmersiveColorSet"` (the user switched app mode) or a high-contrast
//! change, which Windows broadcasts to every top-level window.
//!
//! **Dark windows** (dark, and not high contrast):
//!
//! * the title bar is dark (`DWMWA_USE_IMMERSIVE_DARK_MODE`);
//! * common controls use the system's dark themes (`DarkMode_Explorer` for
//!   buttons, check boxes, radio rows, up-downs and scroll bars,
//!   `DarkMode_CFD` for edits and combo boxes);
//! * the window, containers and static controls paint the dark window
//!   colour, edits the dark control colour, and labels without a colour
//!   draw light text (`WM_CTLCOLOR*`).
//!
//! A check box's label is light with its dark theme; a radio button's is
//! not, so the group draws its rows itself (`radio_paint.rs`).
//!
//! **High contrast** paints with the system colours (`GetSysColor`)
//! everywhere and turns the dark title bar and dark themes off.
//!
//! **System colours** (`ColorValue::System`) resolve per window:
//! the Windows 11 text-fill and stroke values for light and dark, the
//! user's accent colour (`AccentColor` under `HKCU\...\DWM`), and the
//! `GetSysColor` colours under high contrast. Colours with alpha are
//! composited over the window colour, since GDI draws opaque text. They
//! are re-resolved when the window's appearance changes and on every
//! colour setting change (a new accent colour or high-contrast scheme
//! keeps the palette but changes the colours).
//!
//! **Backdrop.** `WindowBackground::Glass` asks for Mica
//! (`DWMWA_SYSTEMBACKDROP_TYPE`, Windows 11 22H2 and later; ignored
//! elsewhere). The client area is painted opaque (GDI controls cannot draw
//! over a backdrop), so Mica shows in the title bar only.

use std::rc::Rc;

use aluminium_core::protocol::{Appearance, Event, WindowAppearance, WindowBackground, WindowId};

use super::dispatch::dispatch_event;
use super::palette::{
    high_contrast, high_contrast_appearance, palette_for, registry_dword, Palette,
};
use super::state::{Shared, State};
use super::util::key;

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWINDOWATTRIBUTE,
};
use windows::Win32::Graphics::Gdi::{
    RedrawWindow, RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE,
};
use windows::Win32::UI::WindowsAndMessaging::SPI_SETHIGHCONTRAST;

/// The `WM_SETTINGCHANGE` area Windows names when the app mode changes.
pub(super) const IMMERSIVE_COLOR_SET: PCWSTR = w!("ImmersiveColorSet");

/// The system's light/dark app mode, or the test driver's stand-in.
pub(super) fn system_appearance(shared: &Shared) -> Appearance {
    if let Some(appearance) = shared.system_override.get() {
        return appearance;
    }
    if high_contrast() {
        return high_contrast_appearance();
    }
    match registry_dword(
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
        w!("AppsUseLightTheme"),
    ) {
        Some(0) => Appearance::Dark,
        _ => Appearance::Light,
    }
}

/// The effective appearance of a window with `requested`.
fn effective(shared: &Shared, requested: WindowAppearance) -> Appearance {
    if high_contrast() && shared.system_override.get().is_none() {
        return high_contrast_appearance();
    }
    match requested {
        WindowAppearance::Light => Appearance::Light,
        WindowAppearance::Dark => Appearance::Dark,
        WindowAppearance::System => system_appearance(shared),
        other => {
            aluminium_core::unhandled!("win32", "WindowAppearance", &other);
            system_appearance(shared)
        }
    }
}

/// Ask for Mica behind a `Glass` window (title bar; see the module docs).
pub(super) fn apply_backdrop(hwnd: HWND, background: WindowBackground) {
    if background == WindowBackground::Glass {
        let kind = DWMSBT_MAINWINDOW;
        // SAFETY: hwnd is live; the attribute value outlives the call. Older
        // Windows rejects the attribute, which is fine.
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                &kind as *const _ as *const _,
                std::mem::size_of_val(&kind) as u32,
            );
        }
    }
}

/// Set the window's override (`None` keeps the current one), work out its
/// effective appearance, restyle it if that changed, and report a change
/// (or the first value).
pub(super) fn update_window(
    shared: &Rc<Shared>,
    window: WindowId,
    requested: Option<WindowAppearance>,
) {
    update(shared, window, requested, false);
}

/// `update_window`, restyling even when the palette is unchanged if
/// `force` (the colours behind it may have changed).
fn update(shared: &Rc<Shared>, window: WindowId, requested: Option<WindowAppearance>, force: bool) {
    let (requested, reported, old_palette) = {
        let mut st = shared.state.borrow_mut();
        let Some(w) = st.shell.windows.get_mut(&window.0) else {
            return;
        };
        if let Some(r) = requested {
            w.appearance = r;
        }
        (w.appearance, w.reported_appearance, w.palette)
    };
    let appearance = effective(shared, requested);
    let palette = palette_for(appearance);
    if force || reported.is_none() || palette != old_palette {
        if let Some(w) = shared.state.borrow_mut().shell.windows.get_mut(&window.0) {
            w.palette = palette;
        }
        restyle(shared, window, palette);
    }
    if reported != Some(appearance) {
        if let Some(w) = shared.state.borrow_mut().shell.windows.get_mut(&window.0) {
            w.reported_appearance = Some(appearance);
        }
        dispatch_event(
            shared,
            Event::WindowAppearanceChanged { window, appearance },
        );
    }
}

/// Apply `palette` to window `window`: its title bar and the fields of its
/// toolbar, then its content, and repaint all of it.
fn restyle(shared: &Shared, window: WindowId, palette: Palette) {
    let hwnd = {
        let st = shared.state.borrow();
        st.shell.windows.get(&window.0).map(|w| w.hwnd)
    };
    let Some(hwnd) = hwnd else {
        return;
    };
    let dark = BOOL::from(palette.is_dark());
    // SAFETY: hwnd is live; the value outlives the call. Builds before
    // Windows 10 20H1 used attribute 19 for the same switch.
    unsafe {
        let size = std::mem::size_of::<BOOL>() as u32;
        let ptr = &dark as *const BOOL as *const _;
        if DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, ptr, size).is_err() {
            let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(19), ptr, size);
        }
    }
    super::command_bar::theme_fields(shared, window, palette.is_dark());
    shared.content().appearance(window);
    // SAFETY: hwnd is live.
    unsafe {
        let _ = RedrawWindow(
            Some(hwnd),
            None,
            None,
            RDW_ERASE | RDW_INVALIDATE | RDW_FRAME | RDW_ALLCHILDREN,
        );
    }
}

/// A system setting changed (`WM_SETTINGCHANGE` to top-level `hwnd`):
/// re-evaluate the window if it was the app mode or high contrast.
pub(super) fn on_setting_change(shared: &Rc<Shared>, hwnd: HWND, action: u32, area: LPARAM) {
    let relevant = action == SPI_SETHIGHCONTRAST.0 || is_immersive_color_set(area);
    if !relevant {
        return;
    }
    let window = shared
        .state
        .borrow()
        .shell
        .window_ids
        .get(&key(hwnd))
        .copied();
    if let Some(window) = window {
        // Restyle even if the palette stays: the accent colour (also an
        // ImmersiveColorSet change) or the high-contrast scheme's colours
        // may have changed under it, and system colours re-resolve.
        update(shared, window, None, true);
    }
}

pub(super) fn is_immersive_color_set(area: LPARAM) -> bool {
    if area.0 == 0 {
        return false;
    }
    // SAFETY: for WM_SETTINGCHANGE a non-null lParam is a NUL-terminated
    // UTF-16 string. Units are read one at a time, and unit `i` only after
    // units `0..i` matched non-NUL units, so no read passes the string's
    // terminator however short it is ("intl", say).
    unsafe { matches_wide(area.0 as *const u16, "ImmersiveColorSet") }
}

/// Whether the NUL-terminated UTF-16 string at `ptr` is exactly `expected`,
/// reading no unit past its terminator or its first mismatch.
///
/// # Safety
/// `ptr` must point at a NUL-terminated UTF-16 string.
pub(super) unsafe fn matches_wide(ptr: *const u16, expected: &str) -> bool {
    let mut i = 0;
    for unit in expected.encode_utf16() {
        // SAFETY: units 0..i matched non-NUL units of `expected`, so unit
        // `i` is within the string (at worst its terminator).
        if unsafe { *ptr.add(i) } != unit {
            return false;
        }
        i += 1;
    }
    // SAFETY: as above.
    unsafe { *ptr.add(i) == 0 }
}

impl Palette {
    pub(super) fn of(st: &State, window: WindowId) -> Palette {
        st.shell
            .windows
            .get(&window.0)
            .map_or(Palette::Light, |w| w.palette)
    }
}
