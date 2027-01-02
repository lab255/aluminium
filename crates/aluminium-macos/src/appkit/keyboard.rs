//! Keyboard dispatch: the contract's four steps, run by the window for
//! every key it receives.
//!
//! AppKit's own routing differs from the contract in order and in who wins:
//! a button with a key equivalent can take Return before the focused text
//! field sees it, menu key equivalents come before the focused control's
//! editing shortcuts, and a focused button, not the declared default one,
//! may take Return. So the window resolves each key itself
//! ([`Shared::handle_key`], called from `AluWindow`'s `sendEvent:` and
//! `performKeyEquivalent:`) and hands it to AppKit only where a native
//! control is meant to handle it. Buttons are [`AluButton`]s, which never
//! answer a key equivalent themselves: steps 3 and 4 click them.
//!
//! 1. **Input method.** While the focused text view has marked text, the
//!    key goes to AppKit (and so to `NSTextInputContext`), and nothing else
//!    happens.
//! 2. **The focused widget** of the window. Text entry consumes typing and
//!    editing keys ([`is_editing_key`], the headless reference's rule), a
//!    text area Return without Command or Control; a text input's plain
//!    Return goes to AppKit, whose action reports `Submitted`, and then
//!    continues. Plain Space goes to a
//!    focused button, checkbox or switch, which AppKit clicks or toggles;
//!    sliders, selects and radio groups get their adjustment keys. A
//!    focusable surface reports every key as `KeyDown`; plain Space then
//!    clicks it when it is clickable and still focused.
//! 3. **Key equivalents**: the first visible, enabled button or clickable
//!    surface (a themed button) in document order whose `KeyEquivalent`
//!    matches exactly, clicked; then **menu shortcuts**:
//!    the first enabled item of the app's menu bar, depth first, whose
//!    shortcut matches exactly, chosen as if clicked
//!    ([`Shared::perform_menu_shortcut`]).
//! 4. **Button roles**: plain Return clicks the first visible, enabled
//!    `Default` button, plain Escape the `Cancel` button.
//!
//! A key none of these consume goes to AppKit, which moves focus on Tab,
//! runs menu key equivalents, and so on.
//!
//! While a modal surface (`Prop::Modal`) is shown in the window, steps 2
//! to 4 consider only the topmost one (the last in document order, which
//! AppKit draws over the others), the widgets inside it and those after it,
//! which are above it (a popover opened from a dialog): a focused control
//! behind it gets no key, and is not first responder either (`behind.rs`),
//! and only its buttons answer key equivalents and
//! roles, so a dialog's default beats the document's. A handler that shows
//! or closes a modal while the key is dispatched ends the dispatch: one
//! key has one owner. Menu shortcuts are the app's, not the window's, and
//! still run.
//!
//! Return never presses a focused clickable surface, themed or plain: it
//! goes to the `Default` button (step 4), or does nothing when there is
//! none. Only Space presses a focused surface.
//!
//! Two details of step 2: a text-entry control's Command editing keys
//! (Command-A, C, V, X, Z and Shift-Command-Z) send their standard action
//! to the control's field editor directly, rather than through whatever
//! menu item has the shortcut, so they edit text even when the app's menu
//! bar has no Edit menu or uses the shortcut for something else. And
//! Shift-F10 on a focused widget with a context menu asks for it.

use std::rc::Rc;

use aluminium_core::protocol::{
    ButtonRole, Event, Key, Modifiers, Shortcut, TextTabKey, TextTabPress, WidgetId, WidgetKind,
};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{define_class, msg_send, sel, ClassType, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSApplication, NSButton, NSEvent, NSEventModifierFlags, NSEventType, NSResponder,
    NSTextInputClient, NSTextView, NSView, NSWindow,
};
use objc2_foundation::{NSObjectProtocol, NSPoint, NSString};

use super::app::Shared;
use super::behind::nothing_focused;
use super::text::AluTextView;
use super::widget::NativeWidget;

define_class!(
    // SAFETY: NSButton has no subclassing requirements; `AluButton` adds no
    // ivars and has no `Drop` impl.
    #[unsafe(super(NSButton, objc2_app_kit::NSControl, NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumButton"]
    /// A push button that leaves its key equivalent to the window's
    /// dispatch (see the module docs). Its key equivalent is still set for
    /// the default button, which AppKit draws with emphasis.
    pub(super) struct AluButton;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for AluButton {}

    impl AluButton {
        // SAFETY: overrides NSView's method with the same signature.
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, _event: &NSEvent) -> bool {
            false
        }
    }
);

impl AluButton {
    /// A push button with the given target and action, as
    /// `buttonWithTitle:target:action:` makes one.
    pub(super) fn new_push(
        mtm: MainThreadMarker,
        target: &AnyObject,
        action: Option<Sel>,
    ) -> Retained<NSButton> {
        let _ = mtm;
        // SAFETY: the class factory of NSButton, sent to the subclass,
        // returns an instance of the subclass; `aluAction:` is defined on
        // the target and takes one object argument.
        let button: Retained<AluButton> = unsafe {
            msg_send![
                AluButton::class(),
                buttonWithTitle: &*NSString::from_str(""),
                target: Some(target),
                action: action
            ]
        };
        button.into_super()
    }
}

