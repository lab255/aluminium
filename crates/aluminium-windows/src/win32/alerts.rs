//! Alerts: `ShowAlert` as a task dialog (`TaskDialogIndirect`, comctl32
//! 6.0), the native Windows alert, or drawn inside its window
//! (`AlertPresentation::InWindow`, `drawn_alert.rs`), which keeps every
//! rule below but runs without a modal loop.
//!
//! * **Ordering.** A request is queued while its batch applies and a
//!   private message opens it from the loop once the core is idle, as for
//!   file dialogs. Alerts that block show one at a time, in request order
//!   (which also keeps them one at a time per window). A `NonBlocking` one
//!   (`notices.rs`) waits for the earlier alerts of its window only, and for
//!   the end of what blocks the whole app.
//! * **Look.** The alert's title is the task dialog's main instruction and
//!   its message the content, under the owner window's title. `style` picks
//!   the main icon (information, warning, error). Buttons are custom task
//!   dialog buttons in Windows order: the `Cancel` button last, the others
//!   as sent. The default (Return) is the `Default` button; without one,
//!   none: a task dialog always defaults to some button (the first, often
//!   the destructive one), so Return is filtered out while such an alert
//!   is open, and the `Cancel` button, if any, only has the focus. It is
//!   filtered out on a focused `Destructive` button too: Space presses it. A
//!   `Destructive` button is never the default (coordinator ruling). Windows has no destructive button
//!   style, so `Destructive` looks like any other. The
//!   reported index is always into the buttons as sent.
//! * **Dismissal.** Escape and the close box are allowed: they choose the
//!   `Cancel` button when there is one, else report `None`.
//! * **Blocking.** An alert is owned by its window, which a task dialog
//!   disables while it shows. The app's other windows go on working, by
//!   keyboard too: the dialog's loop would hand their keys out without the
//!   contract's dispatch, so a filter routes them through it
//!   (`DialogKeys`). `BlockApp` disables the other windows as well, and so
//!   does an alert with no window (`ShowAppAlert`), which has no owner and
//!   takes the foreground. An app-modal file dialog blocks the same way.
//!   These blocks can nest, so they are a stack ([`begin_app_block`]):
//!   a window opened under them, and the `NonBlocking` alerts, are disabled
//!   until the outermost ends. The notification area icons belong to a
//!   window of their own, which stays enabled, and the dialog's loop
//!   delivers their clicks, so status menus go on working under any alert.
//! * **Closed window.** A request whose window closed before it opened is
//!   dropped; destroying the window destroys the dialog it owns, and then
//!   nothing is reported, as the contract asks.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use aluminium_core::protocol::{
    ActivationPolicy, AlertBehavior, AlertButton, AlertStyle, AlertSuppression, ButtonRole, Event,
    WindowId,
};

use super::comctl::comctl32;
use super::dispatch::dispatch_event;
use super::notices;
use super::state::Shared;
use super::text::get_window_text;
use super::util::{key, wide};

use windows::core::{HRESULT, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, S_FALSE, S_OK, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Controls::{
    TASKDIALOGCONFIG, TASKDIALOG_BUTTON, TASKDIALOG_FLAGS, TASKDIALOG_NOTIFICATIONS,
    TDF_ALLOW_DIALOG_CANCELLATION, TDF_CALLBACK_TIMER, TDF_NO_SET_FOREGROUND,
    TDF_POSITION_RELATIVE_TO_WINDOW, TDF_VERIFICATION_FLAG_CHECKED, TDM_CLICK_BUTTON,
    TDN_BUTTON_CLICKED, TDN_CREATED, TDN_DESTROYED, TDN_TIMER,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetCapture, GetFocus, IsWindowEnabled, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DestroyWindow, GetAncestor, GetClassNameW, GetForegroundWindow, GetWindowLongW,
    IsChild, PeekMessageW, PostMessageW, RegisterWindowMessageW, SetForegroundWindow,
    SetWindowsHookExW, UnhookWindowsHookEx, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, BS_TYPEMASK, GA_ROOT,
    GWL_STYLE, HHOOK, IDCANCEL, MSG, MSGF_DIALOGBOX, PEEK_MESSAGE_REMOVE_TYPE, PM_NOREMOVE,
    PM_QS_POSTMESSAGE, PM_REMOVE, WH_MSGFILTER, WM_CHAR, WM_KEYDOWN, WM_KEYFIRST, WM_KEYLAST,
    WM_KEYUP, WM_LBUTTONDOWN, WM_NULL,
};

/// The first custom button id; button `i` as sent is `FIRST_BUTTON + i`.
pub(super) const FIRST_BUTTON: i32 = 100;

/// A `ShowAlert` waiting for the loop.
pub(super) struct PendingAlert {
    pub(super) id: u64,
    /// The owner, or `None` for `ShowAppAlert`: over the whole app.
    pub(super) window: Option<WindowId>,
    pub(super) style: AlertStyle,
    pub(super) title: String,
    pub(super) message: String,
    pub(super) buttons: Vec<AlertButton>,
    pub(super) behavior: AlertBehavior,
    /// The "Don't ask again" checkbox: the task dialog's verification
    /// checkbox.
    pub(super) suppression: Option<AlertSuppression>,
    /// Drawn inside its window (`AlertPresentation::InWindow`) rather than
    /// as a task dialog.
    pub(super) in_window: bool,
}

impl PendingAlert {
    /// What `AlertCompleted` reports for an alert never shown: the state
    /// its checkbox would have opened with.
    pub(super) fn unshown_suppressed(&self) -> bool {
        self.suppression.as_ref().is_some_and(|s| s.checked)
    }
}

/// The alert state of one session.
#[derive(Default)]
pub(super) struct AlertState {
    pending: VecDeque<PendingAlert>,
    /// An alert that blocks is on screen (its task dialog runs a modal
    /// loop): its window, if it has one.
    showing: Option<Option<WindowId>>,
    /// Its task dialog, once created.
    pub(super) dialog: Option<HWND>,
    /// What blocks the whole app, innermost last: the windows each disabled.
    blocks: Vec<Vec<HWND>>,
    /// The `NonBlocking` alerts on screen.
    pub(super) notices: Vec<notices::Notice>,
    /// The alerts drawn inside their windows on screen (`drawn_alert.rs`),
    /// oldest first: at most one that blocks, and notices.
    pub(super) drawn: Vec<super::drawn_alert::Drawn>,
    /// Threads of notices taken down, as far as they still run.
    pub(super) closing: Vec<std::thread::JoinHandle<()>>,
    /// A test driver's alerts on screen, oldest first.
    standing: Vec<Arc<Standing>>,
    /// The alert on screen has no window.
    app_alert: bool,
    /// The last alert closed because its armed key closed nothing.
    #[cfg(test)]
    pub(super) gave_up: bool,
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
    let over = alert
        .window
        .filter(|_| alert.behavior != AlertBehavior::BlockApp);
    super::cues::surface_asked(shared, over);
    match alert.behavior {
        AlertBehavior::NonBlocking => {}
        AlertBehavior::BlockApp => super::modals::dialog_asked(shared, None),
        _ => super::modals::dialog_asked(shared, alert.window),
    }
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
            let unanswered = Event::AlertCompleted {
                id: alert.id,
                button: None,
                suppressed: alert.unshown_suppressed(),
            };
            super::dispatch::push(shared, unanswered);
        }
    }
}

