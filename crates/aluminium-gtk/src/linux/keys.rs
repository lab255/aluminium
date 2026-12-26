//! Keyboard dispatch, as the contract orders it ("Keyboard dispatch" in
//! `docs/BACKEND_CONTRACT.md`; `HeadlessUi::press_key` is the reference).
//!
//! A key controller in the **capture** phase on each window sees every key
//! before the focused widget does, and decides:
//!
//! 1. While the focused text widget has preedit (marked) text, the input
//!    method gets the key: the controller lets it through untouched.
//! 2. Keys the focused widget owns go on to GTK: typing and editing keys in
//!    text inputs, secure inputs, text areas and number inputs; Return in a
//!    text area, unless Control or Super is held (it is then the text
//!    area's only if nothing below takes it); plain Space on a button,
//!    checkbox or switch; arrows, Home, End, Page Up/Down and Space on
//!    sliders, selects and radio groups. A focused `Focusable` surface
//!    reports the key as `KeyDown`, and plain Space then clicks it if it is
//!    clickable and still focused. Plain Return in a text input or secure
//!    input activates it (`Submitted`) and continues; plain Return in a
//!    number input commits what is typed there (`ValueChanged`) and
//!    continues.
//! 3. The first visible, enabled button or clickable surface in document
//!    order whose `KeyEquivalent` matches is clicked.
//! 4. The first enabled item of the app's menu bar whose shortcut matches
//!    is chosen; without an app bar, Ctrl-Q quits and Ctrl-W closes the
//!    window (see `menu`).
//! 5. Plain Return clicks the first visible, enabled `Default` button and
//!    plain Escape the first `Cancel` button.
//!
//! The Menu key and Shift-F10 ask for the focused widget's context menu
//! when it has one.
//!
//! **Who owns Return** ("Who owns Return" in the contract) follows
//! `UiCore::return_key()`, which GNOME sets to `FocusedControl`: a focused
//! push button takes plain Return in step 2 and is clicked, and a focused
//! clickable surface whose `KeyDown` went unconsumed is clicked (if it
//! still has focus); the default button then does not fire. Under
//! `DefaultButton` (the core's default metrics, which the test driver's
//! heuristic mode keeps) Return goes to the default button.
//!
//! Plain Return is consumed whether or not anything matched, so GTK never
//! activates a focused check button or drop-down with it, nor a push
//! button outside the rule above.

use super::native::Native;
use super::{dispatch, focus, Shared};
use aluminium_core::protocol::{
    ButtonRole, Event, Key, Modifiers, Shortcut, WidgetId, WidgetKind, WindowId,
};
use aluminium_core::theme::ReturnKey;
use gtk4::gdk;
use gtk4::glib;
use gtk4::glib::translate::IntoGlib;
use gtk4::prelude::*;
use std::rc::Rc;

