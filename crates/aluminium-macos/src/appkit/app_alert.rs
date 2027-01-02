//! Alerts in panels of their own: those that block the whole app and those
//! that block nothing ("Alerts" in `docs/BACKEND_CONTRACT.md`).
//!
//! **App alerts.** An alert asked for with no window current (a status
//! menu's handler, a poller's timer) blocks every window, as does a
//! window's `BlockApp` alert, but must leave the app's status-item menus
//! working. `runModal` cannot do that: in its modal session the status
//! bar's menus do not open (and an accessibility press still works the
//! windows under it). So the alert is an `NSAlert` laid out
//! and shown as an ordinary panel, above the app's windows
//! (`NSModalPanelWindowLevel`), key, over its window if it has one, else
//! with the app activated (not a
//! `Prohibited` one), and its buttons sent to a target of ours instead of
//! ending a modal session. App-modality is ours to enforce. A local event
//! monitor drops, while the alert is up, mouse presses and keys aimed at
//! the app's own windows and their sheets (with a beep), and a press there
//! brings the alert back to the front; scrolling, gestures and pointer moves
//! there are dropped silently, and a surface's hover is reported once the
//! alert is gone, if it changed. What reaches a control without an event is refused
//! where it arrives ([`Shared::refuse_change`]), the control put
//! back as it was: an accessibility press, text dropped, dictated or set
//! by an assistive app;
//! an alert sheet's buttons and the windows' title-bar buttons, whose
//! actions are AppKit's, are disabled meanwhile. Events for the status bar's windows are not the app's
//! windows' and pass, so the status menus open and choose as usual. (An
//! open or save panel and a web page live in other processes: events to
//! them are dropped, an accessibility press inside them is not seen.)
//!
//! The buttons are those `ShowAlert` builds (`Shared::build_alert`): the
//! same order and key equivalents (Return the Default-role button, Escape
//! the Cancel-role button). Escape on an alert with no Cancel-role button
//! closes it with no button; Return with no Default-role button does
//! nothing. App alerts show one at a time, in order, and not while an
//! app-modal file panel runs; nothing else is presented while one is up.
//!
//! **Sheets.** AppKit drops the events for a window with a sheet, but an
//! accessibility press, or text an assistive app sets, still reaches its
//! controls. They are refused in the same place, for that window only.
//!
//! **Notices.** A `NonBlocking` alert is the same panel without the
//! blocking. With a window it is that window's child, which keeps it above
//! the window and moves it along, and takes the keyboard only from its
//! window; without one it floats above the app's windows, with the app
//! activated, and is an ordinary window while another app is active. An app alert or an app-modal file panel blocks the notices
//! too.
//!
//! The test driver answers one through the same armed answers as any
//! alert, and can hold one up.

use std::collections::HashMap;
use std::ptr::NonNull;
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{
    AlertButton, AlertStyle, AlertSuppression, ButtonRole, Event, Prop, WidgetId, WindowId,
};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSApplication, NSApplicationActivationPolicy,
    NSApplicationDidBecomeActiveNotification, NSApplicationDidResignActiveNotification, NSButton,
    NSEvent, NSEventMask, NSEventType, NSFloatingWindowLevel, NSModalPanelWindowLevel,
    NSModalResponse, NSModalResponseAbort, NSNormalWindowLevel, NSPanel, NSWindow, NSWindowButton,
    NSWindowOrderingMode,
};
use objc2_foundation::{
    NSNotificationCenter, NSObject, NSObjectProtocol, NSPoint, NSRunLoop, NSRunLoopCommonModes,
    NSTimer,
};

use super::app::{Shared, State};
use super::delegate::AluDelegate;
use super::dialog::{alert_controls, answer_dialog, suppression_checked, DialogHost};
use super::widget::NativeWidget;

/// An alert to present in a panel of its own.
pub(super) struct PanelAlert {
    pub(super) id: u64,
    /// Its window; `None` for a `ShowAppAlert`.
    pub(super) owner: Option<WindowId>,
    pub(super) style: AlertStyle,
    pub(super) title: String,
    pub(super) message: String,
    pub(super) buttons: Vec<AlertButton>,
    pub(super) suppression: Option<AlertSuppression>,
}

