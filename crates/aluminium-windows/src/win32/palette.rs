//! Colours: how a window paints ([`Palette`]), the system's colours, the
//! user's accent and contrast theme, and what the protocol's colours are in
//! them. `appearance.rs` says which palette a window has.

use aluminium_core::protocol::{Appearance, ColorValue, Rgba, SystemColor};

use super::util::colorref;

use windows::core::{w, PCWSTR};
use windows::Win32::Graphics::Gdi::{
    GetSysColor, COLOR_BTNFACE, COLOR_CAPTIONTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT,
    COLOR_HIGHLIGHTTEXT, COLOR_HOTLIGHT, COLOR_INACTIVECAPTIONTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT,
    SYS_COLOR_INDEX,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

/// The dark window colour (the Windows 11 dark "Mica alt" fallback).
pub(super) const DARK_FACE: Rgba = Rgba::rgb(32, 32, 32);

/// The light window colour: WinUI's `SolidBackgroundFillColorBase`
/// (#F3F3F3, the Fluent preset's window colour and Mica's light fallback),
/// in place of the classic button face (#F0F0F0).
pub(super) const LIGHT_FACE: Rgba = Rgba::rgb(243, 243, 243);

/// The dark control (edit) background.
pub(super) const DARK_CONTROL: Rgba = Rgba::rgb(43, 43, 43);

/// Text on dark windows.
pub(super) const DARK_TEXT: Rgba = Rgba::rgb(255, 255, 255);

/// The accent colour when the user's cannot be read (Windows' default blue).
const DEFAULT_ACCENT: Rgba = Rgba::rgb(0, 120, 212);

/// How a window paints: the three cases system colours and brushes
/// distinguish.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Palette {
    Light,
    Dark,
    HighContrast,
}

impl Palette {
    /// The window colour.
    pub(super) fn face(self) -> Rgba {
        match self {
            Palette::Dark => DARK_FACE,
            Palette::Light => LIGHT_FACE,
            Palette::HighContrast => sys_color(COLOR_BTNFACE),
        }
    }

    /// The accent as a fill in this palette: `Highlight` in a contrast
    /// theme, the user's accent in light, and its light shade in dark
    /// (`AccentFillColorDefault`, [`dark_accent_fill`]).
    pub(super) fn accent(self) -> Rgba {
        match self {
            Palette::HighContrast => sys_color(COLOR_HIGHLIGHT),
            Palette::Light => accent(),
            Palette::Dark => dark_accent_fill(),
        }
    }

    pub(super) fn is_dark(self) -> bool {
        self == Palette::Dark
    }
}