/// Install the dispatch controller on a window.
pub(super) fn attach(shared: &Rc<Shared>, window: WindowId, gtk_window: &gtk4::ApplicationWindow) {
    let controller = gtk4::EventControllerKey::new();
    controller.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = Rc::downgrade(shared);
    controller.connect_key_pressed(move |controller, keyval, keycode, state| {
        let Some(shared) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        if shared.suppress.get() || native_owns(&shared, window, keyval, state) {
            return glib::Propagation::Proceed;
        }
        // W6-H: a focused cell grid has the press first: its input method,
        // then the core's key table, then the window's steps.
        if let Some(view) = super::cell_grid::focused_view(&shared, window) {
            let handled = super::cell_grid::key_pressed(
                &shared, window, &view, controller, keyval, keycode, state,
            );
            return if handled {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            };
        }
        // The Menu key asks for the focused widget's context menu (not
        // one behind a modal surface).
        if keyval == gdk::Key::Menu && !composing(&shared, window) {
            let modal = topmost_modal(&shared, window);
            if request_context_menu(&shared, window, modal.as_ref()) {
                return glib::Propagation::Stop;
            }
        }
        let Some((key, modifiers)) = translate(controller, keyval, keycode, state) else {
            return glib::Propagation::Proceed;
        };
        if on_key(&shared, window, key, modifiers) {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    let weak = Rc::downgrade(shared);
    controller.connect_key_released(move |controller, _, _, _| {
        let Some(shared) = weak.upgrade() else { return };
        if let Some(view) = super::cell_grid::focused_view(&shared, window) {
            super::cell_grid::key_released(&view, controller);
        }
    });
    gtk_window.add_controller(controller);
}

/// Whether GTK, not the core's dispatch, gets this key: everything while
/// a libadwaita alert is shown inside the window (its buttons and Escape
/// answer it, and the content behind is inert), and plain Return or Space
/// while focus is on native chrome outside the content (a header-bar
/// toolbar button or search field), which activates that widget, unless
/// a modal surface is up: its scope decides first (chrome is behind it,
/// so Return goes to the modal's default).
fn native_owns(
    shared: &Shared,
    window: WindowId,
    keyval: gdk::Key,
    state: gdk::ModifierType,
) -> bool {
    if shared.alerts.borrow().in_window(window) {
        return true;
    }
    let activates = matches!(
        keyval,
        gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter | gdk::Key::space
    );
    let modifiers = gdk::ModifierType::SHIFT_MASK
        | gdk::ModifierType::CONTROL_MASK
        | gdk::ModifierType::ALT_MASK
        | gdk::ModifierType::SUPER_MASK
        | gdk::ModifierType::META_MASK;
    if !activates || state.intersects(modifiers) || topmost_modal(shared, window).is_some() {
        return false;
    }
    let state = shared.state.borrow();
    let Some(entry) = state.windows.get(&window) else {
        return false;
    };
    let Some(focus) = gtk4::prelude::RootExt::focus(&entry.window) else {
        return false;
    };
    let content: &gtk4::Widget = entry.root.upcast_ref();
    !(focus == *content || focus.is_ancestor(content))
}

/// The protocol key and modifiers for a GDK key event. Letters are lower
/// case whatever Shift and Caps Lock say, and a shifted character key is
/// reported as its unshifted character with Shift in the modifiers.
pub(super) fn translate(
    controller: &gtk4::EventControllerKey,
    keyval: gdk::Key,
    keycode: u32,
    state: gdk::ModifierType,
) -> Option<(Key, Modifiers)> {
    let mut modifiers = Modifiers::NONE;
    if state.contains(gdk::ModifierType::SHIFT_MASK) {
        modifiers |= Modifiers::SHIFT;
    }
    if state.contains(gdk::ModifierType::CONTROL_MASK) {
        modifiers |= Modifiers::CONTROL;
    }
    if state.contains(gdk::ModifierType::ALT_MASK) {
        modifiers |= Modifiers::ALT;
    }
    if state.intersects(gdk::ModifierType::SUPER_MASK | gdk::ModifierType::META_MASK) {
        modifiers |= Modifiers::META;
    }
    let key = match keyval {
        gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => Key::Enter,
        gdk::Key::Tab | gdk::Key::ISO_Left_Tab | gdk::Key::KP_Tab => Key::Tab,
        gdk::Key::space | gdk::Key::KP_Space => Key::Space,
        gdk::Key::Escape => Key::Escape,
        gdk::Key::BackSpace => Key::Backspace,
        gdk::Key::Delete | gdk::Key::KP_Delete => Key::Delete,
        gdk::Key::Left | gdk::Key::KP_Left => Key::ArrowLeft,
        gdk::Key::Right | gdk::Key::KP_Right => Key::ArrowRight,
        gdk::Key::Up | gdk::Key::KP_Up => Key::ArrowUp,
        gdk::Key::Down | gdk::Key::KP_Down => Key::ArrowDown,
        gdk::Key::Home | gdk::Key::KP_Home => Key::Home,
        gdk::Key::End | gdk::Key::KP_End => Key::End,
        gdk::Key::Page_Up | gdk::Key::KP_Page_Up => Key::PageUp,
        gdk::Key::Page_Down | gdk::Key::KP_Page_Down => Key::PageDown,
        other => {
            let raw = other.into_glib();
            let f1 = gdk::Key::F1.into_glib();
            if (f1..f1 + 24).contains(&raw) {
                Key::F((raw - f1 + 1) as u8)
            } else {
                // The character of the key without Shift (Shift+1 is "1"
                // with Shift, not "!").
                let base = controller
                    .widget()
                    .map(|w| w.display())
                    .and_then(|display| {
                        display.translate_key(
                            keycode,
                            state - gdk::ModifierType::SHIFT_MASK,
                            controller.group() as i32,
                        )
                    })
                    .map(|(base, ..)| base)
                    .unwrap_or(other);
                let c = base.to_unicode().or_else(|| other.to_unicode())?;
                if c.is_control() {
                    return None;
                }
                Key::Character(c.to_lowercase().next().unwrap_or(c))
            }
        }
    };
    Some((key, modifiers))
}

/// Whether the focused text widget owns this key (step 2 of dispatch); the
/// same rule as the reference backend's on Linux. Ctrl-Shift-U starts GTK's
/// Unicode entry: there is no preedit yet, so step 1 does not see it.
fn is_editing_key(key: Key, modifiers: Modifiers) -> bool {
    let shift_only = (modifiers | Modifiers::SHIFT) == Modifiers::SHIFT;
    let primary = Modifiers::PRIMARY;
    match key {
        Key::Character(_) if shift_only => true,
        Key::Character(c) => {
            let shifted = modifiers == (primary | Modifiers::SHIFT);
            let editing =
                (modifiers == primary || shifted) && matches!(c, 'a' | 'c' | 'v' | 'x' | 'z' | 'y');
            let unicode_entry = shifted && c == 'u';
            editing || unicode_entry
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

/// Whether a focused web or log view takes this key. A page takes typing,
/// editing keys, Space and Return (a form field's newline or submit, a
/// focused link's activation: WebKit does not say whether the page used
/// it, so the page owns it); Escape, Tab and other shortcuts go on to
/// dispatch. A log takes only what reading and copying need, so Return
/// still reaches the default button.
fn content_view_owns(kind: WidgetKind, key: Key, modifiers: Modifiers) -> bool {
    let shift_only = (modifiers | Modifiers::SHIFT) == Modifiers::SHIFT;
    match kind {
        WidgetKind::WebView => {
            is_editing_key(key, modifiers) || (matches!(key, Key::Enter | Key::Space) && shift_only)
        }
        WidgetKind::LogView => match key {
            Key::ArrowLeft
            | Key::ArrowRight
            | Key::ArrowUp
            | Key::ArrowDown
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown => true,
            Key::Character(c) => {
                (modifiers == Modifiers::PRIMARY
                    || modifiers == (Modifiers::PRIMARY | Modifiers::SHIFT))
                    && matches!(c, 'a' | 'c')
            }
            _ => false,
        },
        _ => false,
    }
}

/// Run dispatch for one key in `window`. `true` when the key is consumed.
pub(super) fn on_key(
    shared: &Rc<Shared>,
    window: WindowId,
    key: Key,
    modifiers: Modifiers,
) -> bool {
    if composing(shared, window) {
        // Step 1: the input method takes the key (Return commits the
        // composition, Escape cancels it).
        return false;
    }
    let plain = modifiers.is_empty();
    // `Capabilities::modal_surfaces`: while a modal surface is shown, the
    // widgets behind it are inert. A focused control outside it gets no key
    // (the key goes on to the modal's roles), and key equivalents and
    // button roles stay inside it.
    let modal = topmost_modal(shared, window);
    // WS-6E: a focused web or log view (never reported focused) has first
    // claim on the keys it owns, as a focused control does.
    if let Some((id, kind)) = focus::focused_content_view(shared, window) {
        let reachable = modal.as_ref().is_none_or(|m| inside(shared, id, m));
        if reachable && content_view_owns(kind, key, modifiers) {
            return false;
        }
    }
    let focused = focused_in(shared, window)
        .filter(|(id, _)| modal.as_ref().is_none_or(|m| inside(shared, *id, m)));
    // Shift-F10, like the Menu key, asks for the focused widget's context
    // menu: not one behind a modal surface.
    if key == Key::F(10)
        && modifiers == Modifiers::SHIFT
        && request_context_menu(shared, window, modal.as_ref())
    {
        return true;
    }
    // Plain Return goes to a focused push button or clickable surface
    // first where the platform gives it to the focused control.
    let return_to_focused =
        key == Key::Enter && plain && shared.core.return_key() == ReturnKey::FocusedControl;
    if let Some((id, kind)) = focused {
        let (focusable, clickable, disabled, destructive, entry_widget) = {
            let state = shared.state.borrow();
            let Some(entry) = state.widgets.get(&id) else {
                return false;
            };
            let entry_widget: Option<Box<dyn Fn()>> = match &entry.native {
                Native::Entry(e) => {
                    let e = e.clone();
                    Some(Box::new(move || e.emit_activate()))
                }
                Native::Password(e) => {
                    let e = e.clone();
                    Some(Box::new(move || e.emit_activate()))
                }
                Native::Spin(field) => {
                    let field = field.clone();
                    Some(Box::new(move || field.commit_typed()))
                }
                _ => None,
            };
            (
                entry.state.focusable,
                entry.state.clickable,
                entry.state.disabled,
                entry.state.button_role == ButtonRole::Destructive,
                entry_widget,
            )
        };
        // In a dialog, Return on what destroys something does nothing: the
        // author made another button the default, or none. Space presses it.
        let keeps_return = return_to_focused && destructive && modal.is_some();
        let text_entry = matches!(
            kind,
            WidgetKind::TextInput
                | WidgetKind::SecureInput
                | WidgetKind::TextArea
                | WidgetKind::NumberInput
        );
        if text_entry && is_editing_key(key, modifiers) {
            return false;
        }
        match kind {
            // W6-I: a focused table's keys (`WAVE6.md` §3.5): moving the
            // selection, typing, Ctrl-A, and Return while it activates.
            // A key it leaves goes on (Return to the default button).
            WidgetKind::Table => {
                if super::table::key(shared, id, key, modifiers) {
                    return true;
                }
            }
            // GTK's calendar has no Return: it ends the choice, then goes
            // on to the default button.
            WidgetKind::DatePicker if key == Key::Enter && plain => {
                dispatch(shared, Event::Submitted { id });
                // As for a text input below.
                if topmost_modal(shared, window) != modal {
                    return true;
                }
            }
            WidgetKind::TextArea if key == Key::Enter && !modifiers.has_control_or_meta() => {
                return false
            }
            WidgetKind::TextInput | WidgetKind::SecureInput if key == Key::Enter && plain => {
                // `activate` reports `Submitted`; then dispatch continues.
                if let Some(activate) = entry_widget {
                    activate();
                }
                // One key, one owner: a submit handler that showed or
                // closed a modal took the key with it.
                if topmost_modal(shared, window) != modal {
                    return true;
                }
            }
            WidgetKind::NumberInput if key == Key::Enter && plain => {
                // Commit the typed value (`ValueChanged`), then continue:
                // the default button sees the committed value.
                if let Some(commit) = entry_widget {
                    commit();
                }
                // A `ValueChanged` handler that showed or closed a modal
                // took the key with it.
                if topmost_modal(shared, window) != modal {
                    return true;
                }
            }
            WidgetKind::Button | WidgetKind::Checkbox | WidgetKind::Switch
                if key == Key::Space && plain =>
            {
                // GTK clicks or toggles the focused control.
                return false;
            }
            WidgetKind::Button if keeps_return => return true,
            WidgetKind::Button if return_to_focused => {
                // The focused push button owns Return: clicked at once
                // (`clicked`, as for a key equivalent), and the default
                // button does not fire.
                if let Some(button) = focused_button(shared, id) {
                    button.emit_clicked();
                    return true;
                }
            }
            WidgetKind::Surface if focusable => {
                dispatch(shared, Event::KeyDown { id, key, modifiers });
                // A key the surface's handler consumed goes no further: not
                // a click, key equivalent or button role.
                // Nor does one whose handler showed or closed a modal: it
                // must not then click this surface behind a new dialog.
                if keeps_return
                    || shared.core.key_consumed()
                    || topmost_modal(shared, window) != modal
                {
                    return true;
                }
                // The reply may have hidden, disabled or destroyed the
                // surface, or moved focus: click only if it still has focus
                // and can take it.
                // Space presses it everywhere; Return where the platform
                // gives Return to the focused control.
                let presses = key == Key::Space && plain || return_to_focused;
                // A disabled surface that kept GTK's focus is not pressed.
                if clickable && !disabled && presses && still_focused(shared, id) {
                    dispatch(shared, Event::Clicked { id });
                    return true;
                }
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
                return false;
            }
            _ => {}
        }
    }
    // `clicked` at once, which reports `Clicked`. (`activate` would
    // animate a press and emit it from a timeout, after the key event has
    // been handled.)
    if let Some(target) = equivalent_target(shared, window, modal.as_ref(), key, modifiers) {
        target.click(shared);
        return true;
    }
    // Between key equivalents and button roles: menu shortcuts.
    if super::menu::shortcut(shared, window, key, modifiers) {
        return true;
    }
    if let Some(target) = role_target(shared, window, modal.as_ref(), key, modifiers) {
        target.click(shared);
        return true;
    }
    // A control behind a modal surface gets no key from GTK either (it
    // would click a focused button with Space or type into an entry);
    // Tab still moves focus, which the protocol does not trap. This asks
    // GTK's own focus widget, not the reported focus: a web or log view
    // (never reported focused) behind the modal gets no key either.
    if modal
        .as_ref()
        .is_some_and(|m| native_focus_outside(shared, window, m))
    {
        return key != Key::Tab;
    }
    key == Key::Enter && plain
}

/// `Capabilities::modal_surfaces`: the native root of the topmost (last in
/// document order) visible `Prop::Modal` surface of `window`.
fn topmost_modal(shared: &Shared, window: WindowId) -> Option<gtk4::Widget> {
    let order = focus::document_order(shared, window, true);
    let state = shared.state.borrow();
    order.iter().rev().find_map(|id| {
        let entry = state.widgets.get(id)?;
        entry.state.modal.then(|| entry.native.root())
    })
}

/// Whether GTK's focus widget in `window` is outside `modal` (no focus
/// widget is not outside).
fn native_focus_outside(shared: &Shared, window: WindowId, modal: &gtk4::Widget) -> bool {
    let Some(gtk_window) = shared
        .state
        .borrow()
        .windows
        .get(&window)
        .map(|w| w.window.clone())
    else {
        return false;
    };
    gtk4::prelude::RootExt::focus(&gtk_window)
        .is_some_and(|focus| &focus != modal && !focus.is_ancestor(modal))
}

/// Whether widget `id` is `modal` or inside it.
fn inside(shared: &Shared, id: WidgetId, modal: &gtk4::Widget) -> bool {
    let state = shared.state.borrow();
    state.widgets.get(&id).is_some_and(|entry| {
        let root = entry.native.root();
        &root == modal || root.is_ancestor(modal)
    })
}

/// The Menu key or Shift-F10: ask for the context menu of the focused
/// widget of `window`, at its centre, when it has one. `true` when asked.
fn request_context_menu(
    shared: &Rc<Shared>,
    window: WindowId,
    modal: Option<&gtk4::Widget>,
) -> bool {
    let Some((id, _)) = focused_in(shared, window) else {
        return false;
    };
    if modal.is_some_and(|m| !inside(shared, id, m)) {
        return false;
    }
    let target = {
        let state = shared.state.borrow();
        state
            .widgets
            .get(&id)
            .filter(|entry| entry.state.context_menu)
            .and_then(|entry| entry.frame)
    };
    let Some(frame) = target else {
        return false;
    };
    dispatch(
        shared,
        Event::ContextMenuRequested {
            id,
            x: frame.width / 2.0,
            y: frame.height / 2.0,
        },
    );
    true
}

/// Whether the widget GTK has focused in `window` has preedit text.
fn composing(shared: &Shared, window: WindowId) -> bool {
    let Some(gtk_window) = shared
        .state
        .borrow()
        .windows
        .get(&window)
        .map(|w| w.window.clone())
    else {
        return false;
    };
    let Some(focus) = gtk4::prelude::RootExt::focus(&gtk_window) else {
        return false;
    };
    // SAFETY: `ime::track` only ever stores a `bool` under the key.
    unsafe {
        focus
            .data::<bool>(super::ime::PREEDIT)
            .is_some_and(|p| *p.as_ref())
    }
}

/// The focused core widget of `window`, if it can take focus.
fn focused_in(shared: &Shared, window: WindowId) -> Option<(WidgetId, WidgetKind)> {
    let state = shared.state.borrow();
    let gtk_window = state.windows.get(&window)?.window.clone();
    let focus = gtk4::prelude::RootExt::focus(&gtk_window)?;
    let id = focus::widget_for(&state, &focus)?;
    let entry = state.widgets.get(&id)?;
    focus::can_take_focus(entry).then_some((id, entry.kind))
}

/// Whether `id` still has GTK's focus and may keep it.
fn still_focused(shared: &Shared, id: WidgetId) -> bool {
    let state = shared.state.borrow();
    let Some(entry) = state.widgets.get(&id) else {
        return false;
    };
    let root = entry.native.root();
    let has_focus = root
        .root()
        .and_then(|r| gtk4::prelude::RootExt::focus(&r))
        .is_some_and(|f| f == root || f.is_ancestor(&root));
    has_focus && focus::can_take_focus(entry)
}

/// The visible widgets of `window` in document order, only those inside
/// `modal` when there is one.
fn in_order(shared: &Shared, window: WindowId, modal: Option<&gtk4::Widget>) -> Vec<WidgetId> {
    let mut order = focus::document_order(shared, window, true);
    if let Some(modal) = modal {
        order.retain(|id| inside(shared, *id, modal));
    }
    order
}

/// The visible, enabled buttons of `window` (inside `modal` when there is
/// one), in document order.
fn buttons(
    shared: &Shared,
    window: WindowId,
    modal: Option<&gtk4::Widget>,
) -> Vec<(super::WidgetState, gtk4::Button)> {
    let order = in_order(shared, window, modal);
    let state = shared.state.borrow();
    order
        .iter()
        .filter_map(|id| {
            let entry = state.widgets.get(id)?;
            let Native::Button { button, .. } = &entry.native else {
                return None;
            };
            button
                .is_sensitive()
                .then(|| (entry.state.clone(), button.clone()))
        })
        .collect()
}

/// The push button of widget `id`, when it is visible and enabled.
fn focused_button(shared: &Shared, id: WidgetId) -> Option<gtk4::Button> {
    let state = shared.state.borrow();
    match &state.widgets.get(&id)?.native {
        Native::Button { button, .. } if button.is_sensitive() && button.is_visible() => {
            Some(button.clone())
        }
        _ => None,
    }
}

/// What a key equivalent or a button role clicks.
enum Target {
    Button(gtk4::Button),
    /// A clickable surface (`Capabilities::surface_key_equivalents`,
    /// `Capabilities::surface_button_roles`).
    Surface(WidgetId),
}

impl Target {
    fn click(self, shared: &Rc<Shared>) {
        match self {
            Target::Button(button) => button.emit_clicked(),
            Target::Surface(id) => dispatch(shared, Event::Clicked { id }),
        }
    }
}

/// Whether `entry` is a clickable surface that is not disabled.
fn pressable_surface(entry: &super::WidgetEntry) -> bool {
    matches!(entry.native, Native::Surface { .. })
        && entry.state.clickable
        && !entry.state.disabled
        && entry.native.root().is_sensitive()
}

/// Step 3: the first button or clickable surface, in document order, whose
/// key equivalent matches.
fn equivalent_target(
    shared: &Shared,
    window: WindowId,
    modal: Option<&gtk4::Widget>,
    key: Key,
    modifiers: Modifiers,
) -> Option<Target> {
    let shortcut = Shortcut::new(key, modifiers);
    let order = in_order(shared, window, modal);
    let state = shared.state.borrow();
    order.into_iter().find_map(|id| {
        let entry = state.widgets.get(&id)?;
        if entry.state.key_equivalent != Some(shortcut) {
            return None;
        }
        match &entry.native {
            Native::Button { button, .. } if button.is_sensitive() => {
                Some(Target::Button(button.clone()))
            }
            _ if pressable_surface(entry) => Some(Target::Surface(id)),
            _ => None,
        }
    })
}

/// Step 4: plain Return's `Default` button, plain Escape's `Cancel` one.
/// Role surfaces (a popover's scrim, a themed default or cancel button)
/// come first, the topmost (last in document order) first; then native
/// buttons in document order.
fn role_target(
    shared: &Shared,
    window: WindowId,
    modal: Option<&gtk4::Widget>,
    key: Key,
    modifiers: Modifiers,
) -> Option<Target> {
    let role = match (key, modifiers.is_empty()) {
        (Key::Enter, true) => ButtonRole::Default,
        (Key::Escape, true) => ButtonRole::Cancel,
        _ => return None,
    };
    let surface = {
        let order = in_order(shared, window, modal);
        let state = shared.state.borrow();
        order.into_iter().rev().find(|id| {
            state
                .widgets
                .get(id)
                .is_some_and(|entry| pressable_surface(entry) && entry.state.button_role == role)
        })
    };
    if let Some(id) = surface {
        return Some(Target::Surface(id));
    }
    buttons(shared, window, modal)
        .into_iter()
        .find(|(state, _)| state.button_role == role)
        .map(|(_, button)| Target::Button(button))
}

/// Mark the window holding `widget` for a default-button refresh at the end
/// of the batch (see [`refresh_defaults`]).
pub(super) fn refresh_default_later(shared: &Shared, _widget: &gtk4::Widget) {
    shared.defaults_dirty.set(true);
}

/// Make each window's first visible, enabled `Default` button GTK's default
/// widget, which the theme draws with default-button emphasis.
pub(super) fn refresh_defaults(shared: &Shared) {
    if !shared.defaults_dirty.replace(false) {
        return;
    }
    let windows: Vec<(WindowId, gtk4::ApplicationWindow)> = shared
        .state
        .borrow()
        .windows
        .iter()
        .map(|(id, w)| (*id, w.window.clone()))
        .collect();
    for (id, window) in windows {
        // Behind a modal surface the window's default button is inert.
        let modal = topmost_modal(shared, id);
        let order = in_order(shared, id, modal.as_ref());
        let default = {
            let state = shared.state.borrow();
            order.iter().find_map(|id| {
                let entry = state.widgets.get(id)?;
                match &entry.native {
                    Native::Button { button, .. }
                        if entry.state.button_role == ButtonRole::Default
                            && button.is_sensitive() =>
                    {
                        Some(button.clone())
                    }
                    _ => None,
                }
            })
        };
        window.set_default_widget(default.as_ref());
    }
}
