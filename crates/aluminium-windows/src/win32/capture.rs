//! Window capture for the test driver (`BackendTestDriver::capture`).
//!
//! `PrintWindow(PW_CLIENTONLY | PW_RENDERFULLCONTENT)` into a 32-bit DIB
//! section: the window draws itself into memory, DWM-composed content
//! included (`PW_RENDERFULLCONTENT`, Windows 8.1 and later), so nothing is
//! read back from the screen and an occluded or off-screen window still
//! captures with its full content. The caret, which blinks, is hidden for
//! the capture only; focus and every other state stay as they were.
//!
//! The client area is the window's content area: a `FullSizeContent`
//! window's client includes its title band (`chrome.rs`), so the capture
//! does too, with the content the app put under the title bar. The DWM's
//! caption buttons and the Mica backdrop are composed by the desktop
//! window manager outside the window's own drawing and are not in it.

use aluminium_core::inspect::WindowCapture;
use aluminium_core::protocol::WindowId;

use super::state::Shared;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS, PW_CLIENTONLY};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, HideCaret, ShowCaret, PW_RENDERFULLCONTENT,
};

/// `hwnd`'s client area (window `window`) as 8-bit sRGB RGBA, at its
/// backing scale; `None` when the window has no area or cannot print.
pub(super) fn capture(_shared: &Shared, _window: WindowId, hwnd: HWND) -> Option<WindowCapture> {
    // This thread's caret, wherever it is; HideCaret and ShowCaret nest,
    // so the pair leaves it as it was.
    // SAFETY: hiding this thread's caret; an error if it has none.
    let hidden = unsafe { HideCaret(None) }.is_ok();
    let image = print(hwnd);
    if hidden {
        // SAFETY: undoes the HideCaret above.
        let _ = unsafe { ShowCaret(None) };
    }
    image
}

fn print(hwnd: HWND) -> Option<WindowCapture> {
    let mut client = RECT::default();
    // SAFETY: plain query on a live window.
    unsafe { GetClientRect(hwnd, &mut client) }.ok()?;
    let (w, h) = (client.right - client.left, client.bottom - client.top);
    let mut printed = false;
    let image = draw_into(w, h, |dc| {
        let flags = PRINT_WINDOW_FLAGS(PW_CLIENTONLY.0 | PW_RENDERFULLCONTENT);
        // SAFETY: a live window, printed into the caller's memory DC.
        printed = unsafe { PrintWindow(hwnd, dc, flags) }.as_bool();
    })?;
    printed.then_some(image)
}

/// A `w` x `h` image of what `draw` draws into a memory DC (a 32-bit DIB
/// section, all black first); `None` for an empty size.
pub(super) fn draw_into(w: i32, h: i32, draw: impl FnOnce(HDC)) -> Option<WindowCapture> {
    if w <= 0 || h <= 0 {
        return None;
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            // Negative: top-down rows.
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    // SAFETY: a memory DC and a DIB section owned here, selected while
    // `draw` runs and released before returning; `bits` points at
    // `w * h * 4` bytes while the bitmap lives.
    unsafe {
        let dc = CreateCompatibleDC(None);
        let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(dc);
            return None;
        };
        let old = SelectObject(dc, bitmap.into());
        draw(dc);
        let _ = GdiFlush();
        let data = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
        // B, G, R, x: GDI leaves the fourth byte undefined, and the client
        // area is presented opaque.
        let mut rgba = Vec::with_capacity(data.len());
        for px in data.as_chunks::<4>().0 {
            rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
        SelectObject(dc, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        Some(WindowCapture::new(w as u32, h as u32, rgba))
    }
}
