//! App services without a widget: the clipboard (`SetClipboardText`),
//! opening a URL (`OpenUrl`) and the activation policy
//! (`SetActivationPolicy`).
//!
//! * **Clipboard.** `CF_UNICODETEXT` in a movable global block, handed to
//!   the system with `SetClipboardData` (which then owns it). Another
//!   process may hold the clipboard for a moment, so opening it is
//!   retried briefly; a write that still fails is logged and dropped (the
//!   protocol reports nothing back).
//! * **URLs.** `ShellExecuteW` with the `open` verb, which starts the
//!   default browser or the app registered for the scheme.
//! * **Boundary stubs.** A test driver session records instead: the text
//!   goes to the driver's private clipboard and the URL to a list, so
//!   tests neither overwrite the user's clipboard nor launch a browser
//!   ([`Services::stub`]). A driver can opt back into the system
//!   clipboard to test the real write.
//! * **Accessory policy.** An accessory app has no taskbar presence. Its
//!   windows are given the session's hidden broadcast window as their
//!   owner: an owned window gets no taskbar button and no Alt+Tab entry,
//!   and unlike `WS_EX_TOOLWINDOW` it keeps the normal caption with its
//!   minimise and maximise buttons. A window already on screen is hidden
//!   and shown again so the taskbar notices.

use std::rc::Rc;
use std::time::Duration;

use aluminium_core::protocol::ActivationPolicy;

use super::state::Shared;
use super::util::wide;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindowVisible, SetWindowLongPtrW, ShowWindow, GWLP_HWNDPARENT, SW_HIDE, SW_SHOWNA,
    SW_SHOWNORMAL,
};

/// The services' state in one session.
#[derive(Default)]
pub(super) struct Services {
    /// The app's activation policy (`Regular` until told otherwise).
    pub(super) policy: ActivationPolicy,
    /// Test driver sessions only: record at the boundary instead of
    /// touching the system (see the module docs).
    pub(super) stub: Option<Stub>,
}

/// What a test driver's session recorded instead of acting.
#[derive(Default)]
pub(super) struct Stub {
    /// The driver's private clipboard: the last text written, `None`
    /// before any. Unused while `system_clipboard` is set.
    pub(super) clipboard: Option<String>,
    /// Write to the real clipboard after all (a test of the real path).
    pub(super) system_clipboard: bool,
    /// URLs `OpenUrl` asked to open, in order (never opened).
    pub(super) opened_urls: Vec<String>,
}

// ---------------------------------------------------------------------------
// Clipboard
// ---------------------------------------------------------------------------

/// `SetClipboardText`: replace the clipboard's contents with `text`.
pub(super) fn set_clipboard_text(shared: &Shared, text: String) {
    {
        let mut services = shared.appliance.services.borrow_mut();
        if let Some(stub) = services.stub.as_mut() {
            if !stub.system_clipboard {
                stub.clipboard = Some(text);
                return;
            }
        }
    }
    let owner = shared.state.borrow().shell.timer_hwnd;
    if let Err(err) = write_system_clipboard(owner, &text) {
        eprintln!("aluminium-windows: SetClipboardText failed: {err}");
    }
}

/// Open the clipboard for `owner`, retrying for a moment while another
/// process holds it.
fn open_clipboard(owner: HWND) -> Result<(), String> {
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

/// Write `text` to the system clipboard as `CF_UNICODETEXT`.
pub(super) fn write_system_clipboard(owner: HWND, text: &str) -> Result<(), String> {
    let units = wide(text); // NUL-terminated
    let bytes = units.len() * std::mem::size_of::<u16>();
    open_clipboard(owner)?;
    let result = (|| {
        // SAFETY: the clipboard is open for this thread.
        unsafe { EmptyClipboard() }.map_err(|e| format!("EmptyClipboard: {e}"))?;
        // SAFETY: a fresh movable block of `bytes` bytes.
        let block = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) }
            .map_err(|e| format!("GlobalAlloc: {e}"))?;
        // SAFETY: the block is ours and at least `bytes` long; the copy
        // stays inside it, and it is unlocked before it is handed over.
        let filled = unsafe {
            let dest = GlobalLock(block) as *mut u16;
            if dest.is_null() {
                false
            } else {
                std::ptr::copy_nonoverlapping(units.as_ptr(), dest, units.len());
                let _ = GlobalUnlock(block);
                true
            }
        };
        if !filled {
            // SAFETY: never handed over; ours to free.
            let _ = unsafe { GlobalFree(Some(block)) };
            return Err("GlobalLock failed".into());
        }
        // SAFETY: on success the system owns the block; on failure it is
        // still ours and freed here.
        if let Err(e) =
            unsafe { SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(block.0))) }
        {
            let _ = unsafe { GlobalFree(Some(block)) };
            return Err(format!("SetClipboardData: {e}"));
        }
        Ok(())
    })();
    // SAFETY: balances the OpenClipboard above.
    let _ = unsafe { CloseClipboard() };
    result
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