/// The protocol key and modifiers of a key-down event. `None` for a key
/// the protocol has no name for.
pub(super) fn key_of(event: &NSEvent) -> Option<(Key, Modifiers)> {
    let flags = event.modifierFlags();
    let mut modifiers = Modifiers::NONE;
    for (flag, modifier) in [
        (NSEventModifierFlags::Shift, Modifiers::SHIFT),
        (NSEventModifierFlags::Control, Modifiers::CONTROL),
        (NSEventModifierFlags::Option, Modifiers::ALT),
        (NSEventModifierFlags::Command, Modifiers::META),
    ] {
        if flags.contains(flag) {
            modifiers |= modifier;
        }
    }
    let key = match event.keyCode() {
        36 | 76 => Key::Enter,
        48 => Key::Tab,
        49 => Key::Space,
        53 => Key::Escape,
        51 => Key::Backspace,
        117 => Key::Delete,
        123 => Key::ArrowLeft,
        124 => Key::ArrowRight,
        125 => Key::ArrowDown,
        126 => Key::ArrowUp,
        115 => Key::Home,
        119 => Key::End,
        116 => Key::PageUp,
        121 => Key::PageDown,
        122 => Key::F(1),
        120 => Key::F(2),
        99 => Key::F(3),
        118 => Key::F(4),
        96 => Key::F(5),
        97 => Key::F(6),
        98 => Key::F(7),
        100 => Key::F(8),
        101 => Key::F(9),
        109 => Key::F(10),
        103 => Key::F(11),
        111 => Key::F(12),
        105 => Key::F(13),
        107 => Key::F(14),
        113 => Key::F(15),
        106 => Key::F(16),
        64 => Key::F(17),
        79 => Key::F(18),
        80 => Key::F(19),
        90 => Key::F(20),
        _ => {
            // The character without Shift, Option or Control applied,
            // lower case: Shift is in the modifiers.
            let chars = event.charactersIgnoringModifiers()?.to_string();
            let c = chars.chars().next()?;
            if c.is_control() {
                return None;
            }
            Key::Character(c.to_lowercase().next().unwrap_or(c))
        }
    };
    Some((key, modifiers))
}

/// A key-down event for `key` in `window`, as the event queue delivers a
/// real key press: the virtual key code of an ANSI keyboard and the
/// characters AppKit's key bindings read. [`key_of`] reads it back as
/// `key` and `modifiers`.
pub(super) fn key_event(
    window: &NSWindow,
    key: Key,
    modifiers: Modifiers,
) -> Option<Retained<NSEvent>> {
    let shift = modifiers.contains(Modifiers::SHIFT);
    let (code, ch): (u16, char) = match key {
        Key::Enter => (36, '\r'),
        Key::Tab if shift => (48, '\u{19}'), // back-tab
        Key::Tab => (48, '\t'),
        Key::Space => (49, ' '),
        Key::Escape => (53, '\u{1b}'),
        Key::Backspace => (51, '\u{7f}'),
        Key::Delete => (117, '\u{f728}'),
        Key::ArrowLeft => (123, '\u{f702}'),
        Key::ArrowRight => (124, '\u{f703}'),
        Key::ArrowDown => (125, '\u{f701}'),
        Key::ArrowUp => (126, '\u{f700}'),
        Key::Home => (115, '\u{f729}'),
        Key::End => (119, '\u{f72b}'),
        Key::PageUp => (116, '\u{f72c}'),
        Key::PageDown => (121, '\u{f72d}'),
        Key::F(n @ 1..=20) => {
            const CODES: [u16; 20] = [
                122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79,
                80, 90,
            ];
            let ch = char::from_u32(0xf704 + u32::from(n) - 1)?;
            (CODES[usize::from(n) - 1], ch)
        }
        Key::F(_) => return None,
        Key::Character(c) => (ansi_key_code(c), c),
        _ => return None,
    };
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
    if (0xf700..=0xf8ff).contains(&(ch as u32)) {
        flags |= NSEventModifierFlags::Function;
    }
    let ignoring = ch.to_string();
    let characters = match key {
        Key::Character(c) if shift => c.to_uppercase().collect(),
        _ => ignoring.clone(),
    };
    NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,
        NSPoint::new(0.0, 0.0),
        flags,
        0.0,
        window.windowNumber(),
        None,
        &NSString::from_str(&characters),
        &NSString::from_str(&ignoring),
        false,
        code,
    )
}

/// The ANSI keyboard's virtual key code for a character, or that of `a`
/// (0) for one it has no key for; [`key_of`] reads such keys by their
/// characters, not their code.
fn ansi_key_code(c: char) -> u16 {
    const KEYS: &str = "asdfhgzxcv\0bqweryt123465=97-80]ou[ip\0lj'k;\\,/nm.\0\0`";
    KEYS.chars()
        .position(|k| k == c.to_ascii_lowercase() && k != '\0')
        .map_or(0, |at| at as u16)
}

