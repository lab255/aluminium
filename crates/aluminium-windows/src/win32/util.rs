//! Small conversion helpers: UTF-16 strings, message-parameter words,
//! logical points <-> device pixels, and colours.

use aluminium_core::protocol::{ColorValue, Rgba, TextAlign};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, WPARAM};
use windows::Win32::System::SystemServices::{
    SS_CENTER, SS_LEFT, SS_LEFTNOWORDWRAP, SS_NOPREFIX, SS_RIGHT,
};

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

/// UTF-16 encode with a NUL terminator.
pub(super) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Map key for an HWND.
pub(super) fn key(hwnd: HWND) -> isize {
    hwnd.0 as isize
}

pub(super) fn loword_w(w: WPARAM) -> u32 {
    (w.0 & 0xFFFF) as u32
}

pub(super) fn hiword_w(w: WPARAM) -> u32 {
    ((w.0 >> 16) & 0xFFFF) as u32
}

/// Unsigned low/high words of an LPARAM (client sizes).
pub(super) fn loword_l(l: LPARAM) -> i32 {
    (l.0 & 0xFFFF) as u16 as i32
}

pub(super) fn hiword_l(l: LPARAM) -> i32 {
    ((l.0 >> 16) & 0xFFFF) as u16 as i32
}

/// Signed low/high words of an LPARAM (screen coordinates).
pub(super) fn signed_x(l: LPARAM) -> i32 {
    (l.0 & 0xFFFF) as u16 as i16 as i32
}

pub(super) fn signed_y(l: LPARAM) -> i32 {
    ((l.0 >> 16) & 0xFFFF) as u16 as i16 as i32
}

/// Signed wheel delta from a `WM_MOUSEWHEEL` WPARAM.
pub(super) fn wheel_delta(w: WPARAM) -> i32 {
    ((w.0 >> 16) & 0xFFFF) as u16 as i16 as i32
}

/// Logical points -> device pixels at `dpi`.
pub(super) fn to_px(v: f32, dpi: u32) -> i32 {
    (v * dpi as f32 / 96.0).round() as i32
}

/// Device pixels at `dpi` -> logical points.
pub(super) fn to_pt(px: i32, dpi: u32) -> f32 {
    px as f32 * 96.0 / dpi.max(1) as f32
}

/// Resolve a protocol colour to sRGB.
///
/// PLACEHOLDER (WS-5): `ColorValue::System` goes through the core's static
/// light-appearance table. Replace it with `GetSysColor` and the dark-mode
/// aware equivalents.
pub(super) fn resolve_color(color: ColorValue) -> Rgba {
    match color {
        ColorValue::Rgba(rgba) => rgba,
        ColorValue::System(system) => system.placeholder_rgba(),
        other => {
            aluminium_core::unhandled!("win32", "ColorValue", &other);
            other.placeholder_rgba()
        }
    }
}

pub(super) fn colorref(c: Rgba) -> COLORREF {
    COLORREF(c.r as u32 | (c.g as u32) << 8 | (c.b as u32) << 16)
}

/// `STATIC` style bits for a label's alignment/wrap combination. `SS_LEFT`
/// wraps by default; only left-aligned text has a no-wrap variant.
pub(super) fn static_style_bits(align: TextAlign, wrap: bool) -> u32 {
    let align_bits = match align {
        TextAlign::Start => {
            if wrap {
                SS_LEFT.0
            } else {
                SS_LEFTNOWORDWRAP.0
            }
        }
        TextAlign::Center => SS_CENTER.0,
        TextAlign::End => SS_RIGHT.0,
    };
    align_bits | SS_NOPREFIX.0
}
