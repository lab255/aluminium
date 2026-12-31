//! [`IosTestDriver`]: drives the UIKit backend inside a test app.
//!
//! `UIApplicationMain` owns the main thread and never returns, so a test
//! cannot start an app and go on, as it can on the desktop. [`run_tests`]
//! turns this around: it starts the application, and calls the tests on the
//! main run loop once a scene is there. They start their own apps with the
//! driver and turn the run loop themselves ([`IosTestDriver::pump`]).
//!
//! What differs from an app a user runs:
//!
//! * A window has the size the app asks for, not the scene's, and neither the
//!   safe area nor the keyboard makes its content smaller, so its frames can
//!   be compared with the headless reference's. Those rules are covered by
//!   the UI test of `examples/ipad-rs`.
//! * An action goes to the control as its own event does (`sendActions` for
//!   the control event a touch ends in, `insertText:` for typing), not as a
//!   touch: UIKit has no public way to make one inside the process.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::dialog::{height_of, Shown};
use super::input::is_hidden;
use super::prompt::PromptView;
use super::{ptr_key, run_application, NativeWidget, Pending, Shared, WidgetEntry, RUNNING};
use aluminium_core::inspect::{
    missing_hook, BackendTestDriver, DriverResult, NativeAction, WidgetSnapshot, WindowSnapshot,
};
use aluminium_core::{
    AluError, App, NativeParent, Rect, TextMeasurer, UiCore, WidgetId, WidgetKind, WindowId,
};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{msg_send, sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_core_foundation::{CGPoint, CGRect};
use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSRunLoop, NSString};
use objc2_ui_kit::{
    NSObjectUIAccessibility, NSObjectUIAccessibilityAction, UIControl, UIControlEvents,
    UIGraphicsImageRenderer, UIGraphicsImageRendererContext, UIGraphicsImageRendererFormat,
    UIGraphicsImageRendererFormatRange, UILabel, UIResponder, UISceneActivationState, UIScrollView,
    UITextField, UIView, UIWindowScene,
};

thread_local! {
    /// The scene the tests' apps open their windows in.
    static SCENE: RefCell<Option<Retained<UIWindowScene>>> = const { RefCell::new(None) };
}

/// How long the scene gets to come to the foreground.
const FOREGROUND: Duration = Duration::from_secs(20);

/// The longest single turn of the run loop.
const SLICE: Duration = Duration::from_millis(10);

/// Quiet turns after which nothing more is expected.
const QUIET_SLICES: u32 = 2;

/// Run `tests` in this process's iOS application, on the main thread, once its
/// scene has connected. Never returns: `tests` ends the process, with
/// `std::process::exit`, when it is done.
///
/// # Panics
///
/// Panics when called off the main thread, or if `tests` returns.
pub fn run_tests(tests: impl FnOnce() + 'static) -> ! {
    let mtm = MainThreadMarker::new().expect("run_tests must be called on the main thread");
    run_application(Pending::Tests(Box::new(tests)), mtm)
}

/// Run `tests` from the run loop, after the scene has finished connecting.
pub(super) fn schedule(tests: Box<dyn FnOnce()>, scene: &UIWindowScene) {
    SCENE.set(Some(Retained::from(scene)));
    let tests = RefCell::new(Some(tests));
    let block = RcBlock::new(move || {
        if let Some(tests) = tests.take() {
            tests();
            panic!("the tests returned instead of ending the process");
        }
    });
    // SAFETY: the block is made, run and released on the main thread, whose
    // run loop this is.
    unsafe { NSRunLoop::mainRunLoop().performBlock(&block) };
}

/// A page's `alert`, `confirm` or `prompt`, read from what is on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageDialogSnapshot {
    /// Who asks.
    pub title: String,
    /// What it says.
    pub message: String,
    /// The text of a `prompt`'s field, and whether it can be edited.
    pub field: Option<(String, bool)>,
    /// The titles of the buttons, in the order they were added.
    pub buttons: Vec<String>,
}

/// What reaches a `prompt`, for [`IosTestDriver::send_to_prompt`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptInput<'a> {
    /// Text typed over what the field has.
    Text(&'a str),
    /// Return in the field, from the on-screen keyboard.
    Return,
    /// Return on a hardware keyboard.
    ReturnKey,
    /// Escape on a hardware keyboard.
    EscapeKey,
    /// A touch on the button with this title.
    Button(&'a str),
    /// VoiceOver's gesture to leave.
    Leave,
}

/// Where the parts of a page's dialog are, in points on the screen: what a
/// failed check of a `prompt` that scrolls and makes room for the keyboard has
/// to say. Where they are going, not where an animation has them.
#[derive(Clone, Debug, PartialEq)]
pub struct PageDialogPlaces {
    /// It is still arriving.
    pub arriving: bool,
    /// Where it says who asks.
    pub origin: Option<Rect>,
    /// [`IosTestDriver::page_dialog_origin_in_sight`].
    pub origin_in_sight: Option<bool>,
    /// The field, and whether it has the focus.
    pub field: Option<(Rect, bool)>,
    /// The keyboard; empty before there was one.
    pub keyboard: Rect,
    /// The window below the dialog.
    pub window: Rect,
    /// The offset, the height and the height of the content of every scroll
    /// view in the dialog with more than it shows.
    pub scrolled: Vec<(f32, f32, f32)>,
}

impl std::fmt::Display for PageDialogPlaces {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let span = |place: &Rect| format!("{:.1}..{:.1}", place.y, place.y + place.height);
        let place = |place: Option<&Rect>| place.map_or("none".into(), span);
        f.write_str(if self.arriving { "arriving" } else { "arrived" })?;
        write!(f, ", who asks {}", place(self.origin.as_ref()))?;
        f.write_str(match self.origin_in_sight {
            Some(true) => " in sight",
            _ => " not in sight",
        })?;
        write!(
            f,
            ", field {}",
            place(self.field.as_ref().map(|(at, _)| at))
        )?;
        if self.field.is_some_and(|field| field.1) {
            f.write_str(" with the focus")?;
        }
        write!(f, ", keyboard {}", span(&self.keyboard))?;
        write!(f, ", window {}", span(&self.window))?;
        for (offset, height, content) in &self.scrolled {
            write!(f, ", scrolled {offset:.1}+{height:.1} of {content:.1}")?;
        }
        Ok(())
    }
}

/// Drives an app on the UIKit backend, inside [`run_tests`].
///
/// Dropping it closes the app's windows. One at a time.
pub struct IosTestDriver {
    shared: &'static Rc<Shared>,
}