/// Keys a focused text-entry control consumes; the headless reference's
/// rule (`HeadlessUi::press_key`), for Apple platforms.
fn is_editing_key(key: Key, modifiers: Modifiers) -> bool {
    let shift_only = (modifiers | Modifiers::SHIFT) == Modifiers::SHIFT;
    let primary = Modifiers::PRIMARY;
    match key {
        Key::Character(_) if shift_only => true,
        Key::Character(c) => {
            let editing = (modifiers == primary || modifiers == (primary | Modifiers::SHIFT))
                && matches!(c, 'a' | 'c' | 'v' | 'x' | 'z');
            let emacs = modifiers == Modifiers::CONTROL
                && matches!(
                    c,
                    'a' | 'b' | 'd' | 'e' | 'f' | 'h' | 'k' | 'n' | 'o' | 'p' | 't' | 'v' | 'y'
                );
            editing || emacs
        }
        Key::Space => shift_only,
        Key::Backspace
        | Key::Delete
        | Key::ArrowLeft
        | Key::ArrowRight
        | Key::ArrowUp
        | Key::ArrowDown
        | Key::Home
        | Key::End
        | Key::PageUp
        | Key::PageDown => true,
        _ => false,
    }
}

/// Whether the window's first responder is a text view holding marked
/// text: an input method is composing.
fn composing(window: &NSWindow) -> bool {
    window
        .firstResponder()
        .and_then(|r| r.downcast::<NSTextView>().ok())
        .is_some_and(|text| text.hasMarkedText())
}

/// The standard editing action a Command key sends in a text control.
fn editing_action(key: Key, modifiers: Modifiers) -> Option<Sel> {
    let Key::Character(c) = key else {
        return None;
    };
    let primary = Modifiers::PRIMARY;
    match (c, modifiers) {
        ('a', m) if m == primary => Some(sel!(selectAll:)),
        ('c', m) if m == primary => Some(sel!(copy:)),
        ('v', m) if m == primary => Some(sel!(paste:)),
        ('x', m) if m == primary => Some(sel!(cut:)),
        ('z', m) if m == primary => Some(sel!(undo:)),
        ('z', m) if m == (primary | Modifiers::SHIFT) => Some(sel!(redo:)),
        _ => None,
    }
}

/// The key that is held, from its first key-down on.
pub(super) struct HeldKey {
    code: u16,
    window: isize,
    /// [`Shared::modal_changes`], and what had the focus, as it last came.
    changes: u64,
    on: Option<WidgetId>,
    /// What had the focus as a dialog ended the press, or `None` for the window
    /// itself.
    over: Vec<Option<WidgetId>>,
}

/// What the focused widget does with a key (step 2).
enum Focused {
    /// Send this standard action to the first responder; dispatch ends.
    Action(Sel),
    /// AppKit handles the key; dispatch ends.
    Native,
    /// AppKit handles the key, then dispatch continues (Return in a text
    /// input: `Submitted`, then the default button).
    NativeThen,
    /// Dispatch continues without AppKit having seen the key.
    Continue,
    /// The key was consumed here.
    Consumed,
}

impl Shared {
    /// Whether `event` is the repeat of a key whose press is over: a dialog has
    /// come or gone since. Held on, the key does nothing more to what had the
    /// focus then; on another control its repeats start afresh.
    fn is_spent(&self, window: &NSWindow, event: &NSEvent) -> bool {
        let (code, number) = (event.keyCode(), window.windowNumber());
        let (changes, on) = (self.modal_changes(window), self.focused_in(window));
        let mut held = self.held_key.borrow_mut();
        let again =
            |held: &&mut HeldKey| event.isARepeat() && (held.code, held.window) == (code, number);
        if let Some(held) = held.as_mut().filter(again) {
            if std::mem::replace(&mut held.changes, changes) != changes {
                held.over.push(held.on);
            }
            held.on = on;
            return held.over.contains(&on);
        }
        *held = Some(HeldKey {
            code,
            window: number,
            changes,
            on,
            over: Vec::new(),
        });
        false
    }

