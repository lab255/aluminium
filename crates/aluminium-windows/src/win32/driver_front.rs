//! The test driver's window in front for pointer input: raised above every
//! other window and given the foreground before a pointer message, and,
//! when something else is still under the point, a description of that
//! window (class, title, process) for the error.
//!
//! A hosted CI runner can have windows of its own on the desktop (a
//! console, say). The driver sends pointer input only to the window that
//! is really under the point, as the mouse would, so it puts its window in
//! front first and names whatever still covers it.

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND, RECT};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId, OpenProcess,
    QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetAncestor, GetClassNameW, GetForegroundWindow, GetWindowRect,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow,
    SetWindowPos, GA_ROOT, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
};

/// Put top-level window `root` (of this thread) above every other window
/// and in the foreground.
///
/// It goes to the top of the topmost band, then takes the foreground. When
/// another thread (of any process) has the foreground, this thread's input
/// is attached to that thread's for the call, as Windows allows the
/// foreground to move only within the input state that has it.
pub(super) fn bring_to_front(root: HWND) {
    // SAFETY: plain window-manager calls; `root` is a live window of this
    // thread, and the attachment is undone before returning.
    unsafe {
        let _ = SetWindowPos(
            root,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        let front = GetForegroundWindow();
        if front == root {
            return;
        }
        let ours = GetCurrentThreadId();
        let theirs = if front.0.is_null() {
            0
        } else {
            GetWindowThreadProcessId(front, None)
        };
        let attach = theirs != 0 && theirs != ours;
        if attach {
            let _ = AttachThreadInput(ours, theirs, true);
        }
        let _ = BringWindowToTop(root);
        let _ = SetForegroundWindow(root);
        if attach {
            let _ = AttachThreadInput(ours, theirs, false);
        }
    }
}

/// The program that has the foreground, by its executable's name, if that is
/// another one. No more than that: a title is not for a public log.
pub(super) fn other_program_in_front() -> Option<String> {
    let mut process = 0;
    // SAFETY: plain queries; `process` is valid for the write.
    let front = unsafe {
        let front = GetForegroundWindow();
        GetWindowThreadProcessId(front, Some(&mut process));
        front
    };
    // None has it for a moment while it goes from one window to another.
    // SAFETY: as above.
    let is_other = !front.0.is_null() && process != unsafe { GetCurrentProcessId() };
    is_other.then(|| process_name(process))
}

/// Move top-level window `hwnd` so that the frame the user sees lies in its
/// monitor's work area. One larger than that goes to its top-left corner.
/// A window that fills the work area (maximised, full screen), or is
/// minimised or hidden, stays as it is.
pub(super) fn keep_in_work_area(hwnd: HWND) {
    // SAFETY: plain queries on a live window of this thread.
    if unsafe { IsIconic(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() } {
        return;
    }
    let (frame, work) = super::dispatch::visible_frame(hwnd);
    let fills = frame.left <= work.left
        && frame.top <= work.top
        && frame.right >= work.right
        && frame.bottom >= work.bottom;
    let left = (frame.left.min(work.right - (frame.right - frame.left))).max(work.left);
    let top = (frame.top.min(work.bottom - (frame.bottom - frame.top))).max(work.top);
    if fills || (left, top) == (frame.left, frame.top) {
        return;
    }
    let mut window = RECT::default();
    // SAFETY: as above, `window` valid for the write; then a move only.
    unsafe {
        if GetWindowRect(hwnd, &mut window).is_ok() {
            let _ = SetWindowPos(
                hwnd,
                None,
                window.left + left - frame.left,
                window.top + top - frame.top,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

/// The top-level window holding `hwnd`, described for an error: its window
/// class, its title, and the process it belongs to (by executable name and
/// id, "this process" when it is the test's own).
pub(super) fn describe_window(hwnd: HWND) -> String {
    if hwnd.0.is_null() {
        return "no window".to_string();
    }
    // SAFETY: plain queries on a window handle (a stale one gives empty
    // answers); the process handle is closed before returning.
    unsafe {
        let root = GetAncestor(hwnd, GA_ROOT);
        let root = if root.0.is_null() { hwnd } else { root };
        let mut buf = [0u16; 256];
        let len = GetClassNameW(root, &mut buf).max(0) as usize;
        let class = String::from_utf16_lossy(&buf[..len]);
        let len = GetWindowTextW(root, &mut buf).max(0) as usize;
        let title = String::from_utf16_lossy(&buf[..len]);
        let mut pid = 0u32;
        GetWindowThreadProcessId(root, Some(&mut pid));
        let process = if pid == GetCurrentProcessId() {
            format!("this process (pid {pid})")
        } else {
            format!("{} (pid {pid})", process_name(pid))
        };
        format!("window {root:?} of class {class:?} titled {title:?}, owned by {process}")
    }
}

/// The executable name of process `pid`, or "an unknown process" when it
/// cannot be read.
fn process_name(pid: u32) -> String {
    // SAFETY: the buffer and its length are valid for writes; the handle
    // is closed after use.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return "an unknown process".to_string();
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let named = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        if named.is_err() {
            return "an unknown process".to_string();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit('\\').next().unwrap_or(&path).to_string()
    }
}