/// Float the notice `panel` while the app is active. While it is not, the
/// panel is an ordinary window in front of the app's others.
fn level_notice(panel: &NSWindow, mtm: MainThreadMarker) {
    let app = NSApplication::sharedApplication(mtm);
    if app.isActive() {
        panel.setLevel(NSFloatingWindowLevel);
        return;
    }
    panel.setLevel(NSNormalWindowLevel);
    let windows = app.orderedWindows();
    let front = windows.iter().find(|w| w.isVisible() && **w != *panel);
    if let Some(front) = front {
        panel.orderWindow_relativeTo(NSWindowOrderingMode::Above, front.windowNumber());
    }
}

/// A `NonBlocking` alert on screen.
pub(super) struct Notice {
    id: u64,
    pub(super) owner: Option<WindowId>,
    window: Retained<NSWindow>,
    /// Kept alive while it shows, as for an app alert.
    alert: Retained<NSAlert>,
    _target: Retained<AppAlertTarget>,
    order: Vec<usize>,
    pub(super) title: String,
    answer: Option<Retained<NSTimer>>,
    _escape: Option<EventMonitor>,
}

impl Notice {
    /// Whether the test driver's armed answer is still to come.
    pub(super) fn armed(&self) -> bool {
        self.answer.is_some()
    }

    /// Stop answering and take the panel down.
    fn take_down(self) {
        if let Some(timer) = &self.answer {
            timer.invalidate();
        }
        let host = self.window.parentWindow();
        if let Some(host) = &host {
            host.removeChildWindow(&self.window);
        }
        hide(&self.window, host);
    }
}

/// The app alert on screen.
pub(super) struct AppAlertUp {
    id: u64,
    pub(super) owner: Option<WindowId>,
    /// The owner's native window, which gets the keyboard back.
    host: Option<Retained<NSWindow>>,
    pub(super) window: Retained<NSWindow>,
    /// Kept alive while it shows (the panel does not retain its alert).
    alert: Retained<NSAlert>,
    /// The buttons' target (buttons hold it weakly).
    _target: Retained<AppAlertTarget>,
    /// Native button position to index into the buttons as sent.
    order: Vec<usize>,
    pub(super) title: String,
    answer: Option<Retained<NSTimer>>,
    _monitor: Option<EventMonitor>,
    /// The buttons and checkboxes of the alert sheets and notices under it, disabled
    /// meanwhile.
    sheet_buttons: Vec<Retained<NSButton>>,
    /// The windows' title-bar buttons, disabled meanwhile, and whether each
    /// was enabled.
    title_buttons: Vec<(Retained<NSButton>, bool)>,
}

/// The controls of the blocked windows, and those behind a modal surface, as
/// they were after the last batch: what a refused action restores.
#[derive(Default)]
pub(super) struct BlockedValues {
    values: HashMap<WidgetId, f64>,
    texts: HashMap<WidgetId, String>,
}

impl State {
    /// Whether an alert blocks `window`, or the toolkit window it is a
    /// child of (a popover's is): one for the whole app, or a sheet on it.
    fn blocks(&self, window: Option<Retained<NSWindow>>) -> bool {
        if self.app_alert.is_some() || self.sheets_up.is_empty() {
            return self.app_alert.is_some();
        }
        let mut next = window;
        while let Some(window) = next {
            let ptr = Retained::as_ptr(&window) as usize;
            if let Some(id) = self.window_by_ptr.get(&ptr) {
                return self.sheets_up.contains_key(id);
            }
            next = window.parentWindow();
        }
        false
    }
}

/// A local event monitor, removed when dropped.
pub(super) struct EventMonitor(Retained<AnyObject>);

impl Drop for EventMonitor {
    fn drop(&mut self) {
        // SAFETY: the monitor `addLocalMonitorForEventsMatchingMask:`
        // returned, removed once.
        unsafe { NSEvent::removeMonitor(&self.0) };
    }
}

impl AppAlertUp {
    /// Whether the test driver's armed answer is still to come.
    pub(super) fn armed(&self) -> bool {
        self.answer.is_some()
    }
}

pub(super) struct TargetIvars {
    shared: Weak<Shared>,
    /// The alert's id.
    id: u64,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; `AppAlertTarget`
    // has no `Drop` impl.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumAppAlertTarget"]
    #[ivars = TargetIvars]
    /// The target of the buttons of an alert in a panel of its own.
    pub(super) struct AppAlertTarget;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for AppAlertTarget {}