    /// Resolve a key-down in `window` (see the module docs). `native` hands
    /// the key to AppKit and says whether AppKit handled it. Returns
    /// whether the key was handled.
    pub(super) fn handle_key(
        self: &Rc<Self>,
        window: &NSWindow,
        event: &NSEvent,
        native: &dyn Fn() -> bool,
    ) -> bool {
        // A resend belongs to the original window. A field editor or
        // grid focused in the meantime must never process it as input.
        let resend = take_web_resend(event);
        if resend.is_none() && self.is_spent(window, event) {
            return true;
        }
        if resend.is_some() {
            if !window.isKeyWindow() || event.windowNumber() != window.windowNumber() {
                return true;
            }
        } else {
            // A focused cell grid does step 1 of its own key table, then lets
            // the core decide (`cell_grid.rs`).
            if let Some(handled) = self.cell_grid_key(window, event, native) {
                return handled;
            }
            if composing(window) {
                return native();
            }
        }
        let Some((key, modifiers)) = key_of(event) else {
            // A dead key, or an input method's.
            let modal = self.topmost_modal(window);
            return self.type_into_modal(window, modal.as_deref(), event, None) || native();
        };
        // While a modal surface is shown, the widgets behind it are inert.
        let modal = self.topmost_modal(window);
        let changes = self.modal_changes(window);
        let inside = |id: WidgetId| self.in_reach(window, modal.as_deref(), id);
        // A web page's own keyboard handling comes first (Return in a
        // textarea is a newline). WebKit answers asynchronously, and sends
        // a key the page left unhandled back through `NSApp sendEvent:`;
        // that second pass runs the window's steps, then AppKit's.
        // Standard editing shortcuts belong to the page too. Running the
        // shell's Edit role here would send e.g. undo: before keydown,
        // bypassing an editor that keeps its own history. Other Command
        // shortcuts declared by the app come before the page, unless the app
        // gives it those too (`Prop::WebKeys`).
        let edit = editing_action(key, modifiers);
        let web = self.web_view_responder(window).filter(|&id| inside(id));
        let pages = !is_command_key(event) || edit.is_some() || resend.is_some();
        if pages || web.is_some_and(|id| self.is_page_first(id)) {
            if let Some(original) = resend {
                // A key may itself open or close a dialog through a page
                // message. It cannot also answer the newly exposed UI.
                if original.changes != changes {
                    return true;
                }
                // A button or an app command still belongs to this window.
                // Only the original responder may receive an editing role
                // or the native fallback.
                let same = web == Some(original.id);
                if self.window_action(window, key, modifiers, modal.as_deref(), same) || !same {
                    return true;
                }
                if let Some(action) = edit {
                    // An implicit Edit menu has no item in the app's
                    // model. Send the action with no menu sender, so an
                    // unclaimed undo cannot generate another keydown.
                    let mtm = self.state.borrow().mtm;
                    // SAFETY: standard one-argument responder action.
                    unsafe {
                        NSApplication::sharedApplication(mtm).sendAction_to_from(action, None, None)
                    };
                    return true;
                }
                return native();
            }
            if let Some(id) = web.filter(|_| window.isKeyWindow()) {
                if self.leaves_page(window, id, key, modifiers, modal.as_deref()) {
                    return true;
                }
                remember_web_key(event, id, changes);
                return native();
            }
        }
        let focused = self.focused_in(window).filter(|&id| inside(id));
        let mut handled = false;
        if let Some(id) = focused {
            if key == Key::F(10)
                && modifiers == Modifiers::SHIFT
                && self.request_context_menu_at_centre(id)
            {
                return true;
            }
            match self.focused_key(id, key, modifiers) {
                Focused::Action(action) => {
                    let mtm = self.state.borrow().mtm;
                    // SAFETY: a standard one-argument editing action sent
                    // up the responder chain, which starts at the focused
                    // control's field editor.
                    unsafe {
                        NSApplication::sharedApplication(mtm).sendAction_to_from(action, None, None)
                    };
                    return true;
                }
                Focused::Native => return native(),
                Focused::NativeThen => handled = native(),
                Focused::Consumed => return true,
                Focused::Continue => {}
            }
            // The focused widget's reply (a submit, a key handler) ran app
            // code: one that showed or closed a modal took the key with it.
            if self.modal_changes(window) != changes {
                return true;
            }
        }
        if self.window_key(window, key, modifiers, modal.as_deref()) || handled {
            return true;
        }
        if self.leave_by_tab(window, key, modifiers) {
            return true;
        }
        // Give modified Escape to shortcuts first. If none took it, use
        // the same dismissal as plain Escape: AppKit's cancel can leave
        // the host window without the keyboard on macOS 26.
        if key == Key::Escape
            && !modifiers.is_empty()
            && focused
                .and_then(|id| self.date_picker(id))
                .is_some_and(|picker| picker.escape_calendar())
        {
            return true;
        }
        let pressed = Some((key, modifiers));
        self.type_into_modal(window, modal.as_deref(), event, pressed) || native()
    }

    /// F6 in the page of `id` is not the page's: it is the app's, or goes where
    /// Tab goes from it, and with Shift to what is before it. Whether it did
    /// either: a page that is all there is keeps the key.
    fn leaves_page(
        self: &Rc<Self>,
        window: &NSWindow,
        id: WidgetId,
        key: Key,
        modifiers: Modifiers,
        modal: Option<&NSView>,
    ) -> bool {
        let shift_only = (modifiers | Modifiers::SHIFT) == Modifiers::SHIFT;
        if key != Key::F(6) || !shift_only {
            return false;
        }
        if self.window_key(window, key, modifiers, modal) {
            return true;
        }
        let forward = modifiers.is_empty();
        self.leave(id, forward);
        // At the end of AppKit's loop may be a view that is no control: round
        // from there.
        let in_page = || self.web_view_responder(window) == Some(id);
        if in_page() || nothing_focused(window) {
            let mut order = self.tab_order_around(window, id);
            if let Some(modal) = modal {
                order.drain(..self.position_of(modal, &order));
            }
            if let Some(at) = order.iter().position(|one| *one == id) {
                order.rotate_left(at);
            }
            let moved = self.focus_first_of(window, &order, forward);
            if let Some(page) = self.page_view(id).filter(|_| !moved) {
                window.makeFirstResponder(Some(&page));
            }
        }
        !in_page()
    }

    /// The web view holding the first responder of `window`, if any.
    pub(super) fn web_view_responder(&self, window: &NSWindow) -> Option<WidgetId> {
        let id = self.widget_for_responder(&*window.firstResponder()?)?;
        let st = self.state.borrow();
        (st.widgets.get(&id)?.kind == WidgetKind::WebView).then_some(id)
    }

    /// The window's steps for a key no focused widget took: a button's
    /// key equivalent, a menu shortcut, then the Default or Cancel role;
    /// only in reach of `modal` when one is shown. Returns whether one of them
    /// handled the key.
    pub(super) fn window_key(
        self: &Rc<Self>,
        window: &NSWindow,
        key: Key,
        modifiers: Modifiers,
        modal: Option<&NSView>,
    ) -> bool {
        self.window_action(window, key, modifiers, modal, true)
    }

