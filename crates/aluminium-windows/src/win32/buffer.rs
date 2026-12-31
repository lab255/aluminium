//! Painting into a bitmap first. Direct2D ignores a DC's origin and
//! clipping, and a paint that shows step by step flickers.

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, SRCCOPY,
};

/// A top-down 32-bit bitmap of `w` by `h` pixels, and those pixels.
pub(super) fn bitmap(w: i32, h: i32) -> Option<(HBITMAP, *mut std::ffi::c_void)> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    // SAFETY: info and bits are valid for the call; the section owns its
    // memory.
    let made = unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) };
    Some((made.ok()?, bits))
}

/// A memory DC and its bitmap, released however the paint into it ends (a
/// panic in it unwinds through here).
struct Buffer {
    dc: HDC,
    old: windows::Win32::Graphics::Gdi::HGDIOBJ,
    bitmap: HBITMAP,
    bits: *mut std::ffi::c_void,
}

impl Buffer {
    fn new(like: HDC, w: i32, h: i32) -> Option<Buffer> {
        let (bitmap, bits) = bitmap(w, h)?;
        // SAFETY: a memory DC and bitmap owned by the guard.
        unsafe {
            let dc = CreateCompatibleDC(Some(like));
            let old = SelectObject(dc, bitmap.into());
            let selected = !old.is_invalid();
            let buffer = Buffer {
                dc,
                old,
                bitmap,
                bits,
            };
            // Otherwise its paint would go nowhere, and a blank be copied.
            selected.then_some(buffer)
        }
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        // SAFETY: the DC and bitmap are owned here; the bitmap is
        // deselected before both are deleted.
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

/// Draw with `paint` into a bitmap of `rect`'s size, then copy it to `hdc`.
/// Direct2D ignores a DC's origin and clipping, which a DC handed over with
/// `WM_PRINTCLIENT` has. False when `paint` fails or `hdc` got nothing.
pub(super) fn buffered(hdc: HDC, rect: &RECT, paint: impl FnOnce(HDC) -> bool) -> bool {
    buffered_with(hdc, rect, |dc, _| paint(dc))
}

/// [`buffered`], for a painter that reads what it drew: the bitmap's pixels
/// come with its DC, top row first (blue in the low byte of each).
pub(super) fn buffered_with(
    hdc: HDC,
    rect: &RECT,
    paint: impl FnOnce(HDC, *const u32) -> bool,
) -> bool {
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    if w <= 0 || h <= 0 {
        return true;
    }
    let Some(buffer) = Buffer::new(hdc, w, h) else {
        return false;
    };
    if !paint(buffer.dc, buffer.bits.cast()) {
        return false;
    }
    #[cfg(test)]
    if FAIL_COPY.with(std::cell::Cell::get) {
        return false;
    }
    // SAFETY: both DCs are live for the copy.
    unsafe {
        BitBlt(
            hdc,
            rect.left,
            rect.top,
            w,
            h,
            Some(buffer.dc),
            0,
            0,
            SRCCOPY,
        )
    }
    .is_ok()
}

#[cfg(test)]
thread_local! {
    /// Tests: the copy out of [`buffered`] fails.
    pub(super) static FAIL_COPY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