    impl AppAlertTarget {
        // SAFETY: signature matches a standard `-(void)action:(id)sender`.
        #[unsafe(method(aluAppAlertButton:))]
        fn button(&self, sender: &NSButton) {
            if let Some(shared) = self.ivars().shared.upgrade() {
                // `addButtonWithTitle:` tags the buttons with their
                // responses, from `NSAlertFirstButtonReturn` on.
                shared.panel_button(self.ivars().id, sender.tag());
            }
        }
    }
);

impl AppAlertTarget {
    fn new(mtm: MainThreadMarker, shared: Weak<Shared>, id: u64) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TargetIvars { shared, id });
        // SAFETY: `NSObject`'s `init` on an allocated instance with ivars.
        unsafe { msg_send![super(this), init] }
    }
}

/// Have the delegate told when the app becomes active and stops being it.
pub(super) fn observe_active(delegate: &AluDelegate) {
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: the selector is defined on `AluDelegate` and takes the
    // notification; the centre drops the observer when it deallocates, and
    // the names are AppKit's immutable constants.
    unsafe {
        for name in [
            NSApplicationDidBecomeActiveNotification,
            NSApplicationDidResignActiveNotification,
        ] {
            center.addObserver_selector_name_object(
                delegate,
                sel!(aluActiveChanged:),
                Some(name),
                None,
            );
        }
    }
}

impl Shared {
    /// The app became active, or stopped being it: the notices with no
    /// window are above its windows, not above those of other apps.
    pub(super) fn level_notices(&self) {
        let (mtm, panels) = {
            let st = self.state.borrow();
            let panels = st.notices.iter().filter(|up| up.owner.is_none());
            (
                st.mtm,
                panels.map(|up| up.window.clone()).collect::<Vec<_>>(),
            )
        };
        for panel in panels {
            level_notice(&panel, mtm);
        }
    }

    /// The native window of `owner`: `Some(None)` for no owner, `None`
    /// when it is not open any more.
    fn host_of(&self, owner: Option<WindowId>) -> Option<Option<Retained<NSWindow>>> {
        match owner {
            Some(id) => self.native_window(id).map(Some),
            None => Some(None),
        }
    }

    /// Send the buttons of `alert` to a target of ours, for alert `id`.
    fn retarget(
        self: &Rc<Self>,
        alert: &NSAlert,
        mtm: MainThreadMarker,
        id: u64,
    ) -> Retained<AppAlertTarget> {
        let target = AppAlertTarget::new(mtm, Rc::downgrade(self), id);
        for button in alert.buttons().iter() {
            let target: &AnyObject = &target;
            // SAFETY: `aluAppAlertButton:` is a one-argument action on the
            // target, which `AppAlertUp` keeps alive while the alert shows.
            unsafe {
                button.setTarget(Some(target));
                button.setAction(Some(sel!(aluAppAlertButton:)));
            }
        }
        alert.layout();
        target
    }

    /// Activate the app for an alert with no window (not a `Prohibited`
    /// one).
    fn activate_for_alert(&self, mtm: MainThreadMarker) {
        let app = NSApplication::sharedApplication(mtm);
        if app.activationPolicy() != NSApplicationActivationPolicy::Prohibited {
            self.state.borrow_mut().activations += 1;
            super::app::activate(&app);
        }
    }