    fn window_action(
        self: &Rc<Self>,
        window: &NSWindow,
        key: Key,
        modifiers: Modifiers,
        modal: Option<&NSView>,
        allow_responder: bool,
    ) -> bool {
        let (by_equivalent, by_role) = self.buttons_for(window, key, modifiers, modal);
        match by_equivalent {
            Some(Equivalent::Button(button)) => {
                // SAFETY: `performClick:` takes a nullable sender; the
                // button sends its action, which reports `Clicked`.
                unsafe { button.performClick(None) };
                return true;
            }
            Some(Equivalent::Surface(surface)) => {
                surface.perform_press();
                return true;
            }
            None => {}
        }
        if self.perform_menu_shortcut(key, modifiers, allow_responder) {
            return true;
        }
        match by_role {
            // The menu step ran app code: the target may be gone.
            Some(RoleTarget::Button(button))
                if button.window().is_some()
                    && button.isEnabled()
                    && !button.isHiddenOrHasHiddenAncestor() =>
            {
                // SAFETY: as above.
                unsafe { button.performClick(None) };
                return true;
            }
            Some(RoleTarget::Surface(surface))
                if surface.window().is_some()
                    && surface.is_clickable()
                    && surface.is_enabled()
                    && !surface.isHiddenOrHasHiddenAncestor() =>
            {
                surface.perform_press();
                return true;
            }
            _ => {}
        }
        false
    }

    /// Whether the surface `id` still has focus after its `KeyDown` reply:
    /// it is the first responder of `window`, and `window` is the key
    /// window. AppKit keeps a first responder in a window that stops being
    /// key, so focus moved to another window leaves the surface its old
    /// window's first responder; and a key sent to a window that is not
    /// key reaches no focused widget.
    fn surface_keeps_focus(&self, window: &NSWindow, id: WidgetId) -> bool {
        window.isKeyWindow()
            && self.focused_in(window) == Some(id)
            && self.state.borrow().focused == Some(id)
    }

    /// Step 2 for the focused widget `id`.
    fn focused_key(self: &Rc<Self>, id: WidgetId, key: Key, modifiers: Modifiers) -> Focused {
        let plain = modifiers.is_empty();
        let Some(kind) = self.state.borrow().widgets.get(&id).map(|e| e.kind) else {
            return Focused::Continue;
        };
        let text_entry = matches!(
            kind,
            WidgetKind::TextInput
                | WidgetKind::SecureInput
                | WidgetKind::TextArea
                | WidgetKind::NumberInput
        );
        if text_entry && is_editing_key(key, modifiers) {
            return match editing_action(key, modifiers) {
                Some(action) => Focused::Action(action),
                None => Focused::Native,
            };
        }
        if let Some(press) = self.text_area_tab(id, key, modifiers) {
            return press;
        }
        match kind {
            WidgetKind::TextArea if key == Key::Enter && !modifiers.has_control_or_meta() => {
                Focused::Native
            }
            WidgetKind::TextInput | WidgetKind::SecureInput if key == Key::Enter && plain => {
                Focused::NativeThen
            }
            WidgetKind::Button | WidgetKind::Checkbox | WidgetKind::Switch
                if key == Key::Space && plain =>
            {
                Focused::Native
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
                Focused::Native
            }
            WidgetKind::ColorWell if key == Key::Space && plain => Focused::Native,
            WidgetKind::DatePicker => self.date_picker_key(id, key, modifiers),
            // The table's keys (`WAVE6.md` §3.5): moving the selection,
            // typing, Command-A and, while `TableActivates`, Return. The
            // rest go on (Escape, Tab, a default button's Return).
            WidgetKind::Table => {
                if self.table_key(id, key, modifiers) {
                    Focused::Consumed
                } else {
                    Focused::Continue
                }
            }
            WidgetKind::Surface => {
                let Some(surface) = self.surface(id) else {
                    return Focused::Continue;
                };
                self.dispatch(Event::KeyDown { id, key, modifiers });
                // A key the surface's handler consumed goes no further: not
                // a click, key equivalent or button role.
                if self.core.key_consumed() {
                    super::cues::used(&surface);
                    return Focused::Consumed;
                }
                // The reply ran app code: click only if the surface still
                // has focus (see `surface_keeps_focus`).
                if surface.is_clickable()
                    && key == Key::Space
                    && plain
                    && surface
                        .window()
                        .is_some_and(|w| self.surface_keeps_focus(&w, id))
                {
                    surface.perform_press();
                    return Focused::Consumed;
                }
                Focused::Continue
            }
            _ => Focused::Continue,
        }
    }

    /// Tab in a focused text area, by its `TextTabKey`. `None`: another key
    /// or another widget.
    fn text_area_tab(&self, id: WidgetId, key: Key, modifiers: Modifiers) -> Option<Focused> {
        let text = match &self.state.borrow().widgets.get(&id)?.widget {
            NativeWidget::TextArea { text, .. } => text.clone(),
            _ => return None,
        };
        let view = text.downcast_ref::<AluTextView>()?;
        Some(
            match view.tab_key()?.press(key, modifiers, text.isEditable())? {
                // `insertTab:`, which types it.
                TextTabPress::Types => Focused::Native,
                TextTabPress::Nothing => Focused::Consumed,
                TextTabPress::LeavesFirst { forward } => {
                    self.leave(id, forward);
                    Focused::Consumed
                }
                // Once the shortcuts have had it (`leave_by_tab`).
                TextTabPress::Leaves { .. } => Focused::Continue,
            },
        )
    }

