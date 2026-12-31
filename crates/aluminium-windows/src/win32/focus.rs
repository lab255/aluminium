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

use aluminium_core::protocol::{ActivationPolicy, Event, WidgetId, WindowId};

use super::line::{Content, Focused, InUse};
use super::notices;
use super::state::Shared;
use super::util::key;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, GetFocus, IsWindowEnabled, SetActiveWindow, SetFocus,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetLastActivePopup, IsIconic, SetForegroundWindow, SetWindowPos, ShowWindow,
    GA_ROOT, HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_RESTORE, SW_SHOWNOACTIVATE,
};

/// The window of this session that has the native focus, or a control in it;
/// `None` when native focus tells nothing about them (no focus on the thread,
/// or another app's or session's window has it).
fn native_focus(shared: &Shared) -> Result<Option<WindowId>, InUse> {
    let st = shared.state.try_borrow().map_err(|_| InUse)?;
    // SAFETY: plain queries.
    let root = unsafe {
        let focus = GetFocus();
        match focus.0.is_null() {
            true => return Ok(None),
            false => GetAncestor(focus, GA_ROOT),
        }
    };
    Ok(st.shell.window_ids.get(&key(root)).copied())
}

/// The next focus report, if the reported focus and the native focus
/// differ; updates `Shared::reported_focus` as if the event were already
/// delivered. Call only while the core is idle, and deliver the event
/// before calling again: each report runs app code that may move focus.
pub(super) fn next_focus_event(shared: &Rc<Shared>) -> Option<Event> {
    let content = shared.content();
    content.keep_in_reach();
    // A page's focus, while a menu has its keys: the page keeps it as far
    // as the app can tell.
    if super::drawn_menu::borrows_focus(shared) || super::drawn_menu_bar::borrows_focus(shared) {
        return None;
    }
    // What the content cannot tell now is told in a later turn.
    next_report(shared, &*content).unwrap_or(None)
}

fn next_report(shared: &Shared, content: &dyn Content) -> Result<Option<Event>, InUse> {
    let mut reported = shared.reported_focus.get();
    let mut window = None;
    if let Some(id) = reported {
        window = content.window_of(id)?;
        if window.is_none() {
            // Destroyed: its loss is not reported.
            reported = None;
            shared.reported_focus.set(None);
        }
    }
    let target = match native_focus(shared)? {
        Some(window) => content.focused(window)?,
        None => reported,
    };
    // A widget that cannot hold focus (disabled, hidden) does not have
    // it, whatever the window manager says.
    let usable = match target {
        Some(id) => content.can_focus(id)?.then_some(id),
        None => None,
    };
    let stuck = target.is_some() && usable.is_none();
    if usable == reported {
        return Ok(None);
    }
    let Some((id, focused)) = reported
        .map(|id| (id, false))
        .or(usable.map(|id| (id, true)))
    else {
        return Ok(None);
    };
    shared.reported_focus.set(focused.then_some(id));
    content.focus_told(id, focused, shared.pointer_press.get());
    if let Some(root) = window.filter(|_| stuck && !focused) {
        let st = shared.state.borrow();
        let root = st.shell.windows.get(&root.0).map(|w| w.hwnd);
        drop(st);
        // Native focus would stay on the disabled or hidden control; park
        // it on the top-level window (no widget), where Tab starts over.
        // SAFETY: root is a live top-level window of this thread.
        unsafe {
            if let Some(root) = root {
                let _ = SetFocus(Some(root));
            }
        }
    }
    Ok(Some(Event::FocusChanged { id, focused }))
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
    shared.focus_wish.set(None); // it is for another now
    let content = shared.content();
    if content.can_focus(id) != Ok(true) {
        return;
    }
    let there = content.window_of(id).unwrap_or(None).and_then(|window| {
        let st = shared.state.borrow();
        let root = st.shell.windows.get(&window.0).map(|w| w.hwnd);
        root.map(|root| (window, root))
    });
    let Some((window, root)) = there else {
        return;
    };
    // SAFETY: a live window of this thread. Activating the window first
    // makes it the key window, as the contract asks.
    unsafe {
        if GetActiveWindow() != root {
            let _ = SetActiveWindow(root);
        }
    }
    if content.focus(id) == Focused::NotNow {
        shared.focus_wish.set(Some(Wish {
            widget: id,
            window,
            instead: Instead::now(&*content, window),
        }));
    }
}

/// A focus that the content could not give yet.
#[derive(Clone, Copy)]
pub(super) struct Wish {
    widget: WidgetId,
    window: WindowId,
    instead: Instead,
}

/// What has the focus while a wish waits.
#[derive(Clone, Copy, PartialEq)]
struct Instead {
    hwnd: HWND,
    widget: Result<Option<WidgetId>, InUse>,
}

impl Instead {
    fn now(content: &dyn Content, window: WindowId) -> Self {
        Instead {
            // SAFETY: a plain query.
            hwnd: unsafe { GetFocus() },
            widget: content.focused(window),
        }
    }
}

/// With the queue empty: ask again for the focus that the content could not
/// give. The window is not activated again. The wish is over when the focus
/// has moved since, by the user or the app, or its widget is gone or cannot
/// have it any more.
pub(super) fn try_again(shared: &Shared, content: &dyn Content) {
    let Some(mut wish) = shared.focus_wish.take() else {
        return;
    };
    let now = Instead::now(content, wish.window);
    match (now.widget, wish.instead.widget) {
        // It cannot tell: in a later turn.
        (Err(InUse), _) => return shared.focus_wish.set(Some(wish)),
        // It could not as the wish was made.
        (Ok(_), Err(InUse)) if now.hwnd == wish.instead.hwnd => wish.instead = now,
        _ if now != wish.instead => return,
        _ => {}
    }
    let waits = match content.can_focus(wish.widget) {
        Err(InUse) => true,
        Ok(false) => false,
        Ok(true) => content.focus(wish.widget) == Focused::NotNow,
    };
    if waits {
        shared.focus_wish.set(Some(wish));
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