impl IosTestDriver {
    /// Start `app` with the given text measurer and the reference metrics,
    /// including the fixed UIKit switch size. The headless comparison uses
    /// the same metrics and passes its `HeuristicMeasurer`.
    ///
    /// # Errors
    ///
    /// When not called inside [`run_tests`], when another driver still runs,
    /// or when the scene does not come to the foreground.
    pub fn with_measurer(
        app: App,
        measurer: impl TextMeasurer + 'static,
    ) -> Result<Self, AluError> {
        let error = |what: &str| AluError::Backend(what.into());
        let mtm = MainThreadMarker::new()
            .ok_or_else(|| error("the UIKit test driver must run on the main thread"))?;
        let scene = SCENE
            .with_borrow(Clone::clone)
            .ok_or_else(|| error("the UIKit test driver only runs inside run_tests"))?;
        if RUNNING.get().is_some() {
            return Err(error("another UIKit test driver is still running"));
        }
        let core = UiCore::new(app);
        core.set_measurer(measurer);
        core.set_metrics(crate::ios_metrics::ReferenceMetrics);
        core.set_capabilities(super::capabilities());
        let mut driver = Self {
            shared: Shared::start(core, scene.clone(), true, mtm),
        };
        // An app in the background gets no touches, focus or keyboard.
        let limit = Instant::now() + FOREGROUND;
        while scene.activationState() != UISceneActivationState::ForegroundActive {
            if Instant::now() > limit {
                return Err(error("the scene did not come to the foreground"));
            }
            driver.turn(SLICE);
        }
        Ok(driver)
    }

    /// Supply the system style through the same override UIKit applies to a window.
    pub fn simulate_system_appearance(&mut self, appearance: Option<aluminium_core::Appearance>) {
        self.shared.system_appearance.set(appearance);
        let system = aluminium_core::WindowAppearance::System;
        let windows: Vec<_> = self
            .shared
            .windows
            .borrow()
            .iter()
            .filter(|(_, entry)| entry.appearance.get() == system)
            .map(|(&id, _)| WindowId(id))
            .collect();
        for id in windows {
            self.shared.set_appearance(id, system);
        }
    }

    /// Stand in for an accessibility preference change.
    pub fn simulate_environment(&mut self, environment: aluminium_core::Environment) {
        self.shared
            .dispatch(aluminium_core::Event::EnvironmentChanged(environment));
    }

    /// The core this driver feeds.
    pub fn core(&self) -> &UiCore {
        &self.shared.core
    }

    /// Every live widget id, in ascending order.
    pub fn widget_ids(&self) -> Vec<WidgetId> {
        let mut ids: Vec<_> = self.shared.widgets.borrow().keys().copied().collect();
        ids.sort_unstable();
        ids.into_iter().map(WidgetId).collect()
    }

    /// The scale last reported for a window (1.0 until one is).
    pub fn window_scale(&self, window: WindowId) -> f32 {
        let windows = self.shared.windows.borrow();
        windows
            .get(&window.0)
            .map_or(1.0, |w| w.controller.ivars().scale.get() as f32)
    }

    /// Every widget that is in a window, with the widget, or the window, whose
    /// view holds its view: read from the view hierarchy, not from what the
    /// core asked for.
    pub fn native_parents(&self) -> Vec<(WidgetId, NativeParent)> {
        let widgets = self.shared.widgets.borrow();
        let windows = self.shared.windows.borrow();
        let mut owners: HashMap<usize, NativeParent> = HashMap::new();
        for (id, w) in widgets.iter() {
            let id = WidgetId(*id);
            let parent = match w.native {
                NativeWidget::Scroll(_) => NativeParent::ScrollContent(id),
                _ => NativeParent::SurfaceContent(id),
            };
            owners.insert(ptr_key(w.native.view()), parent);
        }
        for (id, w) in windows.iter() {
            owners.insert(ptr_key(&w.content), NativeParent::Window(WindowId(*id)));
        }
        let owner = |view: &UIView| {
            let mut up = view.superview();
            while let Some(ancestor) = up {
                if let Some(parent) = owners.get(&ptr_key(&ancestor)) {
                    return Some(*parent);
                }
                up = ancestor.superview();
            }
            None
        };
        widgets
            .iter()
            .filter_map(|(id, w)| Some((WidgetId(*id), owner(w.native.view())?)))
            .collect()
    }

    /// Where `id` is in its window's content, scrolling counted.
    pub fn window_frame(&self, id: WidgetId) -> Option<Rect> {
        let view = self.view(id)?;
        let window = view.window()?;
        let windows = self.shared.windows.borrow();
        let entry = windows
            .values()
            .find(|w| std::ptr::eq(&*w.window, &*window))?;
        Some(rect(
            view.convertRect_toView(view.bounds(), Some(&entry.content)),
        ))
    }

    /// Whether any of `id` is within every scroll view around it.
    pub fn scrolled_into_view(&self, id: WidgetId) -> Option<bool> {
        let view = self.view(id)?;
        let mut up = view.superview();
        while let Some(ancestor) = up {
            if ancestor.downcast_ref::<UIScrollView>().is_some() {
                let frame = view.convertRect_toView(view.bounds(), Some(&ancestor));
                if !overlap(frame, ancestor.bounds()) {
                    return Some(false);
                }
            }
            up = ancestor.superview();
        }
        Some(true)
    }

    /// How opaque the view is drawn (`UIView.alpha`).
    pub fn opacity(&self, id: WidgetId) -> Option<f32> {
        Some(self.view(id)?.alpha() as f32)
    }

    /// Whether a progress bar shows its spinner.
    pub fn indeterminate(&self, id: WidgetId) -> Option<bool> {
        self.with(id, |w| match &w.native {
            NativeWidget::ProgressBar { spinner, .. } => Some(spinner.isAnimating()),
            _ => None,
        })?
    }

    /// The title of the window receiving hardware keys, if any.
    pub fn key_window_title(&self) -> Option<String> {
        self.shared
            .windows
            .borrow()
            .values()
            .find(|w| w.window.isKeyWindow())
            .and_then(|w| w.controller.title())
            .map(|title| title.to_string())
    }

    /// Press a hardware key: the window's keyboard dispatcher has it first,
    /// and what that gives back to UIKit is typed, as UIKit does.
    ///
    /// # Errors
    ///
    /// When `window` is not the one with the keyboard, before anything hears
    /// of the key; when UIKit does something with the key that this does not,
    /// and the text would not show what the user's does; or when what has the
    /// keyboard is nothing of ours (a page, its dialog). It says who has it.
    pub fn key_press(
        &mut self,
        window: WindowId,
        key: aluminium_core::Key,
        modifiers: aluminium_core::Modifiers,
    ) -> DriverResult {
        // UIKit gives the keys to the key window alone.
        self.shared.has_keyboard(window)?;
        if self.shared.key_press(window, key, modifiers) {
            return Ok(());
        }
        self.type_key(window, key, modifiers)
    }

