//! `NonBlocking` alerts: task dialogs that block nothing ("Alerts" in
//! `docs/BACKEND_CONTRACT.md`).
//!
//! A task dialog has no modeless form, and it disables the window it is
//! given as its parent. So each notice runs on a thread of its own, with
//! no parent: on the UI thread its loop would nest in whatever runs there,
//! and the first of two notices answered could not report before the
//! second closed. The dialog gets its window as *owner* once it exists
//! (`GWLP_HWNDPARENT`), which keeps it above that window without disabling
//! it. With no window it is topmost while the app is in the foreground,
//! and an ordinary window while another app is.
//!
//! It takes the keyboard from its own window only: with another one in the
//! foreground it opens without activating (`Quiet`).
//!
//! The thread never touches the session. What both sides need is in a
//! [`Link`]; the answer is reported by the UI thread, woken with the alert
//! message. While something blocks the whole app the dialog is disabled,
//! and refuses a press that reaches it all the same (an assistive app's).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use aluminium_core::protocol::{ActivationPolicy, Event, WindowId};

use super::alerts::{alert_message, click, Answering, Content, DialogKeys, PendingAlert};
use super::comctl::VisualStyles;
use super::dispatch::dispatch_event;
use super::state::Shared;

use windows::core::HRESULT;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, S_FALSE, S_OK, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::UI::Controls::{
    TASKDIALOG_NOTIFICATIONS, TDF_ALLOW_DIALOG_CANCELLATION, TDF_CALLBACK_TIMER,
    TDF_NO_SET_FOREGROUND, TDN_BUTTON_CLICKED, TDN_CREATED, TDN_DESTROYED, TDN_DIALOG_CONSTRUCTED,
    TDN_TIMER,
};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, PeekMessageW, PostMessageW, SetWindowLongPtrW, SetWindowPos,
    SetWindowsHookExW, ShowWindowAsync, UnhookWindowsHookEx, GWLP_HWNDPARENT, GWL_EXSTYLE,
    HCBT_ACTIVATE, HCBT_SETFOCUS, HHOOK, HWND_NOTOPMOST, HWND_TOPMOST, IDCANCEL, MSG, PM_NOREMOVE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, WH_CBT, WS_EX_TOPMOST,
};

/// A notice from its request to its report.
pub(super) struct Notice {
    id: u64,
    window: Option<WindowId>,
    link: Arc<Link>,
    thread: JoinHandle<()>,
    /// A test driver holds it ([`Answering::holds`]).
    held: bool,
}

/// What a notice's thread and the UI thread share. Neither calls into the
/// window manager while it holds the lock: such a call can wait for the
/// other thread.
#[derive(Default)]
struct Link(Mutex<LinkState>);

#[derive(Default, Clone, Copy)]
struct LinkState {
    /// The dialog's window once it exists, else 0.
    dialog: isize,
    /// The dialog's loop has gone idle once: all of it is there. Before
    /// that, another thread can find it half built.
    shown: bool,
    /// Something blocks the whole app.
    blocked: bool,
    /// Taken down: whatever it reports is not the user's answer.
    cancelled: bool,
    /// The dialog is gone; `button` is what it reported.
    done: bool,
    button: Option<usize>,
    /// The "Don't ask again" checkbox as it closed.
    suppressed: bool,
}

impl Link {
    fn lock(&self) -> MutexGuard<'_, LinkState> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn get(&self) -> LinkState {
        *self.lock()
    }
}

fn hwnd(raw: isize) -> Option<HWND> {
    (raw != 0).then_some(HWND(raw as *mut _))
}

/// The dialogs on screen, for this crate's tests and `bring_to_front`.
pub(super) fn dialogs(shared: &Shared) -> Vec<HWND> {
    let alerts = shared.alerts.borrow();
    let dialogs = alerts.notices.iter().map(|n| n.link.get().dialog);
    let mut dialogs: Vec<HWND> = dialogs.filter_map(hwnd).collect();
    drop(alerts);
    // Those drawn inside their windows (`drawn_alert.rs`).
    dialogs.extend(super::drawn_alert::notice_popups(shared));
    dialogs
}

impl Notice {
    /// Its window; `None` for one with no window.
    pub(super) fn window(&self) -> Option<WindowId> {
        self.window
    }

