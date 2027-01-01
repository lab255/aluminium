//! A [`BackendTestDriver`] for AppKit: the real backend, pumped by a test
//! instead of `-[NSApplication run]`.

use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::{
    AlertResponse, BackendTestDriver, DriverResult, NativeAction, PointerPress, SnapshotFields,
    WidgetSnapshot, WindowCapture, WindowSnapshot,
};
use aluminium_core::protocol::{
    Appearance, ButtonStyle, ControlSize, CursorKind, Key, Modifiers, Mutation, PointerButton,
    Rect, TextMeasurer, ToolbarItemId, Truncation, WidgetId, WindowId, WindowInsets,
};
use aluminium_core::{AluError, App, UiCore};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, sel, MainThreadMarker, Message};
use objc2_app_kit::{
    NSAccessibility, NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication,
    NSControl, NSControlSize, NSControlStateValueOn, NSEvent, NSEventMask, NSEventModifierFlags,
    NSEventType, NSLineBreakMode, NSMenu, NSResponder, NSSearchToolbarItem, NSTextView, NSView,
    NSWindow,
};
use objc2_foundation::{
    NSDate, NSDefaultRunLoopMode, NSNumber, NSObjectProtocol, NSRange, NSRunLoop,
    NSRunLoopCommonModes, NSString, NSTimer,
};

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
/// The one exception is a key pressed during a composition the driver
/// started with [`compose_text`](Self::compose_text): there the driver
/// stands in for the input method, and an input method takes the keys
/// pressed while it composes (a CJK input method uses Tab, Return and the
/// arrows to pick candidates), so [`key_press`](Self::key_press) hands the
/// key to the simulated input method, which consumes it, instead of to
/// AppKit. Without a real input method AppKit would treat the key as the
/// end of the composition and commit it. A composition AppKit itself
/// started (a dead key) keeps AppKit's behaviour.
///
/// Dropping the driver closes its windows.
///
/// Tests that create a driver must run on the process main thread: use a
/// `harness = false` test target.
pub struct MacosTestDriver {
    pub(super) shared: Rc<Shared>,
    pub(super) mtm: MainThreadMarker,
    /// Each composing input's text before its composition began (see
    /// [`MacosTestDriver::compose_text`]).
    compositions: HashMap<WidgetId, String>,
    /// [`MacosTestDriver::simulate_system_appearance`] set the app's
    /// appearance; dropping the driver clears it.
    appearance_simulated: bool,
    /// The buttons this driver's `pointer_down` holds, so `pointer_move`
    /// drags with them.
    held: Vec<PointerButton>,
    /// Buttons whose release the driver already delivered inside a native
    /// control's own tracking loop (see `send_mouse`).
    released_in_tracking: Vec<PointerButton>,
    /// The answers armed for the next status item menus, in order.
    pub(super) status_menu_answers: VecDeque<super::driver_kinds::StatusMenuAnswer>,
}

impl MacosTestDriver {
    /// Build `app` with the AppKit text measurer.
    pub fn new(app: App) -> Result<Self, AluError> {
        let measurer = MacTextMeasurer::new();
        let layout = Some(measurer.clone());
        Self::launch(UiCore::new(app), measurer, layout, false, true)
    }

    /// Like [`MacosTestDriver::new`], with a core that has what an ops client
    /// made before the start, as the bindings do.
    pub fn from_core(core: UiCore) -> Result<Self, AluError> {
        let measurer = MacTextMeasurer::new();
        let layout = Some(measurer.clone());
        Self::launch(core, measurer, layout, false, true)
    }

    /// Build `app` with a custom text measurer and the core's
    /// default control metrics, retaining the native scroll bar gutter.
    /// Conformance tests pass the headless backend's `HeuristicMeasurer`,
    /// so the core computes the same frames natively as it does headlessly
    /// and snapshots can be compared field by field.
    pub fn with_measurer(
        app: App,
        measurer: impl TextMeasurer + 'static,
    ) -> Result<Self, AluError> {
        Self::launch(UiCore::new(app), measurer, None, false, false)
    }

    /// Build `app` with window frame autosave on, as
    /// [`MacosBackend`](crate::MacosBackend) runs it. The other
    /// constructors leave it off so window positions saved by one test do
    /// not move the next test's windows. Frames are saved in this
    /// process's user defaults under `aluminium-window-<id>`.
    pub fn with_frame_autosave(app: App) -> Result<Self, AluError> {
        let measurer = MacTextMeasurer::new();
        let layout = Some(measurer.clone());
        Self::launch(UiCore::new(app), measurer, layout, true, true)
    }

