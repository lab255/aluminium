//! Alerts (`NSAlert`) and open and save panels, app-modal or as sheets.
//!
//! `ShowAlert` and `ShowFileDialog` queue a [`DialogRequest`]; after each
//! batch, [`Shared::run_dialogs`] presents every request that is ready, in
//! queue order:
//!
//! * a request waits while an earlier request for its window waits or is on
//!   screen, as a sheet or app-modal ("one at a time per window, in
//!   order"), except that one that blocks does not wait for a
//!   `NonBlocking` alert;
//! * an app-modal request also waits while another app-modal dialog runs
//!   (they nest otherwise); sheets on other windows do not wait for it.
//!
//! A `Block` alert of a window is a sheet. The others, which are no
//! sheets, are panels of their own: see `app_alert.rs`. An app-modal file
//! panel runs `runModal`, a nested loop in which events,
//! timers and posts keep reaching the core; a sheet begins and returns at
//! once, and holds its window's place until AppKit has detached it, when
//! its result is reported (see [`Shared::begin_sheet`]). Closing a dialog's
//! window ends the dialog silently (the core has dropped its callback), and
//! drops its window's queued requests.
//!
//! The test driver arms answers (`respond_to_next_alert`,
//! `respond_to_next_file_dialog`); a timer in the run loop's common modes,
//! which include the modal-panel mode, answers each dialog once it is on
//! screen, through the dialog's own buttons where it can. A held alert
//! (`hold_next_alert`) gets no answer: it stays up until its window closes
//! (or the driver is dropped), so a test can read it back and capture it.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use super::app_alert::{EventMonitor, PanelAlert};
use aluminium_core::protocol::{
    AlertBehavior, AlertButton, AlertStyle, AlertSuppression, ButtonRole, DialogPresentation,
    Event, FileDialogKind, FileDialogOptions, FileDialogResult, Key, Modifiers, WindowId,
};
use block2::{RcBlock, StackBlock};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSApplication, NSButton,
    NSControlStateValueOff, NSControlStateValueOn, NSModalResponse, NSModalResponseAbort,
    NSModalResponseOK, NSOpenPanel, NSSavePanel, NSWindow,
};
use objc2_foundation::{NSArray, NSRunLoop, NSRunLoopCommonModes, NSString, NSTimer, NSURL};

use super::app::Shared;

mod web;
pub(super) use web::{FileRequest, WebPanel, WebRequest};

/// A queued app dialog or WebKit sheet.
pub(super) enum DialogRequest {
    Web {
        window: WindowId,
        panel: Rc<WebPanel>,
    },
    Alert {
        id: u64,
        /// `None` for a `ShowAppAlert`.
        window: Option<WindowId>,
        style: AlertStyle,
        title: String,
        message: String,
        buttons: Vec<AlertButton>,
        behavior: AlertBehavior,
        suppression: Option<AlertSuppression>,
    },
    File {
        id: u64,
        window: WindowId,
        kind: FileDialogKind,
        options: FileDialogOptions,
    },
}

impl DialogRequest {
    /// The window the dialog belongs to; `None` for an app alert.
    fn window(&self) -> Option<WindowId> {
        match self {
            Self::Alert { window, .. } => *window,
            Self::File { window, .. } | Self::Web { window, .. } => Some(*window),
        }
    }

    /// Whether it blocks nothing.
    fn non_blocking(&self) -> bool {
        matches!(self, Self::Alert { behavior, .. } if *behavior == AlertBehavior::NonBlocking)
    }

    fn sheet(&self) -> bool {
        match self {
            Self::Alert {
                window, behavior, ..
            } => window.is_some() && *behavior == AlertBehavior::Block,
            Self::File { options, .. } => options.presentation == DialogPresentation::Sheet,
            Self::Web { .. } => true,
        }
    }
}

/// The pending core request that owns this sheet.
#[derive(Clone, Copy)]
enum SheetOwner {
    File(u64),
    Alert(u64),
}
impl SheetOwner {
    fn pending(self, shared: &Shared) -> bool {
        match self {
            Self::File(id) => shared.core.file_dialog_pending(id),
            Self::Alert(id) => shared.core.window_alert_pending(id),
        }
    }
}
impl DialogRequest {
    fn sheet_owner(&self) -> Option<SheetOwner> {
        match self {
            Self::File { id, .. } => Some(SheetOwner::File(*id)),
            Self::Alert {
                id,
                window: Some(_),
                ..
            } => Some(SheetOwner::Alert(*id)),
            _ => None,
        }
    }
}
/// A sheet on screen, by its window.
pub(super) struct SheetUp {
    owner: Option<SheetOwner>,
    web: Option<Rc<WebPanel>>,
    sheet: Retained<NSWindow>,
    /// The alert's title; `None` for a file panel.
    alert: Option<String>,
    /// Set when the window closes first: the completion reports nothing.
    silent: Rc<Cell<bool>>,
    answer: Option<Retained<NSTimer>>,
    /// The test driver armed an answer; `answer` is taken once given.
    armed: bool,
    /// An armed key left the alert up; the next armed answer goes to it.
    unanswered: Rc<Cell<bool>>,
    host: Retained<NSWindow>,
    answerer: Option<Answerer>,
    /// An alert's buttons and checkbox (an app alert over the sheet disables them).
    pub(super) buttons: Vec<Retained<NSButton>>,
    _escape: Option<EventMonitor>,
}

/// The app-modal file panel running, if any.
pub(super) struct ModalUp {
    window: WindowId,
    silent: Rc<Cell<bool>>,
}

pub(super) enum FileAnswer {
    Respond(Option<Vec<PathBuf>>),
    Hold,
}

