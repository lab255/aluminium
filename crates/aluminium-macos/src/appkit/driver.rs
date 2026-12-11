//! A [`BackendTestDriver`] for AppKit: the real backend, pumped by a test
//! instead of `-[NSApplication run]`.

use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::protocol::{
    Appearance, ButtonStyle, ControlSize, Event, Key, Modifiers, Mutation, Rect, TextMeasurer,
    Truncation, WidgetId, WindowId,
};
use aluminium_core::{AluError, App, UiCore};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, MainThreadMarker, Message};
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication, NSControl,
    NSControlSize, NSControlStateValueOn, NSEventMask, NSLineBreakMode, NSResponder, NSTextView,
    NSView, NSWindow,
};
use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSObjectProtocol, NSRange, NSString};

use super::app::{LaunchOptions, Shared};
use super::keyboard;
use super::widget::{NativeWidget, WidgetEntry};
use crate::measure::MacTextMeasurer;

thread_local! {
    /// `finishLaunching` runs once per process, before the first event is
    /// pumped; `-[NSApplication run]` would otherwise do it.
    static LAUNCHED: Cell<bool> = const { Cell::new(false) };
}

/// Drives the AppKit backend from a test on the main thread.
///
/// It builds the app exactly as [`MacosBackend`](crate::MacosBackend) does
/// (same controller, delegate, menu and widgets) but does not enter
/// `-[NSApplication run]`: [`BackendTestDriver::pump`] runs the event loop in
/// slices instead. Snapshots read the native controls back, and actions go
/// through the controls' own target/action and text-editing paths, so the
/// events they cause take the same route as a user's. An action on a
/// disabled control does nothing, as it would for a user.
///
/// Dropping the driver closes its windows.
///
/// Tests that create a driver must run on the process main thread: use a
/// `harness = false` test target.
pub struct MacosTestDriver {
    shared: Rc<Shared>,
    mtm: MainThreadMarker,
    /// Each composing input's text before its composition began (see
    /// [`MacosTestDriver::compose_text`]).
    compositions: HashMap<WidgetId, String>,
    /// [`MacosTestDriver::simulate_system_appearance`] set the app's
    /// appearance; dropping the driver clears it.
    appearance_simulated: bool,
}

impl MacosTestDriver {
    /// Build `app` with the AppKit text measurer.
    pub fn new(app: App) -> Result<Self, AluError> {
        Self::launch(app, MacTextMeasurer::new(), false, true)
    }

    /// Build `app` with a custom text measurer and the core's
    /// `DefaultMetrics` instead of the ones measured from AppKit controls.
    /// Conformance tests pass the headless backend's `HeuristicMeasurer`,
    /// so the core computes the same frames natively as it does headlessly
    /// and snapshots can be compared field by field.
    pub fn with_measurer(
        app: App,
        measurer: impl TextMeasurer + 'static,
    ) -> Result<Self, AluError> {
        Self::launch(app, measurer, false, false)
    }

    /// Build `app` with window frame autosave on, as
    /// [`MacosBackend`](crate::MacosBackend) runs it. The other
    /// constructors leave it off so window positions saved by one test do
    /// not move the next test's windows. Frames are saved in this
    /// process's user defaults under `aluminium-window-<id>`.
    pub fn with_frame_autosave(app: App) -> Result<Self, AluError> {
        Self::launch(app, MacTextMeasurer::new(), true, true)
    }

    fn launch(
        app: App,
        measurer: impl TextMeasurer + 'static,
        frame_autosave: bool,
        platform_metrics: bool,
    ) -> Result<Self, AluError> {
        let Some(mtm) = MainThreadMarker::new() else {
            return Err(AluError::Backend(
                "the AppKit test driver must run on the main thread".into(),
            ));
        };
        if app.windows.is_empty() {
            return Err(AluError::Setup("App has no windows".into()));
        }
        let options = LaunchOptions {
            frame_autosave,
            platform_metrics,
        };
        let shared = Shared::launch(mtm, UiCore::new(app), measurer, options);
        if !LAUNCHED.replace(true) {
            NSApplication::sharedApplication(mtm).finishLaunching();
        }
        shared.state.borrow_mut().file_dialog_responses = Some(VecDeque::new());
        Ok(Self {
            shared,
            mtm,
            compositions: HashMap::new(),
            appearance_simulated: false,
        })
    }