    /// Tab where the control would keep it, or AppKit's own key-view loop
    /// does not lead out: in a text area, whose `NSTextView` would type it;
    /// in a log view that was clicked into; and where it does not lead out
    /// from any control ([`off_the_loop`](Self::off_the_loop)). Returns
    /// whether the press was one of theirs.
    fn leave_by_tab(&self, window: &NSWindow, key: Key, modifiers: Modifiers) -> bool {
        let from = window
            .firstResponder()
            .and_then(|responder| self.widget_for_responder(&responder));
        // One that types tabs has had its turn (`text_area_tab`).
        let press = TextTabKey::MovesFocus.press(key, modifiers, true);
        let Some(TextTabPress::Leaves { forward }) = press else {
            return false;
        };
        let control = modifiers.contains(Modifiers::CONTROL);
        let Some(from) = from else {
            // From nothing, AppKit goes to the window's first control, which
            // is behind a dialog.
            let modal = self.topmost_modal(window);
            let ours = modal.is_some() && nothing_focused(window) && !control;
            if ours {
                let order = self.reach(window, modal.as_deref());
                self.focus_first_of(window, &order, forward);
            }
            return ours;
        };
        let kind = self.state.borrow().widgets.get(&from).map(|e| e.kind);
        let ours = match kind {
            Some(WidgetKind::TextArea | WidgetKind::LogView) => true,
            // Its own Tab moves between the parts of the date, and past
            // them asks the window to go on (`leave_view`).
            Some(WidgetKind::DatePicker) => false,
            // Ctrl-Tab does not leave the others anywhere.
            _ => !control && self.off_the_loop(window, from),
        };
        if ours {
            self.leave(from, forward);
        }
        ours
    }

    /// AppKit is about to move the focus of `window` on from `view`, or
    /// back. Whether that was done here, where its own loop does not lead.
    pub(super) fn leave_view(&self, window: &NSWindow, view: &NSView, forward: bool) -> bool {
        let id = self.widget_for_responder(view);
        let Some(id) = id.filter(|id| self.off_the_loop(window, *id)) else {
            return false;
        };
        self.leave(id, forward);
        true
    }

    /// Whether AppKit's key-view loop leads somewhere else than on from `id`:
    /// in a table's cell, whose controls are in none, and in a modal surface
    /// (or above it), which it goes out of.
    fn off_the_loop(&self, window: &NSWindow, id: WidgetId) -> bool {
        let modal = self.topmost_modal(window);
        match modal.as_deref() {
            Some(modal) => self.in_reach(window, Some(modal), id),
            None => self.cell_around(id).is_some(),
        }
    }

    /// Move the focus from widget `from` to the next control, or the one
    /// before (not `forward`).
    ///
    /// AppKit's key-view loop leads there, and by way of what is not a
    /// widget of ours (a toolbar's search field), but not everywhere:
    ///
    /// * it does not know of a modal surface: while one is shown the focus
    ///   goes round what is in reach, in document order;
    /// * the controls in a table's cells are not in it: those of the row
    ///   come first, then the loop goes on from the table;
    /// * nor is a log view, where Tab does not stop: the loop goes on from
    ///   the control before it, or after it. A web view is in it.
    pub(super) fn leave(&self, from: WidgetId, forward: bool) {
        let Some(window) = self.window_of(from) else {
            return;
        };
        let mut order = self.tab_order_around(&window, from);
        if let Some(modal) = self.topmost_modal(&window) {
            order.drain(..self.position_of(&modal, &order));
            let Some(at) = order.iter().position(|id| *id == from) else {
                return;
            };
            order.rotate_left(at + 1);
            order.pop();
            self.focus_first_of(&window, &order, forward);
            return;
        }
        let Some(mut at) = order.iter().position(|id| *id == from) else {
            return;
        };
        let in_cell = |id: &WidgetId| self.cell_around(*id).is_some();
        if in_cell(&from) {
            // The outermost table, and behind it what is in its row.
            let table = order[..at].iter().rposition(|id| !in_cell(id));
            let Some(table) = table else { return };
            let in_row = order[table + 1..].iter().take_while(|id| in_cell(id));
            let end = table + 1 + in_row.count();
            let row = if forward {
                &order[at + 1..end]
            } else {
                &order[table..at]
            };
            if self.focus_first_of(&window, row, forward) {
                return;
            }
            at = table;
        }
        // On from there as AppKit does. The root view is in its loop, at the
        // end that is also the start.
        let beside = self.page_view(from).or_else(|| match forward {
            true => self.key_views_of(&order[..=at]).pop(),
            false => self.key_views_of(&order[at..]).into_iter().next(),
        });
        let Some(beside) = beside.or_else(|| window.initialFirstResponder()) else {
            return;
        };
        if forward {
            window.selectKeyViewFollowingView(&beside);
        } else {
            window.selectKeyViewPrecedingView(&beside);
        }
    }