/// An armed test-driver answer to an alert.
pub(super) enum AlertAnswer {
    /// Click the button at this index into the buttons as sent; `None`
    /// ends the alert with no button.
    Button(Option<usize>),
    /// Dismiss the alert as a user does: Escape, which answers with its
    /// Cancel-role button (BACKEND_CONTRACT.md, "Alerts"); an alert with no
    /// Cancel-role button is ended with no button.
    Dismiss,
    /// Press this key in the alert's window.
    Key(Key),
    /// Leave the alert up, unanswered.
    Hold,
}

/// What a dialog's result is reported as.
enum Outcome {
    Alert {
        id: u64,
        button: Option<usize>,
        suppressed: bool,
    },
    File {
        id: u64,
        paths: Vec<PathBuf>,
    },
}

impl Outcome {
    fn event(self) -> Event {
        match self {
            Self::Alert {
                id,
                button,
                suppressed,
            } => Event::AlertCompleted {
                id,
                button,
                suppressed,
            },
            Self::File { id, paths } => Event::FileDialogFinished(FileDialogResult::new(id, paths)),
        }
    }
}

/// A dialog built and ready to present.
struct Built {
    window: WindowId,
    host: Retained<NSWindow>,
    dialog: Dialog,
    /// WebKit receives its answer directly. Other dialogs report an event.
    finish: Box<dyn Fn(NSModalResponse) -> Option<Outcome>>,
    /// The armed answer's timer action, if the driver armed one.
    answer: Option<Answer>,
    /// For an alert: how to carry out an answer armed later.
    answerer: Option<Answerer>,
    /// An alert with no Cancel-role button: Escape ends it with none.
    escapes: bool,
}

/// Turns an armed answer into the action on one alert's native buttons.
type Answerer = Rc<dyn Fn(AlertAnswer) -> Option<Answer>>;

enum Dialog {
    Alert(Retained<NSAlert>),
    Panel(Retained<NSSavePanel>),
}

impl Dialog {
    /// What the test driver's `presented_dialogs` calls it.
    fn title(&self) -> String {
        match self {
            Self::Alert(alert) => alert.messageText().to_string(),
            Self::Panel(panel) if panel.downcast_ref::<NSOpenPanel>().is_some() => {
                "open panel".into()
            }
            Self::Panel(_) => "save panel".into(),
        }
    }

    /// The alert's title; `None` for a panel.
    fn alert_title(&self) -> Option<String> {
        match self {
            Self::Alert(alert) => Some(alert.messageText().to_string()),
            Self::Panel(_) => None,
        }
    }

    fn window(&self) -> Retained<NSWindow> {
        match self {
            Self::Alert(alert) => alert.window(),
            Self::Panel(panel) => Retained::into_super(Retained::into_super(panel.clone())),
        }
    }
}

/// How the driver answers a dialog on screen.
#[derive(Clone)]
pub(super) enum Answer {
    /// Click this alert button.
    Click(Retained<NSButton>),
    /// End the dialog with this response, as its OK button or a dismissal
    /// does.
    End(NSModalResponse),
    /// End this save panel with OK once it is in this folder. It takes a
    /// folder up in its own time, from a process of AppKit's, and until then
    /// its `URL` is in the one it showed last.
    Save(Retained<NSSavePanel>, PathBuf),
    /// The panel's `cancel:` action, as its Cancel button sends.
    Cancel,
    /// A key-down delivered to the dialog's window.
    Key(Key),
}

/// The order AppKit gets the buttons in, as indices into `buttons`: AppKit
/// lays the first button out rightmost, where the platform puts the
/// default button, then the cancel button to its left, then the others in
/// their order leftwards.
pub(super) fn native_order(buttons: &[AlertButton]) -> Vec<usize> {
    let default = buttons.iter().position(|b| b.role == ButtonRole::Default);
    let cancel = buttons.iter().position(|b| b.role == ButtonRole::Cancel);
    default
        .into_iter()
        .chain(cancel)
        .chain((0..buttons.len()).filter(|i| Some(*i) != default && Some(*i) != cancel))
        .collect()
}

/// The key equivalent of a button: Return for the default button, Escape
/// for the cancel button, none for the others (AppKit would otherwise give
/// Return to the first button and Escape to one titled "Cancel").
fn alert_key_equivalent(index: usize, buttons: &[AlertButton]) -> &'static str {
    let first = |role| buttons.iter().position(|b| b.role == role);
    if first(ButtonRole::Default) == Some(index) {
        "\r"
    } else if first(ButtonRole::Cancel) == Some(index) {
        "\u{1b}"
    } else {
        ""
    }
}

/// Whether the alert's "Don't ask again" checkbox is checked; `false` for
/// an alert without one.
pub(super) fn suppression_checked(alert: &NSAlert) -> bool {
    alert.showsSuppressionButton()
        && alert
            .suppressionButton()
            .is_some_and(|checkbox| checkbox.state() == NSControlStateValueOn)
}

/// What the user can press in an alert: its buttons and its checkbox, if
/// it has one.
pub(super) fn alert_controls(alert: &NSAlert) -> Vec<Retained<NSButton>> {
    let mut controls = alert.buttons().to_vec();
    if alert.showsSuppressionButton() {
        controls.extend(alert.suppressionButton());
    }
    controls
}

fn has_cancel(buttons: &[AlertButton]) -> bool {
    buttons.iter().any(|b| b.role == ButtonRole::Cancel)
}