    /// The core this driver feeds.
    pub fn core(&self) -> &UiCore {
        &self.shared.core
    }

    /// Whether the core has emitted `Quit`.
    pub fn is_quit(&self) -> bool {
        self.shared.state.borrow().quit
    }

    /// Every live widget id, in ascending order.
    pub fn widget_ids(&self) -> Vec<WidgetId> {
        let mut ids: Vec<WidgetId> = self.shared.state.borrow().widgets.keys().copied().collect();
        ids.sort();
        ids
    }

    /// The outermost native view of a widget: the view its `SetFrame` lands
    /// on (for a text area, the enclosing scroll view).
    pub fn view(&self, id: WidgetId) -> Option<Retained<NSView>> {
        let st = self.shared.state.borrow();
        st.widgets.get(&id).map(|entry| entry.view().retain())
    }

    /// The control that receives a widget's input: the text field of a
    /// number input, the text view of a text area, otherwise the outermost
    /// view.
    pub fn input_view(&self, id: WidgetId) -> Option<Retained<NSView>> {
        let st = self.shared.state.borrow();
        st.widgets.get(&id).map(|entry| input_view(entry).retain())
    }

    /// The backing scale last reported for a window with
    /// `WindowScaleChanged` (1.0 until one is).
    pub fn reported_scale(&self, id: WindowId) -> f32 {
        let st = self.shared.state.borrow();
        st.scales.get(&id).copied().unwrap_or(1.0)
    }

    /// Report `scale` for a window with `WindowScaleChanged`, as if its
    /// backing scale had changed to it, and record it as reported. A test
    /// on a display of one scale uses it to stand in for a move to another
    /// display; the next real backing-properties change reports the true
    /// scale again.
    pub fn simulate_scale_report(&mut self, window: WindowId, scale: f32) {
        self.shared.state.borrow_mut().scales.insert(window, scale);
        self.shared
            .dispatch(aluminium_core::Event::WindowScaleChanged { window, scale });
    }

    /// How many control kinds and sizes the AppKit platform metrics have
    /// measured and cached so far; `None` when the driver uses the core's
    /// default metrics ([`MacosTestDriver::with_measurer`]).
    pub fn cached_control_metrics(&self) -> Option<usize> {
        self.shared.metrics.as_ref().map(|m| m.len())
    }

    /// The accessibility tree of every window as AppKit reports it to
    /// assistive apps, in the form of `HeadlessUi::a11y_tree()` so the two
    /// can be compared. See `ax_dump.rs` for how it is read.
    pub fn a11y_tree(&self) -> String {
        self.shared.a11y_tree()
    }

    /// The native window for a window id.
    pub fn window(&self, id: WindowId) -> Option<Retained<NSWindow>> {
        let st = self.shared.state.borrow();
        st.windows.get(&id).map(|entry| entry.window.clone())
    }

    /// Apply a mutation batch directly, as if the core had emitted it.
    ///
    /// For tests of protocol features the builders cannot express yet (a
    /// system colour on a label, say). The core does not know about the
    /// change, so later core batches may overwrite it.
    pub fn apply(&mut self, batch: Vec<Mutation>) {
        self.shared.apply(batch);
    }

    /// Run the event loop for `duration`, whether or not anything happens.
    /// Use it to wait for timers; [`BackendTestDriver::pump`] returns as soon
    /// as the loop is idle.
    pub fn run_for(&mut self, duration: Duration) {
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline {
            self.pump_slice(deadline - Instant::now());
        }
    }

    /// Run the loop for at most `max`, handling every event that arrives.
    /// Returns whether anything happened: an event was handled or the core
    /// received an event.
    fn pump_slice(&mut self, max: Duration) -> bool {
        let app = NSApplication::sharedApplication(self.mtm);
        let before = self.shared.state.borrow().dispatches;
        let mut handled = false;
        let mut wait = max.min(Duration::from_millis(10)).as_secs_f64();
        loop {
            let until = NSDate::dateWithTimeIntervalSinceNow(wait);
            // SAFETY: `NSDefaultRunLoopMode` is an immutable NSString
            // constant exported by Foundation.
            let mode = unsafe { NSDefaultRunLoopMode };
            let Some(event) = app.nextEventMatchingMask_untilDate_inMode_dequeue(
                NSEventMask::Any,
                Some(&until),
                mode,
                true,
            ) else {
                break;
            };
            app.sendEvent(&event);
            handled = true;
            // Drain what is already queued without waiting again.
            wait = 0.0;
        }
        app.updateWindows();
        handled || self.shared.state.borrow().dispatches != before
    }