/// Whether a high-contrast theme is on.
pub(super) fn high_contrast() -> bool {
    #[cfg(test)]
    if CONTRAST_THEME.with(|t| t.get()).is_some() {
        return true;
    }
    let mut hc = HIGHCONTRASTW {
        cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: hc is valid for writes and its size is passed.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some(&mut hc as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && hc.dwFlags.contains(HCF_HIGHCONTRASTON)
}

/// The appearance of the high-contrast theme: dark when its window colour
/// is dark.
pub(super) fn high_contrast_appearance() -> Appearance {
    let c = sys_color(COLOR_WINDOW);
    let luma = 299 * u32::from(c.r) + 587 * u32::from(c.g) + 114 * u32::from(c.b);
    if luma < 128_000 {
        Appearance::Dark
    } else {
        Appearance::Light
    }
}

pub(super) fn registry_dword(subkey: PCWSTR, value: PCWSTR) -> Option<u32> {
    let mut data = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: data and size are valid for writes; the strings are static.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey,
            value,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    status.is_ok().then_some(data)
}

pub(super) fn sys_color(index: SYS_COLOR_INDEX) -> Rgba {
    #[cfg(test)]
    if let Some(theme) = CONTRAST_THEME.with(|t| t.get()) {
        if let Some(&(_, rgba)) = theme.iter().find(|(i, _)| *i == index) {
            return rgba;
        }
    }
    // SAFETY: plain query.
    let c = unsafe { GetSysColor(index) };
    Rgba::rgb(
        (c & 0xFF) as u8,
        ((c >> 8) & 0xFF) as u8,
        ((c >> 16) & 0xFF) as u8,
    )
}

#[cfg(test)]
thread_local! {
    /// Tests: a contrast theme standing in for the system's. While one is
    /// set, a contrast theme is on and its colours are the system colours
    /// it lists; the app learns of it as of the real one, by
    /// `WM_SETTINGCHANGE` with `SPI_SETHIGHCONTRAST`.
    pub(super) static CONTRAST_THEME:
        std::cell::Cell<Option<&'static [(SYS_COLOR_INDEX, Rgba)]>> =
        const { std::cell::Cell::new(None) };
    /// Tests: an accent colour standing in for the user's.
    pub(super) static ACCENT_OVERRIDE: std::cell::Cell<Option<Rgba>> =
        const { std::cell::Cell::new(None) };
}

/// The user's accent colour.
pub(super) fn accent() -> Rgba {
    #[cfg(test)]
    if let Some(accent) = ACCENT_OVERRIDE.with(|a| a.get()) {
        return accent;
    }
    user_accent().unwrap_or(DEFAULT_ACCENT)
}

/// WinUI's `AccentFillColorDefault` in the dark theme: the accent's light
/// shade (40% white over the accent), which takes black text. Every accent
/// fill in a dark window uses it (the drawn alert's Default button, the
/// core's prominent buttons, selection and badges through
/// `SystemColor::Accent`), so dark has one accent treatment (R5-W17).
pub(super) fn dark_accent_fill() -> Rgba {
    composite(Rgba::new(255, 255, 255, 102), accent())
}

/// The user's accent colour as the registry has it, if it does.
pub(super) fn user_accent() -> Option<Rgba> {
    // AccentColor is 0xAABBGGRR.
    registry_dword(w!("Software\\Microsoft\\Windows\\DWM"), w!("AccentColor")).map(|c| {
        Rgba::rgb(
            (c & 0xFF) as u8,
            ((c >> 8) & 0xFF) as u8,
            ((c >> 16) & 0xFF) as u8,
        )
    })
}

/// The colour of a window title the backend draws itself (a custom title
/// band, `chrome.rs`): the caption text colours of the standard title bar,
/// dimmed while the window is inactive.
pub(super) fn title_text_color(palette: Palette, active: bool) -> Rgba {
    match (palette, active) {
        (Palette::HighContrast, true) => sys_color(COLOR_CAPTIONTEXT),
        (Palette::HighContrast, false) => sys_color(COLOR_INACTIVECAPTIONTEXT),
        (Palette::Dark, true) => DARK_TEXT,
        // Windows 11's inactive caption text: about 40% white on dark,
        // 40% black on light.
        (Palette::Dark, false) => Rgba::rgb(153, 153, 153),
        (Palette::Light, true) => Rgba::rgb(0, 0, 0),
        (Palette::Light, false) => Rgba::rgb(153, 153, 153),
    }
}

/// A system colour's value, alpha included (for the core's metrics and
/// for compositing).
pub(super) fn system_rgba(color: SystemColor, palette: Palette) -> Rgba {
    use SystemColor as S;
    match palette {
        Palette::HighContrast => match color {
            S::Label => sys_color(COLOR_WINDOWTEXT),
            S::SecondaryLabel | S::TertiaryLabel | S::PlaceholderText | S::Separator => {
                sys_color(COLOR_GRAYTEXT)
            }
            S::Link => sys_color(COLOR_HOTLIGHT),
            S::Accent | S::SelectedContentBackground => sys_color(COLOR_HIGHLIGHT),
            S::TextOnAccent | S::SelectedContentText => sys_color(COLOR_HIGHLIGHTTEXT),
            S::WindowBackground => sys_color(COLOR_BTNFACE),
            S::ControlBackground => sys_color(COLOR_WINDOW),
            other => {
                aluminium_core::unhandled!("win32", "SystemColor", &other);
                other.placeholder_rgba()
            }
        },
        // Windows 11 (WinUI) text fill and stroke colours.
        Palette::Light => match color {
            S::Label => Rgba::new(0, 0, 0, 228),
            S::SecondaryLabel => Rgba::new(0, 0, 0, 158),
            S::TertiaryLabel => Rgba::new(0, 0, 0, 114),
            S::PlaceholderText => Rgba::new(0, 0, 0, 158),
            S::Link => Rgba::rgb(0, 95, 184),
            S::Accent => accent(),
            S::WindowBackground => LIGHT_FACE,
            S::ControlBackground => sys_color(COLOR_WINDOW),
            S::Separator => Rgba::new(0, 0, 0, 41),
            S::SelectedContentBackground => sys_color(COLOR_HIGHLIGHT),
            S::TextOnAccent => crate::logic::text_on(accent()),
            S::SelectedContentText => sys_color(COLOR_HIGHLIGHTTEXT),
            other => {
                aluminium_core::unhandled!("win32", "SystemColor", &other);
                other.placeholder_rgba()
            }
        },
        Palette::Dark => match color {
            S::Label => Rgba::rgb(255, 255, 255),
            S::SecondaryLabel => Rgba::new(255, 255, 255, 197),
            S::TertiaryLabel => Rgba::new(255, 255, 255, 135),
            S::PlaceholderText => Rgba::new(255, 255, 255, 197),
            S::Link => Rgba::rgb(153, 235, 255),
            S::Accent => dark_accent_fill(),
            S::WindowBackground => DARK_FACE,
            S::ControlBackground => DARK_CONTROL,
            S::Separator => Rgba::new(255, 255, 255, 41),
            S::SelectedContentBackground => dark_accent_fill(),
            S::TextOnAccent | S::SelectedContentText => crate::logic::text_on(dark_accent_fill()),
            other => {
                aluminium_core::unhandled!("win32", "SystemColor", &other);
                other.placeholder_rgba()
            }
        },
    }
}

/// Resolve a protocol colour for a window with `palette`: concrete colours
/// as given, system colours to the palette's, composited over the window
/// colour when translucent (GDI text and lines are opaque).
pub(super) fn resolve(color: ColorValue, palette: Palette) -> Rgba {
    match color {
        ColorValue::Rgba(rgba) => rgba,
        ColorValue::System(system) => {
            let c = system_rgba(system, palette);
            if c.a == 255 {
                c
            } else {
                composite(c, palette.face())
            }
        }
        other => {
            aluminium_core::unhandled!("win32", "ColorValue", &other);
            other.placeholder_rgba()
        }
    }
}

/// The palette for an effective appearance.
pub(super) fn palette_for(appearance: Appearance) -> Palette {
    if high_contrast() {
        Palette::HighContrast
    } else if appearance == Appearance::Dark {
        Palette::Dark
    } else {
        Palette::Light
    }
}

/// The text colour for a static control without its own colour in a
/// window with `palette`, if it differs from the system's.
pub(super) fn default_text(palette: Palette) -> Option<Rgba> {
    palette.is_dark().then_some(DARK_TEXT)
}

/// `colorref` of a palette's edit background, for `WM_CTLCOLOREDIT`.
pub(super) fn dark_control_colorref() -> windows::Win32::Foundation::COLORREF {
    colorref(DARK_CONTROL)
}

/// `top` composited over an opaque `under`.
pub(super) fn composite(top: Rgba, under: Rgba) -> Rgba {
    let a = u32::from(top.a);
    let mix = |t: u8, u: u8| ((u32::from(t) * a + u32::from(u) * (255 - a) + 127) / 255) as u8;
    Rgba::rgb(
        mix(top.r, under.r),
        mix(top.g, under.g),
        mix(top.b, under.b),
    )
}