/// How the driver carries out `answer` on `alert`, whose native buttons
/// are in `order`; `None` leaves it up (`Hold`).
fn native_answer(
    answer: AlertAnswer,
    alert: &NSAlert,
    order: &[usize],
    cancellable: bool,
) -> Option<Answer> {
    match answer {
        AlertAnswer::Key(key) => Some(Answer::Key(key)),
        AlertAnswer::Dismiss if cancellable => Some(Answer::Key(Key::Escape)),
        AlertAnswer::Dismiss => Some(Answer::End(NSModalResponseAbort)),
        AlertAnswer::Button(button) => Some(
            match button.and_then(|i| order.iter().position(|&n| n == i)) {
                Some(native) => Answer::Click(alert.buttons().objectAtIndex(native)),
                None => Answer::End(NSModalResponseAbort),
            },
        ),
        // A held alert gets no answer and stays up.
        AlertAnswer::Hold => None,
    }
}

impl Shared {
    /// Queue a `ShowAlert` or `ShowFileDialog` until the batch is applied.
    pub(super) fn queue_dialog(&self, request: DialogRequest) {
        self.state.borrow_mut().pending_dialogs.push_back(request);
    }

    /// Present every queued dialog that is ready (see the module docs).
    /// Returns whether the core quit meanwhile.
    pub(super) fn run_dialogs(self: &Rc<Self>) -> bool {
        loop {
            if self.state.borrow().quit {
                // A modal loop can quit from here even when a web sheet
                // completion, outside a core batch, started the panel.
                let mtm = self.state.borrow().mtm;
                self.stop_all_timers();
                self.stop_event_loop(mtm);
                return true;
            }
            let Some(request) = self.next_ready_dialog() else {
                return false;
            };
            let sheet = request.sheet();
            let request = match request {
                DialogRequest::Alert {
                    id,
                    window,
                    style,
                    title,
                    message,
                    buttons,
                    behavior,
                    suppression,
                } if !sheet => {
                    let alert = PanelAlert {
                        id,
                        owner: window,
                        style,
                        title,
                        message,
                        buttons,
                        suppression,
                    };
                    if behavior == AlertBehavior::NonBlocking {
                        self.present_notice(alert);
                    } else {
                        self.present_app_alert(alert);
                    }
                    continue;
                }
                other => other,
            };
            let owner = request.sheet_owner();
            let web = match &request {
                DialogRequest::Web { panel, .. } => Some(panel.clone()),
                _ => None,
            };
            let Some(built) = self.build_dialog(request) else {
                continue; // its window closed
            };
            if sheet {
                self.begin_sheet(built, web, owner);
                continue;
            }
            if let Some(outcome) = self.run_modal(built) {
                self.dispatch(outcome.event());
            }
        }
    }

    /// Take the first queued request that is ready.
    fn next_ready_dialog(&self) -> Option<DialogRequest> {
        let mut st = self.state.borrow_mut();
        // An app alert is app-modal: nothing else is presented
        // while it is up. It waits for the app-modal dialog running, if
        // any; sheets on windows do not hold it back.
        if st.app_alert.is_some() {
            return None;
        }
        let modal_window = st.modal_up.as_ref().map(|modal| modal.window);
        let mut blocked = Vec::new();
        let mut app_blocked = false;
        // Where a `NonBlocking` alert waits already.
        let mut noticed: Vec<Option<WindowId>> = Vec::new();
        let mut ready = None;
        for (index, request) in st.pending_dialogs.iter().enumerate() {
            if request.non_blocking() {
                // It waits for every dialog of its window before it; none
                // that blocks waits for it.
                let owner = request.window();
                let busy = modal_window.is_some()
                    || owner.is_some_and(|w| blocked.contains(&w) || st.sheets_up.contains_key(&w))
                    || (owner.is_none() && app_blocked)
                    || noticed.contains(&owner)
                    || st.notices.iter().any(|up| up.owner == owner);
                if busy {
                    noticed.push(owner);
                    continue;
                }
                ready = Some(index);
                break;
            }
            let Some(window) = request.window() else {
                // App alerts go in order, once no app-modal dialog runs.
                if st.modal_up.is_some() || app_blocked {
                    app_blocked = true;
                    continue;
                }
                ready = Some(index);
                break;
            };
            if blocked.contains(&window) {
                continue;
            }
            // One dialog at a time per window, in request order: a sheet
            // waits for its window's sheet or app-modal dialog, and an
            // app-modal one for any app-modal dialog (they nest
            // otherwise) and for its window's sheet.
            let busy = st.sheets_up.contains_key(&window) || modal_window == Some(window);
            if busy || (!request.sheet() && modal_window.is_some()) {
                blocked.push(window);
                continue;
            }
            ready = Some(index);
            break;
        }
        st.pending_dialogs.remove(ready?)
    }

