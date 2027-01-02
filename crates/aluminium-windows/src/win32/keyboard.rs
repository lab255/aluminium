//! Keyboard dispatch in the message loop: the contract's order for a key
//! pressed in a window (input method, focused widget, key equivalents,
//! button roles), applied to the real `WM_KEYDOWN`/`WM_SYSKEYDOWN`
//! messages before the dialog manager sees them.
//!
//! * While the IME owns the key (`VK_PROCESSKEY`), nothing here runs.
//! * What has the focus in the content takes its keys first
//!   ([`Content::offer`](super::line::Content::offer)).
//! * A key the focused widget passes on activates the first visible,
//!   enabled button whose `KeyEquivalent` matches, else plain Return the
//!   window's `Default` button and plain Escape its `Cancel` button. A
//!   text input's Return reaches the `EDIT` first (it submits), then the
//!   default button, in that order.
//! * Plain Return that nothing takes is dropped: the dialog manager would
//!   otherwise click the focused push button, which the contract forbids.
//! * A web page's keys go to the browser's process. WebView2 asks for those
//!   that may be a command before the page gets them: [`page_key`].

use std::rc::Rc;

use aluminium_core::protocol::{Event, Key, Modifiers, WidgetId, WidgetKind, WindowId};

use super::dispatch::{dispatch_event, tell, when_told};
use super::line::{Content, Deliver, InUse, KeyStep, Offered, Rest, Stroke};
use super::modals::Began;
use super::util::key;
use super::window::{message_key, modifiers_now};
use super::Shared;
use crate::logic::{focused_key, page_owns, FocusedKey};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, VK_PROCESSKEY};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetAncestor, TranslateMessage, GA_ROOT, MSG, WM_KEYDOWN, WM_KEYFIRST,
    WM_KEYLAST, WM_SYSCHAR, WM_SYSKEYDOWN,
};

/// The shortcut that key message `msg` is.
pub(super) fn message_shortcut(msg: &MSG) -> Option<aluminium_core::protocol::Shortcut> {
    let key = message_key(msg)?;
    Some(aluminium_core::protocol::Shortcut::new(
        key,
        modifiers_now(),
    ))
}

/// Whether an input method has marked text in what has the focus, of the
/// content or the toolbar.
pub(super) fn composing_focus(shared: &Shared, window: WindowId, msg: &MSG) -> bool {
    // The content is asked each time: it follows the keys.
    let content = shared.content().composing(window, msg);
    // SAFETY: a plain query.
    content || super::command_bar::composing_field(shared, unsafe { GetFocus() })
}

/// The window `msg` is for, and its handle: one of the session's, or a popup
/// of the content's in one.
fn window_of(shared: &Shared, msg: &MSG) -> Option<(WindowId, HWND)> {
    if msg.hwnd.0.is_null() {
        return None;
    }
    // SAFETY: plain window-manager query.
    let root = unsafe { GetAncestor(msg.hwnd, GA_ROOT) };
    let ours = {
        let st = shared.try_state().ok()?;
        st.window_ids.get(&key(root)).copied()
    };
    match ours {
        Some(window) => Some((window, root)),
        None => {
            let window = shared.content().owns(root)?;
            let st = shared.try_state().ok()?;
            Some((window, st.windows.get(&window.0)?.hwnd))
        }
    }
}

/// Deliver `msg`, which no menu and no alert took: first by the contract's
/// order for a key, else to the walk of the focus and the control it is for.
pub(super) fn deliver(shared: &Rc<Shared>, msg: &MSG) {
    let content = shared.content();
    let Some((window, root)) = window_of(shared, msg) else {
        if content.offer(None, msg, None) != Offered::Used {
            pass_on(msg);
        }
        return;
    };
    if (WM_KEYFIRST..=WM_KEYLAST).contains(&msg.message) && composing_focus(shared, window, msg) {
        // It belongs to the input method: straight to the control, with no
        // step of ours.
        return pass_on(msg);
    }
    let press = pressed(msg);
    let before = press.map(|_| Before::now(shared, window));
    // The toolbar: its buttons, its search field (typed into as a text input
    // is) and F6 between the bar and the content.
    let bar = press.and_then(|(key, modifiers)| {
        super::command_bar::route_key(shared, root, key, modifiers, || {
            match focused_key(WidgetKind::TextInput, key, modifiers) {
                FocusedKey::Consumed => Offered::Pass { walk: true },
                FocusedKey::ThenContinue => Offered::NotTaken(Deliver::Before),
                FocusedKey::Continue => Offered::left(key, modifiers),
            }
        })
    });
    let offered = bar.unwrap_or_else(|| content.offer(Some(window), msg, press));
    let go = |walk: bool| {
        // Alt and a letter on a window with a menu bar, itself focused
        // (nothing inside it has the focus), is the bar's, not the dialog
        // manager's: it would swallow it, and the window would never see
        // the bar's key (`SC_KEYMENU`). A window with no bar keeps the
        // dialog manager's handling.
        let menu_has_it =
            msg.hwnd == root && msg.message == WM_SYSCHAR && super::chrome::has_menu_bar(root);
        if !(walk && content.walk(window, msg, menu_has_it)) {
            pass_on(msg);
        }
    };
    let steps = |(key, modifiers)| steps(shared, &*content, window, key, modifiers);
    match (offered, press) {
        (Offered::Used, _) => {}
        (Offered::Pass { walk }, _) => go(walk),
        // Only a key has steps.
        (Offered::NotTaken(_), None) => go(true),
        (Offered::NotTaken(Deliver::After), Some(press)) => {
            if !steps(press) {
                go(true);
            }
        }
        (Offered::NotTaken(Deliver::Never), Some(press)) => {
            steps(press);
        }
        // The control uses it too; what it opened or closed owns the key.
        (Offered::NotTaken(Deliver::Before), Some(press)) => {
            go(true);
            if !before.is_some_and(|before| before.has_changed(shared, window)) {
                steps(press);
            }
        }
    }
}