    fn launch(
        core: UiCore,
        measurer: impl TextMeasurer + 'static,
        layout_measurer: Option<MacTextMeasurer>,
        frame_autosave: bool,
        platform_metrics: bool,
    ) -> Result<Self, AluError> {
        let Some(mtm) = MainThreadMarker::new() else {
            return Err(AluError::Backend(
                "the AppKit test driver must run on the main thread".into(),
            ));
        };
        let options = LaunchOptions {
            frame_autosave,
            platform_metrics,
            test_driver: true,
            layout_measurer,
        };
        let shared = Shared::launch(mtm, core, measurer, options);
        if !LAUNCHED.replace(true) {
            NSApplication::sharedApplication(mtm).finishLaunching();
        }
        Ok(Self {
            shared,
            mtm,
            compositions: HashMap::new(),
            held: Vec::new(),
            released_in_tracking: Vec::new(),
            status_menu_answers: VecDeque::new(),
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
        self.shared.metrics.as_ref().map(|m| m.cache.len())
    }

    /// How many fonts, strings and line heights the AppKit text measurers
    /// (layout and metrics probes) hold cached. A system font change
    /// empties them.
    pub fn cached_text_entries(&self) -> usize {
        self.shared
            .text_measurers
            .iter()
            .map(MacTextMeasurer::cached_entries)
            .sum()
    }

    /// Measure `text` at `size` points in the system font with the layout
    /// measurer, through its caches, as the core measures a label.
    pub fn measure_text(&self, text: &str, size: f32) -> Option<(f32, f32)> {
        // The layout measurer comes first (see `Shared::launch`).
        let measurer = self.shared.text_measurers.first()?;
        let style = aluminium_core::protocol::TextStyle::new(size);
        let measured = measurer.measure(text, &style, None);
        Some((measured.width, measured.height))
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

    /// Hold the core's timers (`true`), or let them run again: while they
    /// are held no `Event::Tick` reaches the core, so a toast stays up and
    /// an app's clock stands still however long a slow machine takes. Ticks
    /// that fall due meanwhile are dropped, not saved up. The test kit holds
    /// them for a visual capture.
    pub fn hold_timers(&mut self, held: bool) {
        self.shared.state.borrow_mut().timers_held = held;
    }

    /// Whether [`hold_timers`](Self::hold_timers) holds them.
    pub fn timers_held(&self) -> bool {
        self.shared.state.borrow().timers_held
    }

    /// Run the loop for at most `max`, handling every event that arrives.
    /// Returns whether anything happened: an event was handled or the core
    /// received an event.
    pub(super) fn pump_slice(&mut self, max: Duration) -> bool {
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
    ///
    /// While the window's focused input holds a composition the driver
    /// started with [`compose_text`](Self::compose_text), the key goes to
    /// the simulated input method instead, which consumes it as a real CJK
    /// input method does: nothing reaches AppKit and the composition goes
    /// on. This is the one place a key bypasses AppKit's event delivery,
    /// because there is no real input method to receive it first (see the
    /// type's docs). Marked text AppKit made itself (a dead key) is not the
    /// driver's, so such a key is delivered as usual.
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
        if self.driver_composing_in(&native) {
            return Ok(());
        }
        let event = keyboard::key_event(&native, key, modifiers)
            .ok_or_else(|| format!("no key event for {key:?}"))?;
        app.sendEvent(&event);
        Ok(())
    }

    /// Whether the focused input of `window` holds a composition this
    /// driver started with `compose_text` that is still going on. A record
    /// whose composition ended some other way (focus loss, AppKit's own
    /// commit) is dropped here.
    fn driver_composing_in(&mut self, window: &NSWindow) -> bool {
        let Some(id) = self.shared.focused_in(window) else {
            return false;
        };
        if !self.compositions.contains_key(&id) {
            return false;
        }
        let composing = window
            .firstResponder()
            .and_then(|responder| responder.downcast::<NSTextView>().ok())
            // SAFETY: `hasMarkedText` is an NSTextInputClient getter.
            .is_some_and(|editor| unsafe { msg_send![&*editor, hasMarkedText] });
        if !composing {
            self.compositions.remove(&id);
        }
        composing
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

    /// Select `len` UTF-16 units of the input `id`'s text from `start`, as
    /// the user does with the mouse or Shift-arrows (focusing it first if
    /// it has no field editor).
    pub fn select_text(&mut self, id: WidgetId, start: usize, len: usize) -> Result<(), String> {
        let editor = self.text_editor(id)?;
        // SAFETY: `setSelectedRange:` is an NSText setter; the range is
        // clamped by AppKit.
        unsafe {
            let _: () = msg_send![&*editor, setSelectedRange: NSRange::new(start, len)];
        }
        Ok(())
    }

    /// The input `id`'s selection as `(start, length)` in UTF-16 units,
    /// read from its field editor (focusing it first if it has none).
    pub fn text_selection(&mut self, id: WidgetId) -> Result<(usize, usize), String> {
        let editor = self.text_editor(id)?;
        // SAFETY: `selectedRange` is an NSText getter.
        let range: NSRange = unsafe { msg_send![&*editor, selectedRange] };
        Ok((range.location, range.length))
    }

    /// Simulate an input method updating its marked text so that the
    /// input `id` reads `text` (the whole text, as
    /// `HeadlessUi::compose_text` takes it), with `setMarkedText:
    /// selectedRange:replacementRange:`, the `NSTextInputClient` call an
    /// input method makes. What changes is planned (`plan_composition`)
    /// from one snapshot of the editor. Until the composition ends, a
    /// [`key_press`](Self::key_press) in its window goes to this simulated
    /// input method, which consumes the key.
    pub fn compose_text(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        // A cell grid composes in its own view (`cell_grid.rs`).
        if self.shared.cell_view(id).is_some() {
            return self.compose_cells(id, text);
        }
        let editor = self.text_editor(id)?;
        // A composition starts a new session: whatever ended the last one
        // (a commit, a cancel, focus leaving, a write after it ended), the
        // text a cancel goes back to is the text now.
        // SAFETY: `hasMarkedText` is an NSTextInputClient getter.
        let composing: bool = unsafe { msg_send![&*editor, hasMarkedText] };
        if !composing {
            self.compositions.insert(id, editor.string().to_string());
        }
        let (replace, marked) = plan_composition(&editor_snapshot(&editor), text)?;
        let marked = NSString::from_str(&marked);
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
        // A cell grid composes in its own view (`cell_grid.rs`).
        if self.shared.cell_view(id).is_some() {
            return self.commit_cells(id, text);
        }
        let editor = self.composing_editor(id)?;
        let (replace, inserted) = plan_composition(&editor_snapshot(&editor), text)?;
        self.compositions.remove(&id);
        let inserted = NSString::from_str(&inserted);
        // SAFETY: as in `compose_text`.
        unsafe {
            let _: () = msg_send![&*editor, insertText: &*inserted, replacementRange: replace];
        }
        Ok(())
    }

    /// Simulate the user cancelling the composition in `id` (Escape in
    /// most input methods): the input method empties the marked text and
    /// ends the composition, and the input reads its text from before the
    /// composition, as `HeadlessUi::cancel_composition` reverts it. AppKit
    /// does not bring back text the composition replaced, so the simulated
    /// input method puts it back within the same call: the backend reports
    /// one edit, `cancelled`, with the restored text (and `discarded_text`
    /// if it discarded a write held during the composition; the core's
    /// reply then brings the app's value back).
    pub fn cancel_composition(&mut self, id: WidgetId) -> Result<(), String> {
        // A cell grid composes in its own view (`cell_grid.rs`).
        if self.shared.cell_view(id).is_some() {
            return self.cancel_cells(id);
        }
        let editor = self.composing_editor(id)?;
        let base = self.compositions.remove(&id);
        let view = editor
            .downcast_ref::<super::text::AluTextView>()
            .ok_or_else(|| format!("{id} does not compose in an Aluminium text view"))?;
        view.input_call(super::text::InputKind::SetMarked, || {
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
            let now = editor.string();
            if let Some(base) = base.filter(|base| now.to_string() != *base) {
                let base = NSString::from_str(&base);
                let all = NSRange::new(0, now.length());
                if editor.shouldChangeTextInRange_replacementString(all, Some(&base)) {
                    editor.replaceCharactersInRange_withString(all, &base);
                    editor.didChangeText();
                }
            }
        });
        Ok(())
    }

    /// The text an input method has marked in `id`, if a composition is
    /// in progress.
    pub fn marked_text(&mut self, id: WidgetId) -> Option<String> {
        let editor = self.composing_editor(id).ok()?;
        let snapshot = editor_snapshot(&editor);
        let (at, len) = snapshot.marked?;
        String::from_utf16(&snapshot.text[at..at + len]).ok()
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
    /// chooses those paths (only the first, unless the panel allows
    /// several). Each call arms one panel, in order. The panel still runs
    /// as in an app, app-modal with `runModal` or as a sheet, and is
    /// answered once it is on screen: with its `cancel:` action, or by
    /// ending it with OK. An open panel's selection cannot be set
    /// programmatically, so under the driver open panels are a subclass
    /// whose `URLs` returns the armed paths, and the backend reads them
    /// back from `URLs` as it does in an app; a save panel gets the
    /// directory and name of the first path, read back from `URL`, and is
    /// answered once it is in that directory (cancelled if it does not go
    /// there within two seconds). A panel
    /// opened with no answer armed is cancelled, so it cannot block the
    /// test.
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
            .push_back(super::dialog::FileAnswer::Respond(response));
        Ok(())
    }

    /// Keep the next file sheet open until its owner withdraws it.
    pub fn hold_next_file_dialog(&mut self) {
        self.shared
            .state
            .borrow_mut()
            .file_dialog_responses
            .get_or_insert_with(VecDeque::new)
            .push_back(super::dialog::FileAnswer::Hold);
    }
}

/// Pointer input, delivered as mouse events through
/// `NSApplication::sendEvent` (so through the window's routing, its hit
/// test and the views' own handling), and the read-back of cursors and
/// shapes.
impl MacosTestDriver {
    /// Press `button` at `(x, y)` in `window`'s content (top-left origin,
    /// logical points): a single click with no modifiers.
    pub fn pointer_down(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        button: PointerButton,
    ) -> Result<(), String> {
        self.pointer_down_with(window, x, y, button, Modifiers::NONE, 1)
    }

    /// [`pointer_down`](Self::pointer_down) with modifiers and the
    /// platform click count (2 for the second press of a double click).
    /// The middle button cannot be synthesized this way (an error).
    pub fn pointer_down_with(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        button: PointerButton,
        modifiers: Modifiers,
        click_count: u32,
    ) -> Result<(), String> {
        let kind = match button {
            PointerButton::Primary => NSEventType::LeftMouseDown,
            PointerButton::Secondary => NSEventType::RightMouseDown,
            PointerButton::Middle => NSEventType::OtherMouseDown,
            other => return Err(format!("cannot synthesize {other:?} presses")),
        };
        if self.send_mouse(window, kind, x, y, modifiers, click_count)? {
            self.released_in_tracking.push(button);
        } else {
            self.held.push(button);
        }
        Ok(())
    }

    /// Move the pointer to `(x, y)` in `window`: a drag with the button
    /// this driver holds, or a plain move.
    pub fn pointer_move(&mut self, window: WindowId, x: f32, y: f32) -> Result<(), String> {
        let kind = match self.held.last() {
            Some(PointerButton::Primary) => NSEventType::LeftMouseDragged,
            Some(PointerButton::Middle) => NSEventType::OtherMouseDragged,
            Some(_) => NSEventType::RightMouseDragged,
            None => NSEventType::MouseMoved,
        };
        self.put_pointer(window, x, y)?;
        if kind == NSEventType::MouseMoved {
            // AppKit tells the tracking areas of a real pointer only.
            let at = self.mouse_event(window, kind, x, y, Modifiers::NONE, 0)?;
            if let Some(native) = self.window(window) {
                let point = at.locationInWindow();
                self.shared.simulate_areas(&native, point);
            }
        }
        self.send_mouse(window, kind, x, y, Modifiers::NONE, 0)
            .map(drop)
    }

    /// The pointer is at `(x, y)` in `window`, with no event that says so yet.
    /// From then on the real one, which may be anywhere, does not count.
    pub fn put_pointer(&mut self, window: WindowId, x: f32, y: f32) -> Result<(), String> {
        let kind = NSEventType::MouseMoved;
        let at = self.mouse_event(window, kind, x, y, Modifiers::NONE, 0)?;
        if let Some(native) = self.window(window) {
            let hovers = &self.shared.hovers;
            hovers.script_pointer(&native, at.locationInWindow());
        }
        Ok(())
    }

    /// Whether a modal surface went, and the hovers that may begin with that
    /// are still to come: a timer looks for them, later on a busy machine.
    pub fn hovers_may_begin(&self) -> bool {
        self.shared.hovers_may_begin()
    }

    /// Release `button` at `(x, y)` in `window`.
    pub fn pointer_up(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        button: PointerButton,
    ) -> Result<(), String> {
        let kind = match button {
            PointerButton::Primary => NSEventType::LeftMouseUp,
            PointerButton::Secondary => NSEventType::RightMouseUp,
            PointerButton::Middle => NSEventType::OtherMouseUp,
            other => return Err(format!("cannot synthesize {other:?} releases")),
        };
        self.held.retain(|b| *b != button);
        if let Some(i) = self.released_in_tracking.iter().position(|b| *b == button) {
            // Already released inside the control's tracking loop.
            self.released_in_tracking.remove(i);
            return Ok(());
        }
        self.send_mouse(window, kind, x, y, Modifiers::NONE, 1)
            .map(drop)
    }

    /// Deliver a mouse event through `-[NSApplication sendEvent:]`, as the
    /// run loop does. Returns whether a press was released inside a nested
    /// tracking loop.
    ///
    /// A native control (`NSButton`, `NSSlider`, ...) handles a press by
    /// running its own event loop until the release arrives, inside
    /// `sendEvent:`, so a press on one would wait there forever for the
    /// release this driver sends only after it returns (some AppKit
    /// versions give up on their own, others do not). A timer that runs in
    /// the tracking mode posts the release into that loop, at the press's
    /// position, as a user letting go; the later `pointer_up` is then not
    /// sent again. A press that returns at once (a surface, a label)
    /// leaves the timer unfired.
    fn send_mouse(
        &mut self,
        window: WindowId,
        kind: NSEventType,
        x: f32,
        y: f32,
        modifiers: Modifiers,
        click_count: u32,
    ) -> Result<bool, String> {
        let event = self.mouse_event(window, kind, x, y, modifiers, click_count)?;
        let release = match kind {
            NSEventType::LeftMouseDown => Some(NSEventType::LeftMouseUp),
            NSEventType::RightMouseDown => Some(NSEventType::RightMouseUp),
            NSEventType::OtherMouseDown => Some(NSEventType::OtherMouseUp),
            _ => None,
        };
        let Some(release) = release else {
            NSApplication::sharedApplication(self.mtm).sendEvent(&event);
            return Ok(false);
        };
        let up = self.mouse_event(window, release, x, y, modifiers, click_count)?;
        let released = Rc::new(Cell::new(false));
        let flag = released.clone();
        let block = block2::StackBlock::new(move |_timer: std::ptr::NonNull<NSTimer>| {
            if !flag.replace(true) {
                let mtm = MainThreadMarker::new().expect("timers fire on the main thread");
                NSApplication::sharedApplication(mtm).postEvent_atStart(&up, true);
            }
        })
        .copy();
        // SAFETY: the block takes the timer, as the API requires.
        let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(0.1, false, &block) };
        // SAFETY: the mode is an immutable NSString constant exported by
        // Foundation, and the timer is valid.
        unsafe { NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
        NSApplication::sharedApplication(self.mtm).sendEvent(&event);
        timer.invalidate();
        Ok(released.get())
    }

    /// A mouse event at `(x, y)` in `window`'s content (top-left origin).
    fn mouse_event(
        &self,
        window: WindowId,
        kind: NSEventType,
        x: f32,
        y: f32,
        modifiers: Modifiers,
        click_count: u32,
    ) -> Result<Retained<NSEvent>, String> {
        let native = self
            .window(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        // The core's coordinates are the root's (under a hosted sidebar
        // layout, the content view is not the root).
        let root: Retained<NSView> = match self.shared.state.borrow().windows.get(&window) {
            Some(entry) => entry.root.clone().into_super(),
            None => native.contentView().ok_or("no content view")?,
        };
        let point = root.convertPoint_toView(super::context_menu::view_point(&root, x, y), None);
        let mut flags = NSEventModifierFlags::empty();
        for (modifier, flag) in [
            (Modifiers::SHIFT, NSEventModifierFlags::Shift),
            (Modifiers::CONTROL, NSEventModifierFlags::Control),
            (Modifiers::ALT, NSEventModifierFlags::Option),
            (Modifiers::META, NSEventModifierFlags::Command),
        ] {
            if modifiers.contains(modifier) {
                flags |= flag;
            }
        }
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,
            point,
            flags,
            0.0,
            native.windowNumber(),
            None,
            0,
            click_count as isize,
            1.0,
        )
        .ok_or("no mouse event")?;
        if matches!(
            kind,
            NSEventType::OtherMouseDown
                | NSEventType::OtherMouseDragged
                | NSEventType::OtherMouseUp
        ) {
            return middle_button(&event);
        }
        Ok(event)
    }

    /// The cursor `Prop::Cursor` set on widget `id`.
    pub fn cursor(&self, id: WidgetId) -> Option<Retained<objc2_app_kit::NSCursor>> {
        self.with_entry(id, |entry| entry.cursor.as_ref().map(|c| c.owner.cursor()))
    }

    /// Deliver `cursorUpdate:` through widget `id`'s cursor tracking area,
    /// as AppKit does when the pointer enters it. Returns whether the
    /// widget has one with the `CursorUpdate` option on its view.
    pub fn update_cursor(&self, id: WidgetId) -> bool {
        let Some((view, area)) = self.with_entry(id, |entry| {
            let cursor = entry.cursor.as_ref()?;
            Some((entry.view().retain(), cursor.area.clone()))
        }) else {
            return false;
        };
        let installed = view.trackingAreas().iter().any(|a| {
            a == area
                && a.options()
                    .contains(objc2_app_kit::NSTrackingAreaOptions::CursorUpdate)
        });
        if let Some(owner) = area.owner() {
            let event: Option<&NSEvent> = None;
            // SAFETY: the owner is a `CursorOwner`, which implements
            // `cursorUpdate:`; it ignores the event argument.
            let _: () = unsafe { msg_send![&*owner, cursorUpdate: event] };
        }
        installed
    }

    /// The `CAShapeLayer` that draws `Shape` `id`.
    pub fn shape_layer(&self, id: WidgetId) -> Option<Retained<objc2_quartz_core::CAShapeLayer>> {
        self.with_entry(id, |entry| match &entry.widget {
            NativeWidget::Shape(view) => view.shape_layer(),
            _ => None,
        })
    }

    /// The layer of `Surface` `id`'s content view, which clips its
    /// children while the surface has a shadow.
    pub fn surface_content_layer(
        &self,
        id: WidgetId,
    ) -> Option<Retained<objc2_quartz_core::CALayer>> {
        self.with_entry(id, |entry| match &entry.widget {
            NativeWidget::Surface(view) => view.content().layer(),
            _ => None,
        })
    }
}

/// The environment.
impl MacosTestDriver {
    /// How many times the app activated itself: for shown windows (a
    /// regular app for its launch windows only, an accessory app for each batch
    /// that shows one) and for `WindowHandle::focus`.
    pub fn activations(&self) -> u32 {
        self.shared.state.borrow().activations
    }

    /// Focus every toolbar search field in the key window through
    /// `beginSearchInteraction`, as the backend does for one that is not in
    /// the window (shown as a search button). No layout tried on macOS 26 or
    /// 27 shows one so, and a test uses this to run that path.
    pub fn reveal_toolbar_search_always(on: bool) {
        super::toolbar::REVEAL_ALWAYS.set(on);
    }

    /// Pretend, on this thread, that AppKit lacks every API newer than the
    /// oldest supported macOS, so the backend takes its fallbacks (the
    /// visual-effect view for `Glass`, the global current appearance, no
    /// destructive or tint styling). Set it before building the driver for
    /// the fallbacks taken at creation; turn it off when done.
    pub fn pretend_legacy_macos(on: bool) {
        super::availability::pretend_legacy(on);
    }

    /// Report `environment` as the platform's, as a settings change would,
    /// and hold it, ignoring the real settings, until called with `None`,
    /// which reports the real environment again if it differs.
    pub fn simulate_environment(&mut self, environment: Option<aluminium_core::Environment>) {
        match environment {
            Some(environment) => {
                self.shared.state.borrow_mut().environment_simulated = true;
                self.shared.send_environment(environment);
            }
            None => {
                self.shared.state.borrow_mut().environment_simulated = false;
                self.shared.report_environment();
            }
        }
    }

    /// Have the system's locale be `identifier` (`de_DE`) on this thread,
    /// or the user's own again with `None`, and post the notification
    /// macOS posts when the user changes it.
    pub fn simulate_locale(&mut self, identifier: Option<&str>) {
        super::locale::simulate(identifier);
        // SAFETY: a constant name Foundation exports; no object.
        unsafe {
            objc2_foundation::NSNotificationCenter::defaultCenter().postNotificationName_object(
                objc2_foundation::NSCurrentLocaleDidChangeNotification,
                None,
            );
        }
    }

    /// How this backend reports the system's locale writes dates, and the
    /// time now.
    pub fn calendar(
        &self,
    ) -> (
        aluminium_core::metrics::CalendarLocale,
        Option<aluminium_core::protocol::DateTime>,
    ) {
        (super::locale::current(), super::locale::now())
    }

    /// The environment as this backend reads it from the platform now.
    pub fn platform_environment(&self) -> aluminium_core::Environment {
        super::environment::read()
    }
}

/// Alerts and panels, answered through their own buttons.
impl MacosTestDriver {
    /// Arm the answer to the next alert the app shows: `Some(index)`
    /// clicks the button at `index` in the alert's buttons as the app gave
    /// them (`performClick:` on the native button, which ends the alert as
    /// a click does), and `None` dismisses it as a user does: Escape,
    /// which answers with its Cancel-role button, or, with none, ends it
    /// with no button. Each call arms one alert, in order; an alert shown
    /// with no answer armed is ended with no button, so it cannot block the
    /// test. An index out of range also ends it with no button.
    pub fn respond_to_next_alert(&mut self, button: Option<usize>) {
        let answer = match button {
            Some(index) => super::dialog::AlertAnswer::Button(Some(index)),
            None => super::dialog::AlertAnswer::Dismiss,
        };
        self.shared
            .state
            .borrow_mut()
            .alert_responses
            .get_or_insert_with(VecDeque::new)
            .push_back(answer);
        self.shared.answer_unanswered_sheet();
    }

    /// Arm the answer to the next alert as a key pressed in it: a key-down
    /// event delivered to the alert's window once it is on screen, through
    /// `NSApplication::sendEvent`. Return chooses the default button and
    /// Escape the cancel button. A key no button answers (Return with no
    /// default button) leaves a sheet up, and the next answer armed goes to
    /// it; an app-modal alert, which blocks the run loop, or an app alert
    /// is then ended with no button.
    pub fn respond_to_next_alert_with_key(&mut self, key: Key) {
        self.shared
            .state
            .borrow_mut()
            .alert_responses
            .get_or_insert_with(VecDeque::new)
            .push_back(super::dialog::AlertAnswer::Key(key));
        self.shared.answer_unanswered_sheet();
    }

    /// Arm the next alert to stay up, unanswered, so a test can read it
    /// back (`alert_titles`) and capture it, or use the app under it. A
    /// held alert ends when its window closes, or with the driver.
    pub fn hold_next_alert(&mut self) {
        self.shared
            .state
            .borrow_mut()
            .alert_responses
            .get_or_insert_with(VecDeque::new)
            .push_back(super::dialog::AlertAnswer::Hold);
    }

    /// The titles of the alerts on screen for `window` (a sheet, an
    /// app-modal alert), front first.
    pub fn alert_titles(&self, window: WindowId) -> Vec<String> {
        self.shared.alert_titles(window)
    }

    /// The last alert shown, for reading back its buttons, text and style.
    pub fn last_alert(&self) -> Option<Retained<objc2_app_kit::NSAlert>> {
        self.shared.state.borrow().last_alert.clone()
    }

    /// Every alert and file panel presented so far, in order: the alert's
    /// message text (or "open panel", "save panel"), and whether another
    /// dialog was still up as it was presented, on its window for a sheet
    /// and on its window or app-modal for an app-modal one. Unlike
    /// [`last_alert`](Self::last_alert), this does not depend on when it
    /// is read.
    pub fn presented_dialogs(&self) -> Vec<(String, bool)> {
        self.shared.state.borrow().presented_dialogs.clone()
    }

    /// The last open or save panel shown (an open panel downcasts to
    /// `NSOpenPanel`).
    pub fn last_file_panel(&self) -> Option<Retained<objc2_app_kit::NSSavePanel>> {
        self.shared.state.borrow().last_file_panel.clone()
    }

    /// The sheet attached to the window `id`, if one is.
    pub fn attached_sheet(&self, id: WindowId) -> Option<Retained<NSWindow>> {
        self.window(id)?.attachedSheet()
    }
}

/// Menus: the bar and context menus, driven through AppKit's own menu
/// paths.
impl MacosTestDriver {
    /// Choose an item of the main menu by its path (menu titles, then the
    /// item's title), as clicking it does: AppKit validates the menu, and a
    /// disabled item does nothing (an error). The item's action is sent the
    /// way a click sends it (`performActionForItemAtIndex:`).
    pub fn choose_menu_item(&mut self, path: &[&str]) -> Result<(), String> {
        let app = NSApplication::sharedApplication(self.mtm);
        let mut menu = app.mainMenu().ok_or("no main menu")?;
        let (last, submenus) = path.split_last().ok_or("an empty path")?;
        for title in submenus {
            let item = menu
                .itemWithTitle(&NSString::from_str(title))
                .ok_or_else(|| format!("no menu {title:?} in {path:?}"))?;
            menu = item
                .submenu()
                .ok_or_else(|| format!("{title:?} has no submenu"))?;
        }
        menu.update();
        let item = menu
            .itemWithTitle(&NSString::from_str(last))
            .ok_or_else(|| format!("no menu item {path:?}"))?;
        if !item.isEnabled() || item.action().is_none() {
            return Err(format!("menu item {path:?} is disabled"));
        }
        menu.performActionForItemAtIndex(menu.indexOfItem(&item));
        Ok(())
    }

    /// Arm the answer to the next context menu the app shows: `Some(path)`
    /// chooses the item the path names (submenu titles, then the item's
    /// title) and `None` dismisses the menu, as Escape does. Each call arms
    /// one menu, in order. The menu still pops up and tracks in its own
    /// loop, exactly as in an app, and is answered from inside it; a menu
    /// shown with no answer armed is dismissed, so it cannot block the
    /// test. A path naming a disabled item only dismisses the menu.
    pub fn respond_to_next_context_menu(&mut self, response: Option<Vec<String>>) {
        self.shared
            .state
            .borrow_mut()
            .context_menu_responses
            .get_or_insert_with(VecDeque::new)
            .push_back(super::context_menu::MenuAnswer::Path(response));
    }

    /// Apply mutations as the core sends them, from within a menu's or a
    /// panel's own loop.
    pub fn applier(&self) -> impl Fn(Vec<Mutation>) + 'static {
        let shared = self.shared.clone();
        move |batch| shared.apply(batch)
    }

    /// Arm the answer to the next context menu the app shows: `act` gives
    /// it itself, as the user would, through events. It runs in the menu's
    /// tracking loop, every 50 ms, until it returns `true` or the menu
    /// closes; the menu stays open until what `act` did closes it.
    pub fn act_on_next_context_menu(&mut self, act: impl FnMut(&NSMenu) -> bool + 'static) {
        self.shared
            .state
            .borrow_mut()
            .context_menu_responses
            .get_or_insert_with(VecDeque::new)
            .push_back(super::context_menu::MenuAnswer::Act(Box::new(act)));
    }

    /// Arm the next context menu to be held: AppKit tracks a menu in a
    /// loop of its own, so the driver keeps what it shows once it is on
    /// screen (its items and an image of its window) and then dismisses
    /// it, which the core sees as the menu closed. The held menu is read
    /// back with [`held_context_menu_items`](Self::held_context_menu_items)
    /// and drawn into captures until the next context menu opens.
    pub fn hold_next_context_menu(&mut self) {
        self.shared
            .state
            .borrow_mut()
            .context_menu_responses
            .get_or_insert_with(VecDeque::new)
            .push_back(super::context_menu::MenuAnswer::Hold);
    }

    /// The held context menu's top-level items (a submenu's title with
    /// ` ▸`), if one was held over `window`.
    pub fn held_context_menu_items(&self, window: WindowId) -> Option<Vec<String>> {
        let st = self.shared.state.borrow();
        let held = st.held_context_menu.as_ref()?;
        (held.window == Some(window)).then(|| held.items.clone())
    }

    /// The held context menu's pixels and its window's frame on screen
    /// (AppKit coordinates, origin bottom-left), if one was held over
    /// `window` and AppKit drew it.
    pub fn held_context_menu_image(
        &self,
        window: WindowId,
    ) -> Option<(WindowCapture, objc2_foundation::NSRect)> {
        let st = self.shared.state.borrow();
        let held = st.held_context_menu.as_ref()?;
        if held.window != Some(window) {
            return None;
        }
        held.image.clone()
    }

    /// The last context menu shown, kept for inspection after it closed.
    pub fn last_context_menu(&self) -> Option<Retained<objc2_app_kit::NSMenu>> {
        self.shared.state.borrow().last_context_menu.clone()
    }

    /// Ask for a context menu on widget `id` at `(x, y)` from its frame's
    /// top-left corner, as a secondary click there does: a right
    /// mouse-down event delivered through `-[NSApplication sendEvent:]`
    /// (with `control`, a Control-click instead). Arm the answer first with
    /// [`respond_to_next_context_menu`](Self::respond_to_next_context_menu).
    pub fn context_click(
        &mut self,
        id: WidgetId,
        x: f32,
        y: f32,
        control: bool,
    ) -> Result<(), String> {
        let view = self.view(id).ok_or_else(|| format!("no widget {id}"))?;
        let window = view
            .window()
            .ok_or_else(|| format!("{id} is in no window"))?;
        let point = view.convertPoint_toView(super::context_menu::view_point(&view, x, y), None);
        let (kind, flags) = if control {
            (
                objc2_app_kit::NSEventType::LeftMouseDown,
                objc2_app_kit::NSEventModifierFlags::Control,
            )
        } else {
            (
                objc2_app_kit::NSEventType::RightMouseDown,
                objc2_app_kit::NSEventModifierFlags::empty(),
            )
        };
        let event = objc2_app_kit::NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,
            point,
            flags,
            0.0,
            window.windowNumber(),
            None,
            0,
            1,
            1.0,
        )
        .ok_or("no mouse event")?;
        NSApplication::sharedApplication(self.mtm).sendEvent(&event);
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

    /// Whether a progress bar is indeterminate (`isIndeterminate`).
    pub fn indeterminate(&self, id: WidgetId) -> Option<bool> {
        self.with_entry(id, |entry| match &entry.widget {
            NativeWidget::ProgressBar(bar) => Some(bar.isIndeterminate()),
            _ => None,
        })
    }

    /// The backing scale the backend last reported to the core for
    /// `window` with `WindowScaleChanged` (1.0 until one is); the name the
    /// conformance hooks use for [`MacosTestDriver::reported_scale`].
    pub fn window_scale(&self, window: WindowId) -> f32 {
        self.reported_scale(window)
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

    /// A button's style, from how it is drawn: bordered with a tinted
    /// bezel is `Prominent`, bordered `Bordered` (a destructive
    /// button's faint red too), borderless with a tint (the link colour)
    /// `Link`, borderless `Plain`.
    pub fn button_style(&self, id: WidgetId) -> Option<ButtonStyle> {
        self.with_entry(id, |entry| {
            let NativeWidget::Button(button) = &entry.widget else {
                return None;
            };
            let tinted = button.respondsToSelector(objc2::sel!(contentTintColor))
                && button.contentTintColor().is_some();
            // macOS 26: a secondary tint is a destructive button's, at any
            // other the fill is that of a primary action.
            let faint = button.respondsToSelector(objc2::sel!(tintProminence))
                && button.tintProminence() == objc2_app_kit::NSTintProminence::Secondary;
            let filled = button.bezelColor().is_some() && !faint;
            Some(match (button.isBordered(), filled, tinted) {
                (true, true, _) => ButtonStyle::Prominent,
                (true, false, _) => ButtonStyle::Bordered,
                (false, _, true) => ButtonStyle::Link,
                (false, _, false) => ButtonStyle::Plain,
            })
        })
    }
}

/// A text view's text in UTF-16 units and its marked range, read at once.
struct EditorSnapshot {
    text: Vec<u16>,
    /// The marked text's range, if an input method is composing.
    marked: Option<(usize, usize)>,
}

impl EditorSnapshot {
    /// The text without the marked text.
    fn unmarked(&self) -> Vec<u16> {
        match self.marked {
            Some((at, len)) => [&self.text[..at], &self.text[at + len..]].concat(),
            None => self.text.clone(),
        }
    }
}

fn editor_snapshot(editor: &NSTextView) -> EditorSnapshot {
    let text: Vec<u16> = editor.string().to_string().encode_utf16().collect();
    // SAFETY: `hasMarkedText` and `markedRange` are NSTextInputClient
    // getters.
    let (composing, range): (bool, NSRange) = unsafe {
        (
            msg_send![editor, hasMarkedText],
            msg_send![editor, markedRange],
        )
    };
    let marked = (composing && range.location <= text.len()).then(|| {
        (
            range.location,
            range.length.min(text.len() - range.location),
        )
    });
    EditorSnapshot { text, marked }
}

/// Plan the input-method call that makes the editor read `target`: the
/// range of the editor's current text to replace (always covering the
/// marked text, if any) and the string to put there, both in UTF-16
/// units. The unmarked text stays where `target` keeps it (the longest
/// common prefix and suffix), so a composition can extend the text,
/// replace part of it, or sit in the middle. The change is widened to
/// whole grapheme clusters of both texts, as an input method marks them:
/// an accent composed onto a letter marks the letter too, and a ZWJ
/// sequence is marked whole, never its last emoji alone.
fn plan_composition(snapshot: &EditorSnapshot, target: &str) -> Result<(NSRange, String), String> {
    let unmarked = snapshot.unmarked();
    let target16: Vec<u16> = target.encode_utf16().collect();
    let mut prefix = unmarked
        .iter()
        .zip(&target16)
        .take_while(|(a, b)| a == b)
        .count();
    let room = unmarked.len().min(target16.len()) - prefix;
    let mut suffix = unmarked
        .iter()
        .rev()
        .zip(target16.iter().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    // Widen the changed span of each text to whole clusters until both
    // agree on the kept prefix and suffix.
    loop {
        let (u_start, u_end) = clusters(&unmarked, prefix, unmarked.len() - suffix);
        let (t_start, t_end) = clusters(&target16, prefix, target16.len() - suffix);
        let start = u_start.min(t_start);
        let tail = (unmarked.len() - u_end).min(target16.len() - t_end);
        if (start, tail) == (prefix, suffix) {
            break;
        }
        (prefix, suffix) = (start, tail);
    }
    // The span of the unmarked text that changes, widened to the place the
    // marked text sits so that the call replaces it too.
    let anchor = snapshot.marked.map_or(prefix, |(at, _)| at);
    let start = prefix.min(anchor);
    let end = (unmarked.len() - suffix).max(anchor);
    let marked_len = snapshot.marked.map_or(0, |(_, len)| len);
    let kept_tail = unmarked.len() - end;
    let inserted = target16
        .get(
            start
                ..target16
                    .len()
                    .checked_sub(kept_tail)
                    .ok_or("target shorter than kept text")?,
        )
        .ok_or_else(|| format!("cannot reach {target:?} from the current text"))?;
    let inserted = String::from_utf16(inserted).map_err(|e| e.to_string())?;
    Ok((NSRange::new(start, end - start + marked_len), inserted))
}

/// The span `start..end` of `text` (UTF-16) widened to whole composed
/// character sequences (`rangeOfComposedCharacterSequencesForRange:`). An
/// empty span inside a sequence widens to that sequence.
fn clusters(text: &[u16], start: usize, end: usize) -> (usize, usize) {
    if start >= text.len() {
        return (start, end);
    }
    let string = NSString::from_str(&String::from_utf16_lossy(text));
    let range = if start == end {
        let at = string.rangeOfComposedCharacterSequenceAtIndex(start);
        if at.location == start {
            return (start, end);
        }
        at
    } else {
        string.rangeOfComposedCharacterSequencesForRange(NSRange::new(start, end - start))
    };
    (range.location, range.location + range.length)
}

impl Drop for MacosTestDriver {
    /// Close every window through the core, as the app closing each one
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
                // As the app closes a window: its `on_close_requested` and
                // `closable` are for the user.
                let batch = self.shared.core.take_down_window(window);
                self.shared.apply(batch);
            }
        }
        // An alert with no window belongs to none of them; nor do those
        // queued behind it.
        self.shared.state.borrow_mut().pending_dialogs.clear();
        self.shared.close_panels_silently();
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
        // The status items too, which are windows the next test would find:
        // `Shared` takes them away when it goes, but something may hold it
        // for longer (an `applier`, a timer AppKit has yet to release).
        self.shared.remove_status_items();
    }
}

/// The view that receives a widget's keyboard input.
fn input_view(entry: &WidgetEntry) -> &NSView {
    match &entry.widget {
        NativeWidget::NumberInput { field, .. } => field,
        NativeWidget::TextArea { text, .. } => text,
        NativeWidget::CellGrid(grid) => &grid.view,
        // The table view in its scroll view (`table/`, W6-G).
        NativeWidget::Table(table) => &table.view,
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
    let frame = super::pickers::field_outsets(view).slot(view.frame());
    Rect::new(
        frame.origin.x as f32,
        frame.origin.y as f32,
        frame.size.width as f32,
        frame.size.height as f32,
    )
}

/// How long `pump` waits for an armed dialog answer to be reported: longer
/// than the driver waits for a save panel.
const DIALOG_ANSWER_LIMIT: Duration =
    super::dialog::SAVE_FOLDER_LIMIT.saturating_add(Duration::from_secs(5));

impl BackendTestDriver for MacosTestDriver {
    /// Run the event loop until a slice of it passes with no event handled
    /// and no event sent to the core, or until `max` has elapsed.
    fn simulate_reopen(&mut self) -> aluminium_core::inspect::DriverResult {
        self.simulate_reopen_natively();
        Ok(())
    }

    fn simulate_quit_request(&mut self) -> aluminium_core::inspect::DriverResult<bool> {
        Ok(self.simulate_quit_natively())
    }

    fn click_status_item(
        &mut self,
        id: aluminium_core::protocol::StatusItemId,
        button: PointerButton,
    ) -> aluminium_core::inspect::DriverResult {
        self.click_status_item_natively(id, button)
    }

    fn clipboard_text(&self) -> aluminium_core::inspect::DriverResult<Option<String>> {
        Ok(self.pasteboard_text())
    }

    fn pump(&mut self, max: Duration) {
        let deadline = Instant::now() + max;
        loop {
            let now = Instant::now();
            if now >= deadline || !self.pump_slice(deadline - now) {
                break;
            }
        }
        // An armed dialog answer still on its way (a sheet comes in and
        // goes away over a few hundred milliseconds) is not idle.
        let limit = Instant::now() + DIALOG_ANSWER_LIMIT;
        while self.shared.dialog_answer_in_flight() && Instant::now() < limit {
            self.pump_slice(Duration::from_millis(20));
        }
    }

    fn snapshot_fields(&self) -> SnapshotFields {
        SnapshotFields::ALL
    }

    fn run_for(&mut self, duration: Duration) {
        MacosTestDriver::run_for(self, duration);
    }

    fn window_snapshot(&self, window: WindowId) -> Option<WindowSnapshot> {
        let st = self.shared.state.borrow();
        let Some(entry) = st.windows.get(&window) else {
            // A closed window reads back as closed.
            let mut closed = WindowSnapshot::new("", 0.0, 0.0);
            closed.open = false;
            return Some(closed);
        };
        let native = &entry.window;
        let content = super::window::content_size(native);
        let mut snapshot = WindowSnapshot::new(
            native.title().to_string(),
            content.width as f32,
            content.height as f32,
        );
        snapshot.open = native.isVisible();
        snapshot.scale = native.backingScaleFactor() as f32;
        // What the title bar covers, read from AppKit; zero for a window
        // whose content starts below it.
        snapshot.insets = self.window_insets(window).unwrap_or(WindowInsets::ZERO);
        Some(snapshot)
    }

    /// `setContentSize:`, after which AppKit sends `windowDidResize:` to
    /// the backend's delegate. It stands for the user, who can do nothing to
    /// a window of fixed size.
    fn resize_window(&mut self, window: WindowId, width: f32, height: f32) -> DriverResult {
        let native = self
            .window(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        if !native
            .styleMask()
            .contains(objc2_app_kit::NSWindowStyleMask::Resizable)
        {
            return Ok(());
        }
        super::window::set_content_size(
            &native,
            objc2_foundation::NSSize::new(f64::from(width), f64::from(height)),
        );
        Ok(())
    }

    /// `performClose:`, the close button's action.
    fn request_window_close(&mut self, window: WindowId) -> DriverResult {
        let native = self
            .window(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        native.performClose(None);
        Ok(())
    }

    fn capture(&self, window: WindowId) -> Option<WindowCapture> {
        self.capture_window(window).ok()
    }

    fn send_key(&mut self, window: WindowId, key: Key, modifiers: Modifiers) -> DriverResult {
        self.key_press(window, key, modifiers)
    }

    fn ime_compose(&mut self, id: WidgetId, text: &str) -> DriverResult {
        self.compose_text(id, text)
    }

    fn ime_commit(&mut self, id: WidgetId, text: &str) -> DriverResult {
        self.commit_composition(id, text)
    }

    fn ime_cancel(&mut self, id: WidgetId) -> DriverResult {
        self.cancel_composition(id)
    }

    fn cells(&self, id: WidgetId) -> DriverResult<aluminium_core::inspect::CellsSnapshot> {
        Ok(self.cell_view_of(id)?.snapshot())
    }

    fn cell_text(&self, id: WidgetId) -> DriverResult<String> {
        self.cell_view_of(id)?
            .accessible_text()
            .ok_or_else(|| format!("cell grid {id} has published no text"))
    }

    fn presented(
        &mut self,
        id: WidgetId,
    ) -> DriverResult<Vec<aluminium_core::inspect::PresentedFrame>> {
        // A table's frames (`table/driver.rs`, W6-G), else a cell grid's.
        if self.shared.table_view(id).is_some() {
            return super::table::driver::presented(&self.shared, id);
        }
        Ok(self.cell_view_of(id)?.take_presented())
    }

    // ---- tables (W6-G, `table/driver.rs`) --------------------------------

    fn table_rows(
        &self,
        id: WidgetId,
    ) -> DriverResult<Vec<aluminium_core::inspect::TableRowSnapshot>> {
        super::table::driver::rows(&self.shared, id)
    }

    fn table_selection(
        &self,
        id: WidgetId,
    ) -> DriverResult<aluminium_core::inspect::TableSelectionSnapshot> {
        super::table::driver::selection(&self.shared, id)
    }

    /// `setAccessibilityValue:`, where the surface allows it.
    fn adjust_accessibility(&mut self, id: WidgetId, value: f64) -> DriverResult {
        let view = self
            .with_entry(id, |entry| match &entry.widget {
                NativeWidget::Surface(view) => Some(view.clone()),
                _ => None,
            })
            .ok_or_else(|| format!("{id} is not a surface"))?;
        // SAFETY: any selector may be asked about.
        if !unsafe { view.isAccessibilitySelectorAllowed(sel!(setAccessibilityValue:)) } {
            return Err(format!("{id} does not let its accessible value be set"));
        }
        let number = NSNumber::new_f64(value);
        // SAFETY: the value is a number, as this attribute's is.
        unsafe { view.setAccessibilityValue(Some(&number)) };
        Ok(())
    }

    /// `accessibilityPerformPress`, or `setAccessibilitySelected:`, which
    /// selects alone in a selection of one and otherwise adds and removes.
    fn perform_accessibility(
        &mut self,
        id: WidgetId,
        action: aluminium_core::AccessibilityAction,
    ) -> DriverResult {
        use aluminium_core::AccessibilityAction as Action;
        let view = self
            .with_entry(id, |entry| match &entry.widget {
                NativeWidget::Surface(view) => Some(view.clone()),
                _ => None,
            })
            .ok_or_else(|| format!("{id} is not a surface"))?;
        let heard = |driver: &Self| driver.shared.state.borrow().dispatches;
        let before = heard(self);
        match action {
            Action::Press => {
                view.accessibilityPerformPress();
            }
            Action::RemoveFromSelection if view.selects_with(false) == Some(action) => {
                view.setAccessibilitySelected(false);
            }
            _ if view.selects_with(true) == Some(action) => view.setAccessibilitySelected(true),
            _ => return Err(format!("AXSelected of {id} does not do {action:?}")),
        }
        if heard(self) > before {
            Ok(())
        } else {
            Err(format!("{id} refused {action:?}"))
        }
    }

    fn table_rows_in_view(&self, id: WidgetId) -> DriverResult<Vec<u32>> {
        super::table::driver::rows_in_view(&self.shared, id)
    }

    /// Wheel events with pixel deltas at the table's middle, through the
    /// window's `sendEvent:`, until row `top` is at the top edge.
    fn scroll_table(&mut self, id: WidgetId, top: u32) -> DriverResult {
        self.scroll_table_by_wheel(id, top)
    }

    fn press_table_row(&mut self, id: WidgetId, index: u32) -> DriverResult {
        self.press_row(id, index)
    }

    /// A press and a release on the row, with `modifiers` in the events.
    fn click_table_row(&mut self, id: WidgetId, index: u32, modifiers: Modifiers) -> DriverResult {
        self.click_row(id, index, modifiers)
    }

    fn frame_times(&mut self) -> DriverResult<Vec<aluminium_core::inspect::FrameTime>> {
        let views: Vec<_> = {
            let st = self.shared.state.borrow();
            st.widgets.keys().copied().collect::<Vec<_>>()
        };
        let mut times: Vec<_> = views
            .into_iter()
            .filter_map(|id| self.shared.cell_view(id))
            .flat_map(|view| view.take_frame_times())
            .collect();
        // The tables' (`table/`, W6-G).
        times.extend(self.shared.take_table_frame_times());
        times.sort_by_key(|t| t.presented);
        Ok(times)
    }

    fn pointer_down(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        press: PointerPress,
    ) -> DriverResult {
        self.pointer_down_with(
            window,
            x,
            y,
            press.button,
            press.modifiers,
            press.click_count,
        )
    }

    fn pointer_move(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        modifiers: Modifiers,
    ) -> DriverResult {
        if modifiers != Modifiers::NONE {
            return Err("MacosTestDriver moves the pointer with no modifiers held".into());
        }
        MacosTestDriver::pointer_move(self, window, x, y)
    }

    fn pointer_up(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        press: PointerPress,
    ) -> DriverResult {
        MacosTestDriver::pointer_up(self, window, x, y, press.button)
    }

    fn pointer_cancel(&mut self, window: WindowId) -> DriverResult {
        self.take_pointer(window)
    }

    fn secondary_click(&mut self, id: WidgetId, x: f32, y: f32) -> DriverResult {
        self.context_click(id, x, y, false)
    }

    fn cursor(&self, id: WidgetId) -> DriverResult<Option<CursorKind>> {
        let Some(cursor) = MacosTestDriver::cursor(self, id) else {
            return Ok(None);
        };
        Ok(CURSOR_KINDS.iter().copied().find(|&kind| {
            let native = super::pointer::ns_cursor(kind);
            std::ptr::eq(&*native, &*cursor)
        }))
    }

    fn choose_menu_item(&mut self, _window: WindowId, path: &[&str]) -> DriverResult {
        // The menu bar is the application's: one for every window.
        MacosTestDriver::choose_menu_item(self, path)
    }

    fn respond_to_next_context_menu(&mut self, path: Option<Vec<String>>) -> DriverResult {
        MacosTestDriver::respond_to_next_context_menu(self, path);
        Ok(())
    }

    fn respond_to_next_alert(&mut self, response: AlertResponse) -> DriverResult {
        match response {
            AlertResponse::Button(index) => {
                MacosTestDriver::respond_to_next_alert(self, Some(index))
            }
            AlertResponse::Key(key) => self.respond_to_next_alert_with_key(key),
            // Escape, which chooses the Cancel-role button when there is
            // one, else closes the alert with none.
            _ => MacosTestDriver::respond_to_next_alert(self, None),
        }
        Ok(())
    }

    fn respond_to_next_file_panel(&mut self, paths: Option<Vec<PathBuf>>) -> DriverResult {
        self.respond_to_next_file_dialog(paths)
    }

    fn simulate_backing_scale(&mut self, window: WindowId, scale: f32) -> DriverResult {
        self.simulate_scale(window, scale)
    }

    fn simulate_appearance(&mut self, appearance: Option<Appearance>) -> DriverResult {
        self.simulate_system_appearance(appearance)
    }

    fn simulate_environment(
        &mut self,
        environment: Option<aluminium_core::Environment>,
    ) -> DriverResult {
        MacosTestDriver::simulate_environment(self, environment);
        Ok(())
    }

    fn click_toolbar_item(&mut self, window: WindowId, item: ToolbarItemId) -> DriverResult {
        MacosTestDriver::click_toolbar_item(self, window, item)
    }

    fn drag_split_divider(&mut self, id: WidgetId, divider: usize, position: f32) -> DriverResult {
        MacosTestDriver::drag_split_divider(self, id, divider, position)
    }

    fn accessibility_tree(&self) -> DriverResult<String> {
        Ok(self.a11y_tree())
    }

    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        let st = self.shared.state.borrow();
        let entry = st.widgets.get(&id)?;
        let view = entry.view();
        let mut snapshot = WidgetSnapshot::new(entry.kind, ns_frame(view));
        // Hidden itself or inside a hidden surface or scroll: either way
        // the user cannot see it.
        snapshot.hidden = view.isHiddenOrHasHiddenAncestor();
        // One widget has focus: the first responder of the focus window
        // (the key window, or the last of ours that was key while the app
        // is inactive). AppKit keeps a first responder in every window, so
        // another window's is not focus. A radio group has it when one of
        // its rows does.
        let focus_window = st
            .focus_window
            .and_then(|w| st.windows.get(&w))
            .map(|w| &w.window);
        let in_focus_window = |v: &NSView| {
            v.window()
                .zip(focus_window)
                .is_some_and(|(window, focus)| std::ptr::eq(&*window, &**focus))
        };
        snapshot.focused = match &entry.widget {
            // Also while AppKit's calendar over it has the keyboard.
            NativeWidget::DatePicker(picker) => {
                (is_focused(picker) || picker.has_focused_overlay()) && in_focus_window(picker)
            }
            NativeWidget::RadioGroup { buttons, .. } => {
                buttons.iter().any(|b| is_focused(b) && in_focus_window(b))
            }
            // The field or the stepper: either part focused focuses it.
            NativeWidget::NumberInput { field, stepper, .. } => {
                let (field, stepper): (&NSView, &NSView) = (field, stepper);
                [field, stepper]
                    .into_iter()
                    .any(|v| is_focused(v) && in_focus_window(v))
            }
            _ => {
                let input = input_view(entry);
                is_focused(input) && in_focus_window(input)
            }
        };
        // Behind a dialog, for the core it has the focus still.
        snapshot.focused |= focus_window.is_some_and(|w| self.shared.focused_behind(w) == Some(id));
        // The element AppKit exposes: a control's cell, else the view.
        let element: Retained<AnyObject> = {
            let element = super::a11y::element(&entry.widget);
            match element.downcast_ref::<NSControl>().and_then(|c| c.cell()) {
                Some(cell) => cell.into(),
                None => element.retain().into(),
            }
        };
        // SAFETY: views and cells implement the informal accessibility
        // protocol; both getters return an NSString or nil.
        let (role, label): (Option<Retained<NSString>>, Option<Retained<NSString>>) = unsafe {
            (
                msg_send![&*element, accessibilityRole],
                msg_send![&*element, accessibilityLabel],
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
            | NativeWidget::Shape(_)
            | NativeWidget::SplitView(_) => {}
            // `Enabled` on a surface (a themed control) is what assistive
            // technology is told.
            NativeWidget::Surface(view) => snapshot.enabled = view.is_enabled(),
            // A log's text, as the text storage holds it (what the
            // conformance reference reports); a web view's page is the
            // engine's.
            NativeWidget::LogView(log) => snapshot.text = Some(log.string()),
            // What a grid shows is read with `cells` and `cell_text`.
            NativeWidget::CellGrid(grid) => snapshot.enabled = grid.view.acceptsFirstResponder(),
            // What a table holds is read with `table_rows` (W6-G).
            NativeWidget::Table(table) => snapshot.enabled = table.view.isEnabled(),
            NativeWidget::WebView(_) => {}
            NativeWidget::DatePicker(picker) => snapshot.enabled = picker.isEnabled(),
            NativeWidget::ColorWell(well) => snapshot.enabled = well.isEnabled(),
        }
        let (baseline, alignment) = super::metrics::readbacks(entry);
        snapshot.first_baseline = baseline;
        snapshot.alignment_rect = alignment;
        drop(st);
        snapshot.selectable = self.selectable(id);
        snapshot.line_limit = self.line_limit(id);
        snapshot.truncation = self.truncation(id);
        snapshot.control_size = self.control_size(id);
        snapshot.button_style = self.button_style(id);
        snapshot.indeterminate = self.indeterminate(id);
        snapshot.tooltip = self.tooltip(id);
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
            Grid,
            Date(Retained<super::pickers::AluDatePicker>),
            Well(Retained<super::pickers::AluColorWell>),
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
                NativeWidget::CellGrid(_) => Target::Grid,
                NativeWidget::DatePicker(picker) => Target::Date(picker.clone()),
                NativeWidget::ColorWell(well) => Target::Well(well.clone()),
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
            (Target::Control(control), NativeAction::Step(up)) => {
                control
                    .downcast_ref::<super::range::AluSlider>()
                    .unwrap_or_else(|| panic!("Step on non-slider {id}"))
                    .step_by_one(up);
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
                let next = aluminium_core::protocol::clamp_to_range(
                    stepper.doubleValue() + delta,
                    stepper.minValue(),
                    stepper.maxValue(),
                );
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
            (Target::Surface(view), NativeAction::Hover(hovered)) => {
                view.set_inside(hovered);
                if let Some(window) = view.window().filter(|_| hovered) {
                    let (all, size) = (view.bounds(), view.visibleRect());
                    let area = if size.size.width > 0.0 { size } else { all };
                    let middle = objc2_foundation::NSPoint::new(
                        area.origin.x + area.size.width / 2.0,
                        area.origin.y + area.size.height / 2.0,
                    );
                    let at = view.convertPoint_toView(middle, None);
                    self.shared.hovers.set_place(&window, at);
                }
                view.dispatch_hover(hovered)
            }
            (Target::Control(control), NativeAction::Focus) => {
                assert!(self.focus(&control), "could not focus {id}");
            }
            (Target::Text(view) | Target::Other(view), NativeAction::Focus) => {
                assert!(self.focus(&view), "could not focus {id}");
            }
            (Target::Surface(view), NativeAction::Focus) => {
                assert!(self.focus(&view), "could not focus {id}");
            }
            (Target::Date(picker), NativeAction::SetDate(value)) => picker.choose(value),
            (Target::Date(picker), NativeAction::Focus) => {
                assert!(self.focus(&picker), "could not focus {id}");
            }
            (Target::Well(well), NativeAction::SetColor { color, committed }) => {
                well.choose(color, committed);
            }
            (Target::Well(well), NativeAction::Click) => {
                // SAFETY: `performClick:` takes a nullable sender.
                unsafe { well.performClick(None) };
            }
            (Target::Well(well), NativeAction::Focus) => {
                assert!(self.focus(&well), "could not focus {id}");
            }
            // A grid types through its window's key events and the text
            // system (`cell_grid.rs`).
            (Target::Grid, NativeAction::SetText(text)) => {
                if let Err(why) = self.type_cells(id, &text) {
                    panic!("could not type into {id}: {why}");
                }
            }
            (Target::Grid, NativeAction::Focus) => {
                let view = self.cell_view_of(id).expect("a grid");
                assert!(self.focus_cell_view(&view), "could not focus {id}");
            }
            (_, action) => panic!("{action:?} does not apply to widget {id}"),
        }
    }
}

/// `event`, an "other" mouse event, as the middle button's (button number
/// 2): `mouseEventWithType:...` leaves the button number to the type, and
/// only the underlying `CGEvent` can set it.
fn middle_button(event: &NSEvent) -> Result<Retained<NSEvent>, String> {
    use objc2_core_graphics::{CGEvent, CGEventField};
    let cg = event.CGEvent().ok_or("the mouse event has no CGEvent")?;
    CGEvent::set_integer_value_field(Some(&cg), CGEventField::MouseEventButtonNumber, 2);
    let event = NSEvent::eventWithCGEvent(&cg).ok_or("no NSEvent for the CGEvent")?;
    if event.buttonNumber() != 2 {
        return Err(format!(
            "the middle press reads as button {}",
            event.buttonNumber()
        ));
    }
    Ok(event)
}

/// Every cursor kind, to map an `NSCursor` back to one.
const CURSOR_KINDS: &[CursorKind] = &[
    CursorKind::Default,
    CursorKind::PointingHand,
    CursorKind::Text,
    CursorKind::Crosshair,
    CursorKind::Move,
    CursorKind::Grab,
    CursorKind::Grabbing,
    CursorKind::ResizeHorizontal,
    CursorKind::ResizeVertical,
    CursorKind::NotAllowed,
];

/// Phase D inputs and readbacks: toolbars, split views, window capture,
/// and taking the pointer away.
impl MacosTestDriver {
    /// The native toolbar item for model item `item` of `window`'s
    /// toolbar.
    pub fn toolbar_item(
        &self,
        window: WindowId,
        item: ToolbarItemId,
    ) -> Option<Retained<objc2_app_kit::NSToolbarItem>> {
        self.shared.toolbar_delegate(window)?.native_item(item)
    }

    /// Press in the colour panel where the colour of well `id` is (or, not
    /// `down`, let go there): it gives no colour.
    pub fn press_color_panel(&self, id: WidgetId, down: bool) {
        let state = self.shared.state.borrow();
        let well = state.widgets.get(&id).and_then(|e| match &e.widget {
            NativeWidget::ColorWell(well) => Some(well.clone()),
            _ => None,
        });
        drop(state);
        well.expect("a colour well").press_panel(down);
    }

    /// How many of the pointer's presses the backend holds a record of.
    pub fn presses_held(&self) -> usize {
        self.shared.presses_held()
    }

    /// The toolbar model items `window`'s toolbar shows, with their
    /// current state.
    pub fn toolbar_model(
        &self,
        window: WindowId,
    ) -> Vec<aluminium_core::protocol::NativeToolbarItem> {
        self.shared
            .toolbar_delegate(window)
            .map(|d| d.model())
            .unwrap_or_default()
    }

    /// The `NSToolbar` built for `window`'s toolbar model.
    pub fn native_toolbar(&self, window: WindowId) -> Option<Retained<objc2_app_kit::NSToolbar>> {
        self.shared.native_toolbar(window)
    }

    /// The `SurfaceRole` surface `id` paints.
    pub fn surface_role(&self, id: WidgetId) -> Option<aluminium_core::SurfaceRole> {
        let st = self.shared.state.borrow();
        match st.widgets.get(&id).map(|e| &e.widget) {
            Some(NativeWidget::Surface(view)) => view.surface_role(),
            _ => None,
        }
    }

    /// The SF Symbol image `id` shows, if it shows an icon.
    pub fn image_symbol(&self, id: WidgetId) -> Option<String> {
        let st = self.shared.state.borrow();
        match st.widgets.get(&id).map(|e| &e.widget) {
            Some(NativeWidget::Image(view)) => view.symbol(),
            _ => None,
        }
    }

    /// Forget the positions saved under split autosave name `name`.
    pub fn forget_split_positions(name: &str) {
        super::split::forget_state(name);
    }

    /// The frame, in `window`'s coordinates (y up), of the view AppKit
    /// shows for the toolbar item with identifier `identifier` (see
    /// [`MacosTestDriver::toolbar_order`]), when it is on screen.
    pub fn toolbar_item_frame(
        &self,
        window: WindowId,
        identifier: &str,
    ) -> Option<objc2_foundation::NSRect> {
        let host = self.window(window)?;
        let toolbar = self.shared.native_toolbar(window)?;
        let item = toolbar
            .items()
            .iter()
            .find(|i| i.itemIdentifier().to_string() == identifier)?;
        let view = item.view().or_else(|| item_viewer(&host, &item))?;
        Some(view.convertRect_toView(view.bounds(), None))
    }

    /// The layout metrics this backend reports to the core
    /// (`PlatformMetrics::layout_metrics`), measured from AppKit's
    /// containers.
    pub fn layout_metrics(&self) -> aluminium_core::theme::LayoutMetrics {
        use aluminium_core::metrics::PlatformMetrics;
        let metrics = super::metrics::MacMetrics::new(
            self.mtm,
            super::metrics::MetricsCache::default(),
            crate::measure::MacTextMeasurer::new(),
        );
        metrics.layout_metrics()
    }

    /// The sidebar row height for the user's sidebar icon size.
    pub fn sidebar_row_height(&self) -> f32 {
        super::metrics::sidebar_row_height(self.mtm)
    }

    /// Lay out with a particular scroller style without changing the
    /// system preference. Set the native scroll views' style separately.
    pub fn set_scroller_style(&mut self, style: objc2_app_kit::NSScrollerStyle) {
        self.shared.set_scroller_style(style);
    }

    /// The app's observer of changes to the preferred scroller style.
    pub fn scroller_observer(
        &self,
    ) -> Retained<objc2::runtime::ProtocolObject<dyn objc2_foundation::NSObjectProtocol>> {
        let st = self.shared.state.borrow();
        st.environment_observers
            .as_ref()
            .unwrap()
            .scroller
            .1
            .clone()
    }

    /// The scroll bar's `(gutter, overlay)` for the user's scroller style.
    pub fn scroll_gutter(&self) -> (f32, bool) {
        let metrics = self.core().metrics().scroll_metrics();
        (metrics.gutter, metrics.overlay)
    }

    /// The control metrics this backend reports for `kind` at `size`,
    /// probed from a fresh AppKit control.
    pub fn control_metrics(
        &self,
        kind: aluminium_core::WidgetKind,
        size: aluminium_core::ControlSize,
    ) -> aluminium_core::metrics::ControlMetrics {
        use aluminium_core::metrics::PlatformMetrics;
        super::metrics::MacMetrics::new(
            self.mtm,
            super::metrics::MetricsCache::default(),
            crate::measure::MacTextMeasurer::new(),
        )
        .control_metrics(kind, size)
    }

    /// The SF Symbol this backend shows for `icon`.
    pub fn sf_symbol(icon: aluminium_core::Icon) -> Option<&'static str> {
        super::icons::sf_symbol(icon)
    }

    /// The identifiers of `window`'s toolbar items, in display order
    /// (`aluminium.item.<id>`, AppKit's space identifiers, and
    /// `aluminium.tracking-separator`).
    pub fn toolbar_order(&self, window: WindowId) -> Vec<String> {
        self.shared
            .toolbar_delegate(window)
            .map(|d| d.order())
            .unwrap_or_default()
    }

    /// Click toolbar item `item` of `window` as the user does: a press and
    /// release on its view in the title bar, delivered through
    /// `-[NSApplication sendEvent:]`. An item with no view on screen (in
    /// the overflow menu, or a toolbar AppKit has not laid out) is
    /// activated through its menu form, as choosing it from the overflow
    /// menu does. A disabled item does nothing.
    pub fn click_toolbar_item(
        &mut self,
        window: WindowId,
        item: ToolbarItemId,
    ) -> Result<(), String> {
        let native = self
            .toolbar_item(window, item)
            .ok_or_else(|| format!("window {} has no toolbar item {}", window.0, item.0))?;
        // A disabled item ignores the click, as for a user.
        if !native.isEnabled() {
            return Ok(());
        }
        let host = self
            .window(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        // The item's view: its own (a toggle), or the viewer AppKit made
        // for it, found by its frame's owner chain.
        let view = native.view().or_else(|| item_viewer(&host, &native));
        if let Some(view) =
            view.filter(|v| v.window().is_some() && !v.isHiddenOrHasHiddenAncestor())
        {
            let bounds = view.bounds();
            let centre = view.convertPoint_toView(
                objc2_foundation::NSPoint::new(bounds.size.width / 2.0, bounds.size.height / 2.0),
                None,
            );
            self.click_at_window_point(&host, centre)?;
            return Ok(());
        }
        let menu_item = native
            .menuFormRepresentation()
            .ok_or("the toolbar item is not on screen and has no menu form")?;
        let target = menu_item.target().or_else(|| native.target());
        let action = menu_item.action().or_else(|| native.action());
        if let (Some(target), Some(action)) = (target, action) {
            // SAFETY: the item's action takes the sender.
            unsafe {
                NSApplication::sharedApplication(self.mtm).sendAction_to_from(
                    action,
                    Some(&target),
                    Some(&native),
                )
            };
        }
        Ok(())
    }

    /// Type `text` into the native search field of the toolbar's search
    /// item (an `NSSearchToolbarItem`), as a user does: the field takes
    /// focus and `text` replaces what it holds, after which AppKit sends
    /// the field's action, reported as `ToolbarSearchChanged`. A disabled
    /// item ignores it, as for a user. Errors when the item is not a
    /// search item or its field is not on screen (in the overflow menu).
    pub fn type_in_toolbar_search(
        &mut self,
        window: WindowId,
        item: ToolbarItemId,
        text: &str,
    ) -> Result<(), String> {
        let native = self
            .toolbar_item(window, item)
            .ok_or_else(|| format!("window {} has no toolbar item {}", window.0, item.0))?;
        let search = native
            .downcast::<NSSearchToolbarItem>()
            .map_err(|_| format!("toolbar item {} is not a search field", item.0))?;
        if !search.isEnabled() {
            return Ok(());
        }
        let field = search.searchField();
        let shown = |field: &objc2_app_kit::NSSearchField| {
            field.window().is_some() && !field.isHiddenOrHasHiddenAncestor()
        };
        if !shown(&field) {
            // A narrow toolbar (macOS 26) shows the item as its search
            // button: the user clicks it and the field expands. AppKit's
            // own action for that click.
            search.beginSearchInteraction();
            let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while !shown(&field) && std::time::Instant::now() < until {
                self.pump(std::time::Duration::from_millis(50));
            }
        }
        if !shown(&field) {
            return Err(format!(
                "the search field of toolbar item {} is not on screen",
                item.0
            ));
        }
        if !self.type_into(&field, text) {
            return Err(format!(
                "the search field of toolbar item {} did not take focus",
                item.0
            ));
        }
        Ok(())
    }

    /// The messages web view `id`'s page received from the app
    /// (`PostWebMessage`), in order, as the page's bridge logged them: a
    /// message counts once it reached a loaded page's `window.aluminium`
    /// (one queued while the page loads, once it has loaded). `None` for a
    /// widget that is not a web view.
    pub fn page_messages(&self, id: WidgetId) -> Option<Vec<String>> {
        match &self.shared.state.borrow().widgets.get(&id)?.widget {
            NativeWidget::WebView(web) => Some(web.received().to_vec()),
            _ => None,
        }
    }

    /// The insets `window`'s title bar and toolbar cover, read from AppKit
    /// now (the content view less `contentLayoutRect`, 32pt at the top on
    /// macOS 27): what the backend reports with `WindowInsetsChanged`.
    /// Zero for a window whose content starts below its title bar (any
    /// style but `FullSizeContent`), as the backend reports none for it.
    /// `None` for a window that is not open.
    pub fn window_insets(&self, window: WindowId) -> Option<WindowInsets> {
        let state = self.shared.state.borrow();
        let entry = state.windows.get(&window)?;
        Some(
            if entry.style == aluminium_core::WindowStyle::FullSizeContent {
                super::window::content_insets(&entry.window)
            } else {
                WindowInsets::ZERO
            },
        )
    }

    /// A left click at `point` (window coordinates, y-up) in `window`.
    fn click_at_window_point(
        &mut self,
        window: &NSWindow,
        point: objc2_foundation::NSPoint,
    ) -> Result<(), String> {
        let make = |kind| {
            NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind,
                point,
                NSEventModifierFlags::empty(),
                0.0,
                window.windowNumber(),
                None,
                0,
                1,
                1.0,
            )
            .ok_or("no mouse event")
        };
        let down = make(NSEventType::LeftMouseDown)?;
        let up = make(NSEventType::LeftMouseUp)?;
        let app = NSApplication::sharedApplication(self.mtm);
        // A button tracks the press in its own loop: the release is
        // already queued for it.
        app.postEvent_atStart(&up, false);
        app.sendEvent(&down);
        Ok(())
    }

    /// Drag divider `divider` of split view `id` to `position` points from
    /// its leading edge: a press on the divider, a drag and a release,
    /// delivered through `-[NSApplication sendEvent:]` (the drag and the
    /// release are queued for the divider's tracking loop).
    ///
    /// Panes hosted in a window's sidebar layout have AppKit's divider,
    /// whose tracking reads the real mouse buttons, so no synthetic drag
    /// moves it: the divider is moved as that tracking moves it
    /// (`setPosition:ofDividerAtIndex:`), clamped to the panes' limits.
    /// An error when it does not move from where it was and is not at
    /// `position`.
    pub fn drag_split_divider(
        &mut self,
        id: WidgetId,
        divider: usize,
        position: f32,
    ) -> Result<(), String> {
        let split = {
            let st = self.shared.state.borrow();
            match st.widgets.get(&id).map(|e| &e.widget) {
                Some(NativeWidget::SplitView(split)) => split.clone(),
                Some(_) => return Err(format!("{id} is not a split view")),
                None => return Err(format!("no widget {id}")),
            }
        };
        let window = split.window().ok_or("the split view is in no window")?;
        let at = split
            .divider_x(divider)
            .ok_or_else(|| format!("{id} shows no divider {divider}"))?;
        if let Some(hosted) = split.hosted_in() {
            return self.drag_hosted_divider(hosted, divider, f64::from(position));
        }
        let height = split.bounds().size.height / 2.0;
        let point = |x: f32| {
            split.convertPoint_toView(objc2_foundation::NSPoint::new(f64::from(x), height), None)
        };
        let make = |kind, x: f32| {
            NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind,
                point(x),
                NSEventModifierFlags::empty(),
                0.0,
                window.windowNumber(),
                None,
                0,
                1,
                1.0,
            )
            .ok_or("no mouse event")
        };
        // Grab the divider's middle (it is 1 pt wide).
        let grab = at + SPLIT_GRAB;
        let down = make(NSEventType::LeftMouseDown, grab)?;
        let drag = make(NSEventType::LeftMouseDragged, position + SPLIT_GRAB)?;
        let up = make(NSEventType::LeftMouseUp, position + SPLIT_GRAB)?;
        let app = NSApplication::sharedApplication(self.mtm);
        app.postEvent_atStart(&drag, false);
        app.postEvent_atStart(&up, false);
        app.sendEvent(&down);
        Ok(())
    }

    /// `drag_split_divider` on panes hosted in `window`'s sidebar layout:
    /// the divider after pane `divider` moved to `position` (the end of
    /// the pane's slot, as the end of its container).
    fn drag_hosted_divider(
        &mut self,
        window: WindowId,
        divider: usize,
        position: f64,
    ) -> Result<(), String> {
        let controller = self
            .sidebar_controller(window)
            .ok_or("the hosted split view has no controller")?;
        let split = controller.splitView();
        let end = |split: &objc2_app_kit::NSSplitView| {
            let views = split.arrangedSubviews();
            (divider < views.count()).then(|| {
                let frame = views.objectAtIndex(divider).frame();
                frame.origin.x + frame.size.width
            })
        };
        let at = end(&split).ok_or_else(|| format!("no divider {divider}"))?;
        split.setPosition_ofDividerAtIndex(position, divider as isize);
        split.layoutSubtreeIfNeeded();
        let now = end(&split).ok_or_else(|| format!("no divider {divider}"))?;
        if (now - position).abs() < 0.5 || (now - at).abs() >= 0.5 {
            Ok(())
        } else {
            Err(format!(
                "divider {divider} stayed at {at} (asked for {position})"
            ))
        }
    }

    /// The x of divider `divider` of split view `id`, in its coordinates.
    pub fn split_divider_x(&self, id: WidgetId, divider: usize) -> Option<f32> {
        let st = self.shared.state.borrow();
        match st.widgets.get(&id).map(|e| &e.widget) {
            Some(NativeWidget::SplitView(split)) => split.divider_x(divider),
            _ => None,
        }
    }

    /// The `NSSplitViewController` hosting `window`'s root split view
    /// with the native sidebar layout, if it does (`sidebar.rs`).
    pub fn sidebar_controller(
        &self,
        window: WindowId,
    ) -> Option<Retained<objc2_app_kit::NSSplitViewController>> {
        self.shared
            .sidebar_host_of(window)
            .map(|host| host.controller.clone())
    }

    /// The notification observer of `window`'s hosted sidebar layout,
    /// which follows the split view's resizes, if the window hosts one.
    pub fn sidebar_observer(
        &self,
        window: WindowId,
    ) -> Option<Retained<objc2::runtime::ProtocolObject<dyn objc2_foundation::NSObjectProtocol>>>
    {
        let st = self.shared.state.borrow();
        st.windows
            .get(&window)?
            .sidebar
            .as_ref()
            .map(|h| h.observer())
    }

    /// The root view of `window`: where the core's frames are relative
    /// to (the content view, except under a hosted sidebar layout).
    pub fn root_view(&self, window: WindowId) -> Option<Retained<NSView>> {
        let st = self.shared.state.borrow();
        st.windows
            .get(&window)
            .map(|entry| entry.root.clone().into_super())
    }

    /// The pane containers of split view `id`.
    pub fn split_panes(&self, id: WidgetId) -> Vec<Retained<NSView>> {
        let st = self.shared.state.borrow();
        match st.widgets.get(&id).map(|e| &e.widget) {
            Some(NativeWidget::SplitView(split)) => {
                split.panes().into_iter().map(|p| p.into_super()).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Take the pointer away from `window` as the system does when another
    /// window takes over: a panel becomes key for a moment, so `window`
    /// resigns key (AppKit's `resignKeyWindow`), which ends its capture
    /// with `Cancel`; then `window` is made key again. Any button the
    /// driver held is released with it.
    ///
    /// Only a key window can resign, so `window` is made key first. An
    /// error, not `Ok`, when it cannot be, when it does not resign, or when
    /// a capture it held is still held afterwards: the `Cancel` was not
    /// delivered.
    pub fn take_pointer(&mut self, window: WindowId) -> Result<(), String> {
        let host = self
            .window(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        if !host.isKeyWindow() {
            #[allow(deprecated)]
            NSApplication::sharedApplication(self.mtm).activateIgnoringOtherApps(true);
            host.makeKeyAndOrderFront(None);
            let deadline = Instant::now() + Duration::from_secs(2);
            while !host.isKeyWindow() && Instant::now() < deadline {
                self.pump(Duration::from_millis(20));
            }
            if !host.isKeyWindow() {
                return Err(format!(
                    "window {} is not key and could not be made key, so it cannot lose the pointer",
                    window.0
                ));
            }
        }
        let captured_here = |driver: &Self| {
            let capture = driver.shared.state.borrow().pointer_capture.map(|c| c.id);
            capture
                .and_then(|id| driver.shared.window_of(id))
                .is_some_and(|w| std::ptr::eq(&*w, &*host))
        };
        let had_capture = captured_here(self);
        let panel = objc2_app_kit::NSPanel::initWithContentRect_styleMask_backing_defer(
            <objc2_app_kit::NSPanel as objc2::MainThreadOnly>::alloc(self.mtm),
            objc2_foundation::NSRect::new(
                objc2_foundation::NSPoint::new(0.0, 0.0),
                objc2_foundation::NSSize::new(10.0, 10.0),
            ),
            objc2_app_kit::NSWindowStyleMask::Titled,
            objc2_app_kit::NSBackingStoreType::Buffered,
            false,
        );
        // SAFETY: the panel is closed and released here, not by AppKit.
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setAlphaValue(0.0);
        panel.makeKeyAndOrderFront(None);
        let deadline = Instant::now() + Duration::from_secs(2);
        while host.isKeyWindow() && Instant::now() < deadline {
            self.pump(Duration::from_millis(20));
        }
        let resigned = !host.isKeyWindow();
        panel.orderOut(None);
        panel.close();
        host.makeKeyAndOrderFront(None);
        self.pump(Duration::from_millis(50));
        if !resigned {
            return Err("the window did not resign key".into());
        }
        if had_capture && captured_here(self) {
            return Err("the window resigned key but kept its pointer capture".into());
        }
        self.held.clear();
        self.released_in_tracking.clear();
        Ok(())
    }

    /// The window's content as AppKit draws it, at its backing scale:
    /// `cacheDisplayInRect:toBitmapImageRep:` on the content view,
    /// composited over the window's background colour. Focus and state are
    /// untouched.
    pub fn capture_window(&self, window: WindowId) -> Result<WindowCapture, String> {
        let native = self
            .window(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        let view = native
            .contentView()
            .ok_or("the window has no content view")?;
        // A cell grid's cursor does not blink in a capture (WAVE6.md §6.9).
        super::cell_grid::set_steady_cursor(true);
        let capture = render_view(&native, &view, false);
        super::cell_grid::set_steady_cursor(false);
        capture
    }
}

impl MacosTestDriver {
    /// Run `draw` with the glass under `view` hidden. macOS 26 caches glass as
    /// opaque white, in a dark appearance too, where the text on it is white: a
    /// capture of an alert or a menu leaves it out and has the opaque window
    /// background instead. `NSGlassView` is an AppKit class, matched by name;
    /// macOS 27 has none there.
    pub fn without_glass<T>(view: &NSView, draw: impl FnOnce() -> T) -> T {
        fn visible_glass(view: &NSView, out: &mut Vec<Retained<NSView>>) {
            for sub in view.subviews().iter().filter(|v| !v.isHidden()) {
                if sub.class().name().to_string_lossy().contains("NSGlassView") {
                    out.push(sub);
                } else {
                    visible_glass(&sub, out);
                }
            }
        }
        let mut glass = Vec::new();
        visible_glass(view, &mut glass);
        glass.iter().for_each(|v| v.setHidden(true));
        view.displayIfNeeded();
        let drawn = draw();
        glass.iter().for_each(|v| v.setHidden(false));
        drawn
    }
}

/// A whole window (its frame view: a menu's, a panel's) as AppKit draws
/// it, composited over its background colour.
pub(super) fn render_window(native: &NSWindow) -> Result<WindowCapture, String> {
    let content = native
        .contentView()
        .ok_or("the window has no content view")?;
    // SAFETY: `superview` is a weak property; the window is on screen.
    let frame = unsafe { content.superview() }.unwrap_or(content);
    MacosTestDriver::without_glass(&frame, || render_view(native, &frame, true))
}

/// `view` of `native` rendered with `cacheDisplayInRect:toBitmapImageRep:`,
/// composited over the window's background colour, or with `clear_is_window`
/// over the window background colour where that is clear (a menu's).
fn render_view(
    native: &NSWindow,
    view: &NSView,
    clear_is_window: bool,
) -> Result<WindowCapture, String> {
    {
        view.displayIfNeeded();
        let bounds = view.bounds();
        let rep = view
            .bitmapImageRepForCachingDisplayInRect(bounds)
            .ok_or("AppKit gave no bitmap for the view")?;
        view.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
        let background = super::color::with_appearance(
            &objc2_app_kit::NSAppearanceCustomization::effectiveAppearance(native),
            || {
                // A menu's window is clear behind its material: its
                // opaque fallback is the window background.
                let colour = native.backgroundColor();
                let colour = if clear_is_window && colour.alphaComponent() < 0.5 {
                    objc2_app_kit::NSColor::windowBackgroundColor()
                } else {
                    colour
                };
                colour
                    .colorUsingColorSpace(&objc2_app_kit::NSColorSpace::sRGBColorSpace())
                    .map(|c| [c.redComponent(), c.greenComponent(), c.blueComponent()])
            },
        )
        .unwrap_or([1.0, 1.0, 1.0]);
        rgba_of(&rep, background)
    }
}

/// How far into a 1 pt divider a drag grabs it.
const SPLIT_GRAB: f32 = 0.5;

/// The view AppKit made for a toolbar item without one of its own: the
/// toolbar's item viewer whose item it is, searched in the window's frame
/// view (AppKit's private `NSToolbarItemViewer`, which answers `item`).
fn item_viewer(window: &NSWindow, item: &objc2_app_kit::NSToolbarItem) -> Option<Retained<NSView>> {
    // SAFETY: `superview` is a weak property; the content view is retained.
    let frame = unsafe { window.contentView()?.superview() }?;
    let mut stack = vec![frame];
    while let Some(view) = stack.pop() {
        let name = view.class().name().to_string_lossy().into_owned();
        if name.contains("ToolbarItemViewer") && view.respondsToSelector(objc2::sel!(item)) {
            // SAFETY: the viewer's `item` returns its NSToolbarItem.
            let viewed: Option<Retained<objc2_app_kit::NSToolbarItem>> =
                unsafe { msg_send![&*view, item] };
            if viewed.is_some_and(|v| std::ptr::eq(&*v, item)) {
                return Some(view);
            }
        }
        stack.extend(view.subviews().iter());
    }
    None
}

/// An 8-bit RGBA copy of `rep`, un-premultiplied and composited over
/// `background` (sRGB, 0 to 1), as the window server shows it.
fn rgba_of(
    rep: &objc2_app_kit::NSBitmapImageRep,
    background: [f64; 3],
) -> Result<WindowCapture, String> {
    use objc2_app_kit::NSBitmapFormat;
    let (w, h) = (rep.pixelsWide() as usize, rep.pixelsHigh() as usize);
    let (spp, bpp, stride) = (
        rep.samplesPerPixel() as usize,
        rep.bitsPerPixel() as usize,
        rep.bytesPerRow() as usize,
    );
    if bpp != 32 || !(spp == 4 || spp == 3) {
        return Err(format!(
            "unsupported bitmap: {bpp} bits, {spp} samples per pixel"
        ));
    }
    let format = rep.bitmapFormat();
    // SAFETY: the rep owns `stride * h` bytes of meshed pixel data.
    let data = unsafe { std::slice::from_raw_parts(rep.bitmapData(), stride * h) };
    let alpha_first = format.contains(NSBitmapFormat::AlphaFirst);
    let premultiplied = !format.contains(NSBitmapFormat::AlphaNonpremultiplied);
    let bg = background.map(|c| c.clamp(0.0, 1.0) * 255.0);
    let mut pixels = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let p = &data[y * stride + x * 4..y * stride + x * 4 + 4];
            let (r, g, b, a) = match (alpha_first, spp) {
                (_, 3) => (p[0], p[1], p[2], 255),
                (true, _) => (p[1], p[2], p[3], p[0]),
                (false, _) => (p[0], p[1], p[2], p[3]),
            };
            let alpha = f64::from(a) / 255.0;
            let over = |c: u8, bg: f64| {
                let c = f64::from(c);
                let straight = if premultiplied { c } else { c * alpha };
                (straight + bg * (1.0 - alpha)).round().clamp(0.0, 255.0) as u8
            };
            pixels.extend_from_slice(&[over(r, bg[0]), over(g, bg[1]), over(b, bg[2]), 255]);
        }
    }
    Ok(WindowCapture::new(w as u32, h as u32, pixels))
}

#[cfg(test)]
mod tests {
    use super::{plan_composition, EditorSnapshot};

    fn utf16(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    /// Apply a plan to the snapshot's text, as the editor would.
    fn apply(snapshot: &EditorSnapshot, target: &str) -> String {
        let (range, inserted) = plan_composition(snapshot, target).expect("plan");
        let mut text = snapshot.text.clone();
        text.splice(
            range.location..range.location + range.length,
            utf16(&inserted),
        );
        String::from_utf16(&text).unwrap()
    }

    fn plain(text: &str) -> EditorSnapshot {
        EditorSnapshot {
            text: utf16(text),
            marked: None,
        }
    }

    #[test]
    fn a_plan_reaches_the_target_from_any_composition() {
        for (text, marked, target) in [
            ("draft", None, "draftか"),             // extends the text
            ("draftか", Some((5, 1)), "draftかん"), // grows the marked text
            ("draft", None, "x"),                   // replaces it all
            ("x", Some((0, 1)), "draft漢"),         // commits over a replacement
            ("draft", None, "dr仮"),                // replaces a tail
            ("draft", None, "drXaft"),              // in the middle
            ("drXaft", Some((2, 1)), "drXYaft"),    // grows mid-text marked text
            ("a🦊b", None, "a🦊😀b"),               // after a surrogate pair
            ("😀", None, "😃"),                     // shares half a pair
            ("😀x", Some((2, 1)), "😀"),            // empties the marked text
        ] {
            let snapshot = EditorSnapshot {
                text: utf16(text),
                marked,
            };
            assert_eq!(
                apply(&snapshot, target),
                target,
                "{text:?} {marked:?} -> {target:?}"
            );
        }
    }

    #[test]
    fn a_plan_never_splits_a_surrogate_pair() {
        let (range, inserted) = plan_composition(&plain("😀"), "😃").unwrap();
        assert_eq!((range.location, range.length), (0, 2));
        assert_eq!(inserted, "😃");
    }

    /// The marked text is whole grapheme clusters: an accent composed onto
    /// a letter marks the letter with it, and a ZWJ sequence growing out
    /// of an emoji marks the whole sequence.
    #[test]
    fn a_plan_marks_whole_grapheme_clusters() {
        for (text, target, range, marked) in [
            ("cafe", "cafe\u{301}", (3, 1), "e\u{301}"),
            (
                "cafe\u{301}!",
                "cafe\u{301}\u{323}!",
                (3, 2),
                "e\u{301}\u{323}",
            ),
            ("a👩b", "a👩\u{200d}🔬b", (1, 2), "👩\u{200d}🔬"),
            ("a👩\u{200d}🔬b", "a👩\u{200d}🚀b", (1, 5), "👩\u{200d}🚀"),
            ("x🇫🇷", "x🇫🇮", (1, 4), "🇫🇮"),
        ] {
            let (got, inserted) = plan_composition(&plain(text), target).unwrap();
            assert_eq!(
                ((got.location, got.length), inserted.as_str()),
                (range, marked),
                "{text:?} -> {target:?}"
            );
            assert_eq!(apply(&plain(text), target), target);
        }
        // Growing a marked accent keeps the whole cluster marked.
        let snapshot = EditorSnapshot {
            text: utf16("cafe\u{301}"),
            marked: Some((3, 2)),
        };
        let (got, inserted) = plan_composition(&snapshot, "cafe\u{301}\u{323}").unwrap();
        assert_eq!((got.location, got.length), (3, 2));
        assert_eq!(inserted, "e\u{301}\u{323}");
    }

    #[test]
    fn a_plan_keeps_text_outside_the_change() {
        let (range, inserted) = plan_composition(&plain("draft"), "drXaft").unwrap();
        assert_eq!((range.location, range.length), (2, 0));
        assert_eq!(inserted, "X");
    }
}
