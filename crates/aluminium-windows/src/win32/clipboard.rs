//! The system's clipboard.

use std::time::Duration;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;

/// Open the clipboard for `owner`, retrying for a moment while another
/// process holds it.
pub(super) fn open_clipboard(owner: HWND) -> Result<(), String> {
    let mut last = String::new();
    for attempt in 0..10 {
        // SAFETY: plain call; balanced by CloseClipboard by the caller.
        match unsafe { OpenClipboard(Some(owner)) } {
            Ok(()) => return Ok(()),
            Err(e) => last = e.to_string(),
        }
        if attempt < 9 {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    Err(format!("OpenClipboard: {last}"))
}

/// The text on the system clipboard (`None`: no text on it).
pub(super) fn read_system_clipboard(owner: HWND) -> Result<Option<String>, String> {
    // SAFETY: plain query.
    if unsafe { IsClipboardFormatAvailable(u32::from(CF_UNICODETEXT.0)) }.is_err() {
        return Ok(None);
    }
    open_clipboard(owner)?;
    let result = (|| {
        // SAFETY: the clipboard is open; the handle stays the system's.
        let handle = unsafe { GetClipboardData(u32::from(CF_UNICODETEXT.0)) }
            .map_err(|e| format!("GetClipboardData: {e}"))?;
        let block = windows::Win32::Foundation::HGLOBAL(handle.0);
        // SAFETY: a CF_UNICODETEXT block is NUL-terminated UTF-16 of at
        // most GlobalSize bytes; it is unlocked before the clipboard
        // closes.
        unsafe {
            let size = GlobalSize(block) / std::mem::size_of::<u16>();
            let src = GlobalLock(block) as *const u16;
            if src.is_null() {
                return Err("GlobalLock failed".into());
            }
            let units = std::slice::from_raw_parts(src, size);
            let len = units.iter().position(|&u| u == 0).unwrap_or(size);
            let text = String::from_utf16_lossy(&units[..len]);
            let _ = GlobalUnlock(block);
            Ok(Some(text))
        }
    })();
    // SAFETY: balances the OpenClipboard above.
    let _ = unsafe { CloseClipboard() };
    result
}
