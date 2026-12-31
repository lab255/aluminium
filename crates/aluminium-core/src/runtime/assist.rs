//! What assistive technology asks of a surface
//! ([`Event::AccessibilityAction`](crate::protocol::Event)), and when it is
//! done.
//!
//! It may ask for anything, and late, so what it asks for is judged at its
//! turn ([`UiCore::may_assist`]): the surface is there and shown, offers the
//! action, is enabled and not behind a dialog. A press does nothing while the
//! pointer holds one in the window: the first has it.
//!
//! A press that takes the focus, as a click does, has two turns, as a click
//! has. The first asks for the focus ([`press_after_focus`]), and what loses
//! it tells what it has not told yet: a field commits. The second comes with
//! the focus, once the app has answered that, and is judged again. A dialog
//! that came in between ends it, gone again or not. What is asked for
//! meanwhile waits behind it.

use super::context::CURRENT_CORE;
use super::events::Flow;
use super::focus::FocusHandle;
use super::{modal_focus, CoreInner, Timer, UiCore};
use crate::protocol::{AccessibilityAction, Event, Mutation, PointerEvent, PointerPhase, WidgetId};
use crate::view::Assistive;
use std::cell::RefCell;
use std::rc::Rc;

/// How long a press waits for a focus the backend does not give.
const NO_FOCUS_MS: u64 = 250;

#[derive(Default)]
pub(super) struct Assist {
    /// What reported a press that is not over.
    held: Vec<WidgetId>,
    waiting: Option<Waiting>,
}

/// A press between its two turns.
struct Waiting {
    /// What was pressed; `None` once a dialog came over it.
    pressed: Option<WidgetId>,
    /// What gets the focus.
    focus: WidgetId,
    /// Its second turn if that never comes.
    timer: u64,
    /// What was asked for since.
    then: Vec<(WidgetId, AccessibilityAction)>,
}

/// The press of surface `id`, going on now, needs the focus on the widget of
/// `focus`: ask for it, and have the surface hear [`Assistive::Press`] once it
/// is there. `false`: it is there, or never can be.
pub(crate) fn press_after_focus(id: WidgetId, focus: &FocusHandle) -> bool {
    let core = CURRENT_CORE.with(|slot| slot.borrow().clone());
    let core = core.and_then(|core| core.upgrade());
    let (Some(core), Some(to), false) = (core, focus.widget(), focus.is_focused()) else {
        return false;
    };
    focus.focus();
    let mut inner = core.borrow_mut();
    let timer = inner.tree.alloc_timer();
    let window = inner.window_of_widget(to);
    let nothing = Rc::new(RefCell::new(|| {}));
    inner.timers.insert(
        timer,
        Timer {
            window,
            scoped: false,
            background: false,
            callback: nothing,
        },
    );
    let ms = NO_FOCUS_MS;
    let start = Mutation::StartTimer { id: timer, ms };
    inner.tree.mutations.push(start);
    inner.assist.waiting = Some(Waiting {
        pressed: Some(id),
        focus: to,
        timer,
        then: Vec::new(),
    });
    true
}

/// A batch is over: what waits is no more if a dialog is over it now.
pub(super) fn dialog_came(inner: &mut CoreInner) {
    if let Some(mut waiting) = inner.assist.waiting.take() {
        let behind = |id: &WidgetId| modal_focus::is_behind(inner, *id);
        waiting.pressed = waiting.pressed.filter(|id| !behind(id));
        waiting.then.retain(|(id, _)| !behind(id));
        inner.assist.waiting = Some(waiting);
    }
}

impl UiCore {
    /// The pointer went down on a widget, or let go of it.
    pub(super) fn note_held(&self, event: &PointerEvent) {
        let mut inner = self.inner.borrow_mut();
        let mut held = std::mem::take(&mut inner.assist.held);
        match event.phase {
            PointerPhase::Down => {
                held.retain(|id| *id != event.id && inner.window_of_widget(*id).is_some());
                held.push(event.id);
            }
            PointerPhase::Up | PointerPhase::Cancel => held.retain(|id| *id != event.id),
            _ => {}
        }
        inner.assist.held = held;
    }

    /// Whether assistive technology may do `action` with surface `id` now.
    fn may_assist(&self, id: WidgetId, action: AccessibilityAction) -> bool {
        let inner = self.inner.borrow();
        let window = inner.window_of_widget(id);
        // The press on what is gone ended with it: that is in no window.
        let held = &inner.assist.held;
        let busy = held.iter().any(|on| inner.window_of_widget(*on) == window);
        inner.tree.offers(id, action)
            && inner.shows_widget(id)
            && !modal_focus::is_behind(&inner, id)
            && !(busy && action == AccessibilityAction::Press)
    }

    /// Assistive technology asks surface `id` for `action`.
    pub(super) fn assistive(&self, id: WidgetId, action: AccessibilityAction) -> Flow {
        if let Some(waiting) = &mut self.inner.borrow_mut().assist.waiting {
            waiting.then.push((id, action));
            return Flow::Finish;
        }
        if !self.may_assist(id, action) {
            return Flow::Finish;
        }
        self.call(
            id,
            |h| h.on_assistive.clone(),
            |f| f(Assistive::Act(action, id)),
        )
    }

    /// `event` was handled: if it is what a press waits for, that goes on.
    pub(super) fn press_goes_on(&self, event: &Event) {
        let waiting = {
            let mut inner = self.inner.borrow_mut();
            let its = |w: &Waiting| match event {
                Event::FocusChanged { id, focused } => *focused && *id == w.focus,
                Event::Tick { id } => *id == w.timer,
                _ => false,
            };
            if !inner.assist.waiting.as_ref().is_some_and(its) {
                return;
            }
            let waiting = inner.assist.waiting.take();
            inner.stop_timer(waiting.as_ref().map(|w| w.timer));
            waiting
        };
        let Some(waiting) = waiting else { return };
        let press = AccessibilityAction::Press;
        if let Some(id) = waiting.pressed.filter(|id| self.may_assist(*id, press)) {
            let _ = self.call(id, |h| h.on_assistive.clone(), |f| f(Assistive::Press));
        }
        for (id, action) in waiting.then {
            let _ = self.assistive(id, action);
        }
    }
}