    /// Its task dialog, once all of it is there and until it closes.
    pub(super) fn shown_dialog(&self) -> Option<HWND> {
        let state = self.link.get();
        hwnd(state.dialog).filter(|_| state.shown)
    }

    pub(super) fn held_and_opening(&self) -> bool {
        let state = self.link.get();
        self.held && !state.shown && !state.done
    }
}

/// Whether an answer is yet to be reported.
pub(super) fn finished_waiting(shared: &Shared) -> bool {
    let alerts = shared.alerts.borrow();
    alerts.notices.iter().any(|n| n.link.get().done)
}

/// Show `alert` on a thread of its own, over `owner`.
pub(super) fn show(shared: &Rc<Shared>, alert: PendingAlert, owner: Option<HWND>) {
    let content = Content::new(&alert, owner);
    let prohibited = shared.appliance.services.borrow().policy == ActivationPolicy::Prohibited;
    // SAFETY: a plain query.
    let front = unsafe { GetForegroundWindow() };
    let quiet = prohibited || owner.is_some_and(|owner| owner != front);
    let answering = Answering::armed(shared, &alert.buttons, false);
    let held = answering.holds();
    let link = Arc::new(Link::default());
    // Handles are not Send; the thread only passes them on.
    let owner = owner.map_or(0, |h| h.0 as isize);
    let wake = shared.state.borrow().shell.timer_hwnd.0 as isize;
    let hinstance = shared.kit.hinstance.0 as isize;
    let of_thread = link.clone();
    let run = move || {
        let (button, suppressed) = run(
            &content, &of_thread, hinstance, owner, quiet, prohibited, answering,
        );
        {
            let mut state = of_thread.lock();
            state.dialog = 0;
            state.button = button;
            state.suppressed = suppressed;
            state.done = true;
        }
        // SAFETY: a post, which accepts any handle.
        unsafe {
            let _ = PostMessageW(hwnd(wake), alert_message(), WPARAM(0), LPARAM(0));
        }
    };
    match std::thread::Builder::new()
        .name("aluminium alert".into())
        .spawn(run)
    {
        Ok(thread) => shared.alerts.borrow_mut().notices.push(Notice {
            id: alert.id,
            window: alert.window,
            link,
            thread,
            held,
        }),
        // No thread, no dialog: it completes with no button.
        Err(_) => dispatch_event(
            shared,
            Event::AlertCompleted {
                id: alert.id,
                button: None,
                suppressed: alert.unshown_suppressed(),
            },
        ),
    }
}

/// Report every notice answered since the last call.
pub(super) fn report(shared: &Rc<Shared>) {
    loop {
        let answered = {
            let mut alerts = shared.alerts.borrow_mut();
            let index = alerts.notices.iter().position(|n| n.link.get().done);
            index.map(|index| alerts.notices.remove(index))
        };
        let Some(notice) = answered else { return };
        dispatch_event(
            shared,
            Event::AlertCompleted {
                id: notice.id,
                button: notice.link.get().button,
                suppressed: notice.link.get().suppressed,
            },
        );
    }
}

/// Something blocks the whole app now, or no longer does.
pub(super) fn set_blocked(shared: &Shared, blocked: bool) {
    let links: Vec<Arc<Link>> = {
        let alerts = shared.alerts.borrow();
        alerts.notices.iter().map(|n| n.link.clone()).collect()
    };
    for link in links {
        let dialog = {
            let mut state = link.lock();
            state.blocked = blocked;
            state.dialog
        };
        // One still opening takes it from the link.
        if let Some(dialog) = hwnd(dialog) {
            // SAFETY: a window of this process, or a stale handle, which
            // fails.
            unsafe {
                let _ = EnableWindow(dialog, !blocked);
            }
        }
    }
}

/// `window` closes: its notices go with it, unreported.
pub(super) fn window_closed(shared: &Shared, window: WindowId) {
    take_down(shared, |notice| notice.window == Some(window));
}