    /// Present a `NonBlocking` alert (see the module docs).
    pub(super) fn present_notice(self: &Rc<Self>, request: PanelAlert) {
        let Some(host) = self.host_of(request.owner) else {
            return; // its window closed
        };
        let PanelAlert {
            id,
            owner,
            style,
            title,
            message,
            buttons,
            suppression,
        } = request;
        let mtm = self.state.borrow().mtm;
        let (alert, order, answer) =
            self.build_alert(mtm, style, &title, &message, &buttons, suppression.as_ref());
        let target = self.retarget(&alert, mtm, id);
        let window = alert.window();
        if let Some(panel) = window.downcast_ref::<NSPanel>() {
            // An app-modal file panel blocks it, and leaving the app does
            // not hide it.
            panel.setWorksWhenModal(false);
        }
        window.setHidesOnDeactivate(false);
        match &host {
            Some(host) => {
                center_over(&window, host);
                // SAFETY: both are live windows, and the panel is taken
                // out again before it goes (`Notice::take_down`).
                unsafe { host.addChildWindow_ordered(&window, NSWindowOrderingMode::Above) };
                // Only its own window's keys are its to take: the user may
                // be typing in another.
                if host.isKeyWindow() {
                    window.makeKeyWindow();
                }
            }
            None => {
                window.center();
                self.activate_for_alert(mtm);
                window.makeKeyAndOrderFront(None);
                level_notice(&window, mtm);
            }
        }
        let weak = Rc::downgrade(self);
        let end: Rc<dyn Fn(NSModalResponse)> = Rc::new(move |response| {
            if let Some(shared) = weak.upgrade() {
                shared.end_notice(id, response);
            }
        });
        let escapes = !buttons.iter().any(|b| b.role == ButtonRole::Cancel);
        let escape = escapes
            .then(|| {
                let end = end.clone();
                self.escape_monitor(&window, move || end(NSModalResponseAbort))
            })
            .flatten();
        let answer =
            answer.map(|answer| answer_dialog(window.clone(), DialogHost::App(end), answer));
        let mut st = self.state.borrow_mut();
        if st.test_driver {
            st.presented_dialogs.push((title.clone(), false));
        }
        st.notices.push(Notice {
            id,
            owner,
            window,
            alert,
            _target: target,
            order,
            title,
            answer,
            _escape: escape,
        });
    }

    /// Notice `id` ended with `response`: take it down and report it.
    fn end_notice(self: &Rc<Self>, id: u64, response: NSModalResponse) {
        let notice = {
            let mut st = self.state.borrow_mut();
            let index = st.notices.iter().position(|up| up.id == id);
            index.map(|index| st.notices.remove(index))
        };
        let Some(notice) = notice else { return };
        let button = chosen(response, &notice.order);
        let suppressed = suppression_checked(&notice.alert);
        notice.take_down();
        report_when_idle(
            Rc::downgrade(self),
            Some(Event::AlertCompleted {
                id,
                button,
                suppressed,
            }),
        );
    }

    /// A button of alert `id` was pressed. While the whole app is blocked
    /// none of a notice can be: an app alert disables them, and AppKit
    /// refuses them under a modal panel (`setWorksWhenModal`).
    fn panel_button(self: &Rc<Self>, id: u64, response: NSModalResponse) {
        let up = self.state.borrow().app_alert.as_ref().map(|up| up.id);
        if up == Some(id) {
            self.end_app_alert(response);
        } else {
            self.end_notice(id, response);
        }
    }

    /// Whether `window` is a notice's panel.
    pub(super) fn is_notice(&self, window: &NSWindow) -> bool {
        let st = self.state.borrow();
        st.notices
            .iter()
            .any(|up| std::ptr::eq(Retained::as_ptr(&up.window), window))
    }

    /// The notices on screen, for the test driver.
    pub(super) fn notices(&self) -> Vec<(Option<WindowId>, Retained<NSWindow>, String)> {
        let st = self.state.borrow();
        st.notices
            .iter()
            .map(|up| (up.owner, up.window.clone(), up.title.clone()))
            .collect()
    }

    /// Window `id` is closing: its alerts in panels go, unreported.
    pub(super) fn close_panels_of(self: &Rc<Self>, id: WindowId) {
        let (app_alert, notices) = {
            let mut st = self.state.borrow_mut();
            let app_alert = match &st.app_alert {
                Some(up) if up.owner == Some(id) => st.app_alert.take(),
                _ => None,
            };
            let (closing, kept) = std::mem::take(&mut st.notices)
                .into_iter()
                .partition::<Vec<_>, _>(|up| up.owner == Some(id));
            st.notices = kept;
            (app_alert, closing)
        };
        for notice in notices {
            notice.take_down();
        }
        if let Some(up) = app_alert {
            take_down(up);
            // The hover changes it kept from the other windows.
            report_when_idle(Rc::downgrade(self), None);
        }
    }

