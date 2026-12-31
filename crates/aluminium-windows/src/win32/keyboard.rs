//! Keyboard dispatch in the message loop: the contract's order for a key
//! pressed in a window (input method, focused widget, key equivalents,
//! button roles), applied to the real `WM_KEYDOWN`/`WM_SYSKEYDOWN`
//! messages before the dialog manager sees them.
//!
//! * While the IME owns the key (`VK_PROCESSKEY`), nothing here runs.
//! * The focused control handles its own keys as usual (the message goes
//!   on to `IsDialogMessageW` and the control). Which keys it keeps is
//!   decided by `logic::focused_key`, which mirrors the reference.
//! * A focusable surface reports every key as `KeyDown`; plain Space then
//!   clicks it if it is clickable and still focused.
//! * A key the focused widget passes on activates the first visible,
//!   enabled button whose `KeyEquivalent` matches, else plain Return the
//!   window's `Default` button and plain Escape its `Cancel` button. A
//!   text input's Return reaches the `EDIT` first (it submits), then the
//!   default button, in that order.
//! * Where the focused control owns Return (`ReturnKey::FocusedControl`,
//!   Windows' idiom), a focused push button or clickable surface takes
//!   plain Return: it clicks, and the default button does not fire. The
//!   focused push button carries the default emphasis (`BS_DEFPUSHBUTTON`)
//!   while it has focus (`sync_default_emphasis`), as in dialogs.
//! * Plain Return that nothing takes is dropped: the dialog manager would
//!   otherwise click the focused push button, which the contract forbids.

use std::rc::Rc;

use aluminium_core::protocol::{
    ButtonRole, Event, Key, Modifiers, TextTabPress, WidgetId, WidgetKind,
};

use super::dispatch::dispatch_event;
use super::set_aside::Began;
use super::state::Shared;
use super::widget_focus::{can_take_focus, focus_owner};
use super::widget_keys::{
    click_matching_button, is_container, modal_scope, reach, root_matches, root_modal, stop_after,
    tab_order, topmost_modal,
};
use crate::logic::{focused_key, key_from_vk, FocusedKey};

use aluminium_core::theme::ReturnKey;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::{EM_REPLACESEL, EM_SETSEL};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, MapVirtualKeyW, SetFocus, MAPVK_VK_TO_CHAR, VK_CONTROL, VK_LWIN,
    VK_MENU, VK_PROCESSKEY, VK_RWIN, VK_SHIFT, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, DLGC_HASSETSEL, DLGC_WANTALLKEYS, DLGC_WANTTAB, MSG, WM_GETDLGCODE, WM_KEYDOWN,
    WM_KEYFIRST, WM_KEYLAST, WM_SYSKEYDOWN,
};

/// What the loop does with a key message after [`before_dispatch`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum KeyRoute {
    /// Not a key this module handles: process it as usual.
    Normal,
    /// Handled here: do not process it further.
    Consumed,
    /// Process it as usual, then call [`after_dispatch`] with this key and
    /// the modal surfaces as they were before it was processed.
    ThenButtons(Key, Modifiers, Before),
    /// The focused input is composing: the key belongs to the input method,
    /// so it goes straight to the control (no dialog navigation, no key
    /// dispatch to the core).
    ToInputMethod,
}

/// The modifier keys held now, from the thread's key state (which is that
/// of the message being processed).
fn modifiers_now() -> Modifiers {
    // SAFETY: plain queries of this thread's key state.
    let down = |vk: u16| unsafe { GetKeyState(i32::from(vk)) } < 0;
    let mut m = Modifiers::NONE;
    if down(VK_SHIFT.0) {
        m |= Modifiers::SHIFT;
    }
    if down(VK_CONTROL.0) {
        m |= Modifiers::CONTROL;
    }
    if down(VK_MENU.0) {
        m |= Modifiers::ALT;
    }
    if down(VK_LWIN.0) || down(VK_RWIN.0) {
        m |= Modifiers::META;
    }
    m
}

/// The protocol key of a key message.
fn message_key(msg: &MSG) -> Option<Key> {
    let vk = msg.wParam.0 as u16;
    // SAFETY: pure keyboard-layout query.
    let mapped = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_CHAR) };
    // Bit 31 marks a dead key; its character is still the key's.
    let mapped = char::from_u32(mapped & 0x7FFF_FFFF).filter(|c| *c != '\0');
    key_from_vk(vk, mapped)
}

