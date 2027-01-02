//! Keyboard focus and hardware keys in a UIKit window. Text controls
//! remain first responders while editing. For controls without an editor
//! the window takes first responder and routes keys in subview order.
use super::*;
use aluminium_core::protocol::{TextTabKey, TextTabPress};
use aluminium_core::{ButtonRole, Key, Modifiers, Shortcut};
use objc2::runtime::Bool;
use objc2_foundation::{NSDate, NSRunLoop, NSRunLoopCommonModes, NSTimer};
use objc2_ui_kit::{
    UIEvent, UIFocusUpdateContext, UIKey, UIKeyModifierFlags as Flags, UIKeyboardHIDUsage as Hid,
    UIPressPhase, UIPressesEvent, UISceneActivationState,
};

#[derive(Default)]
pub(super) struct Input {
    pub disabled: bool,
    pub focusable: bool,
    pub clickable: bool,
    pub modal: bool,
    pub shortcut: Option<Shortcut>,
    pub role: Option<ButtonRole>,
    /// `Prop::AccessibilityHidden`: no button to a user (a popover's scrim).
    pub unseen: bool,
    /// `Prop::TextTabKey` of a text area.
    pub tab_key: TextTabKey,
}

define_class!(
    // SAFETY: the subclass adds no storage and forwards unhandled events.
    #[unsafe(super(UIWindow))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumWindow"]
    pub(super) struct AppWindow;

    impl AppWindow {
        #[unsafe(method(canBecomeFirstResponder))]
        fn takes_keys(&self) -> bool { true }

        #[unsafe(method(sendEvent:))]
        fn send(&self, event: &UIEvent) {
            if let Some(presses) = event.downcast_ref::<UIPressesEvent>() {
                if self.dispatch_presses(presses) {
                    return;
                }
            }
            // SAFETY: the original UIEvent goes to UIWindow on the main thread.
            unsafe { let _: () = msg_send![super(self), sendEvent: event]; }
        }

        /// With the keys of a hardware keyboard too, nothing behind a page's
        /// `prompt` can be reached.
        #[unsafe(method(shouldUpdateFocusInContext:))]
        fn may_move_focus(&self, context: &UIFocusUpdateContext) -> Bool {
            let state = RUNNING.get();
            let prompt = state.and_then(|state| state.prompt_in(state.window_id(self)?));
            if let Some(prompt) = prompt {
                let next = context.nextFocusedView();
                return Bool::new(next.is_none_or(|next| next.isDescendantOfView(&prompt)));
            }
            // SAFETY: the inherited implementation.
            unsafe { msg_send![super(self), shouldUpdateFocusInContext: context] }
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign(&self) -> bool {
            // SAFETY: the inherited implementation.
            let resigned: bool = unsafe { msg_send![super(self), resignFirstResponder] };
            if let Some(window) = RUNNING.get().and_then(|state| state.window_id(self)) {
                // Who takes over is known once UIKit is done.
                let block = RcBlock::new(move || {
                    if let Some(state) = RUNNING.get() {
                        state.page_took_focus(window);
                    }
                });
                // SAFETY: the block is made, run and released on the main
                // thread, whose run loop this is.
                unsafe { NSRunLoop::mainRunLoop().performBlock(&block) };
            }
            resigned
        }
    }
);

impl AppWindow {
    fn dispatch_presses(&self, presses: &UIPressesEvent) -> bool {
        let Some(state) = RUNNING.get() else {
            return false;
        };
        let Some(window) = state.window_id(self) else {
            return false;
        };
        if let Some(prompt) = state.prompt_in(window) {
            prompt.hold_focus();
        }
        // Also from a modifier alone, pressed or released.
        state.repeat_with(modifiers(presses.modifierFlags()));
        let mut handled = false;
        for press in presses.allPresses().iter() {
            let Some(event) = press.key(state.mtm) else {
                continue;
            };
            match press.phase() {
                UIPressPhase::Began => {
                    if let Some((key, mods)) = translate(&event) {
                        state.begin_repeat(window, event.keyCode(), key, mods);
                        handled |= state.key_press(window, key, mods);
                    }
                }
                UIPressPhase::Ended | UIPressPhase::Cancelled => {
                    state.end_repeat(event.keyCode());
                }
                _ => {}
            }
        }
        handled
    }

    pub(super) fn make(mtm: MainThreadMarker, scene: Option<&UIWindowScene>) -> Retained<UIWindow> {
        // SAFETY: UIWindow initializers, with a live scene or a zero
        // frame until the next scene attaches.
        let window: Retained<Self> = unsafe {
            match scene {
                Some(scene) => msg_send![Self::alloc(mtm), initWithWindowScene: scene],
                None => msg_send![Self::alloc(mtm), initWithFrame: CGRect::ZERO],
            }
        };
        window.into_super()
    }
}

fn modifiers(flags: Flags) -> Modifiers {
    let mut modifiers = Modifiers::NONE;
    for (flag, bit) in [
        (Flags::Shift, Modifiers::SHIFT),
        (Flags::Alternate, Modifiers::ALT),
        (Flags::Control, Modifiers::CONTROL),
        (Flags::Command, Modifiers::META),
    ] {
        if flags.contains(flag) {
            modifiers |= bit;
        }
    }
    modifiers
}

fn translate(event: &UIKey) -> Option<(Key, Modifiers)> {
    let key = match event.keyCode() {
        Hid::KeyboardReturnOrEnter | Hid::KeypadEnter | Hid::KeyboardReturn => Key::Enter,
        Hid::KeyboardEscape => Key::Escape,
        Hid::KeyboardTab => Key::Tab,
        Hid::KeyboardSpacebar => Key::Space,
        Hid::KeyboardDeleteOrBackspace => Key::Backspace,
        Hid::KeyboardDeleteForward => Key::Delete,
        Hid::KeyboardLeftArrow => Key::ArrowLeft,
        Hid::KeyboardRightArrow => Key::ArrowRight,
        Hid::KeyboardUpArrow => Key::ArrowUp,
        Hid::KeyboardDownArrow => Key::ArrowDown,
        Hid::KeyboardHome => Key::Home,
        Hid::KeyboardEnd => Key::End,
        Hid::KeyboardPageUp => Key::PageUp,
        Hid::KeyboardPageDown => Key::PageDown,
        Hid::KeyboardInsert => Key::Insert,
        code if (Hid::KeyboardF1.0..=Hid::KeyboardF12.0).contains(&code.0) => {
            Key::F((code.0 - Hid::KeyboardF1.0 + 1) as u8)
        }
        code if (Hid::KeyboardF13.0..=Hid::KeyboardF24.0).contains(&code.0) => {
            Key::F((code.0 - Hid::KeyboardF13.0 + 13) as u8)
        }
        _ => {
            let chars = event.charactersIgnoringModifiers().to_string();
            let mut chars = chars.chars();
            let c = chars.next()?;
            if c.is_control() || chars.next().is_some() {
                return None;
            }
            Key::Character(c.to_lowercase().next()?)
        }
    };
    Some((key, modifiers(event.modifierFlags())))
}

fn editing(key: Key, mods: Modifiers) -> bool {
    let plain = (mods | Modifiers::SHIFT) == Modifiers::SHIFT;
    match key {
        Key::Character(c) => {
            plain
                || ((mods == Modifiers::META || mods == Modifiers::META | Modifiers::SHIFT)
                    && "acvxz".contains(c))
                || (mods == Modifiers::CONTROL && "abdefhknoptvy".contains(c))
        }
        Key::Space => plain,
        Key::ArrowDown
        | Key::ArrowUp
        | Key::ArrowLeft
        | Key::ArrowRight
        | Key::PageUp
        | Key::PageDown
        | Key::Home
        | Key::End
        | Key::Backspace
        | Key::Delete => true,
        _ => false,
    }
}

/// Hidden itself, or in a view that is.
pub(super) fn is_hidden(view: &UIView) -> bool {
    let mut up: Option<Retained<UIView>> = Some(Retained::from(view));
    while let Some(view) = up {
        if view.isHidden() {
            return true;
        }
        up = view.superview();
    }
    false
}

impl WidgetEntry {
    fn focusable(&self) -> bool {
        !self.input.disabled
            && match self.kind {
                WidgetKind::Surface => self.input.focusable,
                WidgetKind::Button
                | WidgetKind::TextInput
                | WidgetKind::TextArea
                | WidgetKind::NumberInput
                | WidgetKind::Select
                | WidgetKind::RadioGroup
                | WidgetKind::Switch
                | WidgetKind::Checkbox
                | WidgetKind::Slider => true,
                _ => false,
            }
    }

    pub(super) fn editor(&self) -> Option<Retained<UIView>> {
        let view: &UIView = match &self.native {
            NativeWidget::NumberInput { field, .. } | NativeWidget::TextInput(field) => field,
            NativeWidget::TextArea(area) => area,
            _ => return None,
        };
        Some(Retained::from(view))
    }

    fn is_page(&self) -> bool {
        matches!(self.native, NativeWidget::WebView(_))
    }
}

// UIKit reports the lifetime of a physical press. Stationary is a
// snapshot, not a repeat tick. Only a focused surface needs our ticks:
// UIKit owns key repetition for native editors.
pub(super) struct Repeat {
    code: Hid,
    /// Those held now, not those of the first press.
    modifiers: Modifiers,
    timer: Retained<NSTimer>,
}

impl Drop for Repeat {
    fn drop(&mut self) {
        self.timer.invalidate();
    }
}

impl Shared {
    pub(super) fn end_repeat(&self, code: Hid) {
        if self
            .repeat
            .borrow()
            .as_ref()
            .is_some_and(|r| r.code == code)
        {
            self.repeat.take();
        }
    }

    /// The modifiers held have changed. No key repeats with Command: UIKit
    /// may not report its release.
    fn repeat_with(&self, modifiers: Modifiers) {
        let mut repeat = self.repeat.borrow_mut();
        if modifiers.contains(Modifiers::META) {
            *repeat = None;
        } else if let Some(repeat) = &mut *repeat {
            repeat.modifiers = modifiers;
        }
    }

    pub(super) fn begin_repeat(
        self: &Rc<Self>,
        window: WindowId,
        code: Hid,
        key: Key,
        modifiers: Modifiers,
    ) {
        self.repeat.take();
        if modifiers.contains(Modifiers::META) {
            return;
        }
        let Some(id) = self.focused.get() else { return };
        if self
            .widgets
            .borrow()
            .get(&id.0)
            .is_none_or(|e| e.kind != WidgetKind::Surface)
            || !self.order(window).contains(&id)
        {
            return;
        }
        let weak = Rc::downgrade(self);
        let tick = RcBlock::new(move |_: NonNull<NSTimer>| {
            let Some(state) = weak.upgrade() else { return };
            let active = state.windows.borrow().get(&window.0).is_some_and(|w| {
                w.window.isKeyWindow()
                    && w.window.windowScene().is_some_and(|scene| {
                        scene.activationState() == UISceneActivationState::ForegroundActive
                    })
            });
            let modifiers = state.repeat.borrow().as_ref().map(|r| r.modifiers);
            match modifiers {
                Some(modifiers)
                    if active
                        && state.focused.get() == Some(id)
                        && state.order(window).contains(&id)
                        && !state.is_covered(window)
                        && state.page_with_focus(window).is_none() =>
                {
                    state.dispatch(Event::KeyDown { id, key, modifiers });
                }
                _ => drop(state.repeat.take()),
            }
        });
        // SAFETY: NSTimer copies the block and calls it only on the main run loop.
        let timer = unsafe {
            let timer = NSTimer::timerWithTimeInterval_repeats_block(0.05, true, &tick);
            timer.setFireDate(&NSDate::dateWithTimeIntervalSinceNow(0.45));
            NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
            timer
        };
        self.repeat.replace(Some(Repeat {
            code,
            modifiers,
            timer,
        }));
    }

    /// The web view of `window` whose page has the focus, unless a modal
    /// surface is over it.
    fn page_with_focus(&self, window: WindowId) -> Option<WidgetId> {
        let native = self.windows.borrow().get(&window.0)?.window.clone();
        let (id, _) = self.focused_page_in(|w| std::ptr::eq(w, &*native))?;
        self.order(window).contains(&id).then_some(id)
    }

    /// If a page of `window` has the focus, no control has it any more.
    /// Nothing reports this but the first responder: a button or a surface
    /// has none of its own to lose. Whether a page has the focus still, after
    /// the app has heard.
    fn page_took_focus(self: &Rc<Self>, window: WindowId) -> bool {
        if self.page_with_focus(window).is_none() {
            return false;
        }
        self.repeat.take();
        let Some(old) = self.focused.get() else {
            return true;
        };
        self.lose_focus(old);
        self.page_with_focus(window).is_some()
    }

    pub(super) fn window_id(&self, window: &UIWindow) -> Option<WindowId> {
        self.windows
            .borrow()
            .iter()
            .find_map(|(&id, entry)| std::ptr::eq(&*entry.window, window).then_some(WindowId(id)))
    }

    /// Walk actual siblings after insertion/reorder. Do not enter UIKit's
    /// private control subviews or the content of a hidden ancestor.
    pub(super) fn order(&self, window: WindowId) -> Vec<WidgetId> {
        fn visit(
            parent: &UIView,
            views: &HashMap<usize, WidgetId>,
            widgets: &HashMap<u64, WidgetEntry>,
            out: &mut Vec<WidgetId>,
            modal: &mut Option<usize>,
        ) {
            for child in parent.subviews().iter() {
                let Some(&id) = views.get(&ptr_key(&child)) else {
                    continue;
                };
                if child.isHidden() {
                    continue;
                }
                let entry = &widgets[&id.0];
                if entry.input.modal {
                    *modal = Some(out.len());
                }
                out.push(id);
                if matches!(entry.kind, WidgetKind::Scroll | WidgetKind::Surface) {
                    visit(&child, views, widgets, out, modal);
                }
            }
        }
        let windows = self.windows.borrow();
        let Some(host) = windows.get(&window.0) else {
            return Vec::new();
        };
        let widgets = self.widgets.borrow();
        let views = self.by_ptr.borrow();
        let mut ids = Vec::new();
        let mut modal = None;
        visit(&host.content, &views, &widgets, &mut ids, &mut modal);
        ids.drain(..modal.unwrap_or_default());
        ids
    }

    fn focus_target(&self, id: WidgetId) -> Option<(Retained<UIWindow>, Option<Retained<UIView>>)> {
        let widgets = self.widgets.borrow();
        let entry = widgets.get(&id.0)?;
        let view = entry.native.view();
        if !entry.focusable() || is_hidden(view) {
            return None;
        }
        let window = view.window()?;
        Some((window, entry.editor()))
    }

    pub(super) fn can_focus(&self, id: WidgetId) -> bool {
        self.focus_target(id)
            .and_then(|(w, _)| self.window_id(&w))
            .is_some_and(|win| self.order(win).contains(&id))
    }

    pub(super) fn focus(self: &Rc<Self>, id: WidgetId) -> bool {
        let Some((window, editor)) = self.focus_target(id) else {
            return false;
        };
        let Some(win) = self.window_id(&window) else {
            return false;
        };
        if !self.order(win).contains(&id) {
            return false;
        }
        if !window.isKeyWindow() {
            window.makeKeyWindow();
        }
        if self.focused.get() == Some(id) {
            // A page or an alert may have taken the keys in the meantime. An
            // alert keeps them.
            let responder: &UIView = editor.as_deref().unwrap_or(&window);
            return responder.isFirstResponder()
                || self.is_covered(win)
                || (responder.becomeFirstResponder() && responder.isFirstResponder());
        }
        if let Some(old) = self.focused.get() {
            self.lose_focus(old);
            if self.focused.get().is_some()
                || self.pending_focus.get().is_some()
                || self.focus_target(id).is_none()
            {
                return false;
            }
        }
        let responder: &UIView = editor.as_deref().unwrap_or(&window);
        // A page's `prompt` keeps it until the user has answered.
        if self.focus_later(win, responder) {
            self.focus_changed(id, true);
            return self.focused.get() == Some(id);
        }
        if !responder.isFirstResponder() && !responder.becomeFirstResponder() {
            return false;
        }
        // A delegate callback can already have moved focus elsewhere.
        if !responder.isFirstResponder() {
            return false;
        }
        self.focus_changed(id, true);
        self.focused.get() == Some(id)
    }

    pub(super) fn lose_focus(self: &Rc<Self>, id: WidgetId) {
        let (window, editor) = {
            let widgets = self.widgets.borrow();
            let entry = widgets.get(&id.0);
            (
                entry.and_then(|entry| entry.native.view().window()),
                entry.and_then(WidgetEntry::editor),
            )
        };
        if let Some(view) = editor {
            self.forget_focus(&view);
            view.resignFirstResponder();
        } else if let Some(window) = window {
            // What has no editor has the focus by way of the window.
            self.forget_focus(&window);
        }
        self.focus_changed(id, false);
    }

    pub(super) fn reconcile_focus(self: &Rc<Self>) {
        if let Some(id) = self.focused.get() {
            if self.focus_target(id).is_none() {
                self.lose_focus(id);
            }
        }
    }

    /// A page that is hidden has the focus no more: UIKit leaves it the keys.
    pub(super) fn leave_hidden_pages(&self) {
        let hidden: Vec<_> = self
            .widgets
            .borrow()
            .values()
            .filter_map(|entry| match &entry.native {
                NativeWidget::WebView(web) if is_hidden(&web.view) => Some(web.view.clone()),
                _ => None,
            })
            .collect();
        for view in hidden {
            // Does nothing unless the first responder is in it.
            view.endEditing(true);
        }
    }

    pub(super) fn focus_changed(self: &Rc<Self>, id: WidgetId, focused: bool) {
        if focused {
            if let Some(old) = self.focused.get() {
                if old == id {
                    return;
                }
                self.focus_changed(old, false);
                if self.focused.get().is_some() {
                    return;
                }
            }
            if self.focus_target(id).is_none() {
                return;
            }
        } else if self.focused.get() != Some(id) {
            return;
        }
        self.repeat.take();
        self.focused.set(focused.then_some(id));
        if let Some(entry) = self.widgets.borrow().get(&id.0) {
            if entry.editor().is_none() {
                let view = entry.native.view();
                if let Some(tint) = view.tintColor() {
                    // SAFETY: CALayer retains the CGColor of the view's tint.
                    unsafe {
                        let color = tint.CGColor();
                        let _: () = msg_send![&*view.layer(), setBorderColor: &*color];
                    }
                }
                view.layer().setBorderWidth(if focused { 2.0 } else { 0.0 });
            }
        }
        self.dispatch(Event::FocusChanged { id, focused });
    }

    /// A batch is applied: count the modal surfaces that came and went.
    pub(super) fn note_modals(&self) {
        let any = self.widgets.borrow().values().any(|w| w.input.modal);
        if !any && self.modal_changes.none_shown() {
            return;
        }
        let windows: Vec<_> = self.windows.borrow().keys().copied().collect();
        let shown = windows.into_iter().map(|window| {
            let window = WindowId(window);
            (window, self.top_modal(&self.order(window)))
        });
        self.modal_changes.note(shown);
    }

    pub(super) fn top_modal(&self, order: &[WidgetId]) -> Option<WidgetId> {
        let first = *order.first()?;
        self.widgets.borrow()[&first.0].input.modal.then_some(first)
    }

    /// Whether `window` is the one UIKit gives the keys to. The backend has
    /// one scene, so there is one such window in the app.
    ///
    /// # Errors
    ///
    /// Which window it is, if not `window`.
    pub(super) fn has_keyboard(&self, window: WindowId) -> Result<(), String> {
        let windows = self.windows.borrow();
        let Some(named) = windows.get(&window.0) else {
            return Err(format!("there is no window {}", window.0));
        };
        if named.window.isKeyWindow() {
            return Ok(());
        }
        let mut others = windows.iter().filter(|(_, w)| w.window.isKeyWindow());
        let who = match others.next() {
            Some((id, _)) => format!("window {id}"),
            None => "no window of the app".into(),
        };
        Err(format!("{who} has the keyboard, not window {}", window.0))
    }

    /// Where a key the dispatcher gave back to UIKit goes: the text control
    /// of ours in `window` that is the first responder, and what the text is
    /// typed into. `None` when the key does nothing the driver knows of: no
    /// text control has it, or the input method composes in it.
    ///
    /// # Errors
    ///
    /// Who has the keyboard, when that is nothing of ours.
    pub(super) fn typed_into(
        &self,
        window: WindowId,
    ) -> Result<Option<(WidgetKind, Retained<UIView>)>, String> {
        let native = self.windows.borrow();
        let native = native.get(&window.0).map(|entry| entry.window.clone());
        let Some(native) = native else {
            return Err(format!("there is no window {}", window.0));
        };
        let has = |who: &str| Err(format!("{who} has the keyboard, not window {}", window.0));
        if self.prompt_in(window).is_some() {
            return has("a page's prompt");
        }
        if self.is_covered(window) {
            return has("a dialog");
        }
        // A button or a surface has the focus for us alone: the first
        // responder is the window then, or nothing.
        let first = super::kept_focus::first_responder(&native);
        let Some(view) = first.filter(|view| !std::ptr::eq::<UIView>(&**view, &**native)) else {
            return Ok(None);
        };
        let widgets = self.widgets.borrow();
        let ours = widgets.values().find(|entry| {
            let of_ours: &UIView = entry.native.view();
            view.isDescendantOfView(of_ours) && (entry.editor().is_some() || entry.is_page())
        });
        match ours {
            Some(entry) if entry.is_page() => has("a web page"),
            Some(entry) if entry.marked() => Ok(None),
            Some(entry) => Ok(entry.editor().map(|editor| (entry.kind, editor))),
            None => has(&format!("a {}", view.class().name().to_string_lossy())),
        }
    }

    pub(super) fn key_press(self: &Rc<Self>, window: WindowId, key: Key, mods: Modifiers) -> bool {
        // UIKit gives a dialog its keys itself.
        if self.is_covered(window) {
            return false;
        }
        // A page gets every key but the window's own Command shortcuts. The
        // keys it has no use for end there: WebKit does not say which.
        if self.page_took_focus(window) {
            return mods.contains(Modifiers::META)
                && self.press_shortcut(&self.order(window), key, mods);
        }
        let mut order = self.order(window);
        let mut submitted = false;
        let changes = self.modal_changes.count(window);
        let current = self.focused.get().filter(|id| order.contains(id));
        if let Some(id) = current {
            let kind = self.widgets.borrow()[&id.0].kind;
            match kind {
                WidgetKind::TextInput | WidgetKind::TextArea | WidgetKind::NumberInput => {
                    if self.widgets.borrow()[&id.0].marked()
                        || editing(key, mods)
                        || (kind == WidgetKind::TextArea
                            && key == Key::Enter
                            && !mods.has_control_or_meta())
                    {
                        return false;
                    }
                    if kind == WidgetKind::TextArea {
                        let tab = self.widgets.borrow()[&id.0].input.tab_key;
                        match tab.press(key, mods, true) {
                            // UIKit types it.
                            Some(TextTabPress::Types) => return false,
                            Some(TextTabPress::Nothing) => return true,
                            Some(TextTabPress::LeavesFirst { forward }) => {
                                return self.move_focus(&order, current, forward);
                            }
                            // Ctrl-Tab: a shortcut's first.
                            Some(TextTabPress::Leaves { forward })
                                if mods.contains(Modifiers::CONTROL) =>
                            {
                                return self.press_shortcut(&order, key, mods)
                                    || self.move_focus(&order, current, forward);
                            }
                            // Below, as from every other control.
                            Some(TextTabPress::Leaves { .. }) | None => {}
                        }
                    }
                    if key == Key::Enter && mods.is_empty() && kind == WidgetKind::TextInput {
                        self.dispatch(Event::Submitted { id });
                        submitted = true;
                        order = self.order(window);
                        // A handler that showed or closed a dialog, or both,
                        // took the key with it.
                        if self.modal_changes.count(window) != changes {
                            return true;
                        }
                    }
                }
                WidgetKind::Surface => {
                    self.dispatch(Event::KeyDown {
                        id,
                        key,
                        modifiers: mods,
                    });
                    // A key handler can reorder controls or replace the dialog.
                    order = self.order(window);
                    if self.core.key_consumed() || self.modal_changes.count(window) != changes {
                        return true;
                    }
                    if key == Key::Space
                        && mods.is_empty()
                        && self.focused.get() == Some(id)
                        && self
                            .widgets
                            .borrow()
                            .get(&id.0)
                            .is_some_and(|e| e.input.clickable)
                    {
                        self.dispatch(Event::Clicked { id });
                        return true;
                    }
                }
                WidgetKind::Button if key == Key::Space && mods.is_empty() => {
                    self.dispatch(Event::Clicked { id });
                    return true;
                }
                WidgetKind::Switch | WidgetKind::Checkbox
                    if key == Key::Space && mods.is_empty() =>
                {
                    let value = match &self.widgets.borrow()[&id.0].native {
                        NativeWidget::Checkbox { switch_, .. }
                        | NativeWidget::Switch { switch_, .. } => {
                            let value = !switch_.isOn();
                            switch_.setOn_animated(value, true);
                            value
                        }
                        _ => return false,
                    };
                    self.dispatch(Event::Toggled { id, value });
                    return true;
                }
                WidgetKind::Slider | WidgetKind::Select | WidgetKind::RadioGroup
                    if matches!(
                        key,
                        Key::ArrowLeft
                            | Key::ArrowRight
                            | Key::ArrowUp
                            | Key::ArrowDown
                            | Key::Home
                            | Key::End
                            | Key::PageUp
                            | Key::PageDown
                            | Key::Space
                    ) =>
                {
                    // Leave adjustment keys to UIKit, ahead of window shortcuts.
                    return false;
                }
                _ => (),
            }
        }
        if key == Key::Tab && (mods.is_empty() || mods == Modifiers::SHIFT) {
            return self.move_focus(&order, current, mods.is_empty());
        }
        // `submitted`: do not let UITextField send a second Submitted.
        self.press_shortcut(&order, key, mods) || submitted
    }

    /// Focus the tab stop of `order` after `current`, or the one before it.
    /// False if there is none.
    fn move_focus(
        self: &Rc<Self>,
        order: &[WidgetId],
        current: Option<WidgetId>,
        forward: bool,
    ) -> bool {
        let mut stops: Vec<_> = order
            .iter()
            .copied()
            .filter(|id| self.widgets.borrow()[&id.0].focusable())
            .collect();
        if !forward {
            stops.reverse();
        }
        if stops.is_empty() {
            return false;
        }
        let next = stops
            .iter()
            .position(|id| Some(*id) == current)
            .map_or(0, |i| (i + 1) % stops.len());
        self.focus(stops[next])
    }

    /// Press the button of `order` with this shortcut or, for a plain Return
    /// or Escape, this role. False if there is none.
    fn press_shortcut(self: &Rc<Self>, order: &[WidgetId], key: Key, mods: Modifiers) -> bool {
        let shortcut = Shortcut::new(key, mods);
        let target = {
            let widgets = self.widgets.borrow();
            let eligible = |id: &&WidgetId| {
                let e = &widgets[&id.0];
                !e.input.disabled && (e.kind == WidgetKind::Button || e.input.clickable)
            };
            let buttons = order.iter().filter(eligible);
            buttons
                .clone()
                .find(|id| widgets[&id.0].input.shortcut == Some(shortcut))
                .or_else(|| {
                    let role = match key {
                        Key::Enter if mods.is_empty() => ButtonRole::Default,
                        Key::Escape if mods.is_empty() => ButtonRole::Cancel,
                        _ => return None,
                    };
                    let matches = |id: &&WidgetId| widgets[&id.0].input.role == Some(role);
                    let mut with_role = buttons.filter(matches);
                    with_role
                        .clone()
                        .rev()
                        .find(|id| widgets[&id.0].input.unseen)
                        .or_else(|| with_role.next())
                })
                .copied()
        };
        if let Some(id) = target {
            self.dispatch(Event::Clicked { id });
        }
        target.is_some()
    }
}