    /// Present an alert that blocks the whole app (see the module docs).
    pub(super) fn present_app_alert(self: &Rc<Self>, request: PanelAlert) {
        let Some(host) = self.host_of(request.owner) else {
            return; // its window closed
        };
        let PanelAlert {
            id,
            owner,
            style,
            title,
            message,
            buttons,
            suppression,
        } = request;
        let mtm = self.state.borrow().mtm;
        let (alert, order, answer) =
            self.build_alert(mtm, style, &title, &message, &buttons, suppression.as_ref());
        let target = self.retarget(&alert, mtm, id);
        let window = alert.window();
        window.setLevel(NSModalPanelWindowLevel);
        match &host {
            Some(host) => center_over(&window, host),
            None => {
                window.center();
                self.activate_for_alert(mtm);
            }
        }
        super::cues::opened(self, None);
        window.makeKeyAndOrderFront(None);
        let cancellable = buttons.iter().any(|b| b.role == ButtonRole::Cancel);
        let monitor = self.app_alert_monitor(&window, cancellable);
        let answer = answer.map(|answer| {
            let weak = Rc::downgrade(self);
            let end: Rc<dyn Fn(NSModalResponse)> = Rc::new(move |response| {
                if let Some(shared) = weak.upgrade() {
                    shared.end_app_alert(response);
                }
            });
            answer_dialog(window.clone(), DialogHost::App(end), answer)
        });
        let mut st = self.state.borrow_mut();
        if st.test_driver {
            st.presented_dialogs.push((title.clone(), false));
        }
        let sheet_buttons: Vec<_> = st
            .sheets_up
            .values()
            .flat_map(|up| up.buttons.clone())
            .chain(st.notices.iter().flat_map(|up| alert_controls(&up.alert)))
            .filter(|button| button.isEnabled())
            .collect();
        st.app_alert = Some(AppAlertUp {
            id,
            owner,
            host,
            window,
            alert,
            _target: target,
            order,
            title,
            answer,
            _monitor: monitor,
            sheet_buttons: sheet_buttons.clone(),
            title_buttons: Vec::new(),
        });
        drop(st);
        for button in sheet_buttons {
            button.setEnabled(false);
        }
        self.remember_control_values();
        self.block_title_buttons();
    }

    /// While an app alert is up: disable the windows' close, minimize and
    /// zoom buttons, which assistive apps can press. Again after each
    /// batch, which may have opened a window or restyled one.
    pub(super) fn block_title_buttons(&self) {
        let mut st = self.state.borrow_mut();
        let st = &mut *st;
        let Some(up) = &mut st.app_alert else {
            return;
        };
        for entry in st.windows.values() {
            for kind in [
                NSWindowButton::CloseButton,
                NSWindowButton::MiniaturizeButton,
                NSWindowButton::ZoomButton,
            ] {
                let Some(button) = entry.window.standardWindowButton(kind) else {
                    continue;
                };
                if !up.title_buttons.iter().any(|(known, _)| *known == button) {
                    up.title_buttons.push((button.clone(), button.isEnabled()));
                }
                button.setEnabled(false);
            }
        }
    }

    /// Whether an action in `window` must be refused, because an alert
    /// blocks it (it beeps then). Actions of the batch being applied are
    /// not the user's.
    pub(super) fn refuse_input(&self, window: Option<Retained<NSWindow>>) -> bool {
        let refused = {
            let st = self.state.borrow();
            !st.applying && st.blocks(window)
        };
        if refused {
            objc2_app_kit::NSBeep();
        }
        refused
    }

    /// Whether an alert blocks `window`, so its hover changes wait.
    pub(super) fn is_blocked(&self, window: Option<Retained<NSWindow>>) -> bool {
        self.state.borrow().blocks(window)
    }

    /// As an alert goes up and after each batch under it, or with a modal
    /// surface over something: what a refused action restores. Also what is
    /// pressed, when that press is over: the surface may have gone again.
    pub(super) fn remember_control_values(&self) {
        let mut blocked = BlockedValues::default();
        let mut others = Vec::new();
        let modal = self.may_have_modal();
        let mut pressed = self.widgets_of_presses_over();
        pressed.extend(self.forgotten.borrow().iter().copied());
        {
            let st = self.state.borrow();
            if modal || !pressed.is_empty() || st.app_alert.is_some() || !st.sheets_up.is_empty() {
                for (&id, entry) in &st.widgets {
                    let value = control_value(&entry.widget);
                    let text = super::text::native_text(&entry.widget);
                    // Most widgets hold neither.
                    if value.is_none() && text.is_none() {
                        continue;
                    }
                    if !st.blocks(entry.view().window()) {
                        others.push(id);
                    }
                    blocked.values.extend(value.map(|value| (id, value)));
                    blocked.texts.extend(text.map(|text| (id, text)));
                }
            }
        }
        for id in self.not_covered(others) {
            if pressed.contains(&id) {
                continue;
            }
            blocked.values.remove(&id);
            blocked.texts.remove(&id);
        }
        self.state.borrow_mut().blocked_values = blocked;
    }