    /// Make `view` the first responder of its window.
    fn focus(&self, view: &NSView) -> bool {
        let Some(window) = view.window() else {
            return false;
        };
        window.makeFirstResponder(Some(view))
    }

    /// Replace the text of a focused text field or text view as if typed:
    /// select everything in the field editor and insert `text` over it.
    /// Returns `false` when no editor is active.
    fn type_into(&self, view: &NSView, text: &str) -> bool {
        if !self.focus(view) {
            return false;
        }
        let editor: Option<Retained<NSResponder>> =
            if let Some(text_view) = view.downcast_ref::<NSTextView>() {
                Some(text_view.retain().into_super().into_super().into_super())
            } else if let Some(control) = view.downcast_ref::<NSControl>() {
                control
                    .currentEditor()
                    .map(|editor| editor.into_super().into_super())
            } else {
                None
            };
        let Some(editor) = editor else {
            return false;
        };
        let text = NSString::from_str(text);
        // SAFETY: field editors and text views are `NSTextView`s, which
        // implement `selectAll:` and `insertText:`.
        unsafe {
            let _: () = msg_send![&*editor, selectAll: Option::<&AnyObject>::None];
            let _: () = msg_send![&*editor, insertText: &*text];
        }
        true
    }

    /// Press Return in a focused text field: the field editor ends editing
    /// the way it does for a real Return key, firing the field's action and
    /// `controlTextDidEndEditing:`.
    fn press_return(&self, view: &NSView) -> bool {
        let Some(control) = view.downcast_ref::<NSControl>() else {
            return false;
        };
        if control.currentEditor().is_none() && !self.focus(view) {
            return false;
        }
        let Some(editor) = control.currentEditor() else {
            return false;
        };
        // SAFETY: the field editor is an `NSTextView`, which implements
        // `insertNewline:`.
        unsafe {
            let _: () = msg_send![&*editor, insertNewline: Option::<&AnyObject>::None];
        }
        true
    }
}

