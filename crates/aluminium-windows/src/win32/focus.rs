//! Keyboard focus: `Mutation::Focus` requests and `Event::FocusChanged`
//! reports.
//!
//! **Reports.** Rather than hooking every control's `WM_SETFOCUS` and
//! `WM_KILLFOCUS` (composites focus inner windows, and comctl32 controls
//! differ in what they notify), the backend compares the window manager's
//! focus (`GetFocus`) with the widget it last reported, whenever the core
//! is idle: after every message the loop delivers and after every batch.
//! A difference becomes **one** event at a time, losing focus first, and
//! the comparison runs again after the core's reply is applied, so a reply
//! that moves focus elsewhere, or disables, hides or destroys the widget
//! that was about to gain it, decides what is reported next (the
//! contract's "reports agree with the final state").
//!
//! * The focused widget is the nearest widget window at or above the focus
//!   window: a radio group's row counts as the group, a control inside a
//!   surface as that control.
//! * Focus on a top-level window itself, with no control focused, is no
//!   widget.
//! * When the thread has no focus, or it is in a window that is not this
//!   session's (another app, another session on the thread), nothing
//!   changes: deactivating a window keeps its widget's focus, as AppKit's
//!   first responder does, and `WM_ACTIVATE` puts native focus back on it.
//! * A focused widget that becomes disabled or hidden loses focus (Windows
//!   leaves native focus on it): the loss is reported and native focus moves
//!   to the top-level window, from where Tab enters the controls again.
//! * A destroyed widget's loss is not reported.
//! * A widget behind a modal surface keeps its focus as far as the core can
//!   tell, though the top-level window has it (`set_aside.rs`).
//!
//! **Requests.** `Focus { id }` is applied after its batch: the widget's
//! window is activated and the control focused, unless it is hidden,
//! disabled or not focusable. The report follows from the comparison above.

use std::rc::Rc;

use aluminium_core::protocol::{ActivationPolicy, Event, WidgetId};

use super::notices;
use super::state::{Shared, State};
use super::util::key;
use super::widget_focus::{can_take_focus, focus_owner, focus_window, pointer_holds};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, GetFocus, IsWindowEnabled, SetActiveWindow, SetFocus,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetLastActivePopup, IsIconic, SetForegroundWindow, SetWindowPos, ShowWindow,
    GA_ROOT, HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_RESTORE, SW_SHOWNOACTIVATE,
};

/// Where native focus is, in widget terms: `Some(widget or None)` when the
/// focus window is in one of this session's windows, `None` when native
/// focus tells nothing about them (no focus on the thread, or another
/// app's or session's window has it).
fn native_focus(shared: &Shared, st: &State) -> Option<Option<WidgetId>> {
    // SAFETY: plain query.
    let focus = unsafe { GetFocus() };
    if focus.0.is_null() {
        return None;
    }
    // SAFETY: plain window-manager query.
    let root = unsafe { GetAncestor(focus, GA_ROOT) };
    st.shell
        .window_ids
        .contains_key(&key(root))
        .then(|| match focus == root {
            // None, or one behind a dialog, which keeps it for the core.
            true => super::set_aside::focused(shared, st, root),
            false => focus_owner(st, focus),
        })
}

/// The next focus report, if the reported focus and the native focus
/// differ; updates `Shared::reported_focus` as if the event were already
/// delivered. Call only while the core is idle, and deliver the event
/// before calling again: each report runs app code that may move focus.
pub(super) fn next_focus_event(shared: &Rc<Shared>) -> Option<Event> {
    super::set_aside::keep_in_reach(shared);
    // A page's focus, while a menu has its keys: the page keeps it as far
    // as the app can tell.
    if super::drawn_menu::borrows_focus(shared) || super::drawn_menu_bar::borrows_focus(shared) {
        return None;
    }
    let (event, clear_native) = {
        let st = shared.state.try_borrow().ok()?;
        let mut reported = shared.reported_focus.get();
        if reported.is_some_and(|id| !st.content.widgets.contains_key(&id.0)) {
            // Destroyed: its loss is not reported.
            reported = None;
            shared.reported_focus.set(None);
        }
        let target = native_focus(shared, &st).unwrap_or(reported);
        // A widget that cannot hold focus (disabled, hidden) does not have
        // it, whatever the window manager says.
        let usable = target.filter(|id| can_take_focus(&st, *id));
        let stuck = target.is_some() && usable.is_none();
        if usable == reported {
            return None;
        }
        match reported {
            Some(old) => {
                shared.reported_focus.set(None);
                let clear = stuck.then(|| root_of(&st, old)).flatten();
                (
                    Event::FocusChanged {
                        id: old,
                        focused: false,
                    },
                    clear,
                )
            }
            None => {
                let id = usable?;
                shared.reported_focus.set(Some(id));
                (Event::FocusChanged { id, focused: true }, None)
            }
        }
    };
    // The default emphasis follows a focused push button.
    super::widget_keys::sync_default_emphasis(shared);
    if let Some(root) = clear_native {
        // Native focus would stay on the disabled or hidden control; park
        // it on the top-level window (no widget), where Tab starts over.
        // SAFETY: root is a live top-level window of this thread.
        unsafe {
            let _ = SetFocus(Some(root));
        }
    }
    // R5-W1: focus that comes to a widget any way but a pointer press
    // (Tab, a mnemonic, UI Automation's SetFocus, the app) brings it into
    // view, once the batch its report answers is applied. A press focuses
    // what is already under the pointer, and a held one goes on under it.
    if let Event::FocusChanged { id, focused: true } = event {
        if !shared.pointer_press.get() && !pointer_holds(shared, id) {
            shared.state.borrow_mut().content.reveal.push(id);
        }
    }
    Some(event)
}