// ---------------------------------------------------------------------------
// URLs
// ---------------------------------------------------------------------------

/// `OpenUrl`: open `url` with the default browser or the scheme's app.
pub(super) fn open_url(shared: &Shared, url: String) {
    if let Some(stub) = shared.appliance.services.borrow_mut().stub.as_mut() {
        stub.opened_urls.push(url);
        return;
    }
    // The shell's handlers may be COM objects.
    super::util::session_com(&shared.kit);
    let url_w = wide(&url);
    // SAFETY: strings outlive the call; no owner window (the browser is
    // its own app).
    let result = unsafe {
        ShellExecuteW(
            None,
            windows::core::w!("open"),
            PCWSTR(url_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // Values above 32 mean success (the documented convention).
    if result.0 as isize <= 32 {
        eprintln!(
            "aluminium-windows: OpenUrl({url:?}) failed: ShellExecuteW returned {}",
            result.0 as isize
        );
    }
}

/// The program the shell would open `url` with, resolved from its scheme
/// (`AssocQueryStringW`); nothing is opened.
pub(super) fn url_handler(url: &str) -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::UI::Shell::{AssocQueryStringW, ASSOCF_IS_PROTOCOL, ASSOCSTR_EXECUTABLE};
    let scheme = url.split_once(':')?.0;
    let scheme_w = wide(scheme);
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: buffers outlive the call; `len` holds the buffer's size.
    let hr = unsafe {
        AssocQueryStringW(
            ASSOCF_IS_PROTOCOL,
            ASSOCSTR_EXECUTABLE,
            PCWSTR(scheme_w.as_ptr()),
            PCWSTR::null(),
            Some(PWSTR(buf.as_mut_ptr())),
            &mut len,
        )
    };
    if hr.is_err() {
        return None;
    }
    let end = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end])).filter(|s| !s.is_empty())
}

// ---------------------------------------------------------------------------
// Activation policy
// ---------------------------------------------------------------------------

/// `SetActivationPolicy`: apply `policy` to every open window, and to
/// the windows opened later (`window_created`).
pub(super) fn set_activation_policy(shared: &Rc<Shared>, policy: ActivationPolicy) {
    shared.appliance.services.borrow_mut().policy = policy;
    let hwnds: Vec<HWND> = shared
        .state
        .borrow()
        .shell
        .windows
        .values()
        .map(|w| w.hwnd)
        .collect();
    for hwnd in hwnds {
        apply_policy(shared, hwnd, policy, true);
    }
}

/// A window was created (hidden): give it the app's policy.
pub(super) fn window_created(shared: &Shared, hwnd: HWND) {
    let policy = shared.appliance.services.borrow().policy;
    if policy != ActivationPolicy::Regular {
        apply_policy(shared, hwnd, policy, false);
    }
}

fn apply_policy(shared: &Shared, hwnd: HWND, policy: ActivationPolicy, reshow: bool) {
    let owner = match policy {
        ActivationPolicy::Accessory | ActivationPolicy::Prohibited => {
            shared.state.borrow().shell.broadcast_hwnd
        }
        _ => HWND::default(),
    };
    // SAFETY: plain window-manager calls on a live window of this
    // session. GWLP_HWNDPARENT sets a top-level window's owner.
    unsafe {
        let visible = reshow && IsWindowVisible(hwnd).as_bool();
        if visible {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner.0 as isize);
        if visible {
            let _ = ShowWindow(hwnd, SW_SHOWNA);
        }
    }
}

/// Whether `hwnd` would get a taskbar button: a visible, unowned
/// top-level window without `WS_EX_TOOLWINDOW`, or one with
/// `WS_EX_APPWINDOW` (the shell's documented rule). For the test driver.
pub(super) fn has_taskbar_presence(hwnd: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindow, GetWindowLongW, GWL_EXSTYLE, GW_OWNER, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };
    // SAFETY: plain queries on a window handle.
    unsafe {
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if ex & WS_EX_APPWINDOW.0 != 0 {
            return true;
        }
        let owned = GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.0.is_null());
        !owned && ex & WS_EX_TOOLWINDOW.0 == 0
    }
}