    /// What UIKit does with a key in the text control of `window` that is the
    /// first responder; in no other of ours does it do anything the driver
    /// knows of.
    fn type_key(
        &self,
        window: WindowId,
        key: aluminium_core::Key,
        modifiers: aluminium_core::Modifiers,
    ) -> DriverResult {
        use aluminium_core::Key;
        let Some((kind, view)) = self.shared.typed_into(window)? else {
            return Ok(());
        };
        let command = modifiers.has_control_or_meta();
        if (key, modifiers) == (Key::Character('a'), aluminium_core::Modifiers::PRIMARY) {
            // SAFETY: a text field and a text view are responders, and this
            // is their standard edit action.
            let _: () = unsafe { msg_send![&*view, selectAll: None::<&AnyObject>] };
            return Ok(());
        }
        let text = match key {
            Key::Character(c) if modifiers.is_empty() => c.to_string(),
            Key::Character(c) if modifiers == aluminium_core::Modifiers::SHIFT => {
                c.to_uppercase().to_string()
            }
            Key::Space if !command => " ".into(),
            Key::Tab if modifiers.is_empty() => "\t".into(),
            Key::Enter if kind == WidgetKind::TextArea && !command => "\n".into(),
            Key::Backspace if modifiers.is_empty() => String::new(),
            // Return in a field ends the editing, which the dispatcher
            // reported; the others are no text.
            Key::Enter | Key::Escape | Key::Tab | Key::F(_) => return Ok(()),
            _ => {
                return Err(format!(
                    "this driver cannot press {modifiers:?}+{key:?} here"
                ))
            }
        };
        // SAFETY: a text field and a text view implement `UIKeyInput`.
        unsafe {
            if text.is_empty() {
                let _: () = msg_send![&*view, deleteBackward];
            } else {
                let _: () = msg_send![&*view, insertText: &*NSString::from_str(&text)];
            }
        }
        Ok(())
    }

    /// Hold a translated key in the key window and let the native
    /// repeat timer run until release.
    pub fn hold_key(&mut self, key: aluminium_core::Key, duration: Duration) {
        use objc2_ui_kit::UIKeyboardHIDUsage;
        let Some(window) = self
            .shared
            .windows
            .borrow()
            .iter()
            .find_map(|(&id, w)| w.window.isKeyWindow().then_some(WindowId(id)))
        else {
            return;
        };
        let mods = aluminium_core::Modifiers::NONE;
        let code = UIKeyboardHIDUsage(0); // No physical key in the driver.
        self.shared.begin_repeat(window, code, key, mods);
        let _ = self.key_press(window, key, mods);
        let end = Instant::now() + duration;
        while Instant::now() < end {
            self.turn(SLICE);
        }
        self.shared.end_repeat(code);
    }

    /// Perform `action`, or say why the user could not.
    ///
    /// # Errors
    ///
    /// When there is no such widget, its control does not take the action, or
    /// it is disabled or hidden.
    pub fn try_perform(&mut self, id: WidgetId, action: NativeAction) -> DriverResult {
        let target = self
            .with(id, |w| Target::of(&w.native))
            .ok_or_else(|| format!("no widget {id}"))?;
        let kind = self.with(id, |w| w.kind).ok_or("gone")?;
        let refuse = || Err(format!("a {kind:?} on iOS does not take {action:?}"));
        if self.view(id).is_some_and(|view| is_hidden(&view)) {
            return Err(format!("{id} is hidden"));
        }
        // No widget or window is borrowed from here on: UIKit calls back.
        match (&action, target) {
            (NativeAction::Click, Target::Button(button)) => {
                send(&button, UIControlEvents::TouchUpInside)
            }
            (NativeAction::Toggle | NativeAction::Click, Target::Checkbox(container)) => {
                send(&container, UIControlEvents::TouchUpInside)
            }
            (NativeAction::Toggle | NativeAction::Click, Target::Switch(switch)) => {
                enabled(&switch)?;
                switch.setOn_animated(!switch.isOn(), false);
                send(&switch, UIControlEvents::ValueChanged)
            }
            (NativeAction::SetText(text), Target::Field(field)) => type_into(&field, text),
            (NativeAction::SetText(text), Target::TextArea(area)) => {
                if !area.isEditable() {
                    return Err(format!("{id} cannot be edited"));
                }
                type_into(&area, text)
            }
            (NativeAction::Submit, Target::Field(field)) => {
                enabled(&field)?;
                focus(&field)?;
                // Return: the action, then the end of editing.
                send(&field, UIControlEvents::EditingDidEndOnExit)
            }
            (NativeAction::SetValue(value), Target::Slider(slider)) => {
                enabled(&slider)?;
                slider.setValue(*value as f32);
                send(&slider, UIControlEvents::ValueChanged)
            }
            (NativeAction::SetValue(value), Target::Number { field, .. }) => {
                type_into(&field, &super::format_number(*value))?;
                // Leaving the field commits it.
                field.resignFirstResponder();
                Ok(())
            }
            (NativeAction::Step(up), Target::Number { stepper, .. }) => {
                enabled(&stepper)?;
                let before = stepper.value();
                let step = stepper.stepValue();
                // The stepper clamps, and dims an arrow at its bound.
                stepper.setValue(if *up { before + step } else { before - step });
                if stepper.value() == before {
                    return Ok(());
                }
                send(&stepper, UIControlEvents::ValueChanged)
            }
            (NativeAction::Select(index), Target::Select(button)) => {
                enabled(&button)?;
                let actions = button.menu().map(|menu| menu.children());
                let action = actions
                    .filter(|actions| *index < actions.count())
                    .map(|actions| actions.objectAtIndex(*index))
                    .ok_or_else(|| format!("{id} has no item {index}"))?;
                // SAFETY: the menu is the backend's own, of `UIAction`s,
                // which are menu leaves; the sender is a control.
                unsafe {
                    let sender: &AnyObject = &button;
                    let none: Option<&AnyObject> = None;
                    let _: () = msg_send![&*action, performWithSender: sender, target: none];
                }
                Ok(())
            }
            (NativeAction::Select(index), Target::Radio(rows)) => {
                let row = rows
                    .get(*index)
                    .ok_or_else(|| format!("{id} has no item {index}"))?;
                send(row, UIControlEvents::TouchUpInside)
            }
            (NativeAction::Focus, _) if self.shared.focus(id) => Ok(()),
            (NativeAction::Hover(_), _) => Err(missing_hook("hover")),
            _ => refuse(),
        }
    }

