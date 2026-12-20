//! Placeholders drawn by the backend (wave 5 R5-W19).
//!
//! A single-line `EDIT` shows its cue banner (`EM_SETCUEBANNER`) in a
//! colour of comctl32's choosing, #575757 in every appearance: 7:1 on a
//! light field but 1.6:1 to 1.9:1 on a dark one, and unchanged by a
//! contrast theme. The cue banner cannot be recoloured (the `EDIT` takes
//! neither `WM_CTLCOLOREDIT`'s text colour nor any message for it), so the
//! editors' subclasses (`subclass.rs`, and the command bar's search fields)
//! paint an empty field themselves: the field's fill, as the parent
//! answers `WM_CTLCOLOREDIT`, and the cue banner's text in the placeholder
//! colour the caller passes, inside the `EDIT`'s formatting rectangle,
//! where the stock banner sits.
//!
//! The cue banner stays set: it is still the field's placeholder for UI
//! Automation and `EM_GETCUEBANNER`; only its drawing moves here. The
//! placeholder shows while the field is empty, focused or not, as it was
//! (`EM_SETCUEBANNER` with `TRUE`) and as WinUI's does.
//!
//! The colour is the palette's placeholder text (`SystemColor::
//! PlaceholderText`, which the Fluent preset's placeholder token is):
//! WinUI's `TextFillColorSecondary` (62% black in light, 77% white in
//! dark) composited over the field, and the contrast theme's `WindowText` (the
//! Fluent preset's placeholder token there, as WinUI maps it).
//! A disabled field's is dimmer: WinUI's `TextFillColorDisabled` (36%
//! black in light, 36% white in dark) over the field, and the contrast
//! theme's `GrayText`. (The parent's answer to a disabled `EDIT`'s
//! `WM_CTLCOLORSTATIC` sets the field's ordinary text colour, which drew
//! the placeholder brighter than an enabled field's.)

use aluminium_core::protocol::{Rgba, SystemColor};

use super::appearance::{system_rgba, Palette};
use super::util::colorref;
use super::widgets::composite;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, DrawTextW, EndPaint, FillRect, GetObjectW, GetSysColorBrush, SelectObject,
    SetBkMode, SetTextColor, COLOR_WINDOW, DRAW_TEXT_FORMAT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT,
    DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, HBRUSH, HDC, HFONT, HGDIOBJ, LOGBRUSH, PAINTSTRUCT,
    TRANSPARENT,
};
use windows::Win32::UI::Controls::{EM_GETCUEBANNER, EM_GETRECT};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetParent, GetWindowLongPtrW, GetWindowTextLengthW, SendMessageW, ES_CENTER,
    ES_MULTILINE, ES_READONLY, ES_RIGHT, GWL_STYLE, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_GETFONT,
    WM_PAINT, WM_PRINTCLIENT,
};

/// An enabled field's placeholder colour in `palette`, before compositing
/// over the field: `TextFillColorSecondary`, `WindowText` in a contrast
/// theme (as WinUI maps it, and as the core's `Placeholder` token resolves
/// there). `GrayText` is a contrast theme's disabled text: an enabled
/// placeholder in it read 6.69:1 where the token promised more.
pub(super) fn color(palette: Palette) -> Rgba {
    match palette {
        Palette::HighContrast => system_rgba(SystemColor::Label, palette),
        _ => system_rgba(SystemColor::PlaceholderText, palette),
    }
}

/// A disabled field's placeholder colour in `palette`, before compositing
/// over the field: `TextFillColorDisabled`, `GrayText` in a contrast theme.
pub(super) fn disabled_color(palette: Palette) -> Rgba {
    match palette {
        Palette::Light => Rgba::new(0, 0, 0, 92),
        Palette::Dark => Rgba::new(255, 255, 255, 93),
        Palette::HighContrast => system_rgba(SystemColor::PlaceholderText, palette),
    }
}

/// The placeholder colour of a field that is `enabled` or not.
pub(super) fn color_for(palette: Palette, enabled: bool) -> Rgba {
    if enabled {
        color(palette)
    } else {
        disabled_color(palette)
    }
}

