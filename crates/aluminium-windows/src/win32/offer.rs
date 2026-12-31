//! A message of the loop as the widgets take it: what the focused one does
//! with a key, and the walk of the focus. The order of all the steps for a key
//! is `keyboard.rs`.
//!
//! * The focused control handles its own keys as usual (the message goes
//!   on to `IsDialogMessageW` and the control). Which keys it keeps is
//!   decided by `logic::focused_key`, which mirrors the reference.
//! * A focusable surface reports every key as `KeyDown`; plain Space then
//!   clicks it if it is clickable and still focused.
//! * Where the focused control owns Return (`ReturnKey::FocusedControl`,
//!   Windows' idiom), a focused push button or clickable surface takes
//!   plain Return: it clicks, and the default button does not fire. The
//!   focused push button carries the default emphasis (`BS_DEFPUSHBUTTON`)
//!   while it has focus (`sync_default_emphasis`), as in dialogs.

use std::rc::Rc;

use aluminium_core::protocol::{
    ButtonRole, Event, Key, Modifiers, TextTabPress, WidgetId, WidgetKind,
};
use aluminium_core::theme::ReturnKey;

use super::line::{Deliver, Offered};
use super::modals::Began;
use super::widget_focus::{can_take_focus, focus_owner};
use super::widget_keys::{move_on, reach, root_matches, root_modal, topmost_modal};
use super::window::{message_key, modifiers_now};
use super::Win32Content;
use crate::logic::{focused_key, FocusedKey};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::EM_REPLACESEL;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    IsDialogMessageW, SendMessageW, MSG, WM_KEYDOWN, WM_SYSKEYDOWN,
};

/// Whether the control with keyboard focus belongs to an input that is
/// composing (between `WM_IME_STARTCOMPOSITION` and its end).
pub(super) fn composing(shared: &Win32Content) -> bool {
    let Ok(st) = shared.state.try_borrow() else {
        return false;
    };
    // SAFETY: plain query.
    let focus = unsafe { GetFocus() };
    focus_owner(&st, focus)
        .and_then(|id| st.content.widgets.get(&id.0))
        .is_some_and(|w| w.composing)
}

/// The key press `msg` in window `root`, as what has the focus there takes it.
pub(super) fn offer(
    shared: &Rc<Win32Content>,
    root: HWND,
    msg: &MSG,
    key: Key,
    modifiers: Modifiers,
) -> Offered {
    let behind_modal;
    let focused = {
        let Ok(st) = shared.state.try_borrow() else {
            return Offered::Pass { walk: true };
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
            shared
                .shell
                .deliver_now(Event::KeyDown { id, key, modifiers });
            if shared.core.key_consumed() {
                super::cues::show(root);
            }
            // A key the surface's handler consumed goes no further: not a
            // click, key equivalent or button role.
            if shared.core.key_consumed() || before.has_changed(shared, root) {
                return Offered::Used;
            }
            // The KeyDown handler ran app code: activate only if the surface
            // still has focus and can take it.
            let still = shared.told_focus.get() == Some(id)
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
                shared.shell.deliver_now(Event::Clicked { id });
                return Offered::Used;
            }
            Offered::left(key, modifiers)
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
                shared.shell.deliver_now(Event::Clicked { id });
            }
            Offered::Used
        }
        // A cell grid (`cell_grid/keys.rs`): step 1, the layout's text and
        // the IME; else the core, then the window's steps.
        Some((id, WidgetKind::CellGrid, _, _)) => {
            if super::cell_grid::keys::step_one(shared, id, msg, modifiers) {
                return Offered::Pass { walk: false };
            }
            super::cell_grid::keys::to_core(shared, id, key, modifiers);
            if shared.core.key_consumed() || before.has_changed(shared, root) {
                return Offered::Used;
            }
            Offered::left(key, modifiers)
        }
        // A drawn table (`table/input.rs`): its keys, then the rest.
        Some((id, WidgetKind::Table, _, _)) => {
            if super::table::input::key(shared, id, key, modifiers) {
                Offered::Used
            } else {
                Offered::left(key, modifiers)
            }
        }
        // A character selects in a drop-down, unless something takes it.
        Some((_, WidgetKind::Select, _, _))
            if matches!(key, Key::Character(_))
                && (modifiers | Modifiers::SHIFT) == Modifiers::SHIFT =>
        {
            Offered::left(key, modifiers)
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
                    Offered::Used
                }
                Some(TextTabPress::Nothing) => Offered::Used,
                Some(TextTabPress::LeavesFirst { forward }) => {
                    super::cues::show(root);
                    move_on(shared, root, !forward);
                    Offered::Used
                }
                Some(TextTabPress::Leaves { .. }) | None => Offered::left(key, modifiers),
            }
        }
        Some((_, kind, _, _)) => match focused_key(kind, key, modifiers) {
            FocusedKey::Consumed => Offered::Pass { walk: true },
            FocusedKey::ThenContinue => Offered::NotTaken(Deliver::Before),
            FocusedKey::Continue => Offered::left(key, modifiers),
        },
        // Only Tab (which moves focus) still reaches the dialog manager;
        // anything else would type into the control behind.
        None if behind_modal && key != Key::Tab => Offered::NotTaken(Deliver::Never),
        None => Offered::left(key, modifiers),
    }
}

/// Whether `msg`, on its way to a control in window `root`, moves the focus
/// instead: Tab, an arrow in a group, a mnemonic. `menu_has_it`: it is the key
/// of the window's menu bar, not the dialog manager's.
pub(super) fn walk(shared: &Win32Content, root: HWND, msg: &MSG, menu_has_it: bool) -> bool {
    if selects_by_letter(shared, root, msg) {
        super::cues::show(root);
    }
    if super::widget_keys::tab(shared, root, msg) {
        return true;
    }
    // SAFETY: msg came from GetMessageW/PeekMessageW on this thread; root is a
    // live top-level window of this session.
    !menu_has_it && unsafe { IsDialogMessageW(root, msg) }.as_bool()
}

/// Whether `msg` is a character that selects in a drop-down: one nothing took.
fn selects_by_letter(shared: &Win32Content, root: HWND, msg: &MSG) -> bool {
    let press = msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN;
    if !press || !matches!(message_key(msg), Some(Key::Character(_))) {
        return false;
    }
    let plain = (modifiers_now() | Modifiers::SHIFT) == Modifiers::SHIFT;
    plain
        && shared.state.try_borrow().is_ok_and(|st| {
            // SAFETY: plain query.
            let id = focus_owner(&st, unsafe { GetFocus() });
            id.is_some_and(|id| {
                st.content.widgets.get(&id.0).is_some_and(|w| {
                    w.kind == WidgetKind::Select
                        && root_matches(&st, w.window, root)
                        && reach(&st, w.window).is_none_or(|r| r.has(&st, id))
                })
            })
        })
}

/// The modal surfaces of a window as a key came to it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Before {
    /// The topmost one.
    modal: Option<WidgetId>,
    began: Began,
}

impl Before {
    fn now(shared: &Win32Content, root: HWND) -> Self {
        Before {
            modal: root_modal(shared, root),
            began: Began::now(shared),
        }
    }

    /// Whether one was shown or closed since in window `root`, or both.
    fn has_changed(self, shared: &Win32Content, root: HWND) -> bool {
        root_modal(shared, root) != self.modal || !self.began.goes_on(shared, root)
    }
}