    /// Do `what` as if the app were handling an event all the while: the core
    /// hears of what the user does in it afterwards, in order.
    pub fn while_handling(&mut self, what: impl FnOnce(&mut Self)) {
        let before = self.shared.dispatching.replace(true);
        what(self);
        self.shared.dispatching.set(before);
        self.shared.pump();
    }

    /// Run `script`, an expression, in web view `id`'s page and return its
    /// value as a string, turning the run loop until WebKit answers.
    ///
    /// # Errors
    ///
    /// When `id` is not a web view, the script throws, or `timeout` passes.
    pub fn evaluate_js(
        &mut self,
        id: WidgetId,
        script: &str,
        timeout: Duration,
    ) -> Result<String, String> {
        let view = self
            .web(id, |web| web.view.clone())
            .ok_or_else(|| format!("{id} is not a web view"))?;
        let answer: Rc<RefCell<Option<Result<String, String>>>> = Rc::default();
        let slot = answer.clone();
        aluminium_apple_web::script_result(&view, script, move |result| {
            *slot.borrow_mut() = Some(result);
        });
        self.pump_until(timeout, |_| answer.borrow().is_some());
        let answer = answer.borrow_mut().take();
        answer.unwrap_or_else(|| Err("the script did not finish in time".into()))
    }

    /// Turn the run loop until `done` holds or `timeout` passes; whether it
    /// held.
    pub fn pump_until(&mut self, timeout: Duration, mut done: impl FnMut(&Self) -> bool) -> bool {
        let end = Instant::now() + timeout;
        while !done(self) {
            if Instant::now() >= end {
                return false;
            }
            self.turn(SLICE);
        }
        true
    }

    /// The URL web view `id` shows, as WebKit reports it.
    pub fn web_view_url(&self, id: WidgetId) -> Option<String> {
        // SAFETY: a plain property read on the main thread.
        let url = self.web(id, |web| unsafe { web.view.URL() })??;
        Some(aluminium_apple_web::page_text(&*url.absoluteString()?))
    }

    /// Whether web view `id` is loading a page, as WebKit reports it.
    pub fn web_view_loading(&self, id: WidgetId) -> Option<bool> {
        // SAFETY: a plain property read on the main thread.
        self.web(id, |web| unsafe { web.view.isLoading() })
    }

    /// How many load failures web view `id` has reported.
    pub fn web_view_failures_reported(&self, id: WidgetId) -> Option<u32> {
        self.web(id, |web| web.failures_reported())
    }

    /// How many navigations of web view `id`'s page the core refused.
    pub fn web_view_navigations_refused(&self, id: WidgetId) -> Option<u32> {
        self.web(id, |web| web.navigations_refused())
    }

    /// The page's dialog on screen in `window`.
    pub fn page_dialog(&self, window: WindowId) -> Option<PageDialogSnapshot> {
        let dialog = self.shared.page_dialog_up(window)?;
        let shown = dialog.shown()?;
        let text = |s: Option<Retained<NSString>>| s.map(|s| s.to_string()).unwrap_or_default();
        if let Some(prompt) = shown.prompt() {
            // Who asks is on as many lines as there is space for.
            prompt.layoutIfNeeded();
            let field = prompt.field();
            let choices = dialog.choices().into_iter();
            return Some(PageDialogSnapshot {
                title: text(prompt.title_label().text()),
                message: prompt.text().to_owned(),
                field: Some((text(field.text()), field.isEnabled())),
                buttons: choices.map(|(_, title)| title.to_owned()).collect(),
            });
        }
        let Shown::Alert(alert) = shown else {
            return None;
        };
        Some(PageDialogSnapshot {
            title: text(alert.title()),
            message: text(alert.message()),
            field: None,
            buttons: alert.actions().iter().map(|a| text(a.title())).collect(),
        })
    }

    /// Whether the user sees who asks in the dialog in `window`: all of it,
    /// whatever has scrolled and the keyboard covers, and with nothing cut off
    /// to fit the label.
    pub fn page_dialog_origin_in_sight(&self, window: WindowId) -> Option<bool> {
        let label = self.origin_label(window)?;
        Some(is_drawn_whole(&label) && self.in_reach(window, &label, label.bounds(), false)?)
    }

    /// Whether the user sees all of the field of the `prompt` in `window`.
    pub fn page_dialog_field_in_sight(&self, window: WindowId) -> Option<bool> {
        let prompt = self.shared.prompt_in(window)?;
        let field = prompt.field();
        self.in_reach(window, field, field.bounds(), false)
    }

    /// Whether the dialog in `window` has arrived: UIKit has ended its
    /// presentation, and can take it down again.
    pub fn page_dialog_arrived(&self, window: WindowId) -> bool {
        let shown = self.shared.page_dialog_up(window).and_then(|d| d.shown());
        shown.is_some_and(|shown| {
            !shown.is_arriving() && shown.view().is_some_and(|view| view.window().is_some())
        })
    }

    /// Whether the dialog in `window` has arrived and, for a `prompt`, takes an
    /// answer.
    pub fn page_dialog_ready(&self, window: WindowId) -> bool {
        let prompt = self.shared.prompt_in(window);
        self.page_dialog_arrived(window) && prompt.is_none_or(|prompt| prompt.is_ready())
    }

    /// Whether the user sees at least the first line of the message of the
    /// `prompt` in `window`; `None` if it has none.
    pub fn page_dialog_message_in_sight(&self, window: WindowId) -> Option<bool> {
        let prompt = self.shared.prompt_in(window)?;
        let label = prompt.message_label();
        label.text().filter(|text| text.length() > 0)?;
        let mut line = label.bounds();
        // SAFETY: a plain getter.
        line.size.height = unsafe { label.font()?.lineHeight() }.min(line.size.height);
        self.in_reach(window, label, line, false)
    }

    /// Whether the system changes, checks or suggests nothing in the field of
    /// the `prompt` in `window`, and takes it for no password or code.
    pub fn page_dialog_field_is_plain(&self, window: WindowId) -> Option<bool> {
        let prompt = self.shared.prompt_in(window)?;
        let field = prompt.field();
        // As in `set_text_trait`, for the getters.
        type Get = unsafe extern "C-unwind" fn(*const UITextField, Sel) -> isize;
        // SAFETY: getters of UITextInputTraits, which return an NSInteger enum,
        // an object or nil, and a BOOL, of which only the low byte counts.
        let get = |getter: Sel| unsafe {
            let send: Get = std::mem::transmute(objc2::ffi::objc_msgSend as *const ());
            send(field, getter)
        };
        // "No" is the same number in each.
        let off = [
            sel!(autocorrectionType),
            sel!(spellCheckingType),
            sel!(smartQuotesType),
            sel!(smartDashesType),
            sel!(smartInsertDeleteType),
            sel!(inlinePredictionType),
        ];
        Some(
            off.into_iter().all(|getter| get(getter) == 1)
                && get(sel!(textContentType)) == 0
                && get(sel!(isSecureTextEntry)) & 0xff == 0,
        )
    }

