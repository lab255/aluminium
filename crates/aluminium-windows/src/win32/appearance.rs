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
    Appearance, Event, SystemColor, WidgetKind, WindowAppearance, WindowBackground, WindowId,
};

use super::dispatch::dispatch_event;
use super::palette::{
    high_contrast, high_contrast_appearance, palette_for, registry_dword, resolve, system_rgba,
    Palette,
};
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
    RedrawWindow, RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE,
};
use windows::Win32::UI::Controls::{SetWindowTheme, CLR_DEFAULT, PBM_SETBARCOLOR, PBM_SETBKCOLOR};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetClassNameW, GetWindowLongW, SendMessageW, ES_MULTILINE, GWL_STYLE,
    SPI_SETHIGHCONTRAST,
};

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
    let (hwnd, requested, reported, old_palette) = {
        let mut st = shared.state.borrow_mut();
        let Some(w) = st.shell.windows.get_mut(&window.0) else {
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
        if let Some(w) = shared.state.borrow_mut().shell.windows.get_mut(&window.0) {
            w.palette = palette;
        }
        restyle(shared, window, hwnd, palette);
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
        st.content
            .widgets
            .iter()
            .filter(|(_, w)| w.window == window)
            .map(|(id, _)| *id)
            .collect()
    };
    {
        let mut st = shared.state.borrow_mut();
        for id in &ids {
            if let Some(w) = st.content.widgets.get_mut(id) {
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
                st.content.widgets.get(id).is_some_and(|w| {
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
                st.content
                    .widgets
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
            .filter(|id| {
                st.content
                    .widgets
                    .get(id)
                    .is_some_and(|w| w.image.is_some())
            })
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
        super::palette::composite(system_rgba(SystemColor::Separator, palette), palette.face());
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

impl Palette {
    pub(super) fn of(st: &State, window: WindowId) -> Palette {
        st.shell
            .windows
            .get(&window.0)
            .map_or(Palette::Light, |w| w.palette)
    }
}
