//! What assistive technology asks of a surface, or of a row or a title of a drawn table,
//! on its way to the core.
//!
//! An accessible object's call is answered at once, and what it asks for is
//! done from the surface's own message handling, as a click is: the answer
//! must not wait for the app, which may open a dialog. In between the surface
//! may change, or be gone, and so it may before the call: a client keeps an
//! object for as long as it likes. So an object that acts is [`Bound`] to the
//! widget it was made for, and [`ask`] is the one place where a request is
//! taken: of that widget, while the user may change it ([`may_change`]).
//!
//! It keeps what was accepted (the action, the click or the value), for which
//! widget, and when it was made ([`Began`]), and posts its number; [`arrived`]
//! does that and nothing else, or nothing:
//!
//! * another widget has the window by then;
//! * the user may not change it now, or a dialog came since, gone again or not;
//! * what was accepted is not offered any more, or by a role whose object has
//!   no such thing; or the choice has not that option any more, or is disabled;
//!   or the table has not that row any more, or it is disabled.
//!   A press that was withdrawn is no click, though the surface is clickable.
//!
//! A number that nothing was accepted under does nothing: any program may
//! send the message.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aluminium_core::protocol::{AccessibilityAction, ColumnId, Event, WidgetId};

use super::modals::Began;
use super::set_aside::may_change;
use super::state::WidgetData;
use super::table::uia::RowKey;
use super::ui_thread::{on_ui, session_ref, SessionRef};
use super::uia_choice::Chosen;
use super::uia_provider::gone;
use super::util::key;
use super::window::asked_message;
use super::Win32Content;

use windows::core::Result;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Accessibility::{UIA_E_ELEMENTNOTENABLED, UIA_E_INVALIDOPERATION};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// The widget an accessible object was made for, and its window: plain data,
/// so any thread may hold it. The window may be another widget's by the time
/// of a call, and the object does nothing to that.
#[derive(Clone, Copy)]
pub(super) struct Bound {
    hwnd: isize,
    id: WidgetId,
    session: SessionRef<Win32Content>,
}

impl Bound {
    pub(super) fn new(shared: &Rc<Win32Content>, hwnd: HWND, id: WidgetId) -> Self {
        Bound {
            hwnd: hwnd.0 as isize,
            id,
            session: session_ref(shared),
        }
    }

    /// The widget whose window `hwnd` is.
    pub(super) fn at(shared: &Rc<Win32Content>, hwnd: HWND) -> Option<Self> {
        widget_at(shared, hwnd).map(|id| Bound::new(shared, hwnd, id))
    }

    pub(super) fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    /// Do `f` on the UI thread. `Err`: the widget, its window or the session
    /// is gone.
    pub(super) fn with<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Rc<Win32Content>, HWND, WidgetId) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (hwnd, id) = (self.hwnd, self.id);
        on_ui(self.session, self.hwnd(), move |shared| {
            let hwnd = HWND(hwnd as *mut _);
            if widget_at(shared, hwnd) != Some(id) {
                return Err(gone());
            }
            f(shared, hwnd, id)
        })
        .ok_or_else(gone)?
    }
}

/// What a surface is asked for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum What {
    /// What it offers (`AccessibilityActions`).
    Action(AccessibilityAction),
    /// The press of a clickable surface that offers none: its click.
    Click,
    /// The click of the surface that an option of a choice is drawn in
    /// (`uia_choice.rs`).
    Choose(Chosen),
    /// The value of a range (`uia_provider.rs`).
    Value(f64),
    /// The press of a table's row (`table/uia.rs`).
    Row(RowKey),
    /// The press of a column's title, which asks for the rows in its order.
    Title(ColumnId),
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

impl Requests {
    /// Take out request `number`.
    fn take(&self, number: usize) -> Option<Request> {
        let mut waiting = self.waiting.borrow_mut();
        let at = waiting.iter().position(|request| request.number == number);
        at.map(|at| waiting.remove(at))
    }

    #[cfg(test)]
    pub(super) fn count(&self) -> usize {
        self.waiting.borrow().len()
    }
}

/// The widget whose window `hwnd` is.
pub(super) fn widget_at(shared: &Win32Content, hwnd: HWND) -> Option<WidgetId> {
    let st = shared.try_state().ok()?;
    st.widget_ids.get(&key(hwnd)).copied()
}

