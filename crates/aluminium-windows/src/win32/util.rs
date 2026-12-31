//! Small conversion helpers: UTF-16 strings, message-parameter words,
//! logical points <-> device pixels, and colours.

use aluminium_core::protocol::{Rgba, TextAlign, Truncation};

use windows::core::BSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, WPARAM};
use windows::Win32::System::SystemServices::{
    SS_CENTER, SS_ENDELLIPSIS, SS_LEFT, SS_LEFTNOWORDWRAP, SS_NOPREFIX, SS_PATHELLIPSIS, SS_RIGHT,
};
use windows::Win32::System::Variant::VARIANT;

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

/// UTF-16 encode with a NUL terminator.
pub(super) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A text as UI Automation takes it; none for an empty one.
pub(super) fn text_variant(s: &str) -> VARIANT {
    if s.is_empty() {
        VARIANT::default()
    } else {
        VARIANT::from(BSTR::from(s))
    }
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

pub(super) fn colorref(c: Rgba) -> COLORREF {
    COLORREF(c.r as u32 | (c.g as u32) << 8 | (c.b as u32) << 16)
}

/// `STATIC` style bits for a label's alignment, wrap and text policy.
/// `SS_LEFT` wraps by default; only left-aligned text has a no-wrap
/// variant. A truncating label that shows one line (no wrap, or a line
/// limit of 1) gets `SS_ENDELLIPSIS` or, for `Middle`, `SS_PATHELLIPSIS`
/// (`DT_PATH_ELLIPSIS` puts the ellipsis in the middle of text without
/// backslashes); both force a single line. A multi-line limit is clipped
/// at the frame, which the core sizes to the limit; with `End`, the label
/// paints itself instead and ends its last line with an ellipsis
/// (`label_paint.rs`).
pub(super) fn static_style_bits(
    align: TextAlign,
    wrap: bool,
    truncation: Truncation,
    line_limit: u32,
) -> u32 {
    let single_line = !wrap || line_limit == 1;
    let ellipsis = match truncation {
        Truncation::End if single_line => SS_ENDELLIPSIS.0,
        Truncation::Middle if single_line => SS_PATHELLIPSIS.0,
        _ => 0,
    };
    let align_bits = match align {
        // The ellipsis styles need a plain alignment type (not
        // SS_LEFTNOWORDWRAP); they keep the text on one line themselves.
        TextAlign::Start if ellipsis != 0 => SS_LEFT.0,
        TextAlign::Start => {
            if wrap && line_limit != 1 {
                SS_LEFT.0
            } else {
                SS_LEFTNOWORDWRAP.0
            }
        }
        TextAlign::Center => SS_CENTER.0,
        TextAlign::End => SS_RIGHT.0,
    };
    align_bits | ellipsis | SS_NOPREFIX.0
}

// ---------------------------------------------------------------------------
// COM
// ---------------------------------------------------------------------------

/// One successful `CoInitializeEx` on this thread (`S_OK`, or `S_FALSE`
/// when COM was already initialized, which still counts), balanced by a
/// `CoUninitialize` when dropped. Drop it on the same thread, after every
/// interface created under it is released.
pub(super) struct ComGuard(std::marker::PhantomData<*const ()>);

impl ComGuard {
    /// Initialize COM (single-threaded apartment) on this thread. `None`
    /// when it fails, e.g. `RPC_E_CHANGED_MODE` on a thread already in the
    /// multithreaded apartment, where COM is still usable and nothing is
    /// to be balanced.
    pub(super) fn init() -> Option<ComGuard> {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        // SAFETY: plain initialization of this thread's COM apartment.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        // Built only on success: a guard made and dropped on failure would
        // uninitialize an apartment this call never joined.
        hr.is_ok().then(|| ComGuard(std::marker::PhantomData))
    }
}

/// Initialize COM for `shared`'s long-lived interfaces, once per session
/// (see `Kit::com`).
pub(super) fn session_com(shared: &super::state::Shared) {
    let mut com = shared.kit.com.borrow_mut();
    if com.is_none() {
        *com = ComGuard::init();
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        // SAFETY: balances the successful CoInitializeEx in `init`, on the
        // same thread (the guard is not Send).
        unsafe { windows::Win32::System::Com::CoUninitialize() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncating_single_line_labels_get_an_ellipsis_style() {
        let plain = static_style_bits(TextAlign::Start, false, Truncation::None, 0);
        assert_eq!(plain, SS_LEFTNOWORDWRAP.0 | SS_NOPREFIX.0);
        let end = static_style_bits(TextAlign::Start, false, Truncation::End, 0);
        assert_eq!(end, SS_LEFT.0 | SS_ENDELLIPSIS.0 | SS_NOPREFIX.0);
        let middle = static_style_bits(TextAlign::Center, true, Truncation::Middle, 1);
        assert_eq!(middle, SS_CENTER.0 | SS_PATHELLIPSIS.0 | SS_NOPREFIX.0);
        // Wrapping over several lines: no ellipsis style (it would force
        // one line).
        let wrapped = static_style_bits(TextAlign::Start, true, Truncation::End, 3);
        assert_eq!(wrapped, SS_LEFT.0 | SS_NOPREFIX.0);
        // A line limit of 1 never wraps.
        let one = static_style_bits(TextAlign::Start, true, Truncation::None, 1);
        assert_eq!(one, SS_LEFTNOWORDWRAP.0 | SS_NOPREFIX.0);
    }
}