/// `edit`'s cue banner, or `None` when it has none.
pub(super) fn cue_banner(edit: HWND) -> Option<Vec<u16>> {
    let mut buf = [0u16; 512];
    // SAFETY: the buffer outlives the call; its length is passed.
    let ok = unsafe {
        SendMessageW(
            edit,
            EM_GETCUEBANNER,
            Some(WPARAM(buf.as_mut_ptr() as usize)),
            Some(LPARAM(buf.len() as isize)),
        )
    };
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    (ok.0 != 0 && len > 0).then(|| buf[..len].to_vec())
}

/// A solid brush's colour.
fn brush_color(brush: HBRUSH) -> Option<Rgba> {
    let mut lb = LOGBRUSH::default();
    // SAFETY: `lb` is a LOGBRUSH and its size is passed.
    let n = unsafe {
        GetObjectW(
            HGDIOBJ(brush.0),
            std::mem::size_of::<LOGBRUSH>() as i32,
            Some(&mut lb as *mut LOGBRUSH as *mut _),
        )
    };
    let c = lb.lbColor.0;
    (n != 0).then(|| Rgba::rgb(c as u8, (c >> 8) as u8, (c >> 16) as u8))
}

/// Paint empty single-line `edit` with its placeholder in `placeholder`
/// (composited over the field's fill; the caller picks it for the field's
/// enabled state, [`color_for`]) for `msg`, a `WM_PAINT` or a
/// `WM_PRINTCLIENT` (whose DC is `wparam`). `None`: the `EDIT` paints
/// itself (it has text, several lines, no cue banner, or this is another
/// message).
pub(super) fn paint(edit: HWND, msg: u32, wparam: WPARAM, placeholder: Rgba) -> Option<LRESULT> {
    if msg != WM_PAINT && msg != WM_PRINTCLIENT {
        return None;
    }
    // SAFETY: plain queries on a live window.
    let (style, empty, enabled) = unsafe {
        (
            GetWindowLongPtrW(edit, GWL_STYLE) as u32,
            GetWindowTextLengthW(edit) == 0,
            IsWindowEnabled(edit).as_bool(),
        )
    };
    if style & ES_MULTILINE as u32 != 0 || !empty {
        return None;
    }
    let mut cue = cue_banner(edit)?;
    let given = (msg == WM_PRINTCLIENT).then_some(HDC(wparam.0 as *mut _));
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: edit is live and this is its paint; the DC is released by
    // EndPaint, the font deselected before it, and the parent's brush only
    // used, not kept.
    unsafe {
        let hdc = given.unwrap_or_else(|| BeginPaint(edit, &mut ps));
        let mut client = RECT::default();
        let _ = GetClientRect(edit, &mut client);
        // The colours the EDIT itself asks for: a disabled or read-only
        // one as a STATIC.
        let ask = if enabled && style & ES_READONLY as u32 == 0 {
            WM_CTLCOLOREDIT
        } else {
            WM_CTLCOLORSTATIC
        };
        let answer = SendMessageW(
            GetParent(edit).unwrap_or_default(),
            ask,
            Some(WPARAM(hdc.0 as usize)),
            Some(LPARAM(edit.0 as isize)),
        );
        let brush = if answer.0 != 0 {
            HBRUSH(answer.0 as *mut _)
        } else {
            GetSysColorBrush(COLOR_WINDOW)
        };
        FillRect(hdc, &client, brush);
        let fill = brush_color(brush).unwrap_or(Rgba::rgb(255, 255, 255));
        let text = colorref(composite(placeholder, fill));
        let font = HFONT(SendMessageW(edit, WM_GETFONT, None, None).0 as *mut _);
        let old = (!font.0.is_null()).then(|| SelectObject(hdc, HGDIOBJ(font.0)));
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, text);
        let mut rect = client;
        SendMessageW(
            edit,
            EM_GETRECT,
            None,
            Some(LPARAM(&mut rect as *mut RECT as isize)),
        );
        let align: DRAW_TEXT_FORMAT = if style & ES_CENTER as u32 != 0 {
            DT_CENTER
        } else if style & ES_RIGHT as u32 != 0 {
            DT_RIGHT
        } else {
            DT_LEFT
        };
        DrawTextW(
            hdc,
            &mut cue,
            &mut rect,
            DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS | align,
        );
        if let Some(old) = old {
            SelectObject(hdc, old);
        }
        if given.is_none() {
            let _ = EndPaint(edit, &ps);
        }
    }
    Some(LRESULT(0))
}