    /// Build the native dialog for `request`, with its driver answer.
    /// `None` when its window is no longer open.
    fn build_dialog(&self, request: DialogRequest) -> Option<Built> {
        let window = request.window()?;
        let (mtm, host) = {
            let st = self.state.borrow();
            (st.mtm, st.windows.get(&window)?.window.clone())
        };
        match request {
            DialogRequest::Web { panel, .. } => Some(self.build_web_sheet(window, host, panel)),
            DialogRequest::Alert {
                id,
                style,
                title,
                message,
                buttons,
                suppression,
                ..
            } => {
                let (alert, order, answer) =
                    self.build_alert(mtm, style, &title, &message, &buttons, suppression.as_ref());
                let answerer: Answerer = {
                    let (alert, order) = (alert.clone(), order.clone());
                    let cancellable = has_cancel(&buttons);
                    Rc::new(move |answer| native_answer(answer, &alert, &order, cancellable))
                };
                let read = alert.clone();
                let finish = Box::new(move |response: NSModalResponse| {
                    let native = response - NSAlertFirstButtonReturn;
                    let button = usize::try_from(native)
                        .ok()
                        .and_then(|native| order.get(native).copied());
                    Some(Outcome::Alert {
                        id,
                        button,
                        suppressed: suppression_checked(&read),
                    })
                });
                Some(Built {
                    window,
                    host,
                    dialog: Dialog::Alert(alert),
                    finish,
                    answer,
                    answerer: Some(answerer),
                    escapes: !has_cancel(&buttons),
                })
            }
            DialogRequest::File {
                id, kind, options, ..
            } => {
                let panel: Retained<NSSavePanel> = match kind {
                    FileDialogKind::Save => {
                        let panel = NSSavePanel::savePanel(mtm);
                        if let Some(filename) = options.default_filename.as_deref() {
                            panel.setNameFieldStringValue(&NSString::from_str(filename));
                        }
                        configure_file_panel(&panel, &options, true);
                        if self.core.is_download_panel(id) {
                            panel.setExtensionHidden(false);
                        }
                        panel
                    }
                    other => {
                        if other != FileDialogKind::Open {
                            aluminium_core::unhandled!("appkit", "FileDialogKind", &other);
                        }
                        let panel = self.open_panel(mtm);
                        panel.setCanChooseFiles(!options.directories);
                        panel.setCanChooseDirectories(options.directories);
                        panel.setAllowsMultipleSelection(options.multiple);
                        configure_file_panel(&panel, &options, !options.directories);
                        Retained::into_super(panel)
                    }
                };
                let multiple = kind == FileDialogKind::Open && options.multiple;
                let armed = self.take_file_answer();
                let answer = self.prepare_panel(&panel, &armed);
                // A save panel's choice can be set as a user types it: the
                // directory and the name. The driver's answer goes in that
                // way, and is read back from the panel like a user's.
                let save = kind == FileDialogKind::Save;
                if let (true, Some(Some(paths))) = (save, &armed) {
                    let path = &paths[0];
                    if let Some(parent) = path.parent() {
                        let directory = NSURL::fileURLWithPath_isDirectory(
                            &NSString::from_str(&parent.to_string_lossy()),
                            true,
                        );
                        panel.setDirectoryURL(Some(&directory));
                    }
                    if let Some(name) = path.file_name() {
                        panel.setNameFieldStringValue(&NSString::from_str(&name.to_string_lossy()));
                    }
                }
                let read = panel.clone();
                let finish = Box::new(move |response: NSModalResponse| {
                    let mut paths = if response == NSModalResponseOK {
                        panel_paths(&read)
                    } else {
                        Vec::new()
                    };
                    if !multiple {
                        paths.truncate(1);
                    }
                    Some(Outcome::File { id, paths })
                });
                Some(Built {
                    window,
                    host,
                    dialog: Dialog::Panel(panel),
                    finish,
                    answer,
                    answerer: None,
                    escapes: false,
                })
            }
        }
    }