/// Translate and dispatch `msg` as any loop does.
fn pass_on(msg: &MSG) {
    // SAFETY: msg came from GetMessageW/PeekMessageW on this thread.
    unsafe {
        let _ = TranslateMessage(msg);
        DispatchMessageW(msg);
    }
}

/// The key `msg` presses, with the modifiers held, unless the input method has
/// it or the protocol has no name for it.
pub(super) fn pressed(msg: &MSG) -> Option<(Key, Modifiers)> {
    if msg.message != WM_KEYDOWN && msg.message != WM_SYSKEYDOWN {
        return None;
    }
    if msg.wParam.0 as u16 == VK_PROCESSKEY.0 {
        return None;
    }
    Some((message_key(msg)?, modifiers_now()))
}

/// What a key does in its window, by steps 3 to 4.
enum Act {
    Click(WidgetId),
    Command(super::menus::Command),
}

/// Steps 3 to 4 for `window`: the button whose key equivalent is `key`, else
/// the menu item whose shortcut it is (`menus.rs`), else the button the key's
/// role activates.
fn find(
    shared: &Shared,
    content: &dyn Content,
    window: WindowId,
    key: Key,
    modifiers: Modifiers,
) -> Option<Act> {
    let there = shared.try_state();
    if !there.is_ok_and(|st| st.windows.contains_key(&window.0)) {
        return None;
    }
    // `Err`: it cannot be told what is behind a dialog. Nothing, then.
    let target = |step| content.key_target(window, key, modifiers, step);
    if let Some(id) = target(KeyStep::Equivalent).ok()? {
        return Some(Act::Click(id));
    }
    if let Some(command) = super::menus::find_shortcut(shared, window, key, modifiers) {
        return Some(Act::Command(command));
    }
    target(KeyStep::Role).ok()?.map(Act::Click)
}

/// Do what [`find`] finds. Whether there was anything.
fn steps(
    shared: &Rc<Shared>,
    content: &dyn Content,
    window: WindowId,
    key: Key,
    modifiers: Modifiers,
) -> bool {
    let act = find(shared, content, window, key, modifiers);
    let found = act.is_some();
    match act {
        Some(Act::Click(id)) => dispatch_event(shared, Event::Clicked { id }),
        Some(Act::Command(command)) => command.perform(shared),
        None => {}
    }
    found
}

/// `key` comes to the page of a web view that has the focus. Whether the app
/// has it: an enabled command, F6 to the toolbar, or the menu bar's F10 or Alt
/// and a title's letter, or if it `leaves` the page for another stop, but
/// nothing that one types or edits with. It is done in its turn, as the browser
/// waits for the answer and no other program may be called until then.
pub(super) fn page_key(
    shared: &Rc<Shared>,
    (window, page): (WindowId, WidgetId),
    (key, modifiers): (Key, Modifiers),
    stroke: Stroke,
    leaves: bool,
) -> bool {
    let Some(root) = root_of(shared, window) else {
        return false;
    };
    let apps = !page_owns(key, modifiers)
        && (super::command_bar::goes_to_bar(shared, window, key, modifiers)
            || find(shared, &*shared.content(), window, key, modifiers).is_some()
            || super::menus::bar_key(shared, (window, root), key, modifiers).is_some()
            || leaves);
    if apps {
        let pressed = (key, modifiers);
        let waiting = Waiting::now(shared, (window, page), None, pressed, Rest::OfPage(stroke));
        super::dispatch::queue_key(shared, waiting);
    }
    apps
}

