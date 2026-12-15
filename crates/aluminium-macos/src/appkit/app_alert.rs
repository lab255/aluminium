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
//! ending a modal session. App-modality is ours to enforce. A local event
//! monitor drops, while the alert is up, mouse presses and keys aimed at
//! the app's own windows and their sheets (with a beep), and a press there
//! brings the alert back to the front; scrolling, gestures and pointer moves
//! there are dropped silently, and a surface's hover is reported once the
//! alert is gone, if it changed. What reaches a control without an event is refused
//! where it arrives ([`Shared::refuse_under_app_alert`]), the control put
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
//! app-modal `ShowAlert` runs; nothing else is presented while one is up.
//! The test driver answers one through the same armed answers as any
//! alert, and can hold one up.

use std::collections::HashMap;
use std::ptr::NonNull;
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{AlertButton, AlertStyle, ButtonRole, Event, Prop, WidgetId};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSApplication, NSApplicationActivationPolicy, NSButton,
    NSEvent, NSEventMask, NSEventType, NSModalPanelWindowLevel, NSModalResponse,
    NSModalResponseAbort, NSWindow, NSWindowButton,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSRunLoop, NSRunLoopCommonModes, NSTimer};

use super::app::Shared;
use super::dialog::{answer_dialog, DialogHost};
use super::widget::NativeWidget;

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
    _monitor: Option<EventMonitor>,
    /// The buttons of the alert sheets under it, disabled meanwhile.
    sheet_buttons: Vec<Retained<NSButton>>,
    /// The windows' title-bar buttons, disabled meanwhile, and whether each
    /// was enabled.
    title_buttons: Vec<(Retained<NSButton>, bool)>,
    /// The values of the controls a refused action changes, as they were
    /// after the last batch.
    values: HashMap<WidgetId, f64>,
    /// The same for the text of the text inputs.
    texts: HashMap<WidgetId, String>,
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
        let sheet_buttons: Vec<_> = st
            .sheets_up
            .values()
            .flat_map(|up| up.buttons.iter())
            .filter(|button| button.isEnabled())
            .cloned()
            .collect();
        st.app_alert = Some(AppAlertUp {
            id,
            window,
            _alert: alert,
            _target: target,
            order,
            title: title.to_string(),
            answer,
            _monitor: monitor,
            sheet_buttons: sheet_buttons.clone(),
            title_buttons: Vec::new(),
            values: HashMap::new(),
            texts: HashMap::new(),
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

    /// Whether an action from one of the app's windows must be refused,
    /// because an app alert is up (it beeps then). Actions of the batch
    /// being applied are not the user's.
    pub(super) fn refuse_under_app_alert(&self) -> bool {
        let refused = {
            let st = self.state.borrow();
            st.app_alert.is_some() && !st.applying
        };
        if refused {
            objc2_app_kit::NSBeep();
        }
        refused
    }

    /// After a batch under an app alert: what a refused action restores.
    pub(super) fn remember_control_values(&self) {
        let mut st = self.state.borrow_mut();
        let st = &mut *st;
        if let Some(up) = &mut st.app_alert {
            up.values = st
                .widgets
                .iter()
                .filter_map(|(&id, entry)| Some((id, control_value(&entry.widget)?)))
                .collect();
            up.texts = st
                .widgets
                .iter()
                .filter_map(|(&id, entry)| Some((id, super::text::native_text(&entry.widget)?)))
                .collect();
        }
    }

    /// Put the text input `object`, whose edit was refused, back.
    pub(super) fn restore_text(&self, object: &AnyObject) {
        let mut st = self.state.borrow_mut();
        let st = &mut *st;
        let id = st.widget_by_ptr.get(&(object as *const AnyObject as usize));
        let Some(id) = id else { return };
        let text = st.app_alert.as_ref().and_then(|up| up.texts.get(id));
        if let (Some(text), Some(entry)) = (text, st.widgets.get_mut(id)) {
            super::text::apply_prop(entry, Prop::Text(text.clone()));
        }
    }

    /// Put the control `sender`, whose action was refused, back.
    pub(super) fn restore_control_value(&self, sender: &AnyObject) {
        let st = self.state.borrow();
        let id = st.widget_by_ptr.get(&(sender as *const AnyObject as usize));
        let found = id.and_then(|id| {
            let value = *st.app_alert.as_ref()?.values.get(id)?;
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

    /// Whether `window` is one of the app's, or a sheet or child window of
    /// one.
    fn is_of_our_window(&self, mut window: Option<Retained<NSWindow>>) -> bool {
        while let Some(w) = window {
            let ptr = Retained::as_ptr(&w) as usize;
            if self.state.borrow().window_by_ptr.contains_key(&ptr) {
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

    /// After an app alert: the hover changes it kept from the surfaces.
    /// Another alert may be up already; then they wait for that one.
    fn report_hovers(&self) {
        let surfaces: Vec<_> = {
            let st = self.state.borrow();
            let surfaces = st.widgets.values().filter_map(|entry| match &entry.widget {
                NativeWidget::Surface(view) => Some(view.clone()),
                _ => None,
            });
            surfaces.collect()
        };
        for surface in surfaces {
            surface.report_hover();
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
            shared.report_hovers();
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
    up.window.orderOut(None);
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