    fn prepare_panel(
        &self,
        panel: &Retained<NSSavePanel>,
        armed: &Option<Option<Vec<PathBuf>>>,
    ) -> Option<Answer> {
        // The driver's choice for an open panel becomes the test
        // panel's selection, read back through `URLs` as a user's
        // is (see `TestOpenPanel`).
        if let (Some(test), Some(Some(paths))) = (panel.downcast_ref::<TestOpenPanel>(), armed) {
            *test.ivars().urls.borrow_mut() = paths
                .iter()
                .map(|path| NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy())))
                .collect();
        }
        let answer = armed.as_ref().map(|response| match response {
            Some(paths) => match paths[0].parent() {
                Some(folder) if panel.downcast_ref::<NSOpenPanel>().is_none() => {
                    Answer::Save(panel.clone(), folder.to_owned())
                }
                _ => Answer::End(NSModalResponseOK),
            },
            None => Answer::Cancel,
        });
        if self.state.borrow().test_driver {
            self.state.borrow_mut().last_file_panel = Some(panel.clone());
        }
        answer
    }

    /// An `NSAlert` for `buttons` in AppKit's order, with the driver's
    /// armed answer: the alert, the order (native position to index into
    /// `buttons`) and the answer.
    pub(super) fn build_alert(
        &self,
        mtm: MainThreadMarker,
        style: AlertStyle,
        title: &str,
        message: &str,
        buttons: &[AlertButton],
        suppression: Option<&AlertSuppression>,
    ) -> (Retained<NSAlert>, Vec<usize>, Option<Answer>) {
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(message));
        alert.setAlertStyle(match style {
            AlertStyle::Warning => NSAlertStyle::Warning,
            AlertStyle::Critical => NSAlertStyle::Critical,
            _ => NSAlertStyle::Informational,
        });
        if let Some(suppression) = suppression {
            alert.setShowsSuppressionButton(true);
            if let Some(checkbox) = alert.suppressionButton() {
                checkbox.setTitle(&NSString::from_str(&suppression.title));
                checkbox.setState(match suppression.checked {
                    true => NSControlStateValueOn,
                    false => NSControlStateValueOff,
                });
            }
        }
        let order = native_order(buttons);
        for &index in &order {
            let button = &buttons[index];
            let native = alert.addButtonWithTitle(&NSString::from_str(&button.title));
            native.setKeyEquivalent(&NSString::from_str(alert_key_equivalent(index, buttons)));
            // macOS 11 and later.
            if button.role == ButtonRole::Destructive
                && super::availability::responds(&*native, sel!(setHasDestructiveAction:))
            {
                native.setHasDestructiveAction(true);
            }
        }
        let cancellable = has_cancel(buttons);
        let answer = self
            .take_alert_answer()
            .and_then(|answer| native_answer(answer, &alert, &order, cancellable));
        if self.state.borrow().test_driver {
            self.state.borrow_mut().last_alert = Some(alert.clone());
        }
        (alert, order, answer)
    }

    /// The titles of the alerts on screen for `window`: the app-modal
    /// one's, its sheet's and the `NonBlocking` one's, front first.
    pub(super) fn alert_titles(&self, window: WindowId) -> Vec<String> {
        let st = self.state.borrow();
        let app = st.app_alert.as_ref().filter(|up| up.owner == Some(window));
        let sheet = st.sheets_up.get(&window).and_then(|up| up.alert.clone());
        let notices = st.notices.iter().filter(|up| up.owner == Some(window));
        let app = app.map(|up| up.title.clone());
        app.into_iter()
            .chain(sheet)
            .chain(notices.map(|up| up.title.clone()))
            .collect()
    }

    fn take_alert_answer(&self) -> Option<AlertAnswer> {
        let mut st = self.state.borrow_mut();
        let responses = st.alert_responses.as_mut()?;
        Some(responses.pop_front().unwrap_or_else(|| {
            unarmed("an alert", "respond_to_next_alert");
            AlertAnswer::Button(None)
        }))
    }

    fn take_file_answer(&self) -> Option<Option<Vec<PathBuf>>> {
        let mut st = self.state.borrow_mut();
        let responses = st.file_dialog_responses.as_mut()?;
        match responses.pop_front() {
            Some(FileAnswer::Respond(paths)) => Some(paths),
            Some(FileAnswer::Hold) => None,
            None => {
                unarmed("a file panel", "respond_to_next_file_dialog");
                Some(None)
            }
        }
    }

    /// Whether a dialog the test driver armed an answer for has not
    /// reported it yet: its sheet is still coming in or going away, or an
    /// app alert's report waits for its timer. The loop can look idle
    /// meanwhile.
    pub(super) fn dialog_answer_in_flight(&self) -> bool {
        let st = self.state.borrow();
        st.sheets_up
            .values()
            .any(|up| up.armed && !up.unanswered.get())
            || st.app_alert.as_ref().is_some_and(|up| up.armed())
            || st.notices.iter().any(|up| up.armed())
            || st.alert_reports > 0
    }

    /// The driver armed an answer: an alert sheet that an earlier key left
    /// up (Return with no default button) takes it, as the user's next
    /// try, rather than the next alert.
    pub(super) fn answer_unanswered_sheet(&self) {
        let mut st = self.state.borrow_mut();
        let st = &mut *st;
        let Some(up) = st
            .sheets_up
            .values_mut()
            .find(|up| up.unanswered.get() && up.answerer.is_some())
        else {
            return;
        };
        let Some(answer) = st
            .alert_responses
            .as_mut()
            .and_then(|armed| armed.pop_front())
        else {
            return;
        };
        if let Some(answer) = up.answerer.as_ref().and_then(|answerer| answerer(answer)) {
            up.unanswered.set(false);
            let host = DialogHost::Sheet(up.host.clone(), up.unanswered.clone());
            up.answer = Some(answer_dialog(up.sheet.clone(), host, answer));
        }
    }

    /// Run an app-modal dialog to its end. `None` when it ended silently
    /// (its window closed) or the core quit meanwhile.
    fn run_modal(self: &Rc<Self>, built: Built) -> Option<Outcome> {
        let silent = Rc::new(Cell::new(false));
        {
            let mut st = self.state.borrow_mut();
            if st.test_driver {
                let over = NSApplication::sharedApplication(st.mtm)
                    .modalWindow()
                    .is_some()
                    || built.host.attachedSheet().is_some();
                st.presented_dialogs.push((built.dialog.title(), over));
            }
            st.modal_up = Some(ModalUp {
                window: built.window,
                silent: silent.clone(),
            });
            // The nested loop may quit the core (see `stop_event_loop`).
            st.modal_depth += 1;
        }
        let timer = built
            .answer
            .clone()
            .map(|answer| answer_dialog(built.dialog.window(), DialogHost::Modal, answer));
        let response = match &built.dialog {
            // Never an alert: one that blocks the app is a panel of its
            // own (`present_app_alert`).
            Dialog::Alert(_) => NSModalResponseAbort,
            Dialog::Panel(panel) => panel.runModal(),
        };
        if let Some(timer) = timer {
            timer.invalidate();
        }
        {
            let mut st = self.state.borrow_mut();
            st.modal_depth -= 1;
            st.modal_up = None;
        }
        // A quit ended the loop: the core closed the dialog's window and
        // dropped its callback.
        if silent.get() || self.state.borrow().quit {
            return None;
        }
        (built.finish)(response)
    }

    /// Begin a sheet on its window; its completion handler reports it.
    ///
    /// AppKit calls the handler while the sheet is still attached (and,
    /// where beginning or ending a sheet animates in a nested loop, from
    /// inside that loop). Reporting there would present the window's next
    /// dialog over the one ending, from inside its presentation. So the
    /// handler only stops the answer timer; the sheet keeps its window's
    /// slot until AppKit has detached it, and is reported from a timer on
    /// a clean stack (see [`after_detach`]).
    fn begin_sheet(
        self: &Rc<Self>,
        built: Built,
        web: Option<Rc<WebPanel>>,
        owner: Option<SheetOwner>,
    ) {
        let silent = Rc::new(Cell::new(false));
        let sheet = built.dialog.window();
        let window = built.window;
        let weak: Weak<Self> = Rc::downgrade(self);
        let finish: Rc<dyn Fn(NSModalResponse) -> Option<Outcome>> = Rc::from(built.finish);
        let ended = silent.clone();
        let host = built.host.clone();
        let ending = sheet.clone();
        let handler = RcBlock::new(move |response: NSModalResponse| {
            let Some(shared) = weak.upgrade() else {
                return;
            };
            let answer = shared
                .state
                .borrow_mut()
                .sheets_up
                .get_mut(&window)
                .filter(|up| up.sheet == ending)
                .and_then(|up| up.answer.take());
            if let Some(timer) = answer {
                timer.invalidate();
            }
            // AppKit has just confirmed the selection. A file appearing
            // during sheet detachment or the transfer must be protected.
            if response == NSModalResponseOK && !ended.get() {
                if let Some(SheetOwner::File(id)) = owner {
                    if shared.core.is_download_panel(id) {
                        let path = ending
                            .downcast_ref::<NSSavePanel>()
                            .and_then(|panel| panel_paths(panel).into_iter().next());
                        if let Some(path) = path.filter(|p| p.symlink_metadata().is_ok()) {
                            shared.core.confirm_download_replacement(id, &path);
                        }
                    }
                }
            }
            let (weak, ended, finish, ending) =
                (weak.clone(), ended.clone(), finish.clone(), ending.clone());
            after_detach(host.clone(), ending.clone(), move || {
                let Some(shared) = weak.upgrade() else {
                    return;
                };
                {
                    let mut st = shared.state.borrow_mut();
                    if st
                        .sheets_up
                        .get(&window)
                        .is_some_and(|up| up.sheet == ending)
                    {
                        st.sheets_up.remove(&window);
                    }
                }
                shared.remember_control_values();
                if shared.state.borrow().quit {
                    return;
                }
                if ended.get() {
                    // A withdrawn sheet has no outcome to dispatch. Its
                    // successor can only start once AppKit lets go of it.
                    shared.run_dialogs();
                    return;
                }
                shared.report_hovers();
                if let Some(outcome) = finish(response) {
                    shared.dispatch(outcome.event());
                } else {
                    // WebKit replies do not produce a core batch.
                    shared.run_dialogs();
                }
            });
        });
        let armed = built.answer.is_some();
        let unanswered = Rc::new(Cell::new(false));
        let answer = built.answer.map(|answer| {
            answer_dialog(
                sheet.clone(),
                DialogHost::Sheet(built.host.clone(), unanswered.clone()),
                answer,
            )
        });
        let buttons = match &built.dialog {
            Dialog::Alert(alert) => alert_controls(alert),
            Dialog::Panel(_) => Vec::new(),
        };
        let escape = built.escapes.then(|| {
            let (host, sheet) = (built.host.clone(), sheet.clone());
            self.escape_monitor(&sheet.clone(), move || {
                host.endSheet_returnCode(&sheet, NSModalResponseAbort)
            })
        });
        let mut st = self.state.borrow_mut();
        if st.test_driver {
            let over = built.host.attachedSheet().is_some()
                || st.sheets_up.contains_key(&window)
                || st.modal_up.as_ref().is_some_and(|up| up.window == window);
            st.presented_dialogs.push((built.dialog.title(), over));
        }
        st.sheets_up.insert(
            window,
            SheetUp {
                owner,
                web,
                sheet,
                alert: built.dialog.alert_title(),
                silent,
                answer,
                armed,
                unanswered,
                host: built.host.clone(),
                answerer: built.answerer.clone(),
                buttons,
                _escape: escape.flatten(),
            },
        );
        drop(st);
        super::cues::opened(self, Some(window));
        self.remember_control_values();
        match &built.dialog {
            Dialog::Alert(alert) => {
                alert.beginSheetModalForWindow_completionHandler(&built.host, Some(&handler))
            }
            Dialog::Panel(panel) => {
                panel.beginSheetModalForWindow_completionHandler(&built.host, &handler)
            }
        }
    }

    /// A download may disappear while its window lives on. Remove just
    /// its file or confirmation sheet, leaving an unrelated alert or page dialog in place.
    pub(super) fn dismiss_obsolete_sheets(&self) {
        let mut st = self.state.borrow_mut();
        let quit = st.quit;
        let obsolete = |owner: SheetOwner| quit || !owner.pending(self);
        let close: Vec<_> = st
            .sheets_up
            .iter()
            .filter_map(|(&win, up)| up.owner.is_some_and(obsolete).then_some(win))
            .collect();
        st.pending_dialogs
            .retain(|d| !d.sheet_owner().is_some_and(obsolete));
        for win in close {
            if let Some(up) = st.sheets_up.get_mut(&win) {
                // Retain the slot until after_detach, including when
                // the core sent another panel in this very batch.
                up.owner = None;
                up.silent.set(true);
                if let Some(timer) = up.answer.take() {
                    timer.invalidate();
                }
                let (host, sheet) = (up.host.clone(), up.sheet.clone());
                drop(st);
                host.endSheet_returnCode(&sheet, NSModalResponseAbort);
                st = self.state.borrow_mut();
            }
        }
    }

    /// The window `id` is closing (`host` is its native window): end its
    /// dialog silently and drop its queued requests.
    pub(super) fn close_dialogs_of(self: &Rc<Self>, id: WindowId, host: &NSWindow) {
        let (sheet, modal, cancelled) = {
            let mut st = self.state.borrow_mut();
            let (cancelled, keep): (std::collections::VecDeque<_>, _) = st
                .pending_dialogs
                .drain(..)
                .partition(|request| request.window() == Some(id));
            st.pending_dialogs = keep;
            let sheet = st.sheets_up.remove(&id);
            let modal = st
                .modal_up
                .as_ref()
                .filter(|up| up.window == id)
                .map(|up| up.silent.clone());
            (sheet, modal, cancelled)
        };
        drop(cancelled);
        self.close_panels_of(id);
        if let Some(up) = sheet {
            up.silent.set(true);
            if let Some(panel) = &up.web {
                panel.cancel();
            }
            if let Some(timer) = &up.answer {
                timer.invalidate();
            }
            host.endSheet_returnCode(&up.sheet, NSModalResponseAbort);
        }
        if let Some(silent) = modal {
            silent.set(true);
            let mtm = self.state.borrow().mtm;
            NSApplication::sharedApplication(mtm).stopModalWithCode(NSModalResponseAbort);
        }
    }
}

