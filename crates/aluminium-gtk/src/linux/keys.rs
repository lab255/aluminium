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
    ButtonRole, Event, Key, ModalToolbar, Modifiers, Shortcut, TextTabPress, WidgetId, WidgetKind,
    WindowId,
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
            let scope = scope(&shared, window);
            if request_context_menu(&shared, window, scope.as_ref()) {
                return glib::Propagation::Stop;
            }
        }
        let Some((key, modifiers)) = translate(controller, keyval, keycode, state) else {
            return glib::Propagation::Proceed;
        };
        let turn = controller
            .current_event()
            .map(|event| page_turn(&shared, window, key, modifiers, &event));
        let handled = match turn {
            Some(Turn::Pages) => false,
            Some(Turn::Gone) => true,
            Some(Turn::Steps) | None => on_key(&shared, window, key, modifiers),
        };
        if handled {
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

/// Whose turn a key is that comes while the page of a web view has the focus.
enum Turn {
    /// The page's, before the app (`Prop::WebKeys`).
    Pages,
    /// The window's steps.
    Steps,
    /// Nobody's any more: the page did not use it, but meanwhile lost the focus,
    /// or a dialog opened or closed.
    Gone,
}

/// Which event a key was. It is not held on to: that would keep its window and the
/// display. Another one may get its address, but not at the same time.
#[derive(Clone, Copy, PartialEq)]
struct Which {
    address: usize,
    time: u32,
}

impl Which {
    fn of(event: &gdk::Event) -> Self {
        Which {
            address: event.as_ptr() as usize,
            time: event.time(),
        }
    }
}

/// A key that a page had first.
struct PageKey {
    event: Which,
    page: WidgetId,
    /// `Shared::modal_changes` as it came.
    changes: u64,
}

/// How many of them are remembered. WebKit answers within a few events; what is
/// older was used.
const PAGE_KEYS_KEPT: usize = 16;

thread_local! {
    static PAGE_KEYS: std::cell::RefCell<std::collections::VecDeque<PageKey>> =
        const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}

/// Whose turn `event` is. A page that has its keys first gets it, but for F6, which
/// leaves it. WebKit puts the same event into the queue once more if the page did
/// not use it, and then it is the window's.
fn page_turn(
    shared: &Shared,
    window: WindowId,
    key: Key,
    modifiers: Modifiers,
    event: &gdk::Event,
) -> Turn {
    let event = Which::of(event);
    let page = focus::focused_content_view(shared, window).map(|(id, _)| id);
    let changes = shared.modal_changes.count(window);
    let back = PAGE_KEYS.with_borrow_mut(|keys| {
        let at = keys.iter().position(|one| one.event == event)?;
        keys.remove(at)
    });
    if let Some(back) = back {
        return match page == Some(back.page) && changes == back.changes {
            true => Turn::Steps,
            false => Turn::Gone,
        };
    }
    let first = |id: &WidgetId| {
        let state = shared.state.borrow();
        state.widgets.get(id).is_some_and(|e| e.state.page_first)
    };
    let in_reach = |id: &WidgetId| scope(shared, window).is_none_or(|scope| scope.holds(*id));
    let Some(page) = page.filter(first).filter(in_reach) else {
        return Turn::Steps;
    };
    if leaves(key, modifiers) {
        return Turn::Steps;
    }
    PAGE_KEYS.with_borrow_mut(|keys| {
        if keys.len() == PAGE_KEYS_KEPT {
            keys.pop_front();
        }
        keys.push_back(PageKey {
            event,
            page,
            changes,
        });
    });
    Turn::Pages
}

/// F6 and Shift+F6 lead out of a page.
fn leaves(key: Key, modifiers: Modifiers) -> bool {
    key == Key::F(6) && (modifiers | Modifiers::SHIFT) == Modifiers::SHIFT
}

/// Whether a focused web or log view takes this key. A page takes typing,
/// editing keys, Space and Return (a form field's newline or submit, a
/// focused link's activation), whether it uses them or not; Escape, Tab and
/// other shortcuts go on to dispatch. A log takes only what reading and copying need, so Return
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
    // A handler that shows or closes a modal, or both, takes the key with it.
    let before = shared.modal_changes.count(window);
    let plain = modifiers.is_empty();
    // `Capabilities::modal_surfaces`: while a modal surface is shown, the
    // widgets behind it are inert. A focused control outside it gets no key
    // (the key goes on to the modal's roles), and key equivalents and
    // button roles stay inside it.
    let scope = scope(shared, window);
    let modal = scope.as_ref().map(|s| s.modal);
    let reaches = |id| scope.as_ref().is_none_or(|s| s.holds(id));
    // WS-6E: a focused web or log view (never reported focused) has first
    // claim on the keys it owns, as a focused control does.
    if let Some((id, kind)) = focus::focused_content_view(shared, window) {
        if reaches(id) && content_view_owns(kind, key, modifiers) {
            return false;
        }
    }
    let focused = focused_in(shared, window).filter(|(id, _)| reaches(*id));
    // Shift-F10, like the Menu key, asks for the focused widget's context
    // menu: not one behind a modal surface.
    if key == Key::F(10)
        && modifiers == Modifiers::SHIFT
        && request_context_menu(shared, window, scope.as_ref())
    {
        return true;
    }
    // Plain Return goes to a focused push button or clickable surface
    // first where the platform gives it to the focused control.
    let return_to_focused =
        key == Key::Enter && plain && shared.core.return_key() == ReturnKey::FocusedControl;
    if let Some((id, kind)) = focused {
        let (focusable, clickable, disabled, destructive, tab_key, entry_widget) = {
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
                entry.state.tab_key,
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
        if kind == WidgetKind::TextArea {
            match tab_key.press(key, modifiers, !disabled) {
                // The view types it (`accepts-tab`).
                Some(TextTabPress::Types) => return false,
                Some(TextTabPress::Nothing) => return true,
                Some(TextTabPress::LeavesFirst { forward }) => {
                    leave(shared, window, scope.as_ref(), forward);
                    return true;
                }
                // GTK's own bindings, once the shortcuts have had it.
                Some(TextTabPress::Leaves { .. }) | None => {}
            }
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
                if shared.modal_changes.count(window) != before {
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
                if shared.modal_changes.count(window) != before {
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
                if shared.modal_changes.count(window) != before {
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
                if shared.core.key_consumed() && !keeps_return {
                    super::cues::used(shared, window);
                }
                // A key the surface's handler consumed goes no further: not
                // a click, key equivalent or button role.
                // Nor does one whose handler showed or closed a modal: it
                // must not then click this surface behind a new dialog.
                if keeps_return
                    || shared.core.key_consumed()
                    || shared.modal_changes.count(window) != before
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
    if let Some(target) = equivalent_target(shared, window, scope.as_ref(), key, modifiers) {
        target.click(shared);
        return true;
    }
    // Between key equivalents and button roles: menu shortcuts.
    if super::menu::shortcut(shared, window, key, modifiers) {
        return true;
    }
    if let Some(target) = role_target(shared, window, scope.as_ref(), key, modifiers) {
        target.click(shared);
        return true;
    }
    if leaves_page(shared, window, key, modifiers) {
        return true;
    }
    // The widgets may have changed since: what a handler above did.
    if let Some(scope) = self::scope(shared, window) {
        let shift_only = (modifiers | Modifiers::SHIFT) == Modifiers::SHIFT;
        if key == Key::Tab && shift_only {
            return tab_into_modal(shared, window, &scope, plain);
        }
        // A control behind a modal surface gets no key from GTK either (it
        // would click a focused button with Space or type into an entry).
        // This asks GTK's own focus widget, not the reported focus: a web or
        // log view (never reported focused) behind the modal gets no key
        // either.
        let focus = native_focus(shared, window);
        if focus.is_some_and(|(_, id)| !id.is_some_and(|id| scope.holds(id))) {
            return true;
        }
    }
    key == Key::Enter && plain
}

/// What the keyboard reaches while a modal surface is up
/// (`Capabilities::modal_surfaces`).
struct Scope {
    /// The topmost modal surface of the window: the last in document order.
    modal: WidgetId,
    /// It, what is in it, and what is above it: visible widgets, in document
    /// order. An overlay opened from a dialog (a popover) comes after it,
    /// and has the keyboard first. The content and the window's own chrome
    /// (a header bar) are behind.
    reach: Vec<WidgetId>,
}

impl Scope {
    fn holds(&self, id: WidgetId) -> bool {
        self.reach.contains(&id)
    }
}

/// The scope of `window`'s keys, if a visible `Prop::Modal` surface limits
/// it.
fn scope(shared: &Shared, window: WindowId) -> Option<Scope> {
    let mut order = focus::document_order(shared, window, true);
    let modal = {
        let state = shared.state.borrow();
        let is_modal = |id: &WidgetId| state.widgets.get(id).is_some_and(|e| e.state.modal);
        order.iter().rposition(is_modal)?
    };
    let reach = order.split_off(modal);
    Some(Scope {
        modal: reach[0],
        reach,
    })
}

/// A batch was applied: count the modal surfaces that came and went, before the
/// app is told anything.
pub(super) fn note_modals(shared: &Shared) {
    let windows: Vec<WindowId> = shared.state.borrow().windows.keys().copied().collect();
    let shown = windows.into_iter();
    let shown = shown.map(|window| (window, topmost_modal(shared, window)));
    shared.modal_changes.note(shown);
}

/// The topmost modal surface of `window`.
pub(super) fn topmost_modal(shared: &Shared, window: WindowId) -> Option<WidgetId> {
    scope(shared, window).map(|scope| scope.modal)
}

/// What the modal surfaces shown in `window` leave of its toolbar; `None`
/// when none is shown.
pub(super) fn over_toolbar(shared: &Shared, window: WindowId) -> Option<ModalToolbar> {
    let order = focus::document_order(shared, window, true);
    let state = shared.state.borrow();
    let shown = order.iter().filter_map(|id| state.widgets.get(id));
    let modal = shown.filter(|entry| entry.state.modal);
    ModalToolbar::together(modal.map(|entry| entry.state.modal_toolbar))
}

/// F6 in a web page goes where Tab goes from it, and with Shift to what is
/// before it. Whether it did: a page that is all there is keeps the key.
fn leaves_page(shared: &Rc<Shared>, window: WindowId, key: Key, modifiers: Modifiers) -> bool {
    if !leaves(key, modifiers) {
        return false;
    }
    let page = || {
        let view = focus::focused_content_view(shared, window);
        view.filter(|(_, kind)| *kind == WidgetKind::WebView)
    };
    let Some((id, _)) = page() else {
        return false;
    };
    let scope = scope(shared, window);
    if scope.as_ref().is_some_and(|scope| !scope.holds(id)) {
        return false;
    }
    let at = || native_focus(shared, window).map(|(widget, _)| widget);
    let Some(from) = at() else {
        return false;
    };
    // WebKit's view has stops of its own, which the user has no use for.
    let left = gets_out(from.clone(), || {
        leave(shared, window, scope.as_ref(), modifiers.is_empty());
        page().filter(|(now, _)| *now == id).and_then(|_| at())
    });
    // The page has the key then, where it was pressed.
    if !left && at().as_ref() != Some(&from) {
        from.grab_focus();
    }
    left
}

/// Whether `step` after `step` leads out of where `from` is (`None`). Not if it
/// comes to a stop a second time, `from` or any other: it goes round in there.
fn gets_out<T: PartialEq>(from: T, mut step: impl FnMut() -> Option<T>) -> bool {
    let mut passed = vec![from];
    while let Some(now) = step() {
        if passed.contains(&now) {
            return false;
        }
        passed.push(now);
    }
    true
}

/// GTK's focus widget in `window`, and the core's widget it is in.
fn native_focus(shared: &Shared, window: WindowId) -> Option<(gtk4::Widget, Option<WidgetId>)> {
    let state = shared.state.borrow();
    let gtk_window = state.windows.get(&window)?.window.clone();
    let focus = gtk4::prelude::RootExt::focus(&gtk_window)?;
    let id = focus::widget_for(&state, &focus);
    Some((focus, id))
}

/// Move the focus on (`forward`) or back, as Tab does from a control that
/// leaves it to GTK.
fn leave(shared: &Rc<Shared>, window: WindowId, scope: Option<&Scope>, forward: bool) {
    if scope.is_some_and(|scope| tab_into_modal(shared, window, scope, forward)) {
        return;
    }
    let gtk_window = {
        let state = shared.state.borrow();
        state.windows.get(&window).map(|w| w.window.clone())
    };
    if let Some(gtk_window) = gtk_window {
        gtk4::prelude::GtkWindowExt::set_focus_visible(&gtk_window, true);
        gtk_window.emit_move_focus(super::canvas::tab(forward));
    }
}

/// Tab under a modal surface, where GTK's own walk would leave it: from
/// what is behind it (the content, a header-bar button) or from nowhere into
/// it, and from the last stop of an overlay above it too. In the modal
/// itself GTK's walk goes round (`Canvas`), and this leaves it to that.
fn tab_into_modal(shared: &Rc<Shared>, window: WindowId, scope: &Scope, forward: bool) -> bool {
    let (modal, gtk_window) = {
        let state = shared.state.borrow();
        let native = state.widgets.get(&scope.modal).map(|e| &e.native);
        let Some(Native::Surface { canvas, .. }) = native else {
            return false;
        };
        let Some(entry) = state.windows.get(&window) else {
            return false;
        };
        (canvas.clone(), entry.window.clone())
    };
    let root: gtk4::Widget = modal.clone().upcast();
    let above = match native_focus(shared, window) {
        Some((focus, _)) if focus == root || focus.is_ancestor(&root) => return false,
        Some((focus, Some(id))) if scope.holds(id) => Some(focus),
        _ => None,
    };
    // As GTK does for a Tab it handles.
    gtk4::prelude::GtkWindowExt::set_focus_visible(&gtk_window, true);
    // The overlay: what holds the focus, next to what holds the modal.
    let overlay = above.and_then(|focus| {
        let up = std::iter::successors(Some(focus), |w| w.parent());
        up.take_while(|w| !root.is_ancestor(w)).last()
    });
    let moved = overlay.is_some_and(|o| o.child_focus(super::canvas::tab(forward)));
    if !moved {
        modal.enter(forward);
    }
    true
}

/// The Menu key or Shift-F10: ask for the context menu of the focused
/// widget of `window`, at its centre, when it has one. `true` when asked.
fn request_context_menu(shared: &Rc<Shared>, window: WindowId, scope: Option<&Scope>) -> bool {
    let Some((id, _)) = focused_in(shared, window) else {
        return false;
    };
    if scope.is_some_and(|s| !s.holds(id)) {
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
    super::cues::menu_asked(shared, window);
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
    super::ime::marked(&focus)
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

/// Whether `widget`, one of GTK's in `window`, is behind a modal surface: in
/// the content before it, or in the window's own chrome.
pub(super) fn is_behind_modal(shared: &Shared, window: WindowId, widget: &gtk4::Widget) -> bool {
    let id = focus::widget_for(&shared.state.borrow(), widget);
    topmost_modal(shared, window)
        .is_some_and(|modal| id.is_none_or(|id| before(shared, window, modal).contains(&id)))
}

/// The widgets of `window` before its surface `modal` in document order,
/// hidden ones too: a control in a dialog that hides is not behind it.
pub(super) fn before(shared: &Shared, window: WindowId, modal: WidgetId) -> Vec<WidgetId> {
    let mut order = focus::document_order(shared, window, false);
    order.truncate(order.iter().position(|id| *id == modal).unwrap_or(0));
    order
}

/// The widgets of `window` whose keys count, in document order: the visible
/// ones, in tables only those of the rows in view, and only those in `scope`
/// when there is one.
fn in_order(shared: &Shared, window: WindowId, scope: Option<&Scope>) -> Vec<WidgetId> {
    let mut order = focus::order_in_view(shared, window);
    if let Some(scope) = scope {
        let modal = order.iter().position(|id| *id == scope.modal);
        order.drain(..modal.unwrap_or(order.len()));
    }
    order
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
    scope: Option<&Scope>,
    key: Key,
    modifiers: Modifiers,
) -> Option<Target> {
    let shortcut = Shortcut::new(key, modifiers);
    let order = in_order(shared, window, scope);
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
/// What is no button to a user (a popover's scrim, hidden from assistive
/// technology) comes first, the topmost (last in document order) first; then
/// the first button in document order, native or drawn on a surface.
fn role_target(
    shared: &Shared,
    window: WindowId,
    scope: Option<&Scope>,
    key: Key,
    modifiers: Modifiers,
) -> Option<Target> {
    let role = match (key, modifiers.is_empty()) {
        (Key::Enter, true) => ButtonRole::Default,
        (Key::Escape, true) => ButtonRole::Cancel,
        _ => return None,
    };
    let order = in_order(shared, window, scope);
    let state = shared.state.borrow();
    let with_role = order.into_iter().filter_map(|id| {
        let entry = state.widgets.get(&id)?;
        if entry.state.button_role != role {
            return None;
        }
        match &entry.native {
            Native::Button { button, .. } if button.is_sensitive() => {
                Some((false, Target::Button(button.clone())))
            }
            _ if pressable_surface(entry) => Some((entry.state.a11y_hidden, Target::Surface(id))),
            _ => None,
        }
    });
    let (unseen, seen): (Vec<_>, Vec<_>) = with_role.partition(|(unseen, _)| *unseen);
    let target = unseen.into_iter().next_back();
    Some(target.or_else(|| seen.into_iter().next())?.1)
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
        let scope = scope(shared, id);
        let order = in_order(shared, id, scope.as_ref());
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

#[cfg(test)]
mod tests {
    use super::gets_out;

    #[test]
    fn a_round_without_the_first_stop_ends_too() {
        let go = |stops: &[Option<char>]| {
            let mut stops = stops.iter().copied();
            gets_out('a', || stops.next().expect("it goes on and on"))
        };
        assert!(go(&[None]));
        assert!(go(&[Some('b'), Some('c'), None]));
        assert!(!go(&[Some('a')]), "it does not move");
        assert!(!go(&[Some('b'), Some('a')]), "round");
        assert!(!go(&[Some('b'), Some('c'), Some('b')]), "round, without a");
    }
}