/// The inputs the conformance runner sends beyond [`NativeAction`]: the
/// hooks `aluminium-testkit` calls by name (see its `native::hooks`). Each
/// goes through the path the real input takes where AppKit has one.
impl MacosTestDriver {
    /// Press a key in `window` through `-[NSApplication sendEvent:]`, as
    /// the event queue delivers a key press: key equivalents, the key-view
    /// loop, the focused control's key bindings and the backend's
    /// `KeyDown`. The window is made key first, as AppKit delivers keys
    /// only to the key window; if the system will not activate the app,
    /// the press fails rather than going nowhere.
    pub fn key_press(
        &mut self,
        window: WindowId,
        key: Key,
        modifiers: Modifiers,
    ) -> Result<(), String> {
        let native = self
            .window(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        let app = NSApplication::sharedApplication(self.mtm);
        if !native.isKeyWindow() {
            // Not the cooperative `activate` (macOS 14): it declines while
            // another app is frontmost, which a test run usually has.
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
            native.makeKeyAndOrderFront(None);
            self.pump(Duration::from_millis(300));
        }
        if !native.isKeyWindow() {
            return Err(format!(
                "window {} could not become key (the app could not be activated)",
                window.0
            ));
        }
        let event = keyboard::key_event(&native, key, modifiers)
            .ok_or_else(|| format!("no key event for {key:?}"))?;
        app.sendEvent(&event);
        Ok(())
    }

    /// The field editor (or text view) composing for text input `id`,
    /// focusing the input first.
    fn text_editor(&mut self, id: WidgetId) -> Result<Retained<NSTextView>, String> {
        let (view, kind) = {
            let st = self.shared.state.borrow();
            let entry = st
                .widgets
                .get(&id)
                .ok_or_else(|| format!("no widget {id}"))?;
            (input_view(entry).retain(), entry.kind)
        };
        if let Some(text) = view.downcast_ref::<NSTextView>() {
            if !is_focused(&view) && !self.focus(&view) {
                return Err(format!("{kind:?} {id} cannot take focus"));
            }
            return Ok(text.retain());
        }
        let control = view
            .downcast_ref::<NSControl>()
            .ok_or_else(|| format!("{kind:?} {id} is not a text input"))?;
        if control.currentEditor().is_none() && !self.focus(&view) {
            return Err(format!("{kind:?} {id} cannot take focus"));
        }
        control
            .currentEditor()
            .and_then(|editor| editor.downcast::<NSTextView>().ok())
            .ok_or_else(|| format!("{kind:?} {id} has no field editor"))
    }

    /// Simulate an input method updating its marked text so that the
    /// input `id` reads `text` (the whole text, as
    /// `HeadlessUi::compose_text` takes it). What `text` shares with the
    /// input's text before the composition stays unmarked; the rest is
    /// sent as marked text through `setMarkedText:selectedRange:
    /// replacementRange:`, the `NSTextInputClient` call an input method
    /// makes.
    pub fn compose_text(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        let editor = self.text_editor(id)?;
        let base = self
            .compositions
            .entry(id)
            .or_insert_with(|| editor.string().to_string())
            .clone();
        let (start, marked) = split_composition(&base, text);
        let marked = NSString::from_str(marked);
        let replace = NSRange::new(start, utf16_len(&editor.string().to_string()) - start);
        // SAFETY: the editor implements NSTextInputClient; an NSString is
        // a valid marked string and `replace` lies within its text.
        unsafe {
            let _: () = msg_send![
                &*editor,
                setMarkedText: &*marked,
                selectedRange: NSRange::new(marked.length(), 0),
                replacementRange: replace
            ];
        }
        Ok(())
    }

    /// Simulate the input method committing the composition in `id` so
    /// that the input reads `text`, with `insertText:replacementRange:`.
    pub fn commit_composition(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        let editor = self.composing_editor(id)?;
        let base = self.compositions.remove(&id).unwrap_or_default();
        let (start, inserted) = split_composition(&base, text);
        let inserted = NSString::from_str(inserted);
        let replace = NSRange::new(start, utf16_len(&editor.string().to_string()) - start);
        // SAFETY: as in `compose_text`.
        unsafe {
            let _: () = msg_send![&*editor, insertText: &*inserted, replacementRange: replace];
        }
        Ok(())
    }

    /// Simulate the user cancelling the composition in `id` (Escape in
    /// most input methods): the input method empties the marked text and
    /// ends the composition, leaving the text from before it.
    pub fn cancel_composition(&mut self, id: WidgetId) -> Result<(), String> {
        let editor = self.composing_editor(id)?;
        self.compositions.remove(&id);
        let empty = NSString::from_str("");
        // SAFETY: as in `compose_text`; NSNotFound as the replacement
        // location means "the marked text".
        unsafe {
            let _: () = msg_send![
                &*editor,
                setMarkedText: &*empty,
                selectedRange: NSRange::new(0, 0),
                replacementRange: NSRange::new(isize::MAX as usize, 0)
            ];
            let _: () = msg_send![&*editor, unmarkText];
        }
        Ok(())
    }

    fn composing_editor(&mut self, id: WidgetId) -> Result<Retained<NSTextView>, String> {
        let editor = self.text_editor(id)?;
        // SAFETY: `hasMarkedText` is an NSTextInputClient getter.
        let composing: bool = unsafe { msg_send![&*editor, hasMarkedText] };
        if composing {
            Ok(editor)
        } else {
            Err(format!("no composition in progress in {id}"))
        }
    }

    /// Report a backing scale change for `window` (see
    /// [`MacosTestDriver::simulate_scale_report`]): the display cannot be
    /// changed from a test, so the window keeps its real backing store.
    pub fn simulate_scale(&mut self, window: WindowId, scale: f32) -> Result<(), String> {
        if self.window(window).is_none() {
            return Err(format!("no window {}", window.0));
        }
        self.simulate_scale_report(window, scale);
        Ok(())
    }

    /// Stand in for the user switching the system between light and dark
    /// (`None`: back to the real system setting) by setting the
    /// application's appearance, which every window without an override
    /// inherits as the system's would: AppKit then tells each window's
    /// views their effective appearance changed. Dropping the driver
    /// restores the system setting.
    pub fn simulate_system_appearance(
        &mut self,
        appearance: Option<Appearance>,
    ) -> Result<(), String> {
        // SAFETY: the appearance names are immutable NSString constants
        // exported by AppKit.
        let name = match appearance {
            None => None,
            Some(Appearance::Light) => Some(unsafe { NSAppearanceNameAqua }),
            Some(Appearance::Dark) => Some(unsafe { NSAppearanceNameDarkAqua }),
            Some(other) => return Err(format!("no AppKit appearance for {other:?}")),
        };
        let value = name.and_then(NSAppearance::appearanceNamed);
        NSApplication::sharedApplication(self.mtm).setAppearance(value.as_deref());
        self.appearance_simulated = appearance.is_some();
        Ok(())
    }

    /// Arm the answer to the next file panel the app opens: `None`
    /// cancels it, as the user pressing Cancel would, and `Some(paths)`
    /// chooses the first path. Each call arms one panel, in order. The
    /// panel still runs modally with `runModal`, exactly as in an app, and
    /// is answered from inside its modal session; a panel opened with no
    /// answer armed is cancelled, so it cannot block the test.
    pub fn respond_to_next_file_dialog(
        &mut self,
        response: Option<Vec<PathBuf>>,
    ) -> Result<(), String> {
        if let Some(paths) = &response {
            if paths.is_empty() {
                return Err("choose at least one path, or None to cancel".into());
            }
        }
        let mut st = self.shared.state.borrow_mut();
        st.file_dialog_responses
            .get_or_insert_with(VecDeque::new)
            .push_back(response);
        Ok(())
    }
}

/// Read-back of the presentation props `WidgetSnapshot` has no field
/// for. Each reads the native control, not the props the backend was
/// sent, and is `None` for a widget the prop does not apply to.
impl MacosTestDriver {
    fn with_entry<T>(&self, id: WidgetId, f: impl FnOnce(&WidgetEntry) -> Option<T>) -> Option<T> {
        let st = self.shared.state.borrow();
        st.widgets.get(&id).and_then(f)
    }