    /// Put the text input `object`, whose edit was refused, back.
    pub(super) fn restore_text(&self, object: &AnyObject) {
        let mut st = self.state.borrow_mut();
        let st = &mut *st;
        let id = st.widget_by_ptr.get(&(object as *const AnyObject as usize));
        let Some(id) = id else { return };
        let text = st.blocked_values.texts.get(id);
        if let (Some(text), Some(entry)) = (text, st.widgets.get_mut(id)) {
            super::text::apply_prop(entry, Prop::Text(text.clone()));
        }
    }

    /// Put the control `sender`, whose action was refused, back.
    pub(super) fn restore_control_value(&self, sender: &AnyObject) {
        let st = self.state.borrow();
        let id = st.widget_by_ptr.get(&(sender as *const AnyObject as usize));
        let found = id.and_then(|id| {
            let value = *st.blocked_values.values.get(id)?;
            Some((st.widgets.get(id)?, value))
        });
        let Some((entry, value)) = found else {
            return;
        };
        // Plain setters, which send no action.
        match &entry.widget {
            NativeWidget::Checkbox(button) => button.setState(value as isize),
            NativeWidget::Switch(switch) => switch.setState(value as isize),
            NativeWidget::Slider(slider) => slider.setDoubleValue(value),
            NativeWidget::Select(popup) => popup.selectItemAtIndex(value as isize),
            _ => {}
        }
    }

    /// The app alert ended with `response` (a button's, or
    /// `NSModalResponseAbort` for none): take it down and report it, from
    /// a fresh pass of the run loop (this can run inside the alert's own
    /// button action or a driver's timer). The batch that answers it
    /// presents what waited for it.
    pub(super) fn end_app_alert(self: &Rc<Self>, response: NSModalResponse) {
        let Some(up) = self.state.borrow_mut().app_alert.take() else {
            return;
        };
        let button = chosen(response, &up.order);
        let suppressed = suppression_checked(&up.alert);
        let id = up.id;
        take_down(up);
        report_when_idle(
            Rc::downgrade(self),
            Some(Event::AlertCompleted {
                id,
                button,
                suppressed,
            }),
        );
    }

    /// Take the app alert and the notices down without reporting them (the
    /// app quit).
    pub(super) fn close_panels_silently(&self) {
        let (up, notices) = {
            let mut st = self.state.borrow_mut();
            (st.app_alert.take(), std::mem::take(&mut st.notices))
        };
        for notice in notices {
            notice.take_down();
        }
        if let Some(up) = up {
            take_down(up);
        }
    }

