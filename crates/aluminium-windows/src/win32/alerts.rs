//! Alerts: `ShowAlert` as a task dialog (`TaskDialogIndirect`, comctl32
//! 6.0), the native Windows alert.
//!
//! * **Ordering.** A request is queued while its batch applies and a
//!   private message opens it from the loop once the core is idle, as for
//!   file dialogs. Alerts show one at a time, in request order (which also
//!   keeps them one at a time per window).
//! * **Look.** The alert's title is the task dialog's main instruction and
//!   its message the content, under the owner window's title. `style` picks
//!   the main icon (information, warning, error). Buttons are custom task
//!   dialog buttons in Windows order: the `Cancel` button last, the others
//!   as sent. The default (Return) is the `Default` button; without one,
//!   the `Cancel` button; without either, the first button that is not
//!   `Destructive`. A `Destructive` button is never the default
//!   (coordinator ruling), though Windows would default to the first
//!   button, often the destructive one. Windows has no destructive button
//!   style, so `Destructive` looks like any other. The
//!   reported index is always into the buttons as sent.
//! * **Dismissal.** Escape and the close box are allowed: they choose the
//!   `Cancel` button when there is one, else report `None`.
//! * **Presentation.** Both presentations are owned by the alert's window,
//!   which a task dialog disables while it shows (a `Sheet` on Windows).
//!   `Modal` is app-modal: the app's other windows are disabled too, and
//!   enabled again afterwards.
//! * **Closed window.** A request whose window closed before it opened is
//!   dropped; destroying the window destroys the dialog it owns, and then
//!   nothing is reported, as the contract asks.

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::OnceLock;

use aluminium_core::protocol::{
    AlertButton, AlertStyle, ButtonRole, DialogPresentation, Event, WindowId,
};

use super::comctl::comctl32;
use super::dispatch::dispatch_event;
use super::state::Shared;
use super::util::wide;
use super::widgets::get_window_text;

use windows::core::{HRESULT, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, S_OK, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Controls::{
    TASKDIALOGCONFIG, TASKDIALOG_BUTTON, TASKDIALOG_FLAGS, TASKDIALOG_NOTIFICATIONS,
    TDF_ALLOW_DIALOG_CANCELLATION, TDF_CALLBACK_TIMER, TDF_POSITION_RELATIVE_TO_WINDOW,
    TDM_CLICK_BUTTON, TDN_CREATED, TDN_DESTROYED, TDN_TIMER,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, IsWindowEnabled, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DestroyWindow, PostMessageW, RegisterWindowMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, HHOOK, IDCANCEL, MSG, MSGF_DIALOGBOX, WH_MSGFILTER, WM_CHAR, WM_KEYDOWN,
    WM_KEYUP, WM_NULL,
};

/// The first custom button id; button `i` as sent is `FIRST_BUTTON + i`.
const FIRST_BUTTON: i32 = 100;

/// A `ShowAlert` waiting for the loop.
pub(super) struct PendingAlert {
    pub(super) id: u64,
    pub(super) window: WindowId,
    pub(super) style: AlertStyle,
    pub(super) title: String,
    pub(super) message: String,
    pub(super) buttons: Vec<AlertButton>,
    pub(super) presentation: DialogPresentation,
}

/// The alert state of one session.
#[derive(Default)]
pub(super) struct AlertState {
    pending: VecDeque<PendingAlert>,
    /// An alert is on screen (its task dialog runs a modal loop).
    showing: bool,
    /// The task dialog on screen, once created.
    pub(super) dialog: Option<HWND>,
}

/// The private message that opens queued alerts.
pub(super) fn alert_message() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| {
        // SAFETY: registers (or looks up) a message name; no other effect.
        let id = unsafe { RegisterWindowMessageW(windows::core::w!("Aluminium.Alert")) };
        if id == 0 {
            WM_NULL
        } else {
            id
        }
    })
}

/// Whether this session can show task dialogs (comctl32 6.0 loaded).
pub(super) fn supported() -> bool {
    comctl32().has_task_dialog()
}

/// Queue a `ShowAlert` and ask the loop to open it.
pub(super) fn request(shared: &Shared, alert: PendingAlert) {
    shared.alerts.borrow_mut().pending.push_back(alert);
    post(shared);
}