/// The paths an open or save panel returns, in the panel's order.
/// The test driver's open panel: a real `NSOpenPanel`, run and answered as
/// in an app, whose `URLs` (the selection, which AppKit offers no way to
/// set) are the paths the driver armed. The backend reads them back
/// through `URLs`, as it reads a user's choice.
pub(super) struct TestOpenPanelIvars {
    urls: std::cell::RefCell<Vec<Retained<NSURL>>>,
}

define_class!(
    #[unsafe(super(NSOpenPanel, NSSavePanel, objc2_app_kit::NSPanel, NSWindow, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumTestOpenPanel"]
    #[ivars = TestOpenPanelIvars]
    pub(super) struct TestOpenPanel;

    impl TestOpenPanel {
        #[unsafe(method_id(URLs))]
        fn urls(&self) -> Retained<NSArray<NSURL>> {
            NSArray::from_retained_slice(&self.ivars().urls.borrow())
        }
    }
);

impl Shared {
    /// An open panel: AppKit's, or the driver's [`TestOpenPanel`].
    fn open_panel(&self, mtm: MainThreadMarker) -> Retained<NSOpenPanel> {
        if !self.state.borrow().test_driver {
            return NSOpenPanel::openPanel(mtm);
        }
        let this = TestOpenPanel::alloc(mtm).set_ivars(TestOpenPanelIvars {
            urls: std::cell::RefCell::new(Vec::new()),
        });
        // SAFETY: NSWindow's `init`, which NSOpenPanel inherits.
        let panel: Retained<TestOpenPanel> = unsafe { msg_send![super(this), init] };
        Retained::into_super(panel)
    }
}