    /// The local event monitor that makes the alert app-modal and gives
    /// Escape its meaning when no button has it.
    fn app_alert_monitor(
        self: &Rc<Self>,
        alert_window: &NSWindow,
        cancellable: bool,
    ) -> Option<EventMonitor> {
        let weak = Rc::downgrade(self);
        let alert_ptr = alert_window as *const NSWindow as usize;
        let block = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
            let pass = event.as_ptr();
            let Some(shared) = weak.upgrade() else {
                return pass;
            };
            // SAFETY: AppKit passes a valid event for the call.
            let event_ref = unsafe { event.as_ref() };
            let kind = event_ref.r#type();
            let mtm = shared.state.borrow().mtm;
            let window = event_ref.window(mtm);
            let window_ptr = window
                .as_ref()
                .map(|w| Retained::as_ptr(w) as usize)
                .unwrap_or(0);
            if window_ptr == alert_ptr {
                // Escape with no Cancel-role button: closed, no button.
                if kind == NSEventType::KeyDown && event_ref.keyCode() == 53 && !cancellable {
                    shared.end_app_alert(NSModalResponseAbort);
                    return std::ptr::null_mut();
                }
                return pass;
            }
            let ours = shared.is_of_our_window(window);
            let input = matches!(
                kind,
                NSEventType::LeftMouseDown
                    | NSEventType::RightMouseDown
                    | NSEventType::OtherMouseDown
                    | NSEventType::KeyDown
            );
            if ours && input {
                objc2_app_kit::NSBeep();
                let alert = shared
                    .state
                    .borrow()
                    .app_alert
                    .as_ref()
                    .map(|up| up.window.clone());
                if let Some(alert) = alert {
                    alert.makeKeyAndOrderFront(None);
                }
                return std::ptr::null_mut();
            }
            let moves = matches!(
                kind,
                NSEventType::ScrollWheel
                    | NSEventType::Magnify
                    | NSEventType::SmartMagnify
                    | NSEventType::Rotate
                    | NSEventType::Swipe
                    | NSEventType::MouseMoved
            );
            if ours && moves {
                return std::ptr::null_mut();
            }
            pass
        });
        let mask = NSEventMask::ScrollWheel
            | NSEventMask::Magnify
            | NSEventMask::SmartMagnify
            | NSEventMask::Rotate
            | NSEventMask::Swipe
            | NSEventMask::MouseMoved
            | NSEventMask::KeyDown
            | NSEventMask::LeftMouseDown
            | NSEventMask::RightMouseDown
            | NSEventMask::OtherMouseDown;
        // SAFETY: the block returns the event it was given or null, as the
        // API requires; the monitor is removed when the alert ends.
        unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &block) }
            .map(EventMonitor)
    }

    /// Whether `window` is one of the app's (the colour panel is) or a
    /// notice, or a sheet or
    /// child window of one.
    fn is_of_our_window(&self, mut window: Option<Retained<NSWindow>>) -> bool {
        while let Some(w) = window {
            let ptr = Retained::as_ptr(&w) as usize;
            let mtm = self.state.borrow().mtm;
            if self.state.borrow().window_by_ptr.contains_key(&ptr)
                || self.is_notice(&w)
                || super::pickers::is_color_panel(&w, mtm)
            {
                return true;
            }
            window = w.sheetParent().or_else(|| w.parentWindow());
        }
        false
    }

    /// Escape on an alert with no Cancel-role button, as a sheet or
    /// app-modal, ends it with no button: no button has the key, and AppKit
    /// ignores it then. Not under an app alert, which has the keys.
    pub(super) fn escape_monitor(
        self: &Rc<Self>,
        alert_window: &NSWindow,
        end: impl Fn() + 'static,
    ) -> Option<EventMonitor> {
        let weak = Rc::downgrade(self);
        let alert_ptr = alert_window as *const NSWindow as usize;
        let block = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
            let pass = event.as_ptr();
            let Some(shared) = weak.upgrade() else {
                return pass;
            };
            // SAFETY: AppKit passes a valid event for the call.
            let event = unsafe { event.as_ref() };
            let mtm = shared.state.borrow().mtm;
            let here = event
                .window(mtm)
                .is_some_and(|w| Retained::as_ptr(&w) as usize == alert_ptr);
            if !here || event.keyCode() != 53 || shared.state.borrow().app_alert.is_some() {
                return pass;
            }
            end();
            std::ptr::null_mut()
        });
        // SAFETY: as for the app alert's monitor.
        unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &block)
        }
        .map(EventMonitor)
    }

    /// After an alert that blocked: the hover changes it kept from the
    /// surfaces. Another may be up already; then they wait for that one.
    pub(super) fn report_hovers(&self) {
        let mut surfaces = self.surfaces();
        // The outermost first, as a pointer that comes in.
        surfaces.sort_by_cached_key(|surface| {
            // SAFETY: `superview` is a plain property read on the main thread.
            std::iter::successors(unsafe { surface.superview() }, |view| unsafe {
                view.superview()
            })
            .count()
        });
        for surface in surfaces {
            surface.report_hover();
        }
    }

    /// Windows were shown or asked to the front: an app alert keeps the
    /// keyboard, so the next key is its answer, not a blocked window's.
    pub(super) fn keep_alert_key(&self) {
        let alert = self.app_alert().map(|(window, _)| window);
        if let Some(alert) = alert.filter(|window| !window.isKeyWindow()) {
            alert.makeKeyAndOrderFront(None);
        }
    }

    /// The app alert's window and title, for the test driver.
    pub(super) fn app_alert(&self) -> Option<(Retained<NSWindow>, String)> {
        self.state
            .borrow()
            .app_alert
            .as_ref()
            .map(|up| (up.window.clone(), up.title.clone()))
    }
}

