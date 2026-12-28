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
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::{ptr_key, run_application, NativeWidget, Pending, Shared, WidgetEntry, RUNNING};
use aluminium_core::inspect::{
    missing_hook, BackendTestDriver, DriverResult, NativeAction, WidgetSnapshot, WindowSnapshot,
};
use aluminium_core::{
    AluError, App, NativeParent, Rect, TextMeasurer, UiCore, WidgetId, WidgetKind, WindowId,
};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, DefinedClass, MainThreadMarker};
use objc2_core_foundation::CGRect;
use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSRunLoop, NSString};
use objc2_ui_kit::{
    NSObjectUIAccessibility, UIControl, UIControlEvents, UIResponder, UISceneActivationState,
    UIScrollView, UITextField, UIView, UIWindowScene,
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
            (NativeAction::Focus, Target::Field(field) | Target::Number { field, .. }) => {
                enabled(&field)?;
                focus(&field)
            }
            (NativeAction::Focus, Target::TextArea(area)) => focus(&area),
            (NativeAction::Hover(_), _) => Err(missing_hook("hover")),
            _ => refuse(),
        }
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
    fn view(&self, id: WidgetId) -> Option<Retained<UIView>> {
        self.with(id, |w| Retained::from(w.native.view()))
    }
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

/// Hidden itself, or in a view that is.
fn is_hidden(view: &UIView) -> bool {
    let mut up: Option<Retained<UIView>> = Some(Retained::from(view));
    while let Some(view) = up {
        if view.isHidden() {
            return true;
        }
        up = view.superview();
    }
    false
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
            NativeWidget::Scroll(_) | NativeWidget::Image(_) | NativeWidget::Divider(_) => {}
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
        RUNNING.set(None);
    }
}