fn panel_paths(panel: &NSSavePanel) -> Vec<PathBuf> {
    let path = |url: &objc2_foundation::NSURL| url.path().map(|p| PathBuf::from(p.to_string()));
    if let Some(open) = panel.downcast_ref::<NSOpenPanel>() {
        return open.URLs().iter().filter_map(|url| path(&url)).collect();
    }
    panel.URL().and_then(|url| path(&url)).into_iter().collect()
}

/// Whether what a save panel would return now is in `folder`, which AppKit
/// may name through a link (`/var`) or by its target.
fn is_in(panel: &NSSavePanel, folder: &Path) -> bool {
    let resolved = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_owned());
    let paths = panel_paths(panel);
    let now = paths.first().and_then(|path| path.parent());
    now.is_some_and(|now| resolved(now) == resolved(folder))
}

#[allow(deprecated)]
fn configure_file_panel(panel: &NSSavePanel, options: &FileDialogOptions, extensions: bool) {
    if let Some(message) = &options.message {
        panel.setMessage(Some(&NSString::from_str(message)));
    }
    if !options.title.is_empty() {
        panel.setTitle(Some(&NSString::from_str(&options.title)));
    }
    if extensions && !options.allowed_extensions.is_empty() {
        let extensions: Vec<Retained<NSString>> = options
            .allowed_extensions
            .iter()
            .map(|extension| NSString::from_str(extension.trim_start_matches('.')))
            .collect();
        panel.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&extensions)));
    }
}

fn unarmed(what: &str, hook: &str) {
    if cfg!(debug_assertions) {
        eprintln!(
            "aluminium-macos test driver: {what} opened with no response armed ({hook}); \
             dismissing it"
        );
    }
}

/// Run `then` once `host` no longer has `sheet` attached (at most two
/// seconds on), from a timer in the common modes: a fresh pass of the run
/// loop, whatever nested loop AppKit is running, outside the completion
/// handler that ended the sheet.
fn after_detach(
    host: Retained<NSWindow>,
    sheet: Retained<NSWindow>,
    then: impl FnOnce() + 'static,
) {
    let then = Cell::new(Some(Box::new(then) as Box<dyn FnOnce()>));
    let ticks = Cell::new(0u32);
    let block = RcBlock::new(move |timer: NonNull<NSTimer>| {
        ticks.set(ticks.get() + 1);
        let attached = host.attachedSheet().is_some_and(|w| w == sheet);
        if attached && ticks.get() < 200 {
            return;
        }
        // SAFETY: the timer is alive while its block runs.
        unsafe { timer.as_ref() }.invalidate();
        if let Some(then) = then.take() {
            then();
        }
    });
    // SAFETY: the block takes the timer, as the API requires.
    let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(0.01, true, &block) };
    // SAFETY: as in `answer_dialog`.
    unsafe { NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
}

/// How a dialog the driver answers is shown, and so how it is ended.
#[derive(Clone)]
pub(super) enum DialogHost {
    /// App-modal, in `runModal`.
    Modal,
    /// A sheet on this window,
    /// with the flag set when a key left it up.
    Sheet(Retained<NSWindow>, Rc<Cell<bool>>),
    /// An alert in a panel of its own (`app_alert.rs`): up while its
    /// window is visible, ended by calling `end` with the response.
    App(Rc<dyn Fn(NSModalResponse)>),
}

/// How long the driver gives a save panel to reach the folder it was told.
/// The tests wait longer for the answer, so that its message comes first.
pub(super) const SAVE_FOLDER_LIMIT: Duration = Duration::from_secs(10);