/// Dispatch `event` from a zero-delay timer in the common modes, again
/// until no batch is being applied (`Shared::dispatch` drops events then),
/// unless the app has quit. With no event, only the hover changes an app
/// alert kept back.
pub(super) fn report_when_idle(shared: Weak<Shared>, event: Option<Event>) {
    if let Some(shared) = shared.upgrade() {
        shared.state.borrow_mut().alert_reports += 1;
    }
    let event = std::cell::RefCell::new(event);
    let block = RcBlock::new(move |timer: NonNull<NSTimer>| {
        let Some(shared) = shared.upgrade() else {
            // SAFETY: the timer is alive while its block runs.
            unsafe { timer.as_ref() }.invalidate();
            return;
        };
        let (applying, quit) = {
            let st = shared.state.borrow();
            (st.applying, st.quit)
        };
        if applying && !quit {
            return; // try again on the next tick
        }
        // SAFETY: as above.
        unsafe { timer.as_ref() }.invalidate();
        shared.state.borrow_mut().alert_reports -= 1;
        let event = event.borrow_mut().take();
        if quit {
            return;
        }
        shared.report_hovers();
        if let Some(event) = event {
            shared.dispatch(event);
        }
    });
    // SAFETY: the block takes the timer, as the API requires; the mode is
    // Foundation's immutable common-modes constant.
    unsafe {
        let timer = NSTimer::timerWithTimeInterval_repeats_block(0.001, true, &block);
        NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
    }
}

/// Stop answering, stop monitoring and hide the alert's window.
fn take_down(up: AppAlertUp) {
    if let Some(timer) = &up.answer {
        timer.invalidate();
    }
    for button in &up.sheet_buttons {
        button.setEnabled(true);
    }
    for (button, enabled) in &up.title_buttons {
        button.setEnabled(*enabled);
    }
    hide(&up.window, up.host.clone());
}

/// Hide an alert's panel; `host`, if it has one, gets the keyboard back
/// when the panel had it.
fn hide(panel: &NSWindow, host: Option<Retained<NSWindow>>) {
    let had_keys = panel.isKeyWindow();
    panel.orderOut(None);
    if let Some(host) = host.filter(|host| had_keys && host.isVisible()) {
        host.makeKeyWindow();
    }
}

/// The index into the buttons as sent that `response` stands for, with
/// the native buttons in `order`; `None` for no button.
fn chosen(response: NSModalResponse, order: &[usize]) -> Option<usize> {
    let native = usize::try_from(response - NSAlertFirstButtonReturn).ok()?;
    order.get(native).copied()
}

/// Put `panel` over the middle of `host`, on the host's screen.
fn center_over(panel: &NSWindow, host: &NSWindow) {
    let (over, size) = (host.frame(), panel.frame().size);
    let mut origin = NSPoint::new(
        over.origin.x + (over.size.width - size.width) / 2.0,
        over.origin.y + (over.size.height - size.height) / 2.0,
    );
    if let Some(screen) = host.screen() {
        let area = screen.visibleFrame();
        let within =
            |at: f64, size: f64, start: f64, room: f64| at.min(start + room - size).max(start);
        origin.x = within(origin.x, size.width, area.origin.x, area.size.width);
        origin.y = within(origin.y, size.height, area.origin.y, area.size.height);
    }
    panel.setFrameOrigin(origin);
}

/// The value a user's action changes on a control before it is reported.
fn control_value(widget: &NativeWidget) -> Option<f64> {
    Some(match widget {
        NativeWidget::Checkbox(button) => button.state() as f64,
        NativeWidget::Switch(switch) => switch.state() as f64,
        NativeWidget::Slider(slider) => slider.doubleValue(),
        NativeWidget::Select(popup) => popup.indexOfSelectedItem() as f64,
        _ => return None,
    })
}
