//! Alerts with no window: `ShowAppAlert` (wave 5 B2; "Alerts" in
//! `docs/BACKEND_CONTRACT.md`).
//!
//! An alert asked for with no window current (a status menu's handler, a
//! poller's timer) is app-modal, but must leave the app's status-item
//! menus working. `runModal` cannot do that: in its modal session the
//! status bar's menus do not open. So the alert is an `NSAlert` laid out
//! and shown as an ordinary panel, above the app's windows
//! (`NSModalPanelWindowLevel`), key, with the app activated (not a
//! `Prohibited` one), and its buttons sent to a target of ours instead of
//! ending a modal session. App-modality is a local event monitor: while
//! the alert is up, mouse presses and keys aimed at the app's own windows
//! are dropped (with a beep), and a press there brings the alert back to
//! the front. Events for the status bar's windows are not the app's
//! windows' and pass, so the status menus open and choose as usual.
//!
//! The buttons are those `ShowAlert` builds (`Shared::build_alert`): the
//! same order and key equivalents (Return the Default-role button, Escape
//! the Cancel-role button). Escape on an alert with no Cancel-role button
//! closes it with no button; Return with no Default-role button does
//! nothing. App alerts show one at a time, in order, and not while an
//! app-modal `ShowAlert` runs; nothing else is presented while one is up.
//! The test driver answers one through the same armed answers as any
//! alert, and can hold one up.

use std::ptr::NonNull;
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{AlertButton, AlertStyle, ButtonRole, Event};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSApplication, NSApplicationActivationPolicy, NSButton,
    NSEvent, NSEventMask, NSEventType, NSModalPanelWindowLevel, NSModalResponse,
    NSModalResponseAbort, NSWindow,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSRunLoop, NSRunLoopCommonModes, NSTimer};

use super::app::Shared;
use super::dialog::{answer_dialog, DialogHost};

/// The app alert on screen.
pub(super) struct AppAlertUp {
    id: u64,
    pub(super) window: Retained<NSWindow>,
    /// Kept alive while it shows (the panel does not retain its alert).
    _alert: Retained<NSAlert>,
    /// The buttons' target (buttons hold it weakly).
    _target: Retained<AppAlertTarget>,
    /// Native button position to index into the buttons as sent.
    order: Vec<usize>,
    pub(super) title: String,
    answer: Option<Retained<NSTimer>>,
    monitor: Option<Retained<AnyObject>>,
}

impl AppAlertUp {
    /// Whether the test driver's armed answer is still to come.
    pub(super) fn armed(&self) -> bool {
        self.answer.is_some()
    }
}

pub(super) struct TargetIvars {
    shared: Weak<Shared>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; `AppAlertTarget`
    // has no `Drop` impl.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumAppAlertTarget"]
    #[ivars = TargetIvars]
    /// The target of an app alert's buttons.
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
                shared.end_app_alert(sender.tag());
            }
        }
    }
);

impl AppAlertTarget {
    fn new(mtm: MainThreadMarker, shared: Weak<Shared>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TargetIvars { shared });
        // SAFETY: `NSObject`'s `init` on an allocated instance with ivars.
        unsafe { msg_send![super(this), init] }
    }
}

impl Shared {
    /// Present a `ShowAppAlert` (see the module docs).
    pub(super) fn present_app_alert(
        self: &Rc<Self>,
        id: u64,
        style: AlertStyle,
        title: &str,
        message: &str,
        buttons: &[AlertButton],
    ) {
        let mtm = self.state.borrow().mtm;
        let (alert, order, answer) = self.build_alert(mtm, style, title, message, buttons, true);
        let target = AppAlertTarget::new(mtm, Rc::downgrade(self));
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
        let window = alert.window();
        window.setLevel(NSModalPanelWindowLevel);
        window.center();
        let app = NSApplication::sharedApplication(mtm);
        if app.activationPolicy() != NSApplicationActivationPolicy::Prohibited {
            self.state.borrow_mut().activations += 1;
            super::app::activate(&app);
        }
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
            st.presented_dialogs.push((title.to_string(), false));
        }
        st.app_alert = Some(AppAlertUp {
            id,
            window,
            _alert: alert,
            _target: target,
            order,
            title: title.to_string(),
            answer,
            monitor,
        });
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
        let button = usize::try_from(response - NSAlertFirstButtonReturn)
            .ok()
            .and_then(|native| up.order.get(native).copied());
        let id = up.id;
        take_down(up);
        report_when_idle(Rc::downgrade(self), Event::AlertCompleted { id, button });
    }

    /// Take the app alert down without reporting it (the app quit).
    pub(super) fn close_app_alert_silently(&self) {
        let up = self.state.borrow_mut().app_alert.take();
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
    ) -> Option<Retained<AnyObject>> {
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
            let ours = shared
                .state
                .borrow()
                .window_by_ptr
                .contains_key(&window_ptr);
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
            pass
        });
        let mask = NSEventMask::KeyDown
            | NSEventMask::LeftMouseDown
            | NSEventMask::RightMouseDown
            | NSEventMask::OtherMouseDown;
        // SAFETY: the block returns the event it was given or null, as the
        // API requires; the monitor is removed when the alert ends.
        unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &block) }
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
/// unless the app has quit.
fn report_when_idle(shared: Weak<Shared>, event: Event) {
    if let Some(shared) = shared.upgrade() {
        shared.state.borrow_mut().alert_reports += 1;
    }
    let event = std::cell::RefCell::new(Some(event));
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
        if let (Some(event), false) = (event, quit) {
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
    if let Some(monitor) = &up.monitor {
        // SAFETY: the monitor `addLocalMonitorForEventsMatchingMask:`
        // returned, removed once.
        unsafe { NSEvent::removeMonitor(monitor) };
    }
    up.window.orderOut(None);
}