/// A timer in the common modes (which include the modal-panel mode, so it
/// fires inside `runModal` too) that answers `dialog` once it is on screen:
/// app-modal once it is the modal window, a sheet once it is its host's
/// attached sheet, an app alert once its window is visible. It repeats
/// until then; the caller invalidates it once the dialog ends.
pub(super) fn answer_dialog(
    dialog: Retained<NSWindow>,
    host: DialogHost,
    answer: Answer,
) -> Retained<NSTimer> {
    // Ticks since a key was delivered; see `Answer::Key` below.
    let since_key = Cell::new(None::<u32>);
    let key_tries = Cell::new(0u32);
    // Since when a save panel is up and not in its folder; see `Answer::Save`.
    let elsewhere = Cell::new(None::<Instant>);
    let block = StackBlock::new(move |timer: NonNull<NSTimer>| {
        let mtm = MainThreadMarker::new().expect("timers fire on the main thread");
        let app = NSApplication::sharedApplication(mtm);
        let up = match &host {
            DialogHost::Modal => app.modalWindow().is_some_and(|w| w == dialog),
            DialogHost::Sheet(host, _) => host.attachedSheet().is_some_and(|w| w == dialog),
            DialogHost::App(_) => dialog.isVisible(),
        };
        if !up {
            return;
        }
        let end = |response| match &host {
            DialogHost::Modal => app.stopModalWithCode(response),
            DialogHost::Sheet(host, _) => host.endSheet_returnCode(&dialog, response),
            DialogHost::App(end) => end(response),
        };
        if let Some(ticks) = since_key.get() {
            // A key no button answered left the dialog up: end it with no
            // button after a second, so a test fails rather than hangs.
            since_key.set(Some(ticks + 1));
            if let (DialogHost::Sheet(_, unanswered), true) = (&host, ticks >= 10) {
                // A sheet does not block the loop: it stays up, as the
                // contract says, for the next armed answer.
                // SAFETY: the timer is alive while its block runs.
                unsafe { timer.as_ref() }.invalidate();
                unanswered.set(true);
                return;
            }
            if ticks >= 20 {
                // SAFETY: the timer is alive while its block runs.
                unsafe { timer.as_ref() }.invalidate();
                end(NSModalResponseAbort);
            }
            return;
        }
        if matches!(&answer, Answer::Click(button) if !button.isEnabled()) {
            return; // an app alert is over it: once that is answered
        }
        if let Answer::Save(panel, folder) = &answer {
            // The panel's own process takes it there, which a full machine
            // delays. Not for ever, so a test fails rather than hangs.
            let since = elsewhere.get().unwrap_or_else(Instant::now);
            elsewhere.set(Some(since));
            if !is_in(panel, folder) && since.elapsed() < SAVE_FOLDER_LIMIT {
                return;
            }
        }
        if !matches!(answer, Answer::Key(_)) {
            // A key answer may take several ticks; it stays armed.
            // SAFETY: the timer is alive while its block runs.
            unsafe { timer.as_ref() }.invalidate();
        }
        match &answer {
            // SAFETY: `performClick:` takes a nullable sender; the alert
            // button's action ends the alert with its code.
            Answer::Click(button) => unsafe { button.performClick(None) },
            Answer::End(response) => end(*response),
            Answer::Save(panel, folder) => end(if is_in(panel, folder) {
                NSModalResponseOK
            } else {
                eprintln!("aluminium-macos test driver: the save panel did not go to {folder:?}");
                NSModalResponseAbort
            }),
            Answer::Key(key) => {
                // Like a user's key, into the key window: make the dialog
                // key first (activating the app, which takes a pass of the
                // run loop), for up to a second; then deliver it the way
                // `NSApplication` does.
                let tries = key_tries.get();
                if !dialog.isKeyWindow() && tries < 20 {
                    key_tries.set(tries + 1);
                    #[allow(deprecated)]
                    app.activateIgnoringOtherApps(true);
                    dialog.makeKeyWindow();
                    return;
                }
                since_key.set(Some(0));
                if let Some(event) = super::keyboard::key_event(&dialog, *key, Modifiers::NONE) {
                    if dialog.isKeyWindow() {
                        app.sendEvent(&event);
                    } else if !dialog.performKeyEquivalent(&event) {
                        dialog.sendEvent(&event);
                    }
                }
            }
            Answer::Cancel => {
                // SAFETY: NSSavePanel (and NSOpenPanel) implement
                // `cancel:`, the action of their Cancel button, modal or
                // as a sheet.
                unsafe {
                    let _: () = msg_send![&*dialog, cancel: Option::<&AnyObject>::None];
                }
            }
        }
    })
    .copy();
    // SAFETY: the block takes the timer, as the API requires.
    let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(0.05, true, &block) };
    // SAFETY: the mode is an immutable NSString constant exported by
    // Foundation, and the timer is valid.
    unsafe { NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
    timer
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(title: &str, role: ButtonRole) -> AlertButton {
        AlertButton::new(title).role(role)
    }

    #[test]
    fn the_default_button_comes_first_then_cancel_then_the_rest_in_order() {
        let buttons = [
            button("Delete", ButtonRole::Destructive),
            button("Cancel", ButtonRole::Cancel),
            button("Other", ButtonRole::Normal),
            button("Keep", ButtonRole::Default),
        ];
        assert_eq!(native_order(&buttons), [3, 1, 0, 2]);
        assert_eq!(native_order(&buttons[..3]), [1, 0, 2]);
        let plain = [
            button("A", ButtonRole::Normal),
            button("B", ButtonRole::Normal),
        ];
        assert_eq!(native_order(&plain), [0, 1]);
    }

    #[test]
    fn only_the_first_default_and_cancel_buttons_take_return_and_escape() {
        let buttons = [
            button("Keep", ButtonRole::Default),
            button("Also", ButtonRole::Default),
            button("Cancel", ButtonRole::Cancel),
            button("Other", ButtonRole::Normal),
        ];
        let keys: Vec<_> = (0..4).map(|i| alert_key_equivalent(i, &buttons)).collect();
        assert_eq!(keys, ["\r", "", "\u{1b}", ""]);
    }
}
