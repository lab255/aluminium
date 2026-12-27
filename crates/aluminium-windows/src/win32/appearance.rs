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

use aluminium_core::protocol::{
    Appearance, ColorValue, Event, Rgba, SystemColor, WidgetKind, WindowAppearance,
    WindowBackground, WindowId,
};

use super::dispatch::dispatch_event;
use super::state::{Shared, State};
use super::util::{colorref, key};

use windows::core::BOOL;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWINDOWATTRIBUTE,
};
use windows::Win32::Graphics::Gdi::{
    GetSysColor, RedrawWindow, COLOR_BTNFACE, COLOR_CAPTIONTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT,
    COLOR_HIGHLIGHTTEXT, COLOR_HOTLIGHT, COLOR_INACTIVECAPTIONTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT,
    RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE, SYS_COLOR_INDEX,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::Controls::{SetWindowTheme, CLR_DEFAULT, PBM_SETBARCOLOR, PBM_SETBKCOLOR};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetClassNameW, GetWindowLongW, SendMessageW, SystemParametersInfoW,
    ES_MULTILINE, GWL_STYLE, SPI_GETHIGHCONTRAST, SPI_SETHIGHCONTRAST,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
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
fn high_contrast_appearance() -> Appearance {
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
    super::widgets::composite(Rgba::new(255, 255, 255, 102), accent())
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

/// How a window paints: the three cases system colours and brushes
/// distinguish.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Palette {
    Light,
    Dark,
    HighContrast,
}

impl Palette {
    pub(super) fn of(st: &State, window: WindowId) -> Palette {
        st.windows
            .get(&window.0)
            .map_or(Palette::Light, |w| w.palette)
    }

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
                super::widgets::composite(c, palette.face())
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
    let (hwnd, requested, reported, old_palette) = {
        let mut st = shared.state.borrow_mut();
        let Some(w) = st.windows.get_mut(&window.0) else {
            return;
        };
        if let Some(r) = requested {
            w.appearance = r;
        }
        (w.hwnd, w.appearance, w.reported_appearance, w.palette)
    };
    let appearance = effective(shared, requested);
    let palette = palette_for(appearance);
    if force || reported.is_none() || palette != old_palette {
        if let Some(w) = shared.state.borrow_mut().windows.get_mut(&window.0) {
            w.palette = palette;
        }
        restyle(shared, window, hwnd, palette);
    }
    if reported != Some(appearance) {
        if let Some(w) = shared.state.borrow_mut().windows.get_mut(&window.0) {
            w.reported_appearance = Some(appearance);
        }
        dispatch_event(
            shared,
            Event::WindowAppearanceChanged { window, appearance },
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
    let window = shared.state.borrow().window_ids.get(&key(hwnd)).copied();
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

/// Apply `palette` to window `window`: title bar, control themes, every
/// widget's resolved colours, then repaint everything.
fn restyle(shared: &Rc<Shared>, window: WindowId, hwnd: HWND, palette: Palette) {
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
    theme_subtree(hwnd, palette.is_dark());
    let ids: Vec<_> = {
        let st = shared.state.borrow();
        st.widgets
            .iter()
            .filter(|(_, w)| w.window == window)
            .map(|(id, _)| *id)
            .collect()
    };
    {
        let mut st = shared.state.borrow_mut();
        for id in &ids {
            if let Some(w) = st.widgets.get_mut(id) {
                w.color = w.color_value.map(|c| resolve(c, palette));
                w.background = w.background_value.map(|c| resolve(c, palette));
                w.border_color = w.border_value.map(|c| resolve(c, palette));
            }
        }
    }
    // Surface fills composite over the window colour: refresh the
    // outermost surfaces (each refreshes the ones inside it).
    let outer: Vec<_> = {
        let st = shared.state.borrow();
        ids.iter()
            .filter(|id| {
                st.widgets.get(id).is_some_and(|w| {
                    w.kind == WidgetKind::Surface
                        && super::widgets::enclosing_surface(&st, w.parent).is_none()
                })
            })
            .map(|id| aluminium_core::protocol::WidgetId(*id))
            .collect()
    };
    for id in outer {
        super::widgets::refresh_surface_fill(shared, id);
    }
    // A theme change (WM_THEMECHANGED) makes a combo box derive its field
    // height from the font again: fit each Select back to its frame.
    let selects: Vec<_> = {
        let st = shared.state.borrow();
        ids.iter()
            .filter(|id| {
                st.widgets
                    .get(id)
                    .is_some_and(|w| w.kind == WidgetKind::Select)
            })
            .map(|id| aluminium_core::protocol::WidgetId(*id))
            .collect()
    };
    for id in selects {
        super::widgets::fit_select_field(shared, id);
    }
    // Images are composited over the window colour.
    let images: Vec<_> = {
        let st = shared.state.borrow();
        ids.iter()
            .filter(|id| st.widgets.get(id).is_some_and(|w| w.image.is_some()))
            .map(|id| aluminium_core::protocol::WidgetId(*id))
            .collect()
    };
    for id in images {
        super::images::refresh_image(shared, id, true);
    }
    // SAFETY: hwnd is live.
    unsafe {
        let _ = RedrawWindow(
            Some(hwnd),
            None,
            None,
            RDW_ERASE | RDW_INVALIDATE | RDW_FRAME | RDW_ALLCHILDREN,
        );
    }
    super::behind::changed(&mut shared.state.borrow_mut(), None);
    if !shared.dispatching.get() {
        super::behind::refresh(shared);
        super::list_focus::update(shared);
    }
}

/// Give `hwnd` and every window inside it the dark (or default) theme for
/// its class.
pub(super) fn theme_subtree(hwnd: HWND, dark: bool) {
    theme_one(hwnd, dark);
    unsafe extern "system" fn visit(child: HWND, dark: LPARAM) -> BOOL {
        theme_one(child, dark.0 != 0);
        BOOL::from(true)
    }
    // SAFETY: the callback only themes the windows it is handed.
    unsafe {
        let _ = EnumChildWindows(Some(hwnd), Some(visit), LPARAM(isize::from(dark)));
    }
}

/// The dark theme for one window, by class (`None` keeps the default).
/// A multi-line edit takes Explorer's dark theme, whose scroll bars are
/// dark (the common-file-dialog theme darkens only the field).
fn dark_theme_for(class: &str, multiline: bool) -> Option<PCWSTR> {
    match class.to_ascii_lowercase().as_str() {
        "button" | "msctls_updown32" | "aluminiumscroll" => Some(w!("DarkMode_Explorer")),
        "edit" if multiline => Some(w!("DarkMode_Explorer")),
        "edit" | "combobox" => Some(w!("DarkMode_CFD")),
        _ => None,
    }
}

/// A progress bar draws without visual styles in both appearances, so it
/// takes colours: the accent on a track of the separator colour (the
/// themed bar is green on a light trough even in a dark window).
pub(super) fn style_progress_bar(hwnd: HWND, palette: Palette) {
    if palette == Palette::HighContrast {
        // The contrast theme's own colours: the default theme and
        // CLR_DEFAULT, which draw in the system's highlight and face.
        // SAFETY: hwnd is a live progress bar.
        unsafe {
            let _ = SetWindowTheme(hwnd, PCWSTR::null(), PCWSTR::null());
            SendMessageW(
                hwnd,
                PBM_SETBARCOLOR,
                None,
                Some(LPARAM(CLR_DEFAULT as u32 as isize)),
            );
            SendMessageW(
                hwnd,
                PBM_SETBKCOLOR,
                None,
                Some(LPARAM(CLR_DEFAULT as u32 as isize)),
            );
        }
        return;
    }
    let track =
        super::widgets::composite(system_rgba(SystemColor::Separator, palette), palette.face());
    // AccentFillColorDefault, like every accent fill: the light shade in
    // dark (R5-W17).
    let fill = palette.accent();
    // SAFETY: hwnd is a live progress bar; empty theme names turn visual
    // styles off for it.
    unsafe {
        let _ = SetWindowTheme(hwnd, w!(""), w!(""));
        SendMessageW(
            hwnd,
            PBM_SETBARCOLOR,
            None,
            Some(LPARAM(colorref(fill).0 as isize)),
        );
        SendMessageW(
            hwnd,
            PBM_SETBKCOLOR,
            None,
            Some(LPARAM(colorref(track).0 as isize)),
        );
    }
}

fn theme_one(hwnd: HWND, dark: bool) {
    let mut buf = [0u16; 64];
    // SAFETY: the buffer is valid for writes.
    let len = unsafe { GetClassNameW(hwnd, &mut buf) }.max(0) as usize;
    let class = String::from_utf16_lossy(&buf[..len]);
    if class.eq_ignore_ascii_case("msctls_progress32") {
        let palette = if high_contrast() {
            Palette::HighContrast
        } else if dark {
            Palette::Dark
        } else {
            Palette::Light
        };
        style_progress_bar(hwnd, palette);
        return;
    }
    if class.eq_ignore_ascii_case("msctls_trackbar32") {
        // A trackbar keeps the background it fetched with
        // WM_CTLCOLORSTATIC; re-applying its (default) theme sends
        // WM_THEMECHANGED, after which it fetches the new appearance's.
        // SAFETY: hwnd is a live trackbar.
        unsafe {
            let _ = SetWindowTheme(hwnd, PCWSTR::null(), PCWSTR::null());
        }
        return;
    }
    // SAFETY: plain query on a live window.
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
    let multiline = style & ES_MULTILINE as u32 != 0;
    let Some(theme) = dark_theme_for(&class, multiline) else {
        return;
    };
    // SAFETY: hwnd is live; the theme names are static strings. Null
    // restores the class's default theme.
    unsafe {
        let _ = SetWindowTheme(
            hwnd,
            if dark { theme } else { PCWSTR::null() },
            PCWSTR::null(),
        );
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
