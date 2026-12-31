//! How widgets look in their window's appearance: the themes, fonts and
//! brushes of the controls, applied again when it changes. Which appearance
//! a window has is `appearance.rs`.

use std::rc::Rc;

use aluminium_core::protocol::{SystemColor, WidgetKind, WindowId};

use super::palette::{high_contrast, resolve, system_rgba, Palette};
use super::state::Shared;
use super::util::colorref;

use windows::core::BOOL;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWINDOWATTRIBUTE,
};
use windows::Win32::Graphics::Gdi::{
    RedrawWindow, RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE,
};
use windows::Win32::UI::Controls::{SetWindowTheme, CLR_DEFAULT, PBM_SETBARCOLOR, PBM_SETBKCOLOR};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetClassNameW, GetWindowLongW, SendMessageW, ES_MULTILINE, GWL_STYLE,
};

/// Apply `palette` to window `window`: title bar, control themes, every
/// widget's resolved colours, then repaint everything.
pub(super) fn restyle(shared: &Rc<Shared>, window: WindowId, hwnd: HWND, palette: Palette) {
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