/// Open every queued alert in turn, and report the `NonBlocking` ones
/// answered. Runs from the alert message; waits while the core is busy or
/// another alert is on screen.
pub(super) fn show_pending(shared: &Rc<Shared>) {
    if shared.dispatching.get() {
        let alerts = shared.alerts.borrow();
        // With one on screen, its end continues the queue.
        let waiting = alerts.showing.is_none() && !alerts.pending.is_empty();
        drop(alerts);
        if waiting || notices::finished_waiting(shared) {
            post(shared);
        }
        return;
    }
    notices::report(shared);
    show_notices(shared);
    if shared.alerts.borrow().showing.is_some() {
        return; // the open one's loop continues the queue when it closes
    }
    loop {
        let next = {
            let pending = &mut shared.alerts.borrow_mut().pending;
            let blocking = pending
                .iter()
                .position(|a| a.behavior != AlertBehavior::NonBlocking);
            blocking.and_then(|index| pending.remove(index))
        };
        let Some(alert) = next else { break };
        // A menu does not stay under an alert. The app hears it closed, and
        // may close the alert's window at that.
        super::drawn_menu::dismiss(shared);
        if shared.quit.get() {
            break;
        }
        let owner = match alert.window {
            Some(window) => match owner_of(shared, window) {
                Some(owner) => Some(owner),
                None => continue, // its window closed first: nothing to report
            },
            None => None,
        };
        shared.alerts.borrow_mut().showing = Some(alert.window);
        // Drawn inside its window: no modal loop; its answer continues the
        // queue (`drawn_closed`).
        let alert = match owner.filter(|_| alert.in_window) {
            Some(owner) => match super::drawn_alert::open(shared, alert, owner) {
                Ok(()) => return,
                Err(alert) => *alert, // no dialog: the task dialog instead
            },
            None => alert,
        };
        let (button, suppressed) = show(shared, &alert, owner);
        {
            let mut alerts = shared.alerts.borrow_mut();
            alerts.showing = None;
            alerts.dialog = None;
        }
        let closed = alert
            .window
            .is_some_and(|window| owner_of(shared, window).is_none());
        // Closed while the alert showed: nothing to report.
        if !closed {
            dispatch_event(
                shared,
                Event::AlertCompleted {
                    id: alert.id,
                    button,
                    suppressed,
                },
            );
        }
        show_notices(shared);
    }
}

/// Show the queued `NonBlocking` alerts whose turn it is: no earlier alert
/// of the same window (or of none) is queued or on screen, and nothing
/// blocks the whole app.
fn show_notices(shared: &Rc<Shared>) {
    loop {
        if shared.quit.get() {
            return;
        }
        let next = {
            let mut alerts = shared.alerts.borrow_mut();
            if !alerts.blocks.is_empty() {
                return;
            }
            let pending = &alerts.pending;
            let index = (0..pending.len()).find(|&index| {
                let alert = &pending[index];
                alert.behavior == AlertBehavior::NonBlocking
                    && alerts.showing != Some(alert.window)
                    && !pending.iter().take(index).any(|a| a.window == alert.window)
                    && !alerts.notices.iter().any(|n| n.window() == alert.window)
                    && !alerts.drawn.iter().any(|d| Some(d.window) == alert.window)
            });
            index.and_then(|index| alerts.pending.remove(index))
        };
        let Some(alert) = next else { return };
        match alert.window {
            None => notices::show(shared, alert, None),
            Some(window) => {
                // Its window closed first: nothing to report.
                if let Some(owner) = owner_of(shared, window) {
                    let alert = match alert.in_window {
                        true => match super::drawn_alert::open(shared, alert, owner) {
                            Ok(()) => continue,
                            Err(alert) => *alert,
                        },
                        false => alert,
                    };
                    notices::show(shared, alert, Some(owner));
                }
            }
        }
    }
}

fn owner_of(shared: &Shared, window: WindowId) -> Option<HWND> {
    shared.state.borrow().windows.get(&window.0).map(|w| w.hwnd)
}