    /// The tooltip AppKit shows for the widget (`toolTip`).
    pub fn tooltip(&self, id: WidgetId) -> Option<String> {
        self.with_entry(id, |entry| {
            super::a11y::element(&entry.widget)
                .toolTip()
                .map(|tip| tip.to_string())
                .filter(|tip| !tip.is_empty())
        })
    }

    /// Whether a label's text can be selected (`isSelectable`).
    pub fn selectable(&self, id: WidgetId) -> Option<bool> {
        self.with_entry(id, |entry| match &entry.widget {
            NativeWidget::Label(field) => Some(field.isSelectable()),
            _ => None,
        })
    }

    /// A label's line limit (`maximumNumberOfLines`; 0 is none).
    pub fn line_limit(&self, id: WidgetId) -> Option<u32> {
        self.with_entry(id, |entry| match &entry.widget {
            NativeWidget::Label(field) => u32::try_from(field.maximumNumberOfLines()).ok(),
            _ => None,
        })
    }

    /// How a label truncates, from its `lineBreakMode` (and, when it
    /// wraps, its cell's `truncatesLastVisibleLine`: an ellipsis at the
    /// end).
    pub fn truncation(&self, id: WidgetId) -> Option<Truncation> {
        self.with_entry(id, |entry| {
            let NativeWidget::Label(field) = &entry.widget else {
                return None;
            };
            Some(match field.lineBreakMode() {
                NSLineBreakMode::ByTruncatingTail => Truncation::End,
                NSLineBreakMode::ByTruncatingMiddle => Truncation::Middle,
                NSLineBreakMode::ByWordWrapping | NSLineBreakMode::ByCharWrapping
                    if field
                        .cell()
                        .is_some_and(|cell| cell.truncatesLastVisibleLine()) =>
                {
                    Truncation::End
                }
                _ => Truncation::None,
            })
        })
    }