    /// Where the parts of the dialog in `window` are now.
    pub fn page_dialog_places(&self, window: WindowId) -> Option<PageDialogPlaces> {
        let shown = self.shared.page_dialog_up(window)?.shown()?;
        // To no window: to screen coordinates.
        let on_screen = |view: &UIView, place: CGRect| {
            let native = view.window()?;
            let place = view.convertRect_toView(place, Some(&native));
            Some(rect(native.convertRect_toWindow(place, None)))
        };
        let field = shown.prompt().map(PromptView::field);
        let (native, keyboard) = {
            let windows = self.shared.windows.borrow();
            let entry = windows.get(&window.0)?;
            let keyboard = entry.controller.ivars().keyboard.get();
            (entry.window.clone(), keyboard)
        };
        let mut scrolled = Vec::new();
        let mut views: Vec<Retained<UIView>> = shown.view().into_iter().collect();
        while let Some(view) = views.pop() {
            if let Some(scroll) = view.downcast_ref::<UIScrollView>() {
                let (height, content) = (scroll.bounds().size.height, scroll.contentSize().height);
                if content > height {
                    let offset = scroll.contentOffset().y;
                    scrolled.push((offset as f32, height as f32, content as f32));
                }
            }
            views.extend(view.subviews());
        }
        Some(PageDialogPlaces {
            arriving: !self.page_dialog_arrived(window),
            origin: self
                .origin_label(window)
                .and_then(|label| on_screen(&label, label.bounds())),
            origin_in_sight: self.page_dialog_origin_in_sight(window),
            field: field.and_then(|f| Some((on_screen(f, f.bounds())?, f.isFirstResponder()))),
            keyboard: rect(keyboard),
            window: rect(native.frame()),
            scrolled,
        })
    }

    /// The titles of the buttons of the dialog in `window`, and where they are
    /// on the screen; of UIKit's own, where the titles are.
    pub fn page_dialog_buttons(&self, window: WindowId) -> Option<Vec<(String, Rect)>> {
        let dialog = self.shared.page_dialog_up(window)?;
        let shown = dialog.shown()?;
        let place = |(choice, title): (_, &str)| {
            let view: Retained<UIView> = match shown.prompt() {
                Some(prompt) => Retained::from(&***prompt.button(choice)?),
                None => Retained::into_super(label_with(&*shown.view()?, title)?),
            };
            let place = view.convertRect_toView(view.bounds(), Some(&*view.window()?));
            Some((
                title.to_owned(),
                rect(view.window()?.convertRect_toWindow(place, None)),
            ))
        };
        dialog.choices().into_iter().map(place).collect()
    }

    /// Whether the user can press every button of the dialog in `window`:
    /// none is under the keyboard or off the window, unless it scrolls into
    /// sight.
    pub fn page_dialog_buttons_in_reach(&self, window: WindowId) -> Option<bool> {
        let dialog = self.shared.page_dialog_up(window)?;
        let shown = dialog.shown()?;
        for (choice, title) in dialog.choices() {
            let button: Retained<UIView> = match shown.prompt() {
                Some(prompt) => Retained::from(&***prompt.button(choice)?),
                None => Retained::into_super(label_with(&*shown.view()?, title)?),
            };
            if !self.in_reach(window, &button, button.bounds(), true)? {
                return Some(false);
            }
        }
        Some(true)
    }

    /// Whether `place` in `view` is on the screen, with nothing cut off above
    /// or below, and not under the keyboard; with `scrolls`, whether scrolling
    /// can bring it there.
    fn in_reach(
        &self,
        window: WindowId,
        view: &UIView,
        mut place: CGRect,
        scrolls: bool,
    ) -> Option<bool> {
        // Half a point for rounding.
        let within = |inner: CGRect, top: f64, height: f64| {
            inner.origin.y >= top - 0.5 && inner.origin.y + inner.size.height <= top + height + 0.5
        };
        let mut at: Retained<UIView> = Retained::from(view);
        loop {
            if at.isHidden() || at.alpha() == 0.0 {
                return Some(false);
            }
            let has = at.bounds();
            if let Some(scroll) = at.downcast_ref::<UIScrollView>().filter(|_| scrolls) {
                if !within(place, 0.0, scroll.contentSize().height) {
                    return Some(false);
                }
                // As far up as it has to go.
                place.origin.y = has.origin.y;
            }
            let up = at.superview();
            if (at.clipsToBounds() || up.is_none()) && !within(place, has.origin.y, has.size.height)
            {
                return Some(false);
            }
            let Some(up) = up else { break };
            place = at.convertRect_toView(place, Some(&up));
            at = up;
        }
        let controller = self
            .shared
            .windows
            .borrow()
            .get(&window.0)?
            .controller
            .clone();
        let keyboard = controller.ivars().keyboard.get();
        // To no window: to screen coordinates.
        let on_screen = view.window()?.convertRect_toWindow(place, None);
        Some(
            keyboard.size.height == 0.0
                || on_screen.origin.y + on_screen.size.height <= keyboard.origin.y + 0.5,
        )
    }

    /// What the screen shows, as a PNG, where the dialog in `window` says who
    /// asks.
    pub fn page_dialog_origin_picture(&self, window: WindowId) -> Option<Vec<u8>> {
        let label = self.origin_label(window)?;
        let native = label.window()?;
        let place = label.convertRect_toView(label.bounds(), Some(&native));
        let (mut all, corner) = (native.bounds(), place.origin);
        all.origin = CGPoint::new(-corner.x, -corner.y);
        let format = UIGraphicsImageRendererFormat::preferredFormat();
        format.setPreferredRange(UIGraphicsImageRendererFormatRange::Standard);
        let renderer = UIGraphicsImageRenderer::initWithSize_format(
            UIGraphicsImageRenderer::alloc(),
            place.size,
            &format,
        );
        let draw = RcBlock::new(move |_: NonNull<UIGraphicsImageRendererContext>| {
            native.drawViewHierarchyInRect_afterScreenUpdates(all, true);
        });
        // SAFETY: the block runs before the call returns, on this thread.
        Some(unsafe { renderer.PNGDataWithActions(RcBlock::as_ptr(&draw)) }.to_vec())
    }