/// Drawn alert `id` of `window` closed (`drawn_alert.rs`): report `answer`
/// unless the window closed first, and go on with the queue.
pub(super) fn drawn_closed(
    shared: &Rc<Shared>,
    id: u64,
    window: WindowId,
    blocking: bool,
    answer: Option<(Option<usize>, bool)>,
) {
    if blocking {
        shared.alerts.borrow_mut().showing = None;
    }
    if let Some((button, suppressed)) = answer {
        if owner_of(shared, window).is_some() {
            dispatch_event(
                shared,
                Event::AlertCompleted {
                    id,
                    button,
                    suppressed,
                },
            );
        }
    }
    post(shared);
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
    /// Leave it up for the next answer.
    Hold,
}

/// An alert a test driver answers, as the driver sees it: whether it is up
/// and waits for an answer, and that answer once armed. The dialog's thread
/// has the other end, which for a `NonBlocking` alert is not the UI thread.
pub(super) struct Standing {
    buttons: usize,
    state: Mutex<StandingState>,
}

#[derive(Default, Clone, Copy)]
struct StandingState {
    /// Held, or a key was pressed that closed nothing.
    waiting: bool,
    answer: Option<Answer>,
    /// It opened with an answer armed beforehand: a click that has not
    /// closed it, or a key that is not typed yet.
    armed: bool,
    /// A key was pressed, and the next tick says whether it closed it.
    pressed: bool,
    closed: bool,
}

impl Standing {
    fn lock(&self) -> MutexGuard<'_, StandingState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// An answer is under way: what it does is not known yet.
    fn is_answering(&self) -> bool {
        let state = self.lock();
        !state.closed && (state.armed || state.pressed || state.answer.is_some())
    }

    /// Give it `armed`, if it waits for an answer.
    fn offer(&self, armed: ArmedAlert) -> bool {
        let mut state = self.lock();
        let takes = state.waiting && !state.closed && state.answer.is_none();
        if takes {
            state.answer = Some(armed.answer(self.buttons));
        }
        takes
    }
}

/// How a test driver's armed answer is carried out on a task dialog, by the
/// dialog's own callback: for an alert that blocks (below) and for a
/// `NonBlocking` one (`notices.rs`).
///
/// A held alert stays up until an answer reaches it through its
/// [`Standing`]. So does one whose key closed nothing (Return with no
/// default button), as for a user, who can still press something else.
/// `pump` runs inside the loop of an alert that blocks, so [`tick`](Self::tick)
/// leaves that loop to let the test go on (`driver_fiber.rs`). A
/// `NonBlocking` alert has a thread of its own and stops nothing.
pub(super) struct Answering {
    /// `None` outside a test driver: the user answers.
    standing: Option<Arc<Standing>>,
    /// What `created` or the next tick carries out.
    next: Cell<Option<Answer>>,
    /// The dialog's loop holds the test up.
    blocks: bool,
    /// Ticks an alert has waited in a loop the test cannot leave.
    stuck: Cell<u32>,
    /// The dialog was destroyed for that: it reads as a cancel
    /// (`IDCANCEL`), which nobody chose.
    gave_up: Cell<bool>,
}

impl Answering {
    /// The test driver's armed answer to the alert about to open, a cancel
    /// when none is armed.
    pub(super) fn armed(shared: &Shared, buttons: &[AlertButton], blocks: bool) -> Answering {
        let armed = shared
            .alert_responses
            .borrow_mut()
            .as_mut()
            .map(|armed| armed.pop_front());
        let answer = armed.map(|armed| match armed {
            Some(armed) => armed.answer(buttons.len()),
            None => Answer::Click(IDCANCEL.0),
        });
        let standing = answer.map(|answer| {
            Arc::new(Standing {
                buttons: buttons.len(),
                state: Mutex::new(StandingState {
                    waiting: answer == Answer::Hold,
                    armed: answer != Answer::Hold,
                    ..StandingState::default()
                }),
            })
        });
        if let Some(standing) = &standing {
            let standings = &mut shared.alerts.borrow_mut().standing;
            standings.retain(|s| !s.lock().closed);
            standings.push(standing.clone());
        }
        Answering {
            standing,
            next: Cell::new(answer),
            blocks,
            stuck: Cell::new(0),
            gave_up: Cell::new(false),
        }
    }

    /// A test driver answers it: a drawn alert ticks for its answers.
    pub(super) fn has_standing(&self) -> bool {
        self.standing.is_some()
    }

    /// A test driver leaves it up for a later answer.
    pub(super) fn holds(&self) -> bool {
        self.next.get() == Some(Answer::Hold)
    }

    /// Whether the dialog must send `TDN_TIMER`.
    fn needs_timer(&self) -> bool {
        matches!(self.next.get(), Some(Answer::Key(_) | Answer::Hold))
    }

    /// `TDN_CREATED`.
    pub(super) fn created(&self, dialog: HWND) {
        if let Some(Answer::Click(button)) = self.next.get() {
            self.next.set(None);
            click(dialog, button);
        }
    }

    /// `TDN_TIMER`, about every 200 ms. Windows sends it once the dialog's
    /// loop has nothing else to do.
    pub(super) fn tick(&self, dialog: HWND) {
        let Some(standing) = &self.standing else {
            return;
        };
        let idle = {
            let mut state = standing.lock();
            // The key closed nothing.
            state.waiting |= std::mem::take(&mut state.pressed);
            state.waiting && state.answer.is_none()
        };
        if idle && self.blocks {
            if super::driver_fiber::can_yield() {
                super::driver_fiber::yield_to_test();
            } else if self.stuck.replace(self.stuck.get() + 1) + 1 == GIVE_UP_TICKS {
                self.gave_up.set(true);
                // SAFETY: the live dialog of this thread.
                unsafe {
                    let _ = DestroyWindow(dialog);
                }
                return;
            }
        }
        let offered = {
            let mut state = standing.lock();
            let answer = state.answer.take();
            state.waiting &= matches!(answer, None | Some(Answer::Hold));
            answer
        };
        match offered.or(self.next.take()) {
            Some(Answer::Click(button)) => click(dialog, button),
            Some(Answer::Key(vk)) => {
                let mut state = standing.lock();
                (state.armed, state.pressed) = (false, true);
                drop(state);
                type_key(dialog, vk);
            }
            Some(Answer::Hold) | None => {}
        }
    }

