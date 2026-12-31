//! The rows of a native radio group in a dark window.
//!
//! A radio button with visual styles draws its label in its theme's text
//! colour and ignores the one its parent answers `WM_CTLCOLORSTATIC` with,
//! and the dark theme (`DarkMode_Explorer`) has no light one for it: the
//! label is black on the dark window. So in a dark window the group draws
//! its rows when they ask with `NM_CUSTOMDRAW`: the theme's own circle, and
//! the label in the window's text colour where the button puts it. Light
//! and high-contrast windows leave the button to itself.

use aluminium_core::protocol::Rgba;

use super::palette::{composite, default_text};
use super::text::get_window_text;
use super::util::colorref;
use super::widget_procs::{color_behind, palette_at};
use super::Win32Content;

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    DrawFocusRect, DrawTextW, GetTextExtentPoint32W, SelectObject, SetBkMode, SetTextColor,
    DT_CALCRECT, DT_LEFT, DT_SINGLELINE, DT_VCENTER, HGDIOBJ, TRANSPARENT,
};
use windows::Win32::UI::Controls::{
    CloseThemeData, DrawThemeBackground, GetThemePartSize, OpenThemeData, BP_RADIOBUTTON,
    CDDS_PREPAINT, CDRF_SKIPDEFAULT, HTHEME, NMCUSTOMDRAW, NMHDR, NM_CUSTOMDRAW, RBS_CHECKEDNORMAL,
    RBS_UNCHECKEDNORMAL, TS_DRAW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, BM_GETSTATE, WM_GETFONT, WM_QUERYUISTATE,
};

const BST_CHECKED: isize = 0x1;
const BST_PUSHED: isize = 0x4;
const BST_FOCUS: isize = 0x8;
const BST_HOT: isize = 0x200;
const UISF_HIDEFOCUS: isize = 0x1;

/// A disabled label's share of the text colour (36%, WinUI's dark
/// `TextFillColorDisabled`).
const DISABLED_ALPHA: u8 = 92;

/// Answer a row's `WM_NOTIFY` to its group `group`: `None` leaves the row
/// to draw itself.
pub(super) fn notify(shared: &Win32Content, group: HWND, lparam: LPARAM) -> Option<LRESULT> {
    let header = lparam.0 as *const NMHDR;
    if header.is_null() {
        return None;
    }
    // SAFETY: for WM_NOTIFY, lparam points at a live NMHDR, which heads an
    // NMCUSTOMDRAW for this code.
    let draw = unsafe {
        if (*header).code != NM_CUSTOMDRAW {
            return None;
        }
        &*(lparam.0 as *const NMCUSTOMDRAW)
    };
    if draw.dwDrawStage != CDDS_PREPAINT {
        return None;
    }
    let (text, behind) = {
        let st = shared.state.borrow();
        (
            default_text(palette_at(&st, group))?,
            color_behind(&st, group),
        )
    };
    let row = draw.hdr.hwndFrom;
    // SAFETY: a live button of this thread; the theme is closed below.
    let theme = unsafe { OpenThemeData(Some(row), w!("Button")) };
    if theme.is_invalid() {
        return None; // no visual styles: the parent's colour is used
    }
    let drawn = paint(draw, row, theme, text, behind);
    // SAFETY: opened above.
    unsafe {
        let _ = CloseThemeData(theme);
    }
    drawn.then_some(LRESULT(CDRF_SKIPDEFAULT as isize))
}

fn paint(draw: &NMCUSTOMDRAW, row: HWND, theme: HTHEME, text: Rgba, behind: Rgba) -> bool {
    let hdc = draw.hdc;
    let rect = draw.rc;
    // SAFETY: queries on a live button, and GDI and theme calls on the
    // paint DC of this notification; what is selected into it is put back.
    unsafe {
        let state = SendMessageW(row, BM_GETSTATE, None, None).0;
        let ui = SendMessageW(row, WM_QUERYUISTATE, None, None).0;
        let enabled = IsWindowEnabled(row).as_bool();
        // Normal, hot, pressed and disabled follow each other.
        let part_state = if state & BST_CHECKED != 0 {
            RBS_CHECKEDNORMAL.0
        } else {
            RBS_UNCHECKEDNORMAL.0
        } + match () {
            _ if !enabled => 3,
            _ if state & BST_PUSHED != 0 => 2,
            _ if state & BST_HOT != 0 => 1,
            _ => 0,
        };
        let part = BP_RADIOBUTTON.0;
        let Ok(size) = GetThemePartSize(theme, Some(hdc), part, part_state, None, TS_DRAW) else {
            return false;
        };
        let top = rect.top + (rect.bottom - rect.top - size.cy) / 2;
        let circle = RECT {
            left: rect.left,
            top,
            right: rect.left + size.cx,
            bottom: top + size.cy,
        };
        if DrawThemeBackground(theme, hdc, part, part_state, &circle, None).is_err() {
            return false;
        }

        let font = SendMessageW(row, WM_GETFONT, None, None).0;
        let old_font = SelectObject(hdc, HGDIOBJ(font as *mut _));
        let old_mode = SetBkMode(hdc, TRANSPARENT);
        let color = if enabled {
            text
        } else {
            let faint = Rgba {
                a: DISABLED_ALPHA,
                ..text
            };
            composite(faint, behind)
        };
        let old_color = SetTextColor(hdc, colorref(color));
        // The button leaves half a digit between its circle and label.
        let mut digit = SIZE::default();
        let _ = GetTextExtentPoint32W(hdc, &[u16::from(b'0')], &mut digit);
        let mut label = RECT {
            left: circle.right + digit.cx / 2,
            ..rect
        };
        // With its `&&`, as the button reads it.
        let mut title: Vec<u16> = get_window_text(row).encode_utf16().collect();
        if !title.is_empty() {
            DrawTextW(
                hdc,
                &mut title,
                &mut label,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
            if state & BST_FOCUS != 0 && ui & UISF_HIDEFOCUS == 0 {
                let mut focus = label;
                DrawTextW(
                    hdc,
                    &mut title,
                    &mut focus,
                    DT_LEFT | DT_SINGLELINE | DT_CALCRECT,
                );
                let height = focus.bottom - focus.top;
                focus.top = rect.top + (rect.bottom - rect.top - height) / 2;
                focus.bottom = focus.top + height;
                focus.left -= 1;
                focus.right = (focus.right + 1).min(rect.right);
                let _ = DrawFocusRect(hdc, &focus);
            }
        }
        SetTextColor(hdc, old_color);
        SetBkMode(
            hdc,
            windows::Win32::Graphics::Gdi::BACKGROUND_MODE(old_mode as u32),
        );
        SelectObject(hdc, old_font);
    }
    true
}