    /// Whether the page of `id` has its keys before the app.
    fn is_page_first(&self, id: WidgetId) -> bool {
        let st = self.state.borrow();
        let widget = st.widgets.get(&id).map(|entry| &entry.widget);
        matches!(widget, Some(NativeWidget::WebView(web)) if web.page_first)
    }

    /// The view of `id`, if it is a web view.
    fn page_view(&self, id: WidgetId) -> Option<Retained<NSView>> {
        let st = self.state.borrow();
        let entry = st.widgets.get(&id)?;
        (entry.kind == WidgetKind::WebView).then(|| entry.view().retain())
    }

    /// Focus the first of `widgets` that can have the focus now, or the last
    /// (not `forward`). Whether there was one.
    fn focus_first_of(&self, window: &NSWindow, widgets: &[WidgetId], forward: bool) -> bool {
        let mut views = self.key_views_of(widgets);
        if !forward {
            views.reverse();
        }
        let first = views.into_iter().find(|view| view.canBecomeKeyView());
        first.is_some_and(|view| window.makeFirstResponder(Some(&view)))
    }

    /// The views Tab stops on in `widgets`.
    fn key_views_of(&self, widgets: &[WidgetId]) -> Vec<Retained<NSView>> {
        let st = self.state.borrow();
        let entries = widgets.iter().filter_map(|id| st.widgets.get(id));
        entries.flat_map(super::focus::key_views).collect()
    }

    /// A native date picker's keys: those that change its value, and with
    /// its calendar open those that close it. Return in a calendar ends the
    /// choice, then goes on to the default button.
    fn date_picker_key(self: &Rc<Self>, id: WidgetId, key: Key, modifiers: Modifiers) -> Focused {
        let Some(picker) = self.date_picker(id) else {
            return Focused::Continue;
        };
        match key {
            Key::Escape if modifiers.is_empty() && picker.escape_calendar() => Focused::Consumed,
            Key::Enter if picker.is_open() => Focused::Native,
            Key::Enter if picker.is_calendar() && modifiers.is_empty() => {
                self.dispatch(Event::Submitted { id });
                Focused::Continue
            }
            Key::Character(_)
            | Key::Space
            | Key::Backspace
            | Key::Delete
            | Key::ArrowLeft
            | Key::ArrowRight
            | Key::ArrowUp
            | Key::ArrowDown
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
                if !modifiers.has_control_or_meta() =>
            {
                Focused::Native
            }
            _ => Focused::Continue,
        }
    }

    pub(super) fn surface(&self, id: WidgetId) -> Option<Retained<super::surface::SurfaceView>> {
        match self.state.borrow().widgets.get(&id).map(|e| &e.widget) {
            Some(NativeWidget::Surface(surface)) => Some(surface.clone()),
            _ => None,
        }
    }

    /// The topmost visible modal surface of `window`: the last in document
    /// order, which AppKit draws over the others.
    pub(super) fn topmost_modal(&self, window: &NSWindow) -> Option<Retained<NSView>> {
        let ids = self.widgets_in_order(window);
        let st = self.state.borrow();
        ids.iter()
            .rev()
            .find_map(|id| match st.widgets.get(id).map(|e| &e.widget) {
                Some(NativeWidget::Surface(surface))
                    if surface.is_modal() && !surface.isHiddenOrHasHiddenAncestor() =>
                {
                    Some(surface.clone().into_super())
                }
                _ => None,
            })
    }

    /// What of `order`, widgets of a window in document order, the keyboard
    /// reaches while `modal` is shown starts here: it, what is in it, and
    /// what comes after it, which is above it (a popover opened from a
    /// dialog). The core's rule (`HeadlessUi::press_key`); not whether a view
    /// is inside the modal's.
    pub(super) fn position_of(&self, modal: &NSView, order: &[WidgetId]) -> usize {
        let st = self.state.borrow();
        let is_modal = |id: &WidgetId| {
            let entry = st.widgets.get(id);
            entry.is_some_and(|entry| std::ptr::eq(entry.view(), modal))
        };
        order.iter().position(is_modal).unwrap_or(0)
    }

    /// The widgets of `window` the keyboard reaches, in document order; of
    /// those in the cells of a table, the ones in view.
    pub(super) fn reach(&self, window: &NSWindow, modal: Option<&NSView>) -> Vec<WidgetId> {
        let mut order = self.widgets_in_view(window);
        if let Some(modal) = modal {
            order.drain(..self.position_of(modal, &order));
        }
        order
    }

    /// Whether the keyboard reaches widget `id` of `window`: in a table's
    /// cell, in view or not, when it reaches the table.
    pub(super) fn in_reach(&self, window: &NSWindow, modal: Option<&NSView>, id: WidgetId) -> bool {
        let mut outer = id;
        while let Some(cell) = self.cell_around(outer) {
            outer = cell.table;
        }
        modal.is_none() || self.reach(window, modal).contains(&outer)
    }