    /// The title of the dialog in `window`, which is who asks.
    fn origin_label(&self, window: WindowId) -> Option<Retained<UILabel>> {
        match self.shared.page_dialog_up(window)?.shown()? {
            Shown::Prompt(prompt) => Some(Retained::from(prompt.title_label())),
            Shown::Alert(alert) => label_with(&*alert.viewIfLoaded()?, &alert.title()?.to_string()),
        }
    }

    /// The top of the on-screen keyboard in screen coordinates, while it is
    /// up.
    pub fn keyboard_top(&self, window: WindowId) -> Option<f32> {
        let windows = self.shared.windows.borrow();
        let entry = windows.get(&window.0)?;
        let keyboard = entry.controller.ivars().keyboard.get();
        let screen = entry.window.windowScene()?.screen().bounds();
        let up = keyboard.size.height > 0.0 && keyboard.origin.y < screen.size.height;
        up.then_some(keyboard.origin.y as f32)
    }

    /// Put the top of `window` at `y` on the screen, such as to have the
    /// keyboard cover the lower part. Its size stays.
    pub fn move_window(&mut self, window: WindowId, y: f32) {
        let native = self.shared.windows.borrow()[&window.0].window.clone();
        let mut frame = native.frame();
        frame.origin.y = y.into();
        native.setFrame(frame);
    }

    /// Whether a page has the focus of the key window.
    pub fn page_has_focus(&self) -> bool {
        self.shared.focus_in_a_page().is_some()
    }

    /// Whether UIKit presents anything over `window`.
    pub fn is_covered(&self, window: WindowId) -> bool {
        self.shared.is_covered(window)
    }

    /// Press the button titled `button` of the page's dialog in `window`,
    /// after typing `text` in its field, if given. UIKit has no public way to
    /// press one of its own dialogs': the driver takes such a dialog down and
    /// calls what the button does.
    ///
    /// # Errors
    ///
    /// When there is no dialog, no such button, or no field to type in.
    pub fn answer_page_dialog(
        &mut self,
        window: WindowId,
        button: &str,
        text: Option<&str>,
    ) -> DriverResult {
        let dialog = self.shared.page_dialog_up(window).ok_or("no dialog")?;
        let shown = dialog.shown().ok_or("no dialog")?;
        // Nothing counts before.
        self.pump_until(Duration::from_secs(5), |d| d.page_dialog_ready(window));
        let choice = dialog
            .choices()
            .into_iter()
            .find_map(|(choice, title)| (title == button).then_some(choice))
            .ok_or_else(|| format!("no button {button:?}"))?;
        let prompt = shown.prompt();
        if let Some(text) = text {
            type_into(prompt.ok_or("no field")?.field(), text)?;
        }
        if let Some(prompt) = prompt {
            let button = prompt.button(choice).ok_or("no button")?;
            button.sendActionsForControlEvents(UIControlEvents::TouchUpInside);
            return Ok(());
        }
        let Shown::Alert(alert) = &shown else {
            return Err("no alert".into());
        };
        let presenter = alert.presentingViewController().ok_or("not presented")?;
        presenter.dismissViewControllerAnimated_completion(false, None);
        self.shared.choose(&dialog, choice);
        Ok(())
    }

    /// Give the `prompt` in `window` some input at once, whether it takes any
    /// yet or not ([`IosTestDriver::page_dialog_ready`]). A key does what UIKit
    /// does with the dialog's key commands, which it finds from what has the
    /// focus.
    ///
    /// # Errors
    ///
    /// When there is no `prompt`, no such button, or the focus is not where a
    /// key would find the dialog.
    pub fn send_to_prompt(&mut self, window: WindowId, input: PromptInput<'_>) -> DriverResult {
        let dialog = self.shared.page_dialog_up(window).ok_or("no dialog")?;
        let prompt = self.shared.prompt_in(window).ok_or("not a prompt")?;
        let field = prompt.field();
        let key = match input {
            PromptInput::Text(text) => return type_into(field, text),
            PromptInput::Return => {
                let delegate = field.delegate().ok_or("no delegate")?;
                // SAFETY: the delegate is the dialog, which has the method.
                let _: bool = unsafe { msg_send![&*delegate, textFieldShouldReturn: field] };
                return Ok(());
            }
            PromptInput::Button(title) => {
                let mut choices = dialog.choices().into_iter();
                let choice = choices.find_map(|(choice, t)| (t == title).then_some(choice));
                let button = choice.and_then(|choice| prompt.button(choice));
                let button = button.ok_or_else(|| format!("no button {title:?}"))?;
                button.sendActionsForControlEvents(UIControlEvents::TouchUpInside);
                return Ok(());
            }
            PromptInput::Leave => {
                prompt.accessibilityPerformEscape(prompt.mtm());
                return Ok(());
            }
            PromptInput::ReturnKey => NSString::from_str("\r"),
            // SAFETY: a constant of UIKit's.
            PromptInput::EscapeKey => Retained::from(unsafe { objc2_ui_kit::UIKeyInputEscape }),
        };
        if !prompt.isFirstResponder() && !field.isFirstResponder() {
            return Err("the focus is not in the dialog".into());
        }
        let commands = prompt.keyCommands().ok_or("no commands")?;
        let command = commands
            .iter()
            .find(|command| command.input().as_deref() == Some(&*key))
            .ok_or("no such command")?;
        // SAFETY: a plain getter.
        let action = unsafe { command.action() }.ok_or("no action")?;
        // SAFETY: a method of the controller's that takes the sender.
        let _: () = unsafe {
            msg_send![&*prompt, performSelectorOnMainThread: action,
                withObject: &*command, waitUntilDone: true]
        };
        Ok(())
    }

    /// The messages web view `id`'s page received from the app
    /// (`PostWebMessage`), in order.
    pub fn page_messages(&self, id: WidgetId) -> Option<Vec<String>> {
        self.web(id, |web| web.received().to_vec())
    }

    fn web<T>(&self, id: WidgetId, read: impl FnOnce(&super::web_view::WebView) -> T) -> Option<T> {
        self.with(id, |w| match &w.native {
            NativeWidget::WebView(web) => Some(read(web)),
            _ => None,
        })?
    }

    /// Turn the run loop once, for at most `max`; whether the core was given
    /// an event.
    fn turn(&mut self, max: Duration) -> bool {
        let before = self.shared.dispatches.get();
        let until = NSDate::dateWithTimeIntervalSinceNow(max.as_secs_f64());
        // SAFETY: a valid constant exported by Foundation.
        let mode = unsafe { NSDefaultRunLoopMode };
        NSRunLoop::mainRunLoop().runMode_beforeDate(mode, &until);
        self.shared.dispatches.get() != before
    }

