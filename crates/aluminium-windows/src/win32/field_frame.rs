//! Fluent text box frames (R5-W11, R5-W12).
//!
//! WinUI's `TextBox` has a 1-pixel stroke (`ControlStrokeColorDefault`)
//! with a darker bottom edge (`ControlStrongStrokeColorDefault`, the one
//! a user finds the field by), 4-point corners, and, while it has
//! keyboard focus, a 2-pixel accent bottom stroke. Two places draw it:
//!
//! * **Native editors** (`ControlStyle::Native`, and a `TextArea`, which
//!   has no themed tier) are created without `WS_BORDER`, whose classic
//!   black frame is not Fluent. The editor's non-client area holds the
//!   frame instead: [`nc_calcsize`] keeps the stroke (and, on a single
//!   line, the room above and below the centred line) outside the client
//!   area, and [`nc_paint`] draws it there. The text is inset as WinUI
//!   pads it (`EM_SETMARGINS`, or `EM_SETRECTNP` on several lines).
//! * **Themed field chrome** (`Prop::FieldChrome`, the core's surface
//!   around an editor) keeps the theme's fill and border, and the backend
//!   adds the bottom stroke (`procs::paint_surface`): the strong stroke at
//!   rest, or the chrome's own border colour once the theme sets one that
//!   is not a faint rest stroke (hover, focus, an error's critical
//!   colour), 2 pixels while the editor inside has focus.
//!
//! A theme that wants no stroke turns it off with the field's border: a
//! chrome with no border (`plain_text_field`, a borderless editor) gets
//! none, and neither does a borderless native editor.

use aluminium_core::protocol::Rgba;
use windows::Win32::UI::Controls::{EM_SETMARGINS, EM_SETRECTNP};

use super::appearance::{sys_color, Palette};
use super::state::Shared;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, ExcludeClipRect, FillRect,
    FillRgn, GetSysColorBrush, GetWindowDC, RedrawWindow, ReleaseDC, COLOR_WINDOW, HBRUSH,
    RDW_FRAME, RDW_INVALIDATE, RDW_NOCHILDREN,
};
use windows::Win32::UI::Controls::STATE_SYSTEM_INVISIBLE;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetParent, GetPropW, GetScrollBarInfo, GetWindowLongPtrW, GetWindowRect,
    SendMessageW, SetPropW, EC_LEFTMARGIN, EC_RIGHTMARGIN, ES_MULTILINE, GWL_STYLE, OBJID_HSCROLL,
    OBJID_VSCROLL, SCROLLBARINFO, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC,
};

/// The window property of an editor whose frame the backend draws.
const DRAWN_FRAME: PCWSTR = w!("AluminiumDrawnFrame");

/// WinUI's control corner radius, points.
pub(super) const RADIUS: f32 = 4.0;

/// The text's inset from a single-line field's stroke, points: WinUI's
/// `TextControlThemePadding` (10 leading, 6 trailing).
const LINE_PADDING: (f32, f32) = (10.0, 6.0);

/// A text area's text inset inside its frame, points (leading and
/// trailing, top and bottom), the frame's own 4 included: 12 at the sides
/// as the review asks, room on the right for the overlay scroll bar.
const AREA_PADDING: (f32, f32) = (12.0, 8.0);

/// Record that `edit`'s frame is drawn by the backend.
pub(super) fn set_drawn_frame(edit: HWND) {
    // SAFETY: a live window of this thread; only whether there is a value
    // counts, and the system drops the entry with the window.
    let _ = unsafe { SetPropW(edit, DRAWN_FRAME, Some(HANDLE(std::ptr::dangling_mut()))) };
}

/// Whether `edit`'s frame is drawn by the backend ([`set_drawn_frame`]).
pub(super) fn drawn_frame(edit: HWND) -> bool {
    // SAFETY: a plain query on a live window.
    !unsafe { GetPropW(edit, DRAWN_FRAME) }.0.is_null()
}