/// The shortcut that key message `msg` is.
pub(super) fn message_shortcut(msg: &MSG) -> Option<aluminium_core::protocol::Shortcut> {
    let key = message_key(msg)?;
    Some(aluminium_core::protocol::Shortcut::new(
        key,
        modifiers_now(),
    ))
}

/// Whether the control with keyboard focus belongs to an input that is
/// composing (between `WM_IME_STARTCOMPOSITION` and its end).
pub(super) fn composing_focus(shared: &Shared) -> bool {
    let Ok(st) = shared.state.try_borrow() else {
        return false;
    };
    // SAFETY: plain query.
    let focus = unsafe { GetFocus() };
    focus_owner(&st, focus)
        .and_then(|id| st.content.widgets.get(&id.0))
        .is_some_and(|w| w.composing)
        // A command bar's search field (`command_bar.rs`).
        || super::command_bar::composing_field(&st, focus)
}

/// Route a key message of window `root` before the dialog manager.
pub(super) fn before_dispatch(shared: &Rc<Shared>, root: HWND, msg: &MSG) -> KeyRoute {
    if msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN {
        super::cell_grid::key_seen(shared, msg.hwnd);
    }
    if (WM_KEYFIRST..=WM_KEYLAST).contains(&msg.message) && composing_focus(shared) {
        return KeyRoute::ToInputMethod;
    }
    if msg.message != WM_KEYDOWN && msg.message != WM_SYSKEYDOWN {
        return KeyRoute::Normal;
    }
    if msg.wParam.0 as u16 == VK_PROCESSKEY.0 {
        return KeyRoute::Normal; // the input method has it
    }
    let Some(key) = message_key(msg) else {
        return KeyRoute::Normal;
    };
    let modifiers = modifiers_now();
    // The command bar: its buttons, its search field (typed into as a text
    // input is) and F6 between the bar and the content.
    let bar = super::command_bar::route_key(shared, root, key, modifiers, || {
        match focused_key(WidgetKind::TextInput, key, modifiers) {
            FocusedKey::Consumed => KeyRoute::Normal,
            FocusedKey::ThenContinue => {
                KeyRoute::ThenButtons(key, modifiers, Before::now(shared, root))
            }
            FocusedKey::Continue => buttons_or_normal(shared, root, key, modifiers),
        }
    });
    if let Some(route) = bar {
        return route;
    }
    let behind_modal;
    let focused = {
        let Ok(st) = shared.state.try_borrow() else {
            return KeyRoute::Normal;
        };
        // SAFETY: plain query.
        let focus = unsafe { GetFocus() };
        let owner = focus_owner(&st, focus);
        // Behind a modal surface no control gets a key at all (not even as a
        // native message). With the focus on the window itself
        // (`set_aside.rs`) the dialog manager would take the arrows and the
        // letters to the controls there. The system's own go on (Alt+F4).
        let on_window = || {
            let window = st.shell.window_ids.get(&super::util::key(root));
            focus == root
                && msg.message == WM_KEYDOWN
                && window.is_some_and(|w| topmost_modal(&st, *w).is_some())
        };
        behind_modal = match owner {
            Some(id) => st.content.widgets.get(&id.0).is_some_and(|w| {
                root_matches(&st, w.window, root)
                    && reach(&st, w.window).is_some_and(|r| !r.has(&st, id))
            }),
            None => on_window(),
        };
        owner
            .filter(|id| {
                st.content.widgets.get(&id.0).is_some_and(|w| {
                    // A focused control behind a modal surface gets no key:
                    // it goes on to the modal's roles.
                    root_matches(&st, w.window, root)
                        && reach(&st, w.window).is_none_or(|r| r.has(&st, *id))
                })
            })
            .and_then(|id| {
                st.content
                    .widgets
                    .get(&id.0)
                    .map(|w| (id, w.kind, w.focusable, w.clickable))
            })
    };
    // A handler that shows or closes a modal surface while the key is
    // dispatched owns the key: it goes no further (one key, one owner).
    let before = Before::now(shared, root);
    match focused {
        Some((id, WidgetKind::Surface, true, clickable)) => {
            dispatch_event(shared, Event::KeyDown { id, key, modifiers });
            if shared.core.key_consumed() {
                super::cues::show(root);
            }
            // A key the surface's handler consumed goes no further: not a
            // click, key equivalent or button role.
            if shared.core.key_consumed() || before.has_changed(shared, root) {
                return KeyRoute::Consumed;
            }
            // The KeyDown handler ran app code: activate only if the surface
            // still has focus and can take it.
            let still = shared.reported_focus.get() == Some(id)
                && shared.state.try_borrow().is_ok_and(|st| {
                    // A disabled role surface (`Prop::Enabled(false)`
                    // reaches only its themed state) does not press.
                    can_take_focus(&st, id)
                        && st
                            .content
                            .widgets
                            .get(&id.0)
                            .is_some_and(|w| w.a11y.themed.enabled)
                });
            // Space presses it everywhere; plain Return too where the
            // focused control owns Return (Windows: "Who owns Return").
            let presses = key == Key::Space
                || (key == Key::Enter && shared.core.return_key() == ReturnKey::FocusedControl);
            if clickable && presses && modifiers.is_empty() && still {
                dispatch_event(shared, Event::Clicked { id });
                return KeyRoute::Consumed;
            }
            buttons_or_normal(shared, root, key, modifiers)
        }
        // Where the focused control owns Return, a focused push button
        // takes plain Return: it clicks, and the default button does not
        // fire (the dialog manager would otherwise send its own command).
        Some((id, WidgetKind::Button, _, _))
            if key == Key::Enter
                && modifiers.is_empty()
                && shared.core.return_key() == ReturnKey::FocusedControl =>
        {
            // In a dialog, Return runs no destructive action: Space does.
            let usable = shared.state.try_borrow().is_ok_and(|st| {
                let role = st.content.widgets.get(&id.0).map(|w| w.button_role);
                can_take_focus(&st, id)
                    && (before.modal.is_none() || role != Some(ButtonRole::Destructive))
            });
            if usable {
                dispatch_event(shared, Event::Clicked { id });
            }
            KeyRoute::Consumed
        }
        // A cell grid (`cell_grid/keys.rs`): step 1, the layout's text and
        // the IME; else the core, then the window's steps.
        Some((id, WidgetKind::CellGrid, _, _)) => {
            if let Some(route) = super::cell_grid::keys::step_one(shared, id, msg, modifiers) {
                return route;
            }
            super::cell_grid::keys::to_core(shared, id, key, modifiers);
            if shared.core.key_consumed() || before.has_changed(shared, root) {
                return KeyRoute::Consumed;
            }
            buttons_or_normal(shared, root, key, modifiers)
        }
        // A drawn table (`table/input.rs`): its keys, then the rest.
        Some((id, WidgetKind::Table, _, _)) => {
            if super::table::input::key(shared, id, key, modifiers) {
                KeyRoute::Consumed
            } else {
                buttons_or_normal(shared, root, key, modifiers)
            }
        }
        // A character selects in a drop-down, unless something takes it.
        Some((_, WidgetKind::Select, _, _))
            if matches!(key, Key::Character(_))
                && (modifiers | Modifiers::SHIFT) == Modifiers::SHIFT =>
        {
            let route = buttons_or_normal(shared, root, key, modifiers);
            if route == KeyRoute::Normal {
                super::cues::show(root);
            }
            route
        }
        // Tab in a text area, by its `TextTabKey`.
        Some((id, WidgetKind::TextArea, _, _)) if key == Key::Tab => {
            let press = shared.state.try_borrow().ok().and_then(|st| {
                let w = st.content.widgets.get(&id.0)?;
                w.tab_key.press(key, modifiers, can_take_focus(&st, id))
            });
            match press {
                Some(TextTabPress::Types) => {
                    // The EDIT would first ask a dialog that is not there.
                    // Undoable, and reported (`EN_CHANGE`), as typing is.
                    // SAFETY: a live window of this thread; the text
                    // outlives the call.
                    unsafe {
                        let text = windows::core::w!("\t");
                        let (undo, text) = (WPARAM(1), LPARAM(text.as_ptr() as isize));
                        SendMessageW(GetFocus(), EM_REPLACESEL, Some(undo), Some(text));
                    }
                    KeyRoute::Consumed
                }
                Some(TextTabPress::Nothing) => KeyRoute::Consumed,
                Some(TextTabPress::LeavesFirst { forward }) => {
                    super::cues::show(root);
                    move_on(shared, root, !forward);
                    KeyRoute::Consumed
                }
                Some(TextTabPress::Leaves { .. }) | None => {
                    buttons_or_normal(shared, root, key, modifiers)
                }
            }
        }
        Some((_, kind, _, _)) => match focused_key(kind, key, modifiers) {
            FocusedKey::Consumed => KeyRoute::Normal,
            FocusedKey::ThenContinue => KeyRoute::ThenButtons(key, modifiers, before),
            FocusedKey::Continue => buttons_or_normal(shared, root, key, modifiers),
        },
        None => match buttons_or_normal(shared, root, key, modifiers) {
            // Only Tab (which moves focus) still reaches the dialog
            // manager; anything else would type into the control behind.
            KeyRoute::Normal if behind_modal && key != Key::Tab => KeyRoute::Consumed,
            route => route,
        },
    }
}