    fn with<T>(&self, id: WidgetId, read: impl FnOnce(&WidgetEntry) -> T) -> Option<T> {
        self.shared.widgets.borrow().get(&id.0).map(read)
    }

    /// The view the core places.
    pub fn view(&self, id: WidgetId) -> Option<Retained<UIView>> {
        self.with(id, |w| Retained::from(w.native.view()))
    }
}

/// Whether `label` has the height for all its text, on as many lines as its
/// width makes of it.
fn is_drawn_whole(label: &UILabel) -> bool {
    let has = label.bounds().size;
    let (Some(text), Some(font)) = (label.text(), label.font()) else {
        return false;
    };
    height_of(&text.to_string(), &font, has.width) <= has.height + 0.5
}

/// The label in `view` with `text`.
fn label_with(view: &UIView, text: &str) -> Option<Retained<UILabel>> {
    if let Some(label) = view.downcast_ref::<UILabel>() {
        if label.text().is_some_and(|t| t.to_string() == text) {
            return Some(Retained::from(label));
        }
    }
    view.subviews().iter().find_map(|v| label_with(&v, text))
}

/// The control a widget's actions go to, retained, so that nothing stays
/// borrowed while it acts.
enum Target {
    Button(Retained<objc2_ui_kit::UIButton>),
    Checkbox(Retained<UIControl>),
    Switch(Retained<objc2_ui_kit::UISwitch>),
    Field(Retained<UITextField>),
    TextArea(Retained<objc2_ui_kit::UITextView>),
    Slider(Retained<objc2_ui_kit::UISlider>),
    Number {
        field: Retained<UITextField>,
        stepper: Retained<objc2_ui_kit::UIStepper>,
    },
    Select(Retained<objc2_ui_kit::UIButton>),
    Radio(Vec<Retained<objc2_ui_kit::UIButton>>),
    None,
}

impl Target {
    fn of(native: &NativeWidget) -> Self {
        match native {
            NativeWidget::Button(button) => Target::Button(button.clone()),
            NativeWidget::Checkbox { container, .. } => Target::Checkbox(container.clone()),
            NativeWidget::Switch { switch_, .. } => Target::Switch(switch_.clone()),
            NativeWidget::TextInput(field) => Target::Field(field.clone()),
            NativeWidget::TextArea(area) => Target::TextArea(area.clone()),
            NativeWidget::Slider(slider) => Target::Slider(slider.clone()),
            NativeWidget::NumberInput { field, stepper, .. } => Target::Number {
                field: field.clone(),
                stepper: stepper.clone(),
            },
            NativeWidget::Select { button, .. } => Target::Select(button.clone()),
            NativeWidget::RadioGroup { rows, .. } => Target::Radio(rows.borrow().clone()),
            NativeWidget::Label(_)
            | NativeWidget::Scroll(_)
            | NativeWidget::Image(_)
            | NativeWidget::ProgressBar { .. }
            | NativeWidget::Divider(_)
            | NativeWidget::WebView(_)
            | NativeWidget::Placeholder(_) => Target::None,
        }
    }
}

/// A disabled control ignores the user.
fn enabled(control: &UIControl) -> DriverResult {
    if control.isEnabled() {
        Ok(())
    } else {
        Err("the control is disabled".into())
    }
}

/// What the end of a touch sends: `event`, to the control's targets.
fn send(control: &UIControl, event: UIControlEvents) -> DriverResult {
    enabled(control)?;
    control.sendActionsForControlEvents(event);
    Ok(())
}

fn focus(view: &UIResponder) -> DriverResult {
    if view.isFirstResponder() || view.becomeFirstResponder() {
        Ok(())
    } else {
        Err("the control does not take the focus".into())
    }
}

/// Replace the text of a text field or view as the keyboard does: focus it,
/// select everything, and insert (or delete).
fn type_into(view: &UIResponder, text: &str) -> DriverResult {
    if let Some(control) = view.downcast_ref::<UIControl>() {
        enabled(control)?;
    }
    focus(view)?;
    // SAFETY: a text field and a text view implement `selectAll:`, and the
    // methods of `UIKeyInput`.
    unsafe {
        let none: Option<&AnyObject> = None;
        let _: () = msg_send![view, selectAll: none];
        if text.is_empty() {
            let _: () = msg_send![view, deleteBackward];
        } else {
            let _: () = msg_send![view, insertText: &*NSString::from_str(text)];
        }
    }
    Ok(())
}

fn rect(r: CGRect) -> Rect {
    Rect::new(
        r.origin.x as f32,
        r.origin.y as f32,
        r.size.width as f32,
        r.size.height as f32,
    )
}

fn overlap(a: CGRect, b: CGRect) -> bool {
    let along = |a0: f64, a1: f64, b0: f64, b1: f64| a0 < b0 + b1 && b0 < a0 + a1;
    along(a.origin.x, a.size.width, b.origin.x, b.size.width)
        && along(a.origin.y, a.size.height, b.origin.y, b.size.height)
}

impl BackendTestDriver for IosTestDriver {
    /// Turn the run loop until the core gets no more events, or `max` has
    /// passed.
    fn pump(&mut self, max: Duration) {
        let end = Instant::now() + max;
        let mut quiet = 0;
        while quiet < QUIET_SLICES {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let slice = left.min(SLICE);
            let turned = Instant::now();
            let mut busy = false;
            // One turn ends with the first thing it handles.
            while turned.elapsed() < slice {
                busy |= self.turn(slice.saturating_sub(turned.elapsed()));
            }
            quiet = if busy { 0 } else { quiet + 1 };
        }
    }