fn post(shared: &Shared) {
    let hwnd = shared.state.borrow().timer_hwnd;
    // SAFETY: a private message to this session's live message-only
    // window.
    let posted = !hwnd.0.is_null()
        && unsafe { PostMessageW(Some(hwnd), alert_message(), WPARAM(0), LPARAM(0)) }.is_ok();
    if !posted {
        // No loop will open it: complete each with no button (queued if the
        // core is busy).
        let pending: Vec<_> = shared.alerts.borrow_mut().pending.drain(..).collect();
        for alert in pending {
            shared
                .pending
                .borrow_mut()
                .push_back(Event::AlertCompleted {
                    id: alert.id,
                    button: None,
                });
        }
    }
}

/// Open every queued alert in turn. Runs from the alert message; waits
/// while the core is busy or another alert is on screen.
pub(super) fn show_pending(shared: &Rc<Shared>) {
    if shared.alerts.borrow().showing {
        return; // the open one's loop continues the queue when it closes
    }
    if shared.dispatching.get() {
        post(shared);
        return;
    }
    loop {
        let next = shared.alerts.borrow_mut().pending.pop_front();
        let Some(alert) = next else { break };
        if shared.quit.get() {
            break;
        }
        let Some(owner) = owner_of(shared, alert.window) else {
            continue; // its window closed first: nothing to report
        };
        shared.alerts.borrow_mut().showing = true;
        let button = show(shared, &alert, owner);
        {
            let mut alerts = shared.alerts.borrow_mut();
            alerts.showing = false;
            alerts.dialog = None;
        }
        if owner_of(shared, alert.window).is_none() {
            continue; // the window closed while the alert showed
        }
        dispatch_event(
            shared,
            Event::AlertCompleted {
                id: alert.id,
                button,
            },
        );
    }
}

fn owner_of(shared: &Shared, window: WindowId) -> Option<HWND> {
    shared.state.borrow().windows.get(&window.0).map(|w| w.hwnd)
}

/// The buttons in Windows order (the `Cancel` button last), as indexes
/// into `buttons`.
pub(super) fn display_order(buttons: &[AlertButton]) -> Vec<usize> {
    let (cancel, rest): (Vec<usize>, Vec<usize>) =
        (0..buttons.len()).partition(|&i| buttons[i].role == ButtonRole::Cancel);
    rest.into_iter().chain(cancel).collect()
}

/// The index reported for the task dialog's result `pressed`.
pub(super) fn reported_button(buttons: &[AlertButton], pressed: i32) -> Option<usize> {
    if pressed == IDCANCEL.0 {
        return buttons.iter().position(|b| b.role == ButtonRole::Cancel);
    }
    usize::try_from(pressed - FIRST_BUTTON)
        .ok()
        .filter(|i| *i < buttons.len())
}

/// A test driver's armed answer, as the callback carries it out.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Answer {
    /// Click the button with this id.
    Click(i32),
    /// Press this key in the dialog, as the user would.
    Key(u16),
}

/// What the task dialog's callback needs.
struct CallbackData<'a> {
    shared: &'a Shared,
    answer: Option<Answer>,
    /// Timer notifications seen (a key answer is sent on the first).
    ticks: Cell<u32>,
}

/// Timer ticks (about 200 ms each) after which a key that closed nothing
/// gives up: the dialog is destroyed and reports no button, so a test
/// fails rather than hangs.
const KEY_GIVE_UP_TICKS: u32 = 25;