/// Take every notice down, unreported, and wait for the threads (a moment;
/// one that hangs is left behind).
pub(super) fn take_all_down(shared: &Shared) {
    take_down(shared, |_| true);
    let threads = std::mem::take(&mut shared.alerts.borrow_mut().closing);
    let deadline = Instant::now() + Duration::from_secs(3);
    while threads.iter().any(|t| !t.is_finished()) && Instant::now() < deadline {
        let mut msg = MSG::default();
        // Lets in what a closing dialog sends to this thread's windows.
        // SAFETY: msg is valid for writes; nothing is removed.
        unsafe {
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn take_down(shared: &Shared, which: impl Fn(&Notice) -> bool) {
    let closing: Vec<Notice> = {
        let mut alerts = shared.alerts.borrow_mut();
        let (closing, kept) = std::mem::take(&mut alerts.notices)
            .into_iter()
            .partition(|n| which(n));
        alerts.notices = kept;
        closing
    };
    for notice in closing {
        let dialog = {
            let mut state = notice.link.lock();
            state.cancelled = true;
            state.dialog
        };
        // One still opening sees `cancelled` and closes itself.
        if let Some(dialog) = hwnd(dialog) {
            // SAFETY: a window of this process, or a stale handle, which
            // fails. Without its owner, it is not destroyed along with a
            // window of another thread.
            unsafe {
                let _ = ShowWindowAsync(dialog, SW_HIDE);
                SetWindowLongPtrW(dialog, GWLP_HWNDPARENT, 0);
            }
            click(dialog, IDCANCEL.0);
        }
        let mut alerts = shared.alerts.borrow_mut();
        alerts.closing.retain(|thread| !thread.is_finished());
        alerts.closing.push(notice.thread);
    }
}

// ---------------------------------------------------------------------------
// On the notice's thread
// ---------------------------------------------------------------------------

/// What the dialog's callback needs.
struct CallbackData<'a> {
    link: &'a Link,
    owner: Option<HWND>,
    prohibited: bool,
    answering: Answering,
}

/// Run the dialog on this thread; the button it reports.
fn run(
    content: &Content,
    link: &Link,
    hinstance: isize,
    owner: isize,
    quiet: bool,
    prohibited: bool,
    answering: Answering,
) -> (Option<usize>, bool) {
    if link.get().cancelled {
        return (None, content.suppressed(None));
    }
    // Activation contexts are per thread: this one needs comctl32 6.0 too.
    let Ok(_styles) = VisualStyles::activate() else {
        return (None, content.suppressed(None));
    };
    let (no_default, destructive) = (content.no_default(), content.destructive());
    let _keys = (no_default || !destructive.is_empty())
        .then(|| DialogKeys::install(None, no_default, destructive));
    let _quiet = quiet.then(Quiet::install);
    let data = CallbackData {
        link,
        owner: hwnd(owner),
        prohibited,
        answering,
    };
    let flags = TDF_ALLOW_DIALOG_CANCELLATION.0
        | TDF_CALLBACK_TIMER.0
        | if quiet { TDF_NO_SET_FOREGROUND.0 } else { 0 };
    let pressed = content.run(
        HWND::default(),
        hinstance,
        flags,
        callback,
        &data as *const CallbackData as isize,
    );
    let suppressed = content.suppressed(pressed.map(|(_, verified)| verified));
    if data.answering.gave_up() {
        return (None, suppressed);
    }
    let button = pressed.and_then(|(pressed, _)| content.reported(pressed));
    (button, suppressed)
}

unsafe extern "system" fn callback(
    dialog: HWND,
    msg: TASKDIALOG_NOTIFICATIONS,
    wparam: WPARAM,
    _lparam: LPARAM,
    data: isize,
) -> HRESULT {
    // A panic must not unwind into comctl32.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `data` is the CallbackData that `run` passed, alive for
        // the whole TaskDialogIndirect call.
        let data = unsafe { &*(data as *const CallbackData) };
        match msg {
            TDN_DIALOG_CONSTRUCTED => {
                if let Some(owner) = data.owner {
                    // SAFETY: this thread's own window, not shown yet; an
                    // owner that is gone fails.
                    unsafe {
                        SetWindowLongPtrW(dialog, GWLP_HWNDPARENT, owner.0 as isize);
                    }
                }
            }
            TDN_CREATED => created(data, dialog),
            TDN_TIMER => tick(data, dialog),
            TDN_BUTTON_CLICKED => {
                let state = data.link.get();
                let held = state.blocked && !state.cancelled;
                if held || DialogKeys::refuses(wparam.0 as i32) {
                    return S_FALSE; // stays up
                }
            }
            TDN_DESTROYED => data.link.lock().dialog = 0,
            _ => {}
        }
        S_OK
    }))
    .unwrap_or(S_OK)
}