    pub(super) fn gave_up(&self) -> bool {
        self.gave_up.get()
    }
}

impl Drop for Answering {
    fn drop(&mut self) {
        if let Some(standing) = &self.standing {
            standing.lock().closed = true;
        }
    }
}

/// The alerts up that wait for an answer take the armed ones, oldest
/// first; what is left is for the next alerts.
pub(super) fn offer_answers(shared: &Shared) {
    let standings = shared.alerts.borrow().standing.clone();
    let mut responses = shared.alert_responses.borrow_mut();
    let Some(responses) = responses.as_mut() else {
        return;
    };
    for standing in standings {
        match responses.front() {
            Some(armed) if standing.offer(*armed) => {
                responses.pop_front();
            }
            Some(_) => {}
            None => return,
        }
    }
}

/// Whether an armed answer may leave the next alert up.
pub(super) fn may_hold(shared: &Shared) -> bool {
    let responses = shared.alert_responses.borrow();
    responses.iter().flatten().any(|armed| match armed {
        ArmedAlert::Hold | ArmedAlert::Return => true,
        // They close it.
        ArmedAlert::Button(_) | ArmedAlert::Escape => false,
    })
}

/// Whether a held alert with a thread of its own is still opening there.
pub(super) fn held_one_is_opening(shared: &Shared) -> bool {
    let alerts = shared.alerts.borrow();
    alerts.notices.iter().any(|n| n.held_and_opening())
}

/// Whether an answer of the driver's to an alert is under way: one is up
/// that has its answer, or the next to open has one armed.
pub(super) fn one_is_answering(shared: &Shared) -> bool {
    let armed = shared.alert_responses.borrow();
    let armed = armed.as_ref().is_some_and(|armed| !armed.is_empty());
    let alerts = shared.alerts.borrow();
    alerts.standing.iter().any(|one| one.is_answering())
        || (armed && alerts.showing.is_none() && !alerts.pending.is_empty())
}

/// The dialogs on screen for `window`'s alerts, front first.
pub(super) fn dialogs_of(shared: &Shared, window: WindowId) -> Vec<HWND> {
    let alerts = shared.alerts.borrow();
    let blocking = alerts
        .dialog
        .filter(|_| alerts.showing == Some(Some(window)));
    let notices = alerts.notices.iter().rev();
    let notices = notices.filter(|n| n.window() == Some(window));
    let drawn = alerts.drawn.iter().rev();
    let drawn = drawn.filter(|d| d.window == window && !d.blocking);
    blocking
        .into_iter()
        .chain(drawn.map(|d| d.popup))
        .chain(notices.filter_map(|n| n.shown_dialog()))
        .collect()
}

/// Press the button with this id, through the dialog's own loop: the same
/// as a click.
pub(super) fn click(dialog: HWND, button: i32) {
    // SAFETY: a post, which accepts any handle.
    unsafe {
        let _ = PostMessageW(
            Some(dialog),
            TDM_CLICK_BUTTON.0 as u32,
            WPARAM(button as usize),
            LPARAM(0),
        );
    }
}

/// What the task dialog's callback needs.
struct CallbackData<'a> {
    shared: &'a Shared,
    answering: Answering,
}

/// Timer ticks (about 200 ms each) after which an alert left up in a loop
/// the test cannot leave is destroyed and reports no button, so a test
/// fails rather than hangs.
const GIVE_UP_TICKS: u32 = 25;

