//! What assistive technology asks of a surface, on its way to the core.
//!
//! An accessible object's call is answered at once, and what it asks for is
//! done from the surface's own message handling, as a click is: the answer
//! must not wait for the app, which may open a dialog. In between the surface
//! may change, or be gone. So a request keeps what was accepted (the action,
//! the click or the value), for which widget, and when it was made
//! ([`Began`]); [`ask`] keeps it and posts its number, and [`arrived`] does
//! that and nothing else, or nothing:
//!
//! * another widget has the window by then;
//! * the user may not change it now ([`may_change`]), or a dialog came since,
//!   gone again or not;
//! * what was accepted is not offered any more. A press that was withdrawn is
//!   no click, though the surface is clickable.
//!
//! A number that nothing was accepted under does nothing: any program may
//! send the message.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aluminium_core::protocol::{AccessibilityAction, Event, WidgetId};

use super::modals::Began;
use super::set_aside::may_change;
use super::uia_provider::gone;
use super::util::key;
use super::window::asked_message;
use super::Win32Content;

use windows::core::Result;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Accessibility::UIA_E_INVALIDOPERATION;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// What a surface is asked for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum What {
    /// What it offers (`AccessibilityActions`).
    Action(AccessibilityAction),
    /// The press of a clickable surface that offers none: its click.
    Click,
    /// The value of a range (`uia_provider.rs`).
    Value(f64),
}

struct Request {
    number: usize,
    id: WidgetId,
    began: Began,
    what: What,
}

/// The requests whose messages are on their way.
#[derive(Default)]
pub(super) struct Requests {
    last: Cell<usize>,
    waiting: RefCell<Vec<Request>>,
}

/// The widget whose window `hwnd` is.
pub(super) fn widget_at(shared: &Win32Content, hwnd: HWND) -> Option<WidgetId> {
    let st = shared.state.try_borrow().ok()?;
    st.content.widget_ids.get(&key(hwnd)).copied()
}

/// Keep that widget `id` is asked for `what` now; the number its message has.
pub(super) fn accept(shared: &Win32Content, id: WidgetId, what: What) -> usize {
    let requests = &shared.requests;
    let number = requests.last.get().wrapping_add(1);
    requests.last.set(number);
    let mut waiting = requests.waiting.borrow_mut();
    // The message of a window that is gone never comes.
    if let Ok(st) = shared.state.try_borrow() {
        waiting.retain(|request| st.content.widgets.contains_key(&request.id.0));
    }
    waiting.push(Request {
        number,
        id,
        began: Began::now(shared),
        what,
    });
    number
}

/// Ask widget `id`, whose window `hwnd` is, for `what` (on the UI thread).
pub(super) fn ask(shared: &Win32Content, hwnd: HWND, id: WidgetId, what: What) -> Result<()> {
    if widget_at(shared, hwnd) != Some(id) {
        return Err(gone());
    }
    let number = accept(shared, id, what);
    // SAFETY: posting to a live window of this thread.
    unsafe { PostMessageW(Some(hwnd), asked_message(), WPARAM(number), LPARAM(0)) }
}

/// Press surface `hwnd`: the press it offers, else its click. `Err`: it has
/// neither.
pub(super) fn press(shared: &Win32Content, hwnd: HWND) -> Result<()> {
    let id = widget_at(shared, hwnd).ok_or_else(gone)?;
    let what = {
        let st = shared.state.try_borrow().map_err(|_| gone())?;
        let w = st.content.widgets.get(&id.0).ok_or_else(gone)?;
        if w.a11y.actions.offers(AccessibilityAction::Press) {
            Some(What::Action(AccessibilityAction::Press))
        } else {
            w.clickable.then_some(What::Click)
        }
    };
    match what {
        Some(what) => ask(shared, hwnd, id, what),
        None => Err(windows::core::HRESULT(UIA_E_INVALIDOPERATION as i32).into()),
    }
}

/// The message of request `number` came to surface `hwnd`.
pub(super) fn arrived(shared: &Rc<Win32Content>, hwnd: HWND, number: usize) {
    let request = {
        let mut waiting = shared.requests.waiting.borrow_mut();
        let at = waiting.iter().position(|request| request.number == number);
        at.map(|at| waiting.remove(at))
    };
    let Some(Request {
        id, began, what, ..
    }) = request
    else {
        return;
    };
    if widget_at(shared, hwnd) != Some(id)
        || !may_change(shared, hwnd)
        || !began.goes_on(shared, hwnd)
    {
        return;
    }
    let offered = {
        let st = shared.state.borrow();
        // (A disabled cell keeps its window enabled, for the keys.)
        let w = st.content.widgets.get(&id.0);
        w.filter(|w| w.a11y.themed.enabled)
            .is_some_and(|w| match what {
                What::Action(action) => w.a11y.actions.offers(action),
                What::Click => w.clickable,
                What::Value(_) => true,
            })
    };
    if !offered {
        return;
    }
    match what {
        What::Action(action) => shared
            .shell
            .deliver_now(Event::AccessibilityAction { id, action }),
        What::Click => shared.shell.deliver_now(Event::Clicked { id }),
        What::Value(value) => super::uia_provider::set_value(shared, hwnd, value),
    }
}