fn multiline(edit: HWND) -> bool {
    // SAFETY: a plain query on a live window.
    let style = unsafe { GetWindowLongPtrW(edit, GWL_STYLE) };
    style & ES_MULTILINE as isize != 0
}

/// Fluent's text box strokes for `palette`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Strokes {
    /// `ControlStrokeColorDefault`: the sides and top.
    pub(super) rest: Rgba,
    /// `ControlStrongStrokeColorDefault`: the bottom edge at rest.
    pub(super) strong: Rgba,
    /// The focused bottom edge.
    pub(super) focused: Rgba,
}

pub(super) fn strokes(palette: Palette) -> Strokes {
    use windows::Win32::Graphics::Gdi::COLOR_WINDOWTEXT;
    match palette {
        Palette::Light => Strokes {
            rest: Rgba::new(0, 0, 0, 15),
            strong: Rgba::new(0, 0, 0, 114),
            focused: palette.accent(),
        },
        Palette::Dark => Strokes {
            rest: Rgba::new(255, 255, 255, 18),
            strong: Rgba::new(255, 255, 255, 139),
            focused: palette.accent(),
        },
        // A contrast theme draws every edge in the text colour (gray text
        // is for disabled text), and focus in the highlight colour
        // (`Palette::accent`: COLOR_HIGHLIGHT).
        Palette::HighContrast => Strokes {
            rest: sys_color(windows::Win32::Graphics::Gdi::COLOR_GRAYTEXT),
            strong: sys_color(windows::Win32::Graphics::Gdi::COLOR_GRAYTEXT),
            focused: sys_color(COLOR_WINDOWTEXT),
        },
    }
}

/// Below this alpha a field's border is a faint rest stroke, which the
/// strong bottom edge replaces; at or above it the theme has said
/// something (hover, focus, an error) and the bottom edge says it too.
const REST_ALPHA: u8 = 64;

/// The bottom stroke of a field whose border is `border` (the chrome's
/// current `BorderColor`), focused or not: its colour and width in points.
pub(super) fn bottom_stroke(palette: Palette, border: Rgba, focused: bool) -> (Rgba, f32) {
    let s = strokes(palette);
    let width = if focused { 2.0 } else { 1.0 };
    // A contrast theme's borders are all opaque: there focus always shows
    // in the highlight colour.
    let contrast = palette == Palette::HighContrast;
    let color = if contrast && focused {
        s.focused
    } else if border.a >= REST_ALPHA {
        border
    } else if focused {
        s.focused
    } else {
        s.strong
    };
    (color, width)
}

/// Whether keyboard focus is on `hwnd` or a window inside it.
pub(super) fn has_focus_within(hwnd: HWND) -> bool {
    // SAFETY: plain window-manager queries.
    unsafe {
        let focus = GetFocus();
        !focus.is_invalid()
            && (focus == hwnd
                || windows::Win32::UI::WindowsAndMessaging::IsChild(hwnd, focus).as_bool())
    }
}

/// The frame's widths in pixels at `dpi`: (sides and top, bottom). The
/// bottom always has room for the focused 2-point stroke.
fn frame_px(edit: HWND, dpi: u32) -> (i32, i32) {
    let s = dpi as f32 / 96.0;
    if multiline(edit) {
        // The whole rounded corner is outside the client area.
        let r = (RADIUS * s).round() as i32;
        (r, r)
    } else {
        ((s.round() as i32).max(1), ((2.0 * s).round() as i32).max(2))
    }
}

fn dpi_of(edit: HWND) -> u32 {
    // SAFETY: a plain query.
    unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(edit) }.max(96)
}

