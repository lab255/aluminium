//! The app's lifecycle beyond its windows: the waker that lets other
//! threads post work ([`UiHandle`](aluminium_core::UiHandle)), and the
//! platform's own requests to end the app (logoff, shutdown, the `Quit`
//! menu role and the standard Ctrl-Q).
//!
//! * **Waker.** The core calls it from any thread after work is posted.
//!   It posts a private registered message to the session's message-only
//!   window (`PostMessageW` is thread-safe), and the loop turns that
//!   message into `Event::Wake` on the UI thread, through the normal
//!   dispatch queue, so it never re-enters the core. The waker holds the
//!   window handle as an integer and does nothing else; once the session
//!   ends it is replaced by a no-op, so a late post never reaches a
//!   destroyed (or reused) window.
//! * **Zero windows.** Nothing here ends the loop when the last window
//!   closes: the core sends `Quit` itself when the app's policy says so.
//!   Timers belong to the message-only window, so they keep firing while
//!   no window is open.
//! * **Termination.** `WM_QUERYENDSESSION` reaches top-level windows only
//!   (a message-only window gets no broadcasts), so each session owns a
//!   hidden, never-shown top-level window that receives it even with no
//!   app window open. A request to end the app sends
//!   `WindowCloseRequested` for every open window in ascending id order,
//!   applying each reply, until a `Quit` has been applied. The app agreed
//!   if it quit (or had no window open to refuse with); it refused if a
//!   window is still open, and only then does `WM_QUERYENDSESSION` answer
//!   `FALSE`.

use std::ffi::c_void;
use std::rc::Rc;
use std::sync::OnceLock;

use aluminium_core::protocol::{Event, WindowId};

use super::dispatch::dispatch_event;
use super::procs::wake_loop;
use super::state::Shared;
use super::ALU_WINDOW_CLASS;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, PostMessageW, RegisterWindowMessageW, WINDOW_STYLE, WM_ENDSESSION, WM_NULL,
    WM_QUERYENDSESSION, WM_SETTINGCHANGE, WM_TIMER, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// The private message the waker posts.
pub(super) fn posted_work_message() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| {
        // SAFETY: registers (or looks up) a message name; no other effect.
        let id = unsafe { RegisterWindowMessageW(windows::core::w!("Aluminium.PostedWork")) };
        if id == 0 {
            WM_NULL
        } else {
            id
        }
    })
}

/// Install the core's waker: post [`posted_work_message`] to `target`, the
/// session's message-only window.
pub(super) fn install_waker(shared: &Shared, target: HWND) {
    let message = posted_work_message();
    // A handle is not `Send`; the waker only passes it back to Windows.
    let target = target.0 as isize;
    shared.core.set_waker(move || {
        // SAFETY: PostMessageW may be called from any thread; a stale
        // handle fails harmlessly.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(target as *mut c_void)),
                message,
                WPARAM(0),
                LPARAM(0),
            );
        }
    });
}

/// Replace the waker with a no-op when the session ends.
pub(super) fn remove_waker(shared: &Shared) {
    shared.core.set_waker(|| {});
}

/// The waker's message arrived on the UI thread: drain the posted work.
pub(super) fn on_posted_work(shared: &Rc<Shared>) {
    dispatch_event(shared, Event::Wake);
}

/// Create the session's hidden top-level window, which receives the
/// broadcasts a message-only window does not (`WM_QUERYENDSESSION`,
/// `WM_ENDSESSION`, `WM_SETTINGCHANGE`). It is never shown and never
/// activated.
pub(super) fn create_broadcast_window(shared: &Rc<Shared>) -> Option<HWND> {
    // SAFETY: the class is registered; the Rc handed over is released in
    // WM_NCDESTROY.
    unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            ALU_WINDOW_CLASS,
            PCWSTR::null(),
            WINDOW_STYLE(WS_POPUP.0),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(shared.hinstance),
            Some(Rc::into_raw(shared.clone()) as *const c_void),
        )
    }
    .ok()
}

/// Messages for the broadcast window. `None` lets the default procedure
/// have the rest.
pub(super) fn broadcast_message(shared: &Rc<Shared>, msg: u32, wparam: WPARAM) -> Option<LRESULT> {
    match msg {
        WM_QUERYENDSESSION => {
            let agreed = request_termination(shared);
            Some(LRESULT(agreed as isize))
        }
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                // The session is ending whatever the app said: end the
                // loop, as for any platform quit.
                shared.quit.set(true);
                wake_loop(shared);
            }
            Some(LRESULT(0))
        }
        WM_TIMER if wparam.0 == super::transactions::ANIMATION_TIMER => {
            super::transactions::tick(shared);
            Some(LRESULT(0))
        }
        WM_SETTINGCHANGE | super::environment::WM_DWMCOLORIZATIONCOLORCHANGED => {
            super::environment::refresh(shared);
            None
        }
        _ => None,
    }
}

/// The open windows, in ascending id order.
fn open_windows(shared: &Shared) -> Vec<WindowId> {
    let mut ids: Vec<WindowId> = shared
        .state
        .borrow()
        .windows
        .keys()
        .map(|id| WindowId(*id))
        .collect();
    ids.sort();
    ids
}

/// The contract's termination sequence: `WindowCloseRequested` for every
/// open window, ascending, applying each reply before the next, until a
/// `Quit` has been applied. Returns whether the app agreed to end: it
/// quit, or it had no window left open to refuse with.
/// An explicit request to quit the app from inside it (the `Quit` role, the
/// standard Ctrl-Q): ask the core as for any termination request and, if
/// it agreed (every window closed, or `Quit` applied), end the loop,
/// whatever the quit-on-last-window-closed policy says. A veto keeps
/// everything running.
pub(super) fn quit_explicitly(shared: &Rc<Shared>) {
    if shared.dispatching.get() {
        // Never answered without the core: a nested loop delivered this.
        return;
    }
    if request_termination(shared) {
        shared.quit.set(true);
        wake_loop(shared);
    }
}

pub(super) fn request_termination(shared: &Rc<Shared>) -> bool {
    if shared.quit.get() {
        return true;
    }
    if shared.dispatching.get() {
        // The core is mid-event (a nested loop delivered the request):
        // it cannot be asked now, and refusing would cancel a logoff.
        return true;
    }
    for window in open_windows(shared) {
        if shared.quit.get() {
            break;
        }
        // The window may have closed in an earlier reply.
        if !shared.state.borrow().windows.contains_key(&window.0) {
            continue;
        }
        dispatch_event(shared, Event::WindowCloseRequested { window });
    }
    shared.quit.get() || shared.state.borrow().windows.is_empty()
}