unsafe extern "system" fn callback(
    hwnd: HWND,
    msg: TASKDIALOG_NOTIFICATIONS,
    _wparam: WPARAM,
    _lparam: LPARAM,
    data: isize,
) -> HRESULT {
    // A panic must not unwind into comctl32.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `data` is the CallbackData that `show` passed, alive for
        // the whole TaskDialogIndirect call.
        let data = unsafe { &*(data as *const CallbackData) };
        if msg == TDN_CREATED {
            if let Ok(mut alerts) = data.shared.alerts.try_borrow_mut() {
                alerts.dialog = Some(hwnd);
            }
            if let Some(Answer::Click(button)) = data.answer {
                // SAFETY: a message to the live dialog of this thread,
                // handled by its own loop: the same as a click.
                unsafe {
                    let _ = PostMessageW(
                        Some(hwnd),
                        TDM_CLICK_BUTTON.0 as u32,
                        WPARAM(button as usize),
                        LPARAM(0),
                    );
                }
            }
        } else if msg == TDN_TIMER {
            if let Some(Answer::Key(vk)) = data.answer {
                let ticks = data.ticks.get() + 1;
                data.ticks.set(ticks);
                // SAFETY: messages to live windows of this thread: the
                // dialog's focused window receives the key as typed.
                unsafe {
                    if ticks == 1 {
                        let focus = GetFocus();
                        let target = if focus.0.is_null() { hwnd } else { focus };
                        let _ =
                            PostMessageW(Some(target), WM_KEYDOWN, WPARAM(vk.into()), LPARAM(1));
                        let _ = PostMessageW(
                            Some(target),
                            WM_KEYUP,
                            WPARAM(vk.into()),
                            LPARAM(0xC000_0001u32 as isize),
                        );
                    } else if ticks == KEY_GIVE_UP_TICKS {
                        let _ = DestroyWindow(hwnd);
                    }
                }
            }
        } else if msg == TDN_DESTROYED {
            if let Ok(mut alerts) = data.shared.alerts.try_borrow_mut() {
                alerts.dialog = None;
            }
        }
    }));
    S_OK
}

/// A test driver's armed answer to the next alert.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ArmedAlert {
    /// Click the button at this index into the alert's buttons as sent.
    Button(usize),
    /// Press Return: the default button.
    Return,
    /// Press Escape: the Cancel-role button, else close with no button.
    Escape,
}

/// Show `alert` owned by `owner`; the reported button.
fn show(shared: &Rc<Shared>, alert: &PendingAlert, owner: HWND) -> Option<usize> {
    let window_title = wide(&get_window_text(owner));
    let title = wide(&alert.title);
    let message = wide(&alert.message);
    let labels: Vec<Vec<u16>> = alert.buttons.iter().map(|b| wide(&b.title)).collect();
    let buttons: Vec<TASKDIALOG_BUTTON> = display_order(&alert.buttons)
        .into_iter()
        .map(|i| TASKDIALOG_BUTTON {
            nButtonID: FIRST_BUTTON + i as i32,
            pszButtonText: PCWSTR(labels[i].as_ptr()),
        })
        .collect();
    let roles: Vec<ButtonRole> = alert.buttons.iter().map(|b| b.role).collect();
    let default = crate::logic::alert_default(&roles, &display_order(&alert.buttons));
    // A task dialog always has a default (0 means the first button), so
    // with none allowed (only Destructive buttons) Return is filtered out
    // of the dialog's loop instead (`NoReturn`).
    let no_default = default.is_none();
    let default = default.map_or(0, |i| FIRST_BUTTON + i as i32);
    // TD_INFORMATION_ICON, TD_WARNING_ICON, TD_ERROR_ICON
    // (MAKEINTRESOURCEW(-3), (-1), (-2)).
    let icon = match alert.style {
        AlertStyle::Warning => -1i16,
        AlertStyle::Critical => -2,
        _ => -3,
    };
    // A test driver's armed answer (or a cancel when none is armed).
    // Return and Escape are typed into the dialog, so the dialog's own
    // default and cancel handling answers.
    let answer =
        shared
            .alert_responses
            .borrow_mut()
            .as_mut()
            .map(|armed| match armed.pop_front() {
                Some(ArmedAlert::Button(index)) if index < alert.buttons.len() => {
                    Answer::Click(FIRST_BUTTON + index as i32)
                }
                Some(ArmedAlert::Return) => Answer::Key(VK_RETURN.0),
                Some(ArmedAlert::Escape) => Answer::Key(VK_ESCAPE.0),
                _ => Answer::Click(IDCANCEL.0),
            });
    let keyed = matches!(answer, Some(Answer::Key(_)));
    let data = CallbackData {
        shared,
        answer,
        ticks: Cell::new(0),
    };
    let mut config = TASKDIALOGCONFIG {
        cbSize: std::mem::size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: owner,
        hInstance: shared.hinstance,
        dwFlags: TASKDIALOG_FLAGS(
            TDF_ALLOW_DIALOG_CANCELLATION.0
                | TDF_POSITION_RELATIVE_TO_WINDOW.0
                | if keyed { TDF_CALLBACK_TIMER.0 } else { 0 },
        ),
        pszWindowTitle: PCWSTR(window_title.as_ptr()),
        pszMainInstruction: PCWSTR(title.as_ptr()),
        pszContent: if alert.message.is_empty() {
            PCWSTR::null()
        } else {
            PCWSTR(message.as_ptr())
        },
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        nDefaultButton: default,
        pfCallback: Some(callback),
        lpCallbackData: &data as *const CallbackData as isize,
        ..Default::default()
    };
    config.Anonymous1.pszMainIcon = PCWSTR(icon as u16 as usize as *const u16);
    // App-modal: the app's other windows are disabled while it shows.
    let disabled: Vec<HWND> = if alert.presentation == DialogPresentation::Modal {
        disable_other_windows(shared, owner)
    } else {
        Vec::new()
    };
    // SAFETY: every pointer in `config` (strings, buttons, callback data)
    // outlives the call, which runs the dialog's modal loop on this thread.
    let result = {
        let _filter = no_default.then(NoReturn::install);
        unsafe { comctl32().task_dialog_indirect(&config) }
    };
    enable_again(disabled);
    match result {
        Some((hr, pressed)) if hr.is_ok() => reported_button(&alert.buttons, pressed),
        _ => None,
    }
}