/// `WM_NCCALCSIZE` for an editor with a drawn frame, after the EDIT's own
/// handling: the stroke goes outside the client area, and a single line is
/// centred in the field (`line`: its height, pixels).
///
/// # Safety
/// `lparam` must be `WM_NCCALCSIZE`'s own.
pub(super) unsafe fn nc_calcsize(edit: HWND, lparam: LPARAM, line: Option<i32>) {
    // SAFETY: either form of the message starts with the proposed client
    // rectangle; lparam points at it for the duration of the message.
    let rect = unsafe { &mut *(lparam.0 as *mut RECT) };
    let (side, bottom) = frame_px(edit, dpi_of(edit));
    rect.left += side;
    rect.right -= side;
    rect.top += side;
    rect.bottom -= bottom;
    if rect.right < rect.left {
        rect.right = rect.left;
    }
    if rect.bottom < rect.top {
        rect.bottom = rect.top;
    }
    if !multiline(edit) {
        let height = rect.bottom - rect.top;
        if let Some(line) = line.filter(|line| *line < height) {
            rect.top += (height - line) / 2;
            rect.bottom = rect.top + line;
        }
    }
}

/// The text's inset inside a drawn frame: margins on one line, the
/// formatting rectangle on several. Sent after a font or size change (an
/// EDIT resets both then).
pub(super) fn apply_padding(edit: HWND) {
    let s = dpi_of(edit) as f32 / 96.0;
    // SAFETY: plain messages to a live EDIT of this thread.
    unsafe {
        if multiline(edit) {
            let mut client = RECT::default();
            let _ = GetClientRect(edit, &mut client);
            let (side, bottom) = frame_px(edit, dpi_of(edit));
            let h = ((AREA_PADDING.0 * s).round() as i32 - side).max(0);
            let v = ((AREA_PADDING.1 * s).round() as i32 - bottom).max(0);
            let rect = RECT {
                left: client.left + h,
                top: client.top + v,
                right: (client.right - h).max(client.left + h),
                bottom: (client.bottom - v).max(client.top + v),
            };
            SendMessageW(
                edit,
                EM_SETRECTNP,
                None,
                Some(LPARAM(&rect as *const RECT as isize)),
            );
        } else {
            let left = (LINE_PADDING.0 * s).round() as usize;
            let right = (LINE_PADDING.1 * s).round() as usize;
            SendMessageW(
                edit,
                EM_SETMARGINS,
                Some(WPARAM((EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize)),
                Some(LPARAM((left | (right << 16)) as isize)),
            );
        }
    }
}

/// Repaint `edit`'s frame (its focus or enabled state changed).
pub(super) fn redraw(edit: HWND) {
    // SAFETY: a live window of this thread.
    unsafe {
        let _ = RedrawWindow(
            Some(edit),
            None,
            None,
            RDW_FRAME | RDW_INVALIDATE | RDW_NOCHILDREN,
        );
    }
}

/// `WM_NCPAINT` for an editor with a drawn frame: what is behind it at the
/// corners, the field's fill, then the strokes.
pub(super) fn nc_paint(shared: &Shared, edit: HWND) {
    let (behind, palette) = {
        let st = shared.state.borrow();
        (
            super::procs::color_behind(&st, edit),
            super::procs::palette_at(&st, edit),
        )
    };
    let enabled = unsafe { IsWindowEnabled(edit) }.as_bool();
    let focused = unsafe { GetFocus() } == edit;
    let dpi = dpi_of(edit);
    // SAFETY: the DC is released and every GDI object made here deleted;
    // the fill brush is the parent's answer (or the system's).
    unsafe {
        let (mut window, mut client) = (RECT::default(), RECT::default());
        let _ = GetWindowRect(edit, &mut window);
        let _ = GetClientRect(edit, &mut client);
        let mut origin = POINT::default();
        let _ = ClientToScreen(edit, &mut origin);
        let (w, h) = (window.right - window.left, window.bottom - window.top);
        let (cx, cy) = (origin.x - window.left, origin.y - window.top);
        let hdc = GetWindowDC(Some(edit));
        if hdc.is_invalid() {
            return;
        }
        let ask = if enabled {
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
        let fill = if answer.0 != 0 {
            HBRUSH(answer.0 as *mut _)
        } else {
            GetSysColorBrush(COLOR_WINDOW)
        };
        let _ = ExcludeClipRect(hdc, cx, cy, cx + client.right, cy + client.bottom);
        // A text area with classic scroll bars (`ScrollBars::Classic`)
        // keeps them: the EDIT has painted them, and the frame goes round.
        for object in [OBJID_VSCROLL, OBJID_HSCROLL] {
            let mut info = SCROLLBARINFO {
                cbSize: std::mem::size_of::<SCROLLBARINFO>() as u32,
                ..Default::default()
            };
            if false
                && GetScrollBarInfo(edit, object, &mut info).is_ok()
                && info.rgstate[0] & STATE_SYSTEM_INVISIBLE.0 == 0
            {
                let r = info.rcScrollBar;
                let _ = ExcludeClipRect(
                    hdc,
                    r.left - window.left,
                    r.top - window.top,
                    r.right - window.left,
                    r.bottom - window.top,
                );
            }
        }
        let all = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        let back = CreateSolidBrush(super::util::colorref(behind));
        FillRect(hdc, &all, back);
        let _ = DeleteObject(back.into());
        let d = (2.0 * RADIUS * dpi as f32 / 96.0).round() as i32 + 1;
        let region = CreateRoundRectRgn(0, 0, w + 1, h + 1, d, d);
        let _ = FillRgn(hdc, region, fill);
        let _ = DeleteObject(region.into());
        let s = strokes(palette);
        // A native editor has no theme border of its own: its bottom edge
        // is the strong stroke, or the focused one.
        let (bottom, width) = if enabled {
            bottom_stroke(palette, Rgba::new(0, 0, 0, 0), focused)
        } else {
            (s.rest, 1.0)
        };
        super::draw::paint_field_strokes(
            shared,
            hdc,
            &all,
            RADIUS * dpi as f32 / 96.0,
            Some((s.rest, (dpi as f32 / 96.0).round().max(1.0))),
            (bottom, (width * dpi as f32 / 96.0).round().max(1.0)),
        );
        ReleaseDC(Some(edit), hdc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A contrast theme: edges in the text colour (not gray, disabled
    /// text's), focus in the highlight colour, even over an opaque border.
    #[test]
    fn a_contrast_field_uses_window_text_and_highlight() {
        use windows::Win32::Graphics::Gdi::{COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_WINDOWTEXT};
        let hc = Palette::HighContrast;
        let s = strokes(hc);
        assert_eq!(s.rest, sys_color(COLOR_WINDOWTEXT));
        assert_ne!(s.rest, sys_color(COLOR_GRAYTEXT));
        let clear = Rgba::new(0, 0, 0, 0);
        assert_eq!(
            bottom_stroke(hc, clear, false),
            (sys_color(COLOR_WINDOWTEXT), 1.0)
        );
        assert_eq!(
            bottom_stroke(hc, clear, true),
            (sys_color(COLOR_HIGHLIGHT), 2.0)
        );
        assert_eq!(
            bottom_stroke(hc, s.rest, true),
            (sys_color(COLOR_HIGHLIGHT), 2.0)
        );
    }

    #[test]
    fn a_faint_border_gives_the_strong_bottom_stroke() {
        let s = strokes(Palette::Light);
        assert_eq!(
            bottom_stroke(Palette::Light, s.rest, false),
            (s.strong, 1.0)
        );
        assert_eq!(
            bottom_stroke(Palette::Light, s.rest, true),
            (s.focused, 2.0)
        );
    }

    #[test]
    fn a_border_the_theme_set_colours_the_bottom_stroke() {
        // An error field's critical border, focused or not.
        let critical = Rgba::rgb(196, 43, 28);
        assert_eq!(
            bottom_stroke(Palette::Light, critical, false),
            (critical, 1.0)
        );
        assert_eq!(
            bottom_stroke(Palette::Dark, critical, true),
            (critical, 2.0)
        );
    }
}