    /// Steps 3 and 4: the button or clickable surface a key equivalent
    /// picks in `window` (in document order), and what a role picks, if
    /// anything: what is no button to a user (a popover's scrim, hidden from
    /// assistive technology), the topmost, last in document order, first; else
    /// the first visible, enabled button or clickable surface with it
    /// (`surface_button_roles`).
    /// Only what is in [`reach`](Self::reach) while `modal` is shown.
    fn buttons_for(
        &self,
        window: &NSWindow,
        key: Key,
        modifiers: Modifiers,
        modal: Option<&NSView>,
    ) -> (Option<Equivalent>, Option<RoleTarget>) {
        let role = match (key, modifiers.is_empty()) {
            (Key::Enter, true) => Some(ButtonRole::Default),
            (Key::Escape, true) => Some(ButtonRole::Cancel),
            _ => None,
        };
        let shortcut = Shortcut::new(key, modifiers);
        let in_order = self.reach(window, modal);
        let st = self.state.borrow();
        let reachable = |view: &NSView| !view.isHiddenOrHasHiddenAncestor();
        // A themed button, a clickable surface with a shortcut
        // (`surface_key_equivalents`), takes its turn in document order
        // with the native buttons.
        let by_equivalent = in_order.iter().find_map(|id| {
            let entry = st.widgets.get(id)?;
            if entry.key_equivalent != Some(shortcut) {
                return None;
            }
            match &entry.widget {
                NativeWidget::Button(button) if button.isEnabled() && reachable(button) => {
                    Some(Equivalent::Button(button.clone()))
                }
                NativeWidget::Surface(surface)
                    if surface.is_clickable() && surface.is_enabled() && reachable(surface) =>
                {
                    Some(Equivalent::Surface(surface.clone()))
                }
                _ => None,
            }
        });
        let with_role = in_order.iter().filter_map(|id| {
            let entry = st.widgets.get(id)?;
            if Some(entry.button_role) != role {
                return None;
            }
            match &entry.widget {
                NativeWidget::Button(button) if button.isEnabled() && reachable(button) => {
                    Some((false, RoleTarget::Button(button.clone())))
                }
                NativeWidget::Surface(surface)
                    if surface.is_clickable() && surface.is_enabled() && reachable(surface) =>
                {
                    Some((entry.a11y_hidden, RoleTarget::Surface(surface.clone())))
                }
                _ => None,
            }
        });
        let (unseen, seen): (Vec<_>, Vec<_>) = with_role.partition(|(unseen, _)| *unseen);
        let by_role = unseen.into_iter().next_back();
        let by_role = by_role.or_else(|| seen.into_iter().next());
        (by_equivalent, by_role.map(|(_, target)| target))
    }
}

/// What a key equivalent clicks (step 3).
enum Equivalent {
    Button(Retained<NSButton>),
    Surface(Retained<super::surface::SurfaceView>),
}

/// What a plain Return or Escape clicks in keyboard dispatch step 4.
enum RoleTarget {
    Button(Retained<NSButton>),
    Surface(Retained<super::surface::SurfaceView>),
}

/// How many keys passed to a web view are remembered for WebKit's resend.
/// WebKit answers within a few events; older ones were handled.
const WEB_KEYS_KEPT: usize = 16;

struct WebKey {
    event: Retained<NSEvent>,
    id: WidgetId,
    /// [`Shared::modal_changes`] as it came.
    changes: u64,
}

thread_local! {
    /// Keys passed to a web view first, which WebKit may send back
    /// unhandled (the same `NSEvent`).
    static WEB_KEYS: std::cell::RefCell<Vec<WebKey>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

pub(super) fn remember_web_key(event: &NSEvent, id: WidgetId, changes: u64) {
    WEB_KEYS.with(|keys| {
        let mut keys = keys.borrow_mut();
        if keys.len() == WEB_KEYS_KEPT {
            keys.remove(0);
        }
        keys.push(WebKey {
            event: event.retain(),
            id,
            changes,
        });
    });
}

/// The web view that declined this event, if WebKit sent it back.
fn take_web_resend(event: &NSEvent) -> Option<WebKey> {
    WEB_KEYS.with(|keys| {
        let mut keys = keys.borrow_mut();
        let index = keys.iter().position(|k| std::ptr::eq(&*k.event, event))?;
        Some(keys.remove(index))
    })
}

/// Whether `event` is a key passed to a web view first (see
/// [`take_web_resend`]), without forgetting it.
pub(super) fn is_web_resend(event: &NSEvent) -> bool {
    WEB_KEYS.with(|keys| keys.borrow().iter().any(|k| std::ptr::eq(&*k.event, event)))
}

/// Whether `event` turns the user away from what the app focused, whatever
/// it does: Escape, Tab, or a press of a mouse button.
pub(super) fn turns_away(event: &NSEvent) -> bool {
    match event.r#type() {
        NSEventType::LeftMouseDown | NSEventType::RightMouseDown | NSEventType::OtherMouseDown => {
            true
        }
        NSEventType::KeyDown => matches!(event.keyCode(), 48 | 53),
        _ => false,
    }
}

/// Whether AppKit would deliver this key-down to `performKeyEquivalent:`
/// first: one with Command held.
pub(super) fn is_command_key(event: &NSEvent) -> bool {
    event
        .modifierFlags()
        .contains(NSEventModifierFlags::Command)
}

/// Whether this key-down is F6, or Shift and F6.
pub(super) fn is_f6(event: &NSEvent) -> bool {
    key_of(event).is_some_and(|(key, modifiers)| {
        key == Key::F(6) && (modifiers | Modifiers::SHIFT) == Modifiers::SHIFT
    })
}