/// Steps 3 and 4 for a key nothing focused consumed: click the matching
/// button, or let the message go on (dropping a plain Return nothing took).
fn buttons_or_normal(shared: &Rc<Shared>, root: HWND, key: Key, modifiers: Modifiers) -> KeyRoute {
    if click_matching_button(shared, root, key, modifiers) {
        return KeyRoute::Consumed;
    }
    if key == Key::Enter && modifiers.is_empty() {
        KeyRoute::Consumed
    } else {
        KeyRoute::Normal
    }
}

/// After a `ThenButtons` key was processed by the focused control: the
/// buttons step, unless processing it showed or closed a modal surface
/// (since `before`), which then owns the key.
pub(super) fn after_dispatch(
    shared: &Rc<Shared>,
    root: HWND,
    key: Key,
    modifiers: Modifiers,
    before: Before,
) {
    if before.has_changed(shared, root) {
        return;
    }
    click_matching_button(shared, root, key, modifiers);
}

/// The modal surfaces of a window as a key came to it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Before {
    /// The topmost one.
    modal: Option<WidgetId>,
    began: Began,
}

impl Before {
    fn now(shared: &Shared, root: HWND) -> Self {
        Before {
            modal: root_modal(shared, root),
            began: Began::now(shared),
        }
    }