/// Keep that widget `id` is asked for `what` now; the number its message has.
pub(super) fn accept(shared: &Win32Content, id: WidgetId, what: What) -> usize {
    let requests = &shared.requests;
    let number = requests.last.get().wrapping_add(1);
    requests.last.set(number);
    let mut waiting = requests.waiting.borrow_mut();
    // The message of a window that is gone never comes.
    if let Ok(st) = shared.try_state() {
        waiting.retain(|request| st.widgets.contains_key(&request.id.0));
    }
    waiting.push(Request {
        number,
        id,
        began: Began::now(shared),
        what,
    });
    number
}

pub(super) fn refused(code: u32) -> windows::core::Error {
    windows::core::HRESULT(code as i32).into()
}

/// Ask widget `id`, whose window `hwnd` is, for `what` it has now (on the UI
/// thread); for `None` there is nothing to do. `Err`: another widget has the
/// window, the user may not change it now, or it does not have that.
pub(super) fn ask(
    shared: &Win32Content,
    hwnd: HWND,
    id: WidgetId,
    what: impl FnOnce(&WidgetData) -> Result<Option<What>>,
) -> Result<()> {
    if widget_at(shared, hwnd) != Some(id) {
        return Err(gone());
    }
    let what = {
        let st = shared.try_state().map_err(|_| gone())?;
        let w = st.widgets.get(&id.0).ok_or_else(gone)?;
        // (A disabled cell keeps its window enabled, for the keys.)
        if !w.a11y.themed.enabled || !may_change(shared, hwnd) {
            return Err(refused(UIA_E_ELEMENTNOTENABLED));
        }
        what(w)?
    };
    let Some(what) = what else { return Ok(()) };
    let number = accept(shared, id, what);
    // SAFETY: posting to a live window of this thread.
    let posted = unsafe { PostMessageW(Some(hwnd), asked_message(), WPARAM(number), LPARAM(0)) };
    if posted.is_err() {
        // It never comes.
        shared.requests.take(number);
    }
    posted
}

/// Press surface `id`, whose window `hwnd` is: the press it offers, else its
/// click. `Err`: as [`ask`]; `UIA_E_INVALIDOPERATION` if it has neither.
pub(super) fn press(shared: &Win32Content, hwnd: HWND, id: WidgetId) -> Result<()> {
    ask(shared, hwnd, id, |w| {
        if w.a11y.actions.offers(AccessibilityAction::Press) {
            Ok(Some(What::Action(AccessibilityAction::Press)))
        } else if w.clickable {
            Ok(Some(What::Click))
        } else {
            Err(refused(UIA_E_INVALIDOPERATION))
        }
    })
}

/// The message of request `number` came to surface `hwnd`. (With the state
/// borrowed for a change nothing can be told, and nothing is done.)
pub(super) fn arrived(shared: &Rc<Win32Content>, hwnd: HWND, number: usize) {
    let Some(request) = shared.requests.take(number) else {
        return;
    };
    let Request {
        id, began, what, ..
    } = request;
    if widget_at(shared, hwnd) != Some(id)
        || !may_change(shared, hwnd)
        || !began.goes_on(shared, hwnd)
    {
        return;
    }
    // Where it is now: the rows may have moved.
    let row = match what {
        What::Row(row) => super::table::uia::pressable(shared, id, row),
        _ => None,
    };
    let sorts = match what {
        What::Title(column) => super::table::uia::sorts(shared, id, column),
        _ => false,
    };
    let offered = {
        let st = shared.state.borrow();
        let w = st.widgets.get(&id.0);
        w.filter(|w| w.a11y.themed.enabled)
            .is_some_and(|w| match what {
                // Every role is pressed; selected is what `Acted` serves.
                What::Action(AccessibilityAction::Press) => {
                    w.a11y.actions.offers(AccessibilityAction::Press)
                }
                What::Action(action) => {
                    w.a11y.actions.offers(action) && super::uia_actions::served(w)
                }
                What::Click => w.clickable,
                What::Choose(option) => w.clickable && option.is_still(shared, &st, id),
                What::Value(_) => super::uia_provider::settable(w),
                What::Title(_) => sorts,
                What::Row(_) => row.is_some() && w.a11y.actions.offers(AccessibilityAction::Press),
            })
    };
    if !offered {
        return;
    }
    match what {
        What::Action(action) => shared
            .shell
            .deliver_now(Event::AccessibilityAction { id, action }),
        What::Click | What::Choose(_) => shared.shell.deliver_now(Event::Clicked { id }),
        What::Value(value) => super::uia_provider::set_value(shared, hwnd, value),
        What::Title(column) => shared
            .shell
            .deliver_now(Event::SortRequested { id, column }),
        What::Row(_) => {
            if let Some((revision, row)) = row {
                let pressed = Event::RowPressed { id, revision, row };
                shared.shell.deliver_now(pressed);
            }
        }
    }
}