    /// `None` for a kind the backend does not implement: the empty view that
    /// keeps its id valid is not the widget. A `Surface` is one, as its view
    /// does hold its children, although nothing of its own is drawn.
    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        let mtm = self.shared.mtm;
        let widgets = self.shared.widgets.borrow();
        let entry = widgets.get(&id.0)?;
        let view = entry.native.view();
        let mut out = WidgetSnapshot::new(entry.kind, rect(view.frame()));
        out.hidden = is_hidden(view);
        out.focused = self.shared.focused.get() == Some(id);
        out.enabled = !entry.input.disabled;
        // The element assistive technology reads: the control itself.
        let mut element: &UIView = view;
        let field_text = |field: &UITextField| field.text().map(|t| t.to_string());
        match &entry.native {
            NativeWidget::Label(label) => {
                out.text = Some(label.text().map(|t| t.to_string()).unwrap_or_default());
            }
            NativeWidget::Button(button) => {
                let title = button.currentTitle();
                out.text = Some(title.map(|t| t.to_string()).unwrap_or_default());
                out.enabled = button.isEnabled();
            }
            NativeWidget::TextInput(field) => {
                out.text = Some(field_text(field).unwrap_or_default());
                out.enabled = field.isEnabled();
                out.focused = field.isFirstResponder();
            }
            NativeWidget::Checkbox {
                container,
                switch_,
                label,
            } => {
                out.text = Some(label.text().map(|t| t.to_string()).unwrap_or_default());
                out.checked = Some(switch_.isOn());
                out.enabled = container.isEnabled() && switch_.isEnabled();
                element = switch_;
            }
            NativeWidget::Slider(slider) => {
                out.value = Some(f64::from(slider.value()));
                out.enabled = slider.isEnabled();
            }
            // A web view's page is the engine's.
            NativeWidget::Scroll(_)
            | NativeWidget::Image(_)
            | NativeWidget::Divider(_)
            | NativeWidget::WebView(_) => {}
            NativeWidget::TextArea(area) => {
                out.text = Some(area.text().to_string());
                out.enabled = area.isEditable();
                out.focused = area.isFirstResponder();
            }
            NativeWidget::ProgressBar { bar, min, max, .. } => {
                // The view keeps a fraction only.
                let (min, max) = (min.get(), max.get());
                out.value = Some(min + f64::from(bar.progress()) * (max - min));
            }
            NativeWidget::Select {
                button, selected, ..
            } => {
                let count = button.menu().map_or(0, |menu| menu.children().count());
                out.selected = (count > 0).then(|| selected.get());
                out.enabled = button.isEnabled();
                element = button;
            }
            NativeWidget::Switch { switch_, .. } => {
                out.checked = Some(switch_.isOn());
                out.enabled = switch_.isEnabled();
                element = switch_;
            }
            NativeWidget::RadioGroup { rows, selected, .. } => {
                let rows = rows.borrow();
                out.selected = (!rows.is_empty()).then(|| selected.get());
                out.enabled = rows.iter().all(|row| row.isEnabled());
            }
            NativeWidget::NumberInput { field, stepper, .. } => {
                out.value = field_text(field).and_then(|text| super::parse_number(&text));
                out.enabled = field.isEnabled() && stepper.isEnabled();
                out.focused = field.isFirstResponder();
                element = field;
            }
            NativeWidget::Placeholder(_) if entry.kind == WidgetKind::Surface => {}
            NativeWidget::Placeholder(_) => return None,
        }
        // A field behind a dialog of the app's has the focus, if not the
        // keyboard.
        let editor = entry.editor();
        out.focused |= self.shared.focused.get() == Some(id)
            && editor.is_some_and(|editor| self.shared.is_set_aside(&editor));
        out.a11y_label = element.accessibilityLabel(mtm).map(|l| l.to_string());
        Some(out)
    }

    /// # Panics
    ///
    /// When the user could not perform it ([`IosTestDriver::try_perform`]).
    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        if let Err(refused) = self.try_perform(id, action) {
            panic!("{refused}");
        }
    }

    fn window_snapshot(&self, window: WindowId) -> Option<WindowSnapshot> {
        let windows = self.shared.windows.borrow();
        let Some(entry) = windows.get(&window.0) else {
            // A closed window reads back as closed.
            let mut closed = WindowSnapshot::new("", 0.0, 0.0);
            closed.open = false;
            return Some(closed);
        };
        let content = entry.content.frame().size;
        let title = entry.controller.title();
        let mut out = WindowSnapshot::new(
            title.map(|t| t.to_string()).unwrap_or_default(),
            content.width as f32,
            content.height as f32,
        );
        out.open = !entry.window.isHidden() && entry.window.windowScene().is_some();
        out.scale = entry.controller.ivars().scale.get() as f32;
        Some(out)
    }

    /// The window gets the size; UIKit then lays it out, and the backend
    /// reports what it got.
    fn resize_window(&mut self, window: WindowId, width: f32, height: f32) -> DriverResult {
        if !self.shared.windows.borrow().contains_key(&window.0) {
            return Err(format!("no window {}", window.0));
        }
        self.shared.set_window_size(window, width, height);
        Ok(())
    }
}

impl Drop for IosTestDriver {
    /// Close the app's windows through the core, which runs their clean-up.
    fn drop(&mut self) {
        let mut open: Vec<u32> = self.shared.windows.borrow().keys().copied().collect();
        open.sort_unstable();
        // Not from a panic inside a batch: the core is borrowed then.
        if !std::thread::panicking() && !self.shared.dispatching.get() {
            for window in open {
                let batch = self.shared.core.take_down_window(WindowId(window));
                self.shared.apply(batch);
            }
        }
        self.shared.stop_sources();
        RUNNING.set(None);
    }
}

impl IosTestDriver {
    /// Set the full provisional string through UIKit's input method.
    pub fn compose_text(&mut self, id: WidgetId, text: &str) -> DriverResult {
        self.mark(id, text, false)
    }

    /// Replace the marked range and end composition.
    pub fn commit_composition(&mut self, id: WidgetId, text: &str) -> DriverResult {
        self.mark(id, text, true)
    }

    /// Clear the marked range, as when an input method cancels conversion.
    pub fn cancel_composition(&mut self, id: WidgetId) -> DriverResult {
        if !self.with(id, WidgetEntry::marked).unwrap_or(false) {
            return Err("no composition".into());
        }
        self.mark(id, "", false)
    }

    fn mark(&self, id: WidgetId, text: &str, finish: bool) -> DriverResult {
        use objc2_foundation::NSRange;
        use objc2_ui_kit::UITextInput;
        fn set(editor: &(impl UITextInput + objc2::Message), text: &str, finish: bool) {
            if editor.markedTextRange().is_none() {
                let range = editor.textRangeFromPosition_toPosition(
                    &editor.beginningOfDocument(),
                    &editor.endOfDocument(),
                );
                editor.setSelectedTextRange(range.as_deref());
            }
            if finish {
                // insertText replaces the marked range in a single edit.
                editor.insertText(&NSString::from_str(text));
            } else {
                editor.setMarkedText_selectedRange(
                    Some(&NSString::from_str(text)),
                    NSRange::new(text.encode_utf16().count(), 0),
                );
            }
        }
        let view = self.view(id).ok_or("missing editor")?;
        if !view.isFirstResponder() {
            return Err("editor is not focused".into());
        }
        if let Some(field) = view.downcast_ref::<UITextField>() {
            set(field, text, finish)
        } else if let Some(area) = view.downcast_ref::<objc2_ui_kit::UITextView>() {
            set(area, text, finish)
        } else {
            return Err("not an editor".into());
        }
        Ok(())
    }
}