    /// Whether one was shown or closed since in window `root`, or both.
    fn has_changed(self, shared: &Shared, root: HWND) -> bool {
        root_modal(shared, root) != self.modal || !self.began.goes_on(shared, root)
    }
}

/// Tab or Shift+Tab, also with Ctrl as the dialog manager takes them, where
/// that does not move the focus as it
/// should: while the top-level window itself has it (no control focused), in a
/// window with a focusable surface ([`tab_order`]), and behind a modal one,
/// whose stops are the only ones. Returns whether the key was handled.
pub(super) fn tab(shared: &Shared, root: HWND, msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN || msg.wParam.0 as u16 != VK_TAB.0 {
        return false;
    }
    let modifiers = modifiers_now();
    let either = Modifiers::CONTROL | Modifiers::SHIFT;
    if (modifiers | either) != either {
        return false;
    }
    // SAFETY: plain query.
    let focus = unsafe { GetFocus() };
    let modal = modal_scope(shared, root);
    let order = tab_order(modal.unwrap_or(root), modal.is_some());
    if focus != root {
        let ours = modal.is_some() || order.iter().any(|(h, stops)| *stops && is_container(*h));
        // SAFETY: a query of a live window; `msg` outlives it.
        let wanted = || unsafe {
            let (vk, at) = (WPARAM(VK_TAB.0.into()), LPARAM(msg as *const MSG as isize));
            SendMessageW(focus, WM_GETDLGCODE, Some(vk), Some(at)).0 as u32
                & (DLGC_WANTTAB | DLGC_WANTALLKEYS)
        };
        if !ours || msg.hwnd != focus || wanted() != 0 {
            return false;
        }
    }
    // With no stop in the modal the dialog manager would go behind it.
    move_on(shared, root, modifiers.contains(Modifiers::SHIFT)) || modal.is_some()
}

/// Move the focus of the window `root` to its next tab stop, or to the one
/// before. Returns whether there is one, or the only one has the focus.
fn move_on(shared: &Shared, root: HWND, backwards: bool) -> bool {
    let modal = modal_scope(shared, root);
    let order = tab_order(modal.unwrap_or(root), modal.is_some());
    // SAFETY: plain query.
    let focus = unsafe { GetFocus() };
    let from = (focus != root).then_some(focus);
    let Some(target) = stop_after(&order, from, backwards) else {
        // The only stop keeps the focus.
        return focus != root;
    };
    // SAFETY: a live window of this thread. A field reached by Tab has its
    // text selected, as the dialog manager does.
    unsafe {
        let _ = SetFocus(Some(target));
        let code = SendMessageW(target, WM_GETDLGCODE, None, None).0 as u32;
        if code & DLGC_HASSETSEL != 0 {
            SendMessageW(target, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
    }
    true
}