unsafe extern "system" fn callback(
    hwnd: HWND,
    msg: TASKDIALOG_NOTIFICATIONS,
    wparam: WPARAM,
    _lparam: LPARAM,
    data: isize,
) -> HRESULT {
    if msg == TDN_BUTTON_CLICKED && DialogKeys::refuses(wparam.0 as i32) {
        return S_FALSE; // stays up
    }
    // A panic must not unwind into comctl32.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `data` is the CallbackData that `show` passed, alive for
        // the whole TaskDialogIndirect call.
        let data = unsafe { &*(data as *const CallbackData) };
        if msg == TDN_CREATED {
            if let Ok(mut alerts) = data.shared.alerts.try_borrow_mut() {
                alerts.dialog = Some(hwnd);
            }
            DialogKeys::created(hwnd);
            data.answering.created(hwnd);
        } else if msg == TDN_TIMER {
            data.answering.tick(hwnd);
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
    /// Leave it up, unanswered, for the next answer armed.
    Hold,
}

impl ArmedAlert {
    /// For an alert with this many buttons: one it does not have cancels.
    /// Return and Escape are typed into the dialog, so the dialog's own
    /// default and cancel handling answers.
    fn answer(self, buttons: usize) -> Answer {
        match self {
            ArmedAlert::Button(index) if index < buttons => {
                Answer::Click(FIRST_BUTTON + index as i32)
            }
            ArmedAlert::Button(_) => Answer::Click(IDCANCEL.0),
            ArmedAlert::Return => Answer::Key(VK_RETURN.0),
            ArmedAlert::Escape => Answer::Key(VK_ESCAPE.0),
            ArmedAlert::Hold => Answer::Hold,
        }
    }
}

/// Type `vk` into `dialog`, a dialog of this thread: its focused control
/// receives the key.
pub(super) fn type_key(dialog: HWND, vk: u16) {
    // SAFETY: a query, and messages to live windows of this thread.
    unsafe {
        // The focus may be in another window: a thread whose dialog has an
        // owner on another thread shares that thread's input state.
        let focus = GetFocus();
        let target = if IsChild(dialog, focus).as_bool() {
            focus
        } else {
            dialog
        };
        let _ = PostMessageW(Some(target), WM_KEYDOWN, WPARAM(vk.into()), LPARAM(1));
        let _ = PostMessageW(
            Some(target),
            WM_KEYUP,
            WPARAM(vk.into()),
            LPARAM(0xC000_0001u32 as isize),
        );
    }
}

/// What a task dialog shows, for whichever thread runs it.
pub(super) struct Content {
    window_title: Vec<u16>,
    title: Vec<u16>,
    message: Option<Vec<u16>>,
    buttons: Vec<AlertButton>,
    labels: Vec<Vec<u16>>,
    style: AlertStyle,
    /// The verification checkbox's text, and whether it opens checked.
    verification: Option<(Vec<u16>, bool)>,
}

impl Content {
    pub(super) fn new(alert: &PendingAlert, owner: Option<HWND>) -> Content {
        Content {
            // With no owner, its own title: the task dialog would show the
            // executable's file name.
            window_title: match owner {
                Some(owner) => wide(&get_window_text(owner)),
                None => wide(&alert.title),
            },
            title: wide(&alert.title),
            message: (!alert.message.is_empty()).then(|| wide(&alert.message)),
            labels: alert.buttons.iter().map(|b| wide(&b.title)).collect(),
            buttons: alert.buttons.clone(),
            style: alert.style,
            verification: alert
                .suppression
                .as_ref()
                .map(|s| (wide(&s.title), s.checked)),
        }
    }

    /// What `AlertCompleted` reports of the checkbox, given its state as
    /// the dialog closed (`None`: it never showed).
    pub(super) fn suppressed(&self, verified: Option<bool>) -> bool {
        match &self.verification {
            Some((_, checked)) => verified.unwrap_or(*checked),
            None => false,
        }
    }

    fn roles(&self) -> Vec<ButtonRole> {
        self.buttons.iter().map(|b| b.role).collect()
    }

    /// No button is the default. A task dialog always has one (0 means the
    /// first button), so Return is filtered out of the dialog's loop
    /// instead ([`DialogKeys`]), and the safe button starts with the focus.
    pub(super) fn no_default(&self) -> bool {
        crate::logic::alert_default(&self.roles()).is_none()
    }

    /// The ids of its `Destructive` buttons.
    pub(super) fn destructive(&self) -> Vec<i32> {
        let roles = self.buttons.iter().map(|b| b.role);
        (FIRST_BUTTON..)
            .zip(roles)
            .filter(|(_, role)| *role == ButtonRole::Destructive)
            .map(|(id, _)| id)
            .collect()
    }

    /// The index reported for the task dialog's result.
    pub(super) fn reported(&self, pressed: i32) -> Option<usize> {
        reported_button(&self.buttons, pressed)
    }

    /// Run the task dialog on this thread until it closes; the id of the
    /// button that closed it and the verification checkbox's state, `None`
    /// if it could not be shown. `callback` gets `data`.
    pub(super) fn run(
        &self,
        parent: HWND,
        hinstance: isize,
        flags: i32,
        callback: unsafe extern "system" fn(
            HWND,
            TASKDIALOG_NOTIFICATIONS,
            WPARAM,
            LPARAM,
            isize,
        ) -> HRESULT,
        data: isize,
    ) -> Option<(i32, bool)> {
        let buttons: Vec<TASKDIALOG_BUTTON> = display_order(&self.buttons)
            .into_iter()
            .map(|i| TASKDIALOG_BUTTON {
                nButtonID: FIRST_BUTTON + i as i32,
                pszButtonText: PCWSTR(self.labels[i].as_ptr()),
            })
            .collect();
        let roles = self.roles();
        let default = crate::logic::alert_default(&roles)
            .or_else(|| roles.iter().position(|r| *r == ButtonRole::Cancel))
            .map_or(0, |i| FIRST_BUTTON + i as i32);
        // TD_INFORMATION_ICON, TD_WARNING_ICON, TD_ERROR_ICON
        // (MAKEINTRESOURCEW(-3), (-1), (-2)).
        let icon = match self.style {
            AlertStyle::Warning => -1i16,
            AlertStyle::Critical => -2,
            _ => -3,
        };
        let mut config = TASKDIALOGCONFIG {
            cbSize: std::mem::size_of::<TASKDIALOGCONFIG>() as u32,
            hwndParent: parent,
            hInstance: HINSTANCE(hinstance as *mut _),
            dwFlags: TASKDIALOG_FLAGS(flags),
            pszWindowTitle: PCWSTR(self.window_title.as_ptr()),
            pszMainInstruction: PCWSTR(self.title.as_ptr()),
            pszContent: self
                .message
                .as_ref()
                .map_or(PCWSTR::null(), |message| PCWSTR(message.as_ptr())),
            cButtons: buttons.len() as u32,
            pButtons: buttons.as_ptr(),
            nDefaultButton: default,
            pfCallback: Some(callback),
            lpCallbackData: data,
            ..Default::default()
        };
        if let Some((text, checked)) = &self.verification {
            config.pszVerificationText = PCWSTR(text.as_ptr());
            if *checked {
                // A packed struct: assign the field whole.
                let flags = config.dwFlags;
                config.dwFlags = flags | TDF_VERIFICATION_FLAG_CHECKED;
            }
        }
        config.Anonymous1.pszMainIcon = PCWSTR(icon as u16 as usize as *const u16);
        // SAFETY: every pointer in `config` (strings, buttons, the caller's
        // callback data) outlives the call, which runs the dialog's modal
        // loop on this thread.
        match unsafe { comctl32().task_dialog_indirect(&config) } {
            Some((hr, pressed, verified)) if hr.is_ok() => Some((pressed, verified)),
            _ => None,
        }
    }
}

/// Show `alert` owned by `owner` (no window for an app alert); the
/// reported button and checkbox.
fn show(shared: &Rc<Shared>, alert: &PendingAlert, owner: Option<HWND>) -> (Option<usize>, bool) {
    let content = Content::new(alert, owner);
    let data = CallbackData {
        shared,
        answering: Answering::armed(shared, &alert.buttons, true),
    };
    let prohibited = shared.appliance.services.borrow().policy == ActivationPolicy::Prohibited;
    let flags = TDF_ALLOW_DIALOG_CANCELLATION.0
        | TDF_POSITION_RELATIVE_TO_WINDOW.0
        | if data.answering.needs_timer() { TDF_CALLBACK_TIMER.0 } else { 0 }
        // A background app never takes the foreground.
        | if prohibited { TDF_NO_SET_FOREGROUND.0 } else { 0 };
    // SAFETY: plain queries.
    let (front, owner_was_enabled) = unsafe {
        (
            GetForegroundWindow(),
            owner.is_none_or(|owner| IsWindowEnabled(owner).as_bool()),
        )
    };
    if let Some(owner) = owner {
        end_press(owner);
    }
    let blocks_app = owner.is_none() || alert.behavior == AlertBehavior::BlockApp;
    if blocks_app {
        begin_app_block(shared, owner, None);
    }
    // Nothing owns an app alert, so Windows would activate another app's
    // window when it closes over the app's disabled ones: the app's window
    // that was in front comes back instead.
    let front = {
        let mut alerts = shared.alerts.borrow_mut();
        alerts.app_alert = owner.is_none();
        let disabled = alerts.blocks.last();
        (owner.is_none() && disabled.is_some_and(|d| d.contains(&front))).then_some(front)
    };
    let pressed = {
        let _keys = DialogKeys::install(Some(shared), content.no_default(), content.destructive());
        content.run(
            owner.unwrap_or_default(),
            shared.kit.hinstance.0 as isize,
            flags,
            callback,
            &data as *const CallbackData as isize,
        )
    };
    {
        let mut alerts = shared.alerts.borrow_mut();
        alerts.app_alert = false;
        #[cfg(test)]
        {
            alerts.gave_up = data.answering.gave_up();
        }
    }
    // Something else may block the owner still, which the dialog enabled; and
    // a dialog destroyed for a key that closed nothing leaves it disabled.
    let gave_up = data.answering.gave_up();
    if let Some(owner) = owner.filter(|_| !owner_was_enabled || gave_up) {
        // SAFETY: the owner, or a stale handle, which fails.
        unsafe {
            let _ = EnableWindow(owner, owner_was_enabled);
        }
    }
    if blocks_app {
        end_app_block(shared);
    }
    if let Some(front) = front {
        // SAFETY: a plain call; any handle is accepted.
        unsafe {
            let _ = SetForegroundWindow(front);
        }
    }
    let suppressed = content.suppressed(pressed.map(|(_, verified)| verified));
    let button = pressed
        .filter(|_| !data.answering.gave_up())
        .and_then(|(pressed, _)| content.reported(pressed));
    (button, suppressed)
}

/// Block the whole app but `owner`, which the dialog about to open disables
/// itself, and `dialog`, the drawn alert that blocks (a task dialog is not
/// open yet). Ends with [`end_app_block`]; blocks nest.
pub(super) fn begin_app_block(shared: &Shared, owner: Option<HWND>, dialog: Option<HWND>) {
    let disabled = disable_other_windows(shared, owner, dialog);
    shared.alerts.borrow_mut().blocks.push(disabled);
    notices::set_blocked(shared, true);
}

/// The innermost block of the whole app is over: what it disabled works
/// again.
pub(super) fn end_app_block(shared: &Shared) {
    let (disabled, last, waiting) = {
        let mut alerts = shared.alerts.borrow_mut();
        let disabled = alerts.blocks.pop().unwrap_or_default();
        (
            disabled,
            alerts.blocks.is_empty(),
            !alerts.pending.is_empty(),
        )
    };
    enable_again(disabled);
    if last {
        notices::set_blocked(shared, false);
        if waiting {
            post(shared); // `NonBlocking` alerts waited for this
        }
    }
}

/// A window was just shown: what blocks the whole app blocks it as it does
/// the windows that were there first, until the outermost block ends.
pub(super) fn window_shown(shared: &Shared, hwnd: HWND) {
    match shared.alerts.borrow_mut().blocks.first_mut() {
        Some(disabled) => disabled.push(hwnd),
        None => return,
    }
    // SAFETY: a plain call on a live window of this thread.
    unsafe {
        let _ = EnableWindow(hwnd, false);
    }
}

/// The app quits: no window owns an app alert, so nothing else would
/// close it and end its loop. The `NonBlocking` alerts go too.
pub(super) fn close_app_alert(shared: &Rc<Shared>) {
    notices::take_all_down(shared);
    super::drawn_alert::take_all_down(shared);
    let dialog = {
        let alerts = shared.alerts.borrow();
        alerts.dialog.filter(|_| alerts.app_alert)
    };
    if let Some(dialog) = dialog {
        // SAFETY: the live dialog of this thread; its callback reports
        // `TDN_DESTROYED` and its loop ends.
        unsafe {
            let _ = DestroyWindow(dialog);
        }
    }
}

/// The keys of the dialog loop running on this thread.
#[derive(Clone)]
struct KeyRules {
    /// The session whose windows may be usable under the dialog.
    session: Option<Weak<Shared>>,
    /// An alert with no Default button has no default, and Return must not
    /// press one (focused or first), until the user has moved the focus to a
    /// button with the keyboard.
    no_return: bool,
    /// The last key went into the dialog while the focus was here. A task
    /// dialog moves it some messages later.
    key_from: Option<isize>,
    /// A key moved the focus in the dialog.
    moved: bool,
    /// The ids of its `Destructive` buttons: Return on one presses nothing.
    /// A task dialog's button does not tell its id, only the notification of
    /// its press does ([`DialogKeys::refuses`]).
    destructive: Vec<i32>,
    /// The message the dialog's loop handled last is Return. The press it
    /// made, if any, is in the queue ([`take_back_return`]), or was refused
    /// already ([`DialogKeys::refuses`]).
    returned: bool,
    /// The task dialog, once created. Its loop runs the keys of dialogs
    /// opened meanwhile through the filter too (a file chooser's).
    dialog: Option<isize>,
}

thread_local! {
    /// Innermost dialog last.
    static KEY_RULES: RefCell<Vec<KeyRules>> = const { RefCell::new(Vec::new()) };
    /// A key is on its way through `process_message`, whose own
    /// `IsDialogMessageW` runs the filter again.
    static ROUTING: Cell<bool> = const { Cell::new(false) };
}

/// While alive, a thread message filter (`WH_MSGFILTER`) sees the keys of
/// the task dialog's loop on this thread first. Keys for the app's windows,
/// those the alert leaves usable, go through the contract's dispatch
/// (`process_message`), as in the app's own loop. Of the dialog's, it drops
/// plain Return when there is no default; Escape, Space and clicks still
/// answer.
pub(super) struct DialogKeys(HHOOK);

impl DialogKeys {
    pub(super) fn install(
        session: Option<&Rc<Shared>>,
        no_return: bool,
        destructive: Vec<i32>,
    ) -> DialogKeys {
        let session = session.map(Rc::downgrade);
        KEY_RULES.with_borrow_mut(|rules| {
            rules.push(KeyRules {
                session,
                no_return,
                key_from: None,
                moved: false,
                destructive,
                returned: false,
                dialog: None,
            })
        });
        // SAFETY: a thread-local hook on this thread, removed on drop.
        let hook = unsafe {
            SetWindowsHookExW(
                WH_MSGFILTER,
                Some(dialog_filter),
                None,
                GetCurrentThreadId(),
            )
        }
        .unwrap_or_default();
        DialogKeys(hook)
    }

    /// The task dialog the innermost rules are for was created.
    pub(super) fn created(dialog: HWND) {
        KEY_RULES.with_borrow_mut(|rules| {
            if let Some(rules) = rules.last_mut() {
                rules.dialog = Some(key(dialog));
            }
        });
    }

    /// Whether the press of `button`, an id, in the innermost dialog must do
    /// nothing (`TDN_BUTTON_CLICKED`): it is destructive, and the dialog is
    /// still handling the Return that pressed it. One that it posted instead
    /// never gets here ([`take_back_return`]).
    pub(super) fn refuses(button: i32) -> bool {
        let refuses = |r: &KeyRules| r.returned && r.destructive.contains(&button);
        KEY_RULES.with_borrow(|rules| rules.last().is_some_and(refuses))
    }
}

impl Drop for DialogKeys {
    fn drop(&mut self) {
        KEY_RULES.with_borrow_mut(|rules| rules.pop());
        if !self.0.is_invalid() {
            // SAFETY: the hook installed by `install`.
            unsafe {
                let _ = UnhookWindowsHookEx(self.0);
            }
        }
    }
}

/// Whether the key was dealt with, so the dialog's loop must not see it.
pub(super) fn filter_key(msg: &MSG) -> bool {
    let Some(rules) = KEY_RULES.with_borrow(|rules| rules.last().cloned()) else {
        return false;
    };
    if let Some(shared) = rules.session.and_then(|session| session.upgrade()) {
        // SAFETY: a plain query.
        let root = unsafe { GetAncestor(msg.hwnd, GA_ROOT) };
        let ours = shared
            .try_state()
            .is_ok_and(|st| st.window_ids.contains_key(&key(root)));
        if ours {
            ROUTING.set(true);
            super::procs::guarded(Some(&shared), || {
                super::process_message(&shared, msg);
                LRESULT(0)
            });
            ROUTING.set(false);
            return true;
        }
    }
    let enter = match msg.message {
        WM_CHAR => msg.wParam.0 == 0x0D,
        WM_KEYDOWN => msg.wParam.0 == usize::from(VK_RETURN.0),
        _ => false,
    };
    // SAFETY: a plain query.
    let root = unsafe { GetAncestor(msg.hwnd, GA_ROOT) };
    let ours = rules.dialog == Some(key(root));
    enter && ours && rules.no_return && !(rules.moved && is_push_button(msg.hwnd))
}

/// Whether a task dialog's `hwnd` is one of its buttons, not its check box:
/// Return there is the default button's.
fn is_push_button(hwnd: HWND) -> bool {
    let mut name = [0u16; 16];
    // SAFETY: plain queries on a live window, one into a local buffer.
    let (length, style) = unsafe {
        let style = GetWindowLongW(hwnd, GWL_STYLE);
        (GetClassNameW(hwnd, &mut name).max(0) as usize, style)
    };
    String::from_utf16_lossy(&name[..length]).eq_ignore_ascii_case("button")
        && [BS_PUSHBUTTON, BS_DEFPUSHBUTTON].contains(&(style & BS_TYPEMASK))
}

/// The dialog's loop has got `msg`: did the key before it move the focus?
fn note_focus(msg: &MSG) {
    // SAFETY: plain queries.
    let (focus, root) = unsafe { (GetFocus(), GetAncestor(msg.hwnd, GA_ROOT)) };
    KEY_RULES.with_borrow_mut(|rules| {
        if let Some(rules) = rules.last_mut() {
            let inside = |root: HWND| rules.dialog == Some(key(root));
            // SAFETY: a plain query.
            let here = inside(unsafe { GetAncestor(focus, GA_ROOT) });
            rules.moved |= here && rules.key_from.is_some_and(|from| from != key(focus));
            if msg.message == WM_KEYDOWN {
                rules.key_from = (here && inside(root)).then(|| key(focus));
            } else if msg.message == WM_LBUTTONDOWN {
                rules.key_from = None;
            }
        }
    });
}

/// A task dialog does not press its button while it handles Return: it posts
/// itself the press (`TDM_CLICK_BUTTON`, with the button's id), behind
/// whatever else was in the queue. Here its loop has got `msg`, the first
/// message since. The queue has kept its order and held no press when Return
/// went in ([`press_waiting`]), so the first one there now is Return's, no
/// matter what comes before it: one of a `Destructive` button is taken out.
/// True when that press is `msg` itself.
fn take_back_return(msg: &MSG) -> bool {
    let after_return = KEY_RULES.with_borrow_mut(|rules| {
        let rules = rules.last_mut()?;
        let returned = std::mem::take(&mut rules.returned);
        let dialog = rules.dialog.filter(|_| returned)?;
        Some((HWND(dialog as *mut _), rules.destructive.clone()))
    });
    let Some((dialog, destructive)) = after_return else {
        return false;
    };
    let destroys = |press: &MSG| destructive.contains(&(press.wParam.0 as i32));
    if msg.hwnd == dialog && msg.message == TDM_CLICK_BUTTON.0 as u32 {
        return destroys(msg);
    }
    if press_waiting(dialog, PM_NOREMOVE).is_some_and(|press| destroys(&press)) {
        press_waiting(dialog, PM_REMOVE);
    }
    false
}

/// The first press posted to `dialog` that its loop has not got yet.
fn press_waiting(dialog: HWND, how: PEEK_MESSAGE_REMOVE_TYPE) -> Option<MSG> {
    let press = TDM_CLICK_BUTTON.0 as u32;
    let mut msg = MSG::default();
    // Posted messages only: no other thread's call is let in meanwhile.
    // SAFETY: msg is valid for writes; filtered to this window and message.
    let found = unsafe {
        let how = how | PM_QS_POSTMESSAGE;
        PeekMessageW(&mut msg, Some(dialog), press, press, how)
    };
    // A `WM_QUIT` passes every filter.
    (found.as_bool() && msg.message == press).then_some(msg)
}

/// The dialog's loop is about to handle `msg`. True for a Return that comes
/// too late: a button is pressed already, by Space, the pointer or another
/// Return, and the dialog has yet to hear of it.
fn note_return(msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN || msg.wParam.0 != usize::from(VK_RETURN.0) {
        return false;
    }
    let dialog = KEY_RULES.with_borrow(|rules| rules.last().and_then(|r| r.dialog));
    // SAFETY: a plain query.
    let root = unsafe { GetAncestor(msg.hwnd, GA_ROOT) };
    if dialog != Some(key(root)) {
        return false;
    }
    if press_waiting(root, PM_NOREMOVE).is_some() {
        return true;
    }
    KEY_RULES.with_borrow_mut(|rules| {
        if let Some(rules) = rules.last_mut() {
            rules.returned = true;
        }
    });
    false
}

unsafe extern "system" fn dialog_filter(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == MSGF_DIALOGBOX as i32 && lparam.0 != 0 && !ROUTING.get() {
        // SAFETY: for WH_MSGFILTER, lparam points at the MSG being filtered.
        let msg = unsafe { *(lparam.0 as *const MSG) };
        let taken_back = take_back_return(&msg);
        note_focus(&msg);
        if taken_back {
            return LRESULT(1);
        }
        if (WM_KEYFIRST..=WM_KEYLAST).contains(&msg.message) && filter_key(&msg) {
            return LRESULT(1);
        }
        if note_return(&msg) {
            return LRESULT(1);
        }
    }
    // SAFETY: passing the hook on.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// A dialog is about to disable window `root`: what holds the pointer there ends.
/// Disabling a window leaves the pointer with what holds it, and the drag would go
/// on behind the dialog.
pub(super) fn end_press(root: HWND) {
    // SAFETY: plain queries.
    let (held, its_root) = unsafe {
        let held = GetCapture();
        (held, GetAncestor(held, GA_ROOT))
    };
    if !held.0.is_null() && its_root == root {
        super::window::take_pointer(held);
    }
}

/// For app-modal native UI (alerts, file dialogs) owned by `owner`:
/// disable the app's other enabled windows (all of them with no owner),
/// and return them for [`enable_again`].
fn disable_other_windows(shared: &Shared, owner: Option<HWND>, exempt: Option<HWND>) -> Vec<HWND> {
    let mut others: Vec<HWND> = shared
        .state
        .borrow()
        .windows
        .values()
        .map(|w| w.hwnd)
        .filter(|h| Some(*h) != owner)
        .collect();
    // Every drawn alert but the one that blocks, `exempt`: a notice up on
    // `owner` itself is behind the block too. Their buttons refuse what
    // reaches them while disabled.
    others.extend(
        shared
            .alerts
            .borrow()
            .drawn
            .iter()
            .filter(|d| Some(d.popup) != exempt)
            .map(|d| d.popup),
    );
    others
        .into_iter()
        // SAFETY: plain calls on live windows of this thread.
        .filter(|h| unsafe { IsWindowEnabled(*h) }.as_bool())
        .inspect(|h| {
            end_press(*h);
            // SAFETY: as above.
            unsafe {
                let _ = EnableWindow(*h, false);
            }
        })
        .collect()
}

/// Enable again the windows [`disable_other_windows`] disabled, if they
/// still exist.
fn enable_again(disabled: Vec<HWND>) {
    for hwnd in disabled {
        // SAFETY: a window disabled for modal UI, if it still exists.
        unsafe {
            if windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(hwnd)).as_bool() {
                let _ = EnableWindow(hwnd, true);
            }
        }
    }
}