/// The top-level window holding widget `id`.
fn root_of(st: &State, id: WidgetId) -> Option<HWND> {
    let w = st.content.widgets.get(&id.0)?;
    st.shell.windows.get(&w.window.0).map(|d| d.hwnd)
}

/// Record a `Focus { id }` request; the last one in a batch wins and is
/// applied by [`apply_focus_request`] once the batch is done.
pub(super) fn request_focus(shared: &Shared, id: WidgetId) {
    shared.focus_request.set(Some(id));
}

/// Apply the batch's focus request, if any: activate the widget's window
/// and focus its control, unless it cannot take focus (then the request is
/// ignored, as the contract says).
pub(super) fn apply_focus_request(shared: &Rc<Shared>) {
    let Some(id) = shared.focus_request.take() else {
        return;
    };
    let (hwnd, root) = {
        let st = shared.state.borrow();
        if !can_take_focus(&st, id) {
            return;
        }
        let Some(w) = st.content.widgets.get(&id.0) else {
            return;
        };
        let Some(root) = st.shell.windows.get(&w.window.0).map(|d| d.hwnd) else {
            return;
        };
        (focus_window(w), root)
    };
    // SAFETY: live windows of this thread. Activating the window first
    // makes it the key window, as the contract asks; SetFocus then raises
    // the focus messages synchronously (their events are queued while the
    // batch applies, and delivered afterwards).
    unsafe {
        if GetActiveWindow() != root {
            let _ = SetActiveWindow(root);
        }
    }
    if super::set_aside::ask(shared, id, hwnd) {
        return;
    }
    // SAFETY: as above.
    unsafe {
        let _ = SetFocus(Some(hwnd));
    }
    // R5-W1: focus moved by the app is revealed as keyboard focus is, but
    // for what a press is on, which would move under the pointer: a colour
    // picker's square, taller than the flyout it scrolls in.
    if !pointer_holds(shared, id) {
        super::frames::scroll_to_visible(shared, id);
    }
}

/// `FocusWindow`, once the batch's windows are shown: bring each window to
/// the front with the keyboard, restored if it is minimised. A background
/// (`Prohibited`) app's window only comes to the top of the app's own
/// windows, without the foreground.
pub(super) fn apply_window_focus_requests(shared: &Rc<Shared>) {
    let requests = shared.window_focus_requests.take();
    for id in requests {
        let Some(hwnd) = shared
            .state
            .borrow()
            .shell
            .windows
            .get(&id.0)
            .map(|w| w.hwnd)
        else {
            continue; // closed in the same batch
        };
        let prohibited = shared.appliance.services.borrow().policy == ActivationPolicy::Prohibited;
        // SAFETY: plain calls on a live window of this thread.
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(
                    hwnd,
                    if prohibited {
                        SW_SHOWNOACTIVATE
                    } else {
                        SW_RESTORE
                    },
                );
            }
            if prohibited {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOP),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                continue;
            }
        }
        bring_to_front(shared, hwnd);
    }
}

/// Make `hwnd` the foreground window, or, while an alert or dialog has it
/// disabled, the one the user has to answer. Windows grants this to an app
/// the user is interacting with (a tray click, a key, a click in one of
/// its windows); otherwise it flashes the window's taskbar button instead
/// (`SetForegroundWindow`'s documented rule), which is left so.
pub(super) fn bring_to_front(shared: &Shared, hwnd: HWND) {
    // SAFETY: plain calls on live windows of this thread.
    unsafe {
        let target = if IsWindowEnabled(hwnd).as_bool() {
            hwnd
        } else {
            let popup = GetLastActivePopup(hwnd);
            // A `NonBlocking` alert may be the one last active, or none.
            let blocking = shared.alerts.borrow().dialog;
            match blocking {
                Some(alert) if popup == hwnd || notices::dialogs(shared).contains(&popup) => alert,
                _ => popup,
            }
        };
        let _ = SetForegroundWindow(target);
    }
}

/// While held, focus changes are reported as a pointer press's, which
/// does not reveal what it focused (R5-W1). Held across delivering the
/// press and the focus reports that follow it.
pub(super) struct PointerPress<'a> {
    shared: &'a Shared,
    previous: bool,
}

impl<'a> PointerPress<'a> {
    /// Hold it if `pressing`; otherwise leave the state as it is.
    pub(super) fn enter(shared: &'a Shared, pressing: bool) -> Self {
        let previous = shared.pointer_press.get();
        shared.pointer_press.set(previous || pressing);
        PointerPress { shared, previous }
    }
}

impl Drop for PointerPress<'_> {
    fn drop(&mut self) {
        self.shared.pointer_press.set(self.previous);
    }
}