fn created(data: &CallbackData, dialog: HWND) {
    match data.owner {
        Some(owner) => centre(dialog, owner),
        None => stay_above_the_app(data, dialog),
    }
    data.link.lock().dialog = dialog.0 as isize;
    // Blocked before or while it opened. Again if that changed meanwhile:
    // the UI thread's call and this one come in no set order.
    let mut blocked = data.link.get().blocked;
    while blocked {
        // SAFETY: this thread's own window.
        unsafe {
            let _ = EnableWindow(dialog, false);
        }
        if data.link.get().blocked {
            break;
        }
        // SAFETY: as above.
        unsafe {
            let _ = EnableWindow(dialog, true);
        }
        blocked = data.link.get().blocked;
    }
    if data.link.get().cancelled {
        click(dialog, IDCANCEL.0);
    } else {
        DialogKeys::created(dialog);
        data.answering.created(dialog);
    }
}

/// About every 200 ms.
fn tick(data: &CallbackData, dialog: HWND) {
    QUIET.set(false);
    data.link.lock().shown = true;
    if data.owner.is_none() {
        stay_above_the_app(data, dialog);
    }
    data.answering.tick(dialog);
}

/// Centre `dialog` on `owner`, within its monitor's work area.
fn centre(dialog: HWND, owner: HWND) {
    let (mut size, mut over) = (RECT::default(), RECT::default());
    let mut monitor = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain queries into valid out-pointers, and a move of this
    // thread's own window.
    unsafe {
        let nearest = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
        if GetWindowRect(dialog, &mut size).is_err()
            || GetWindowRect(owner, &mut over).is_err()
            || !GetMonitorInfoW(nearest, &mut monitor).as_bool()
        {
            return; // where the task dialog put it
        }
        let work = monitor.rcWork;
        let (width, height) = (size.right - size.left, size.bottom - size.top);
        let x = (over.left + over.right - width) / 2;
        let y = (over.top + over.bottom - height) / 2;
        let _ = SetWindowPos(
            dialog,
            None,
            x.min(work.right - width).max(work.left),
            y.min(work.bottom - height).max(work.top),
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// With no window to own it: topmost while the app is in the foreground,
/// behind the other app's window while it is not.
fn stay_above_the_app(data: &CallbackData, dialog: HWND) {
    let topmost = |window: HWND| {
        // SAFETY: a plain query; any handle is accepted.
        let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) };
        style & WS_EX_TOPMOST.0 as isize != 0
    };
    // SAFETY: plain queries.
    let (front, ours) = unsafe {
        let front = GetForegroundWindow();
        let mut process = 0;
        GetWindowThreadProcessId(front, Some(&mut process));
        (front, process == GetCurrentProcessId())
    };
    if ours == topmost(dialog) {
        return;
    }
    let after = if ours {
        HWND_TOPMOST
    } else if front.0.is_null() || topmost(front) || data.prohibited {
        HWND_NOTOPMOST
    } else {
        front // not topmost, so nor is what goes behind it
    };
    // SAFETY: this thread's own window.
    unsafe {
        let _ = SetWindowPos(
            dialog,
            Some(after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

thread_local! {
    /// The dialog of this thread is opening and must not take the keyboard.
    static QUIET: Cell<bool> = const { Cell::new(false) };
}

/// While alive and [`QUIET`], a hook refuses to activate this thread's
/// windows: a task dialog activates itself when it shows, whatever its
/// flags, and the thread shares its input state with the owner's.
struct Quiet(HHOOK);

impl Quiet {
    fn install() -> Quiet {
        QUIET.set(true);
        // SAFETY: a thread-local hook on this thread, removed on drop.
        let hook = unsafe {
            SetWindowsHookExW(WH_CBT, Some(refuse_activation), None, GetCurrentThreadId())
        };
        Quiet(hook.unwrap_or_default())
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        QUIET.set(false);
        if !self.0.is_invalid() {
            // SAFETY: the hook installed by `install`.
            unsafe {
                let _ = UnhookWindowsHookEx(self.0);
            }
        }
    }
}

unsafe extern "system" fn refuse_activation(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let activates = code == HCBT_ACTIVATE as i32 || code == HCBT_SETFOCUS as i32;
    if activates && QUIET.get() {
        return LRESULT(1);
    }
    // SAFETY: passing the hook on.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}