    /// A control's size (`controlSize`); for a radio group, its first row's.
    pub fn control_size(&self, id: WidgetId) -> Option<ControlSize> {
        self.with_entry(id, |entry| {
            let control: &NSControl = match &entry.widget {
                NativeWidget::Label(_) | NativeWidget::TextArea { .. } => return None,
                NativeWidget::RadioGroup { buttons, .. } => buttons.first()?,
                NativeWidget::NumberInput { field, .. } => field,
                other => super::a11y::element(other).downcast_ref::<NSControl>()?,
            };
            Some(match control.controlSize() {
                NSControlSize::Small | NSControlSize::Mini => ControlSize::Small,
                NSControlSize::Large => ControlSize::Large,
                _ => ControlSize::Regular,
            })
        })
    }

    /// A button's style, from how it is drawn: bordered with an accent
    /// bezel is `Prominent`, bordered `Bordered`, borderless with a tint
    /// (the link colour) `Link`, borderless `Plain`.
    pub fn button_style(&self, id: WidgetId) -> Option<ButtonStyle> {
        self.with_entry(id, |entry| {
            let NativeWidget::Button(button) = &entry.widget else {
                return None;
            };
            let tinted = button.respondsToSelector(objc2::sel!(contentTintColor))
                && button.contentTintColor().is_some();
            Some(
                match (button.isBordered(), button.bezelColor().is_some(), tinted) {
                    (true, true, _) => ButtonStyle::Prominent,
                    (true, false, _) => ButtonStyle::Bordered,
                    (false, _, true) => ButtonStyle::Link,
                    (false, _, false) => ButtonStyle::Plain,
                },
            )
        })
    }
}

/// Where `text` departs from `base` (the input's text before the
/// composition), in UTF-16 units, and the rest of `text`: the part an
/// input method has marked or commits.
fn split_composition<'a>(base: &str, text: &'a str) -> (usize, &'a str) {
    let shared: usize = base
        .chars()
        .zip(text.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    (utf16_len(&text[..shared]), &text[shared..])
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

impl Drop for MacosTestDriver {
    /// Close every window through the core, as the user closing each one
    /// would, while the controller is still alive: the core disposes each
    /// window's reactive scope (running its `on_cleanup`s) and the backend
    /// applies the resulting teardown. Then close natively whatever is left
    /// (nothing, unless the driver is dropped mid-batch or by a panic).
    fn drop(&mut self) {
        // The last window closing quits the core; there is no run loop to
        // stop, and a stray `-[NSApplication stop:]` would reach the next
        // test's.
        self.shared.state.borrow_mut().stopped = true;
        let unwinding = std::thread::panicking();
        let applying = self.shared.state.borrow().applying;
        if !unwinding && !applying {
            let mut open: Vec<WindowId> =
                self.shared.state.borrow().windows.keys().copied().collect();
            open.sort();
            for window in open {
                self.shared.dispatch(Event::WindowCloseRequested { window });
            }
        }
        self.shared.stop_all_timers();
        if self.appearance_simulated {
            NSApplication::sharedApplication(self.mtm).setAppearance(None);
        }
        let windows: Vec<Retained<NSWindow>> = {
            let mut st = self.shared.state.borrow_mut();
            st.window_by_ptr.clear();
            st.windows.drain().map(|(_, entry)| entry.window).collect()
        };
        for window in windows {
            window.setDelegate(None);
            window.orderOut(None);
            window.close();
        }
    }
}

/// The view that receives a widget's keyboard input.
fn input_view(entry: &WidgetEntry) -> &NSView {
    match &entry.widget {
        NativeWidget::NumberInput { field, .. } => field,
        NativeWidget::TextArea { text, .. } => text,
        _ => entry.view(),
    }
}

/// Whether `view` (or the field editor working for it) is its window's first
/// responder.
fn is_focused(view: &NSView) -> bool {
    let Some(window) = view.window() else {
        return false;
    };
    let Some(responder) = window.firstResponder() else {
        return false;
    };
    let responder_ptr = Retained::as_ptr(&responder) as usize;
    if responder_ptr == view as *const NSView as usize {
        return true;
    }
    // A text field being edited hands first responder to the window's field
    // editor, whose delegate is the field.
    if let Some(editor) = responder.downcast_ref::<NSTextView>() {
        if editor.isFieldEditor() {
            // SAFETY: `delegate` returns the text's delegate or nil.
            let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![editor, delegate] };
            return delegate
                .is_some_and(|d| std::ptr::eq(Retained::as_ptr(&d).cast::<NSView>(), view));
        }
    }
    false
}

fn ns_frame(view: &NSView) -> Rect {
    let frame = view.frame();
    Rect::new(
        frame.origin.x as f32,
        frame.origin.y as f32,
        frame.size.width as f32,
        frame.size.height as f32,
    )
}

impl BackendTestDriver for MacosTestDriver {
    /// Run the event loop until a slice of it passes with no event handled
    /// and no event sent to the core, or until `max` has elapsed.
    fn pump(&mut self, max: Duration) {
        let deadline = Instant::now() + max;
        loop {
            let now = Instant::now();
            if now >= deadline || !self.pump_slice(deadline - now) {
                break;
            }
        }
    }

    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        let st = self.shared.state.borrow();
        let entry = st.widgets.get(&id)?;
        let view = entry.view();
        let mut snapshot = WidgetSnapshot::new(entry.kind, ns_frame(view));
        // Hidden itself or inside a hidden surface or scroll: either way
        // the user cannot see it.
        snapshot.hidden = view.isHiddenOrHasHiddenAncestor();
        snapshot.focused = is_focused(input_view(entry));
        // SAFETY: every NSView implements the informal accessibility
        // protocol; both getters return an NSString or nil.
        let (role, label): (Option<Retained<NSString>>, Option<Retained<NSString>>) = unsafe {
            (
                msg_send![view, accessibilityRole],
                msg_send![view, accessibilityLabel],
            )
        };
        snapshot.a11y_role = role.map(|r| r.to_string());
        snapshot.a11y_label = label.map(|l| l.to_string());
        match &entry.widget {
            NativeWidget::Label(field) | NativeWidget::TextInput(field) => {
                snapshot.text = Some(field.stringValue().to_string());
                snapshot.enabled = field.isEnabled();
            }
            NativeWidget::SecureInput(field) => {
                snapshot.text = Some(field.stringValue().to_string());
                snapshot.enabled = field.isEnabled();
            }
            NativeWidget::Button(button) => {
                snapshot.text = Some(button.title().to_string());
                snapshot.enabled = button.isEnabled();
            }
            NativeWidget::Checkbox(button) => {
                snapshot.text = Some(button.title().to_string());
                snapshot.checked = Some(button.state() == NSControlStateValueOn);
                snapshot.enabled = button.isEnabled();
            }
            NativeWidget::Switch(switch) => {
                snapshot.checked = Some(switch.state() == NSControlStateValueOn);
                snapshot.enabled = switch.isEnabled();
            }
            NativeWidget::Slider(slider) => {
                snapshot.value = Some(slider.doubleValue());
                snapshot.enabled = slider.isEnabled();
            }
            NativeWidget::ProgressBar(bar) => {
                snapshot.value = Some(bar.doubleValue());
            }
            NativeWidget::NumberInput {
                field,
                stepper,
                value,
                ..
            } => {
                debug_assert_eq!(stepper.doubleValue(), *value);
                snapshot.value = field.stringValue().to_string().parse().ok();
                snapshot.enabled = field.isEnabled() && stepper.isEnabled();
            }
            NativeWidget::TextArea { text, .. } => {
                snapshot.text = Some(text.string().to_string());
                snapshot.enabled = text.isEditable();
            }
            NativeWidget::Select(popup) => {
                let index = popup.indexOfSelectedItem();
                snapshot.selected = usize::try_from(index).ok();
                snapshot.enabled = popup.isEnabled();
            }
            NativeWidget::RadioGroup { buttons, .. } => {
                snapshot.selected = buttons
                    .iter()
                    .position(|button| button.state() == NSControlStateValueOn);
                snapshot.enabled = buttons.iter().all(|button| button.isEnabled());
            }
            NativeWidget::Scroll { .. }
            | NativeWidget::Image { .. }
            | NativeWidget::Divider(_)
            | NativeWidget::Placeholder(_)
            | NativeWidget::Surface(_) => {}
        }
        Some(snapshot)
    }

    /// Actions on a disabled control do nothing, as for a user: several
    /// paths below set a native value and send the action themselves, which
    /// AppKit's enabled check would not stop.
    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        if self.snapshot(id).is_some_and(|snapshot| !snapshot.enabled) {
            return;
        }
        // Clone the handles out: every action below can re-enter the
        // delegate, which borrows the state.
        enum Target {
            Control(Retained<NSControl>),
            Text(Retained<NSView>),
            Stepper(Retained<objc2_app_kit::NSStepper>, Retained<NSView>),
            Radio(Vec<Retained<objc2_app_kit::NSButton>>),
            Surface(Retained<super::surface::SurfaceView>),
            Other(Retained<NSView>),
        }
        let target = {
            let st = self.shared.state.borrow();
            let Some(entry) = st.widgets.get(&id) else {
                panic!("perform {action:?} on unknown widget {id}");
            };
            match &entry.widget {
                NativeWidget::TextArea { text, .. } => {
                    Target::Text(text.retain().into_super().into_super())
                }
                NativeWidget::NumberInput { field, stepper, .. } => {
                    Target::Stepper(stepper.clone(), field.retain().into_super().into_super())
                }
                NativeWidget::RadioGroup { buttons, .. } => Target::Radio(buttons.clone()),
                NativeWidget::Surface(view) => Target::Surface(view.clone()),
                _ => match entry.control() {
                    Some(control) => Target::Control(control.retain()),
                    None => Target::Other(entry.view().retain()),
                },
            }
        };
        match (target, action) {
            (Target::Control(control), NativeAction::Click | NativeAction::Toggle) => {
                // SAFETY: `performClick:` takes a nullable sender.
                unsafe { control.performClick(None) };
            }
            (Target::Control(control), NativeAction::SetText(text)) => {
                assert!(self.type_into(&control, &text), "could not type into {id}");
            }
            (Target::Text(view), NativeAction::SetText(text)) => {
                assert!(self.type_into(&view, &text), "could not type into {id}");
            }
            (Target::Control(control), NativeAction::Submit) => {
                assert!(self.press_return(&control), "could not submit {id}");
            }
            (Target::Control(control), NativeAction::SetValue(value)) => {
                control.setDoubleValue(value);
                // SAFETY: sending a control's own action to its own target
                // is what a click does.
                unsafe { control.sendAction_to(control.action(), control.target().as_deref()) };
            }
            (Target::Control(control), NativeAction::Select(index)) => {
                let popup = control
                    .downcast_ref::<objc2_app_kit::NSPopUpButton>()
                    .unwrap_or_else(|| panic!("Select on non-select {id}"));
                popup.selectItemAtIndex(index as isize);
                // SAFETY: as for `SetValue`.
                unsafe { popup.sendAction_to(popup.action(), popup.target().as_deref()) };
            }
            (Target::Stepper(_, field), NativeAction::SetValue(value)) => {
                assert!(
                    self.type_into(&field, &format!("{value}")),
                    "could not type into {id}"
                );
                assert!(self.press_return(&field), "could not commit {id}");
            }
            (Target::Stepper(stepper, _), NativeAction::Step(up)) => {
                let delta = if up {
                    stepper.increment()
                } else {
                    -stepper.increment()
                };
                let next =
                    (stepper.doubleValue() + delta).clamp(stepper.minValue(), stepper.maxValue());
                stepper.setDoubleValue(next);
                // SAFETY: as for `SetValue`.
                unsafe { stepper.sendAction_to(stepper.action(), stepper.target().as_deref()) };
            }
            (Target::Stepper(_, field), NativeAction::Focus) => {
                assert!(self.focus(&field), "could not focus {id}");
            }
            (Target::Radio(buttons), NativeAction::Select(index)) => {
                let row = buttons
                    .get(index)
                    .unwrap_or_else(|| panic!("radio {id} has no row {index}"));
                // SAFETY: `performClick:` takes a nullable sender.
                unsafe { row.performClick(None) };
            }
            (Target::Surface(view), NativeAction::Click) => view.perform_press(),
            (Target::Surface(view), NativeAction::Hover(hovered)) => view.dispatch_hover(hovered),
            (Target::Control(control), NativeAction::Focus) => {
                assert!(self.focus(&control), "could not focus {id}");
            }
            (Target::Text(view) | Target::Other(view), NativeAction::Focus) => {
                assert!(self.focus(&view), "could not focus {id}");
            }
            (Target::Surface(view), NativeAction::Focus) => {
                assert!(self.focus(&view), "could not focus {id}");
            }
            (_, action) => panic!("{action:?} does not apply to widget {id}"),
        }
    }
}