/// While alive, a thread message filter (`WH_MSGFILTER`) drops plain
/// Return from dialog loops on this thread: an alert whose buttons are all
/// `Destructive` has no default, and Return must not press one (focused
/// or first). Space and clicks still do.
struct NoReturn(HHOOK);

impl NoReturn {
    fn install() -> NoReturn {
        // SAFETY: a thread-local hook on this thread, removed on drop.
        let hook = unsafe {
            SetWindowsHookExW(
                WH_MSGFILTER,
                Some(no_return_filter),
                None,
                GetCurrentThreadId(),
            )
        }
        .unwrap_or_default();
        NoReturn(hook)
    }
}

impl Drop for NoReturn {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: the hook installed by `install`.
            unsafe {
                let _ = UnhookWindowsHookEx(self.0);
            }
        }
    }
}

unsafe extern "system" fn no_return_filter(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == MSGF_DIALOGBOX as i32 && lparam.0 != 0 {
        // SAFETY: for WH_MSGFILTER, lparam points at the MSG being filtered.
        let msg = unsafe { &*(lparam.0 as *const MSG) };
        let key = msg.message == WM_KEYDOWN || msg.message == WM_CHAR;
        let enter = if msg.message == WM_CHAR {
            msg.wParam.0 == 0x0D
        } else {
            msg.wParam.0 == usize::from(VK_RETURN.0)
        };
        if key && enter {
            return LRESULT(1);
        }
    }
    // SAFETY: passing the hook on.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// For app-modal native UI (alerts, file dialogs) owned by `owner`:
/// disable the app's other enabled windows, and return them for
/// [`enable_again`].
pub(super) fn disable_other_windows(shared: &Shared, owner: HWND) -> Vec<HWND> {
    let others: Vec<HWND> = shared
        .state
        .borrow()
        .windows
        .values()
        .map(|w| w.hwnd)
        .filter(|h| *h != owner)
        .collect();
    others
        .into_iter()
        // SAFETY: plain calls on live windows of this thread.
        .filter(|h| unsafe { IsWindowEnabled(*h) }.as_bool())
        .inspect(|h| unsafe {
            let _ = EnableWindow(*h, false);
        })
        .collect()
}

/// Enable again the windows [`disable_other_windows`] disabled, if they
/// still exist.
pub(super) fn enable_again(disabled: Vec<HWND>) {
    for hwnd in disabled {
        // SAFETY: a window disabled for modal UI, if it still exists.
        unsafe {
            if windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(hwnd)).as_bool() {
                let _ = EnableWindow(hwnd, true);
            }
        }
    }
}