/// The turn of a key of [`page_key`]: the same once more, as it is now.
fn do_page_key(
    shared: &Rc<Shared>,
    content: &dyn Content,
    (window, root): (WindowId, HWND),
    page: WidgetId,
    (key, modifiers): (Key, Modifiers),
) {
    if super::command_bar::goes_to_bar(shared, window, key, modifiers) {
        super::command_bar::route_key(shared, root, key, modifiers, || Offered::Used);
    } else if !steps(shared, content, window, key, modifiers) {
        if let Some(key) = super::menus::bar_key(shared, (window, root), key, modifiers) {
            super::menus::post_bar_key(root, key);
        } else {
            content.untaken(page, key, modifiers);
        }
    }
}

fn root_of(shared: &Shared, window: WindowId) -> Option<HWND> {
    let st = shared.try_state().ok()?;
    st.windows.get(&window.0).map(|w| w.hwnd)
}

/// A key in the queue ([`Shell::emit_key`](super::line::Shell::emit_key)).
pub(super) struct Waiting {
    window: WindowId,
    /// The one it was for.
    widget: WidgetId,
    event: Option<Event>,
    key: Key,
    modifiers: Modifiers,
    rest: Rest,
    /// As it was pressed.
    before: Before,
}

impl Waiting {
    /// The key, if a page had it, and the window it is for.
    pub(super) fn of_page(&self, shared: &Shared) -> Option<(HWND, Stroke)> {
        match self.rest {
            Rest::OfPage(stroke) => Some((root_of(shared, self.window)?, stroke)),
            _ => None,
        }
    }

    /// What there is to tell with the key.
    pub(super) fn event(&self) -> Option<&Event> {
        self.event.as_ref()
    }

    pub(super) fn now(
        shared: &Shared,
        (window, widget): (WindowId, WidgetId),
        event: Option<Event>,
        (key, modifiers): (Key, Modifiers),
        rest: Rest,
    ) -> Self {
        let before = Before::now(shared, window);
        Waiting {
            window,
            widget,
            event,
            key,
            modifiers,
            rest,
            before,
        }
    }
}

/// The turn of a key that waited: tell its event, then do for it what nobody
/// has done. Called with the queue in dispatch.
pub(super) fn take_up(shared: &Rc<Shared>, content: &dyn Content, waiting: Waiting) {
    let Waiting {
        window,
        widget,
        event,
        key,
        modifiers,
        rest,
        before,
    } = waiting;
    let root = || {
        let st = shared.state.borrow();
        st.windows.get(&window.0).map(|w| w.hwnd)
    };
    if root().is_none() {
        if let Some(event) = event {
            // Its widget went with the window.
            let _ = shared.untold.borrow_mut().dropped(&event);
        }
        return;
    }
    let event = event.and_then(|event| when_told(shared, content, before.began, event));
    if let Some(event) = event {
        // After any other event the core still has the answer to the last key.
        let answers = matches!(event, Event::KeyDown { .. });
        tell(shared, event);
        if answers && shared.core.key_consumed() {
            return;
        }
    }
    // It was pressed before the dialog that is there now, or there was.
    let changed = before.has_changed(shared, window);
    let Some(root) = root().filter(|_| !changed && !shared.quit.get()) else {
        return;
    };
    // What the key does comes before what was queued after it.
    let after = shared.pending.take();
    if let Rest::OfPage(_) = rest {
        if content.can_focus(widget) == Ok(true) {
            do_page_key(shared, content, (window, root), widget, (key, modifiers));
        }
        shared.pending.borrow_mut().extend(after);
        return;
    }
    let untaken = rest == Rest::StepsThenUntaken;
    let taken = untaken && content.declined(widget, key, modifiers);
    if !taken && !steps(shared, content, window, key, modifiers) && untaken {
        content.untaken(widget, key, modifiers);
    }
    shared.pending.borrow_mut().extend(after);
}

/// The modal surfaces of a window as a key came to it.
struct Before {
    /// The topmost one.
    modal: Result<Option<WidgetId>, InUse>,
    began: Began,
}

impl Before {
    fn now(shared: &Shared, window: WindowId) -> Self {
        Before {
            modal: shared.modal(window).map(|modal| modal.topmost),
            began: Began::now(shared),
        }
    }

    /// Whether one was shown or closed since in `window`, or both, or that
    /// cannot be told: it owns the key then.
    fn has_changed(&self, shared: &Shared, window: WindowId) -> bool {
        let now = Before::now(shared, window);
        now.modal.is_err() || now.modal != self.modal || self.began.is_over(shared, window)
    }
}
