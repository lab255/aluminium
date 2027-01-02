//! What the user does with the rows, by the pointer, a finger and the keyboard, by the
//! rules of the core's state of a table (`TableState::{click_of, released_on, key}`).
//!
//! **A click is decided late**, as on a surface (`kinds/pointer.rs`): a release over the
//! row that was pressed goes into the queue as what it may become, and when its turn
//! comes the content asks the table ([`Table::told`]). The user may have clicked again
//! by then, as the app's thread may be busy, and XAML may bring several inputs at once. So
//! each click is kept with its own row and keys (`TableState::keep_click`), and the
//! queue has its number. Until then nothing is selected
//! here. So a dialog that the app opens before leaves the table and the core alike, and
//! a row that it takes away is not clicked.

use aluminium_core::protocol::{
    AccessibilityAction, ActivationTargets, Event, Key, Modifiers, PointerButton, PointerEvent,
    PointerPhase, RowRef, WidgetId,
};
use aluminium_core::rows::KeyOutcome;
use aluminium_windows::table_reading::{self, RowKey};
use windows_core::Interface;

use super::plan;
use super::windows_only::Table;
use crate::bindings::{FocusState, IUIElement};
use crate::kinds::Control;
use crate::xaml::Result;

/// A press on the row that the state has as the clicked one.
#[derive(Clone, Copy)]
pub(super) struct Press {
    modifiers: Modifiers,
    count: u32,
}

/// The queue's word for a click that is still to be decided: of a revision that no
/// table gets to.
const UNDECIDED: u64 = u64::MAX;

/// With the click's number where a row would be.
fn selects(id: WidgetId, click: u32) -> Event {
    Event::RowSelectionChanged {
        id,
        revision: UNDECIDED,
        ranges: Vec::new(),
        lead: Some(RowRef::new(click, None)),
    }
}

fn activates(id: WidgetId, click: u32) -> Event {
    Event::RowsActivated {
        id,
        revision: UNDECIDED,
        targets: ActivationTargets::Row(RowRef::new(click, None)),
    }
}

/// The number of the click that `event` stands for.
fn undecided(event: &Event) -> Option<u32> {
    match event {
        Event::RowSelectionChanged { revision, lead, .. } if *revision == UNDECIDED => {
            lead.as_ref().map(|click| click.index)
        }
        Event::RowsActivated {
            revision,
            targets: ActivationTargets::Row(click),
            ..
        } if *revision == UNDECIDED => Some(click.index),
        _ => None,
    }
}

impl Table {
    /// What its [`Pointer`](crate::kinds::pointer::Pointer) tells. The core hears of
    /// rows, not of this.
    pub(super) fn pointed(&self, event: Event) {
        match event {
            Event::Pointer(event) => self.pointer_did(&event),
            Event::HoverChanged { hovered: false, .. } => self.hover(None),
            _ => {}
        }
    }

    fn pointer_did(&self, event: &PointerEvent) {
        let at = (f64::from(event.x), f64::from(event.y));
        let is_primary = event.button == Some(PointerButton::Primary);
        match event.phase {
            PointerPhase::Down if is_primary => self.press(at, event.modifiers, event.click_count),
            // For the menu that comes at its end. Refused, the focus stays.
            PointerPhase::Down if event.button == Some(PointerButton::Secondary) => {
                let _ = self.take_focus();
            }
            PointerPhase::Move if event.button.is_none() => self.hover(Some(at)),
            PointerPhase::Move if is_primary => self.head_drag(at.0),
            PointerPhase::Up if is_primary => {
                self.head_release(at);
                self.release(at);
            }
            PointerPhase::Cancel => {
                let had = (self.press.take().is_some(), self.grab.take().is_some());
                if had != (false, false) {
                    self.changed();
                }
            }
            _ => {}
        }
    }

    pub(super) fn take_focus(&self) -> Result<bool> {
        self.panel.cast::<IUIElement>()?.Focus(FocusState::Pointer)
    }

    fn row_at(&self, at: (f64, f64)) -> Option<u32> {
        plan::row_at(&self.state.borrow(), self.header(), at)
    }

    fn press(&self, at: (f64, f64), modifiers: Modifiers, count: u32) {
        // On the row that they see.
        let _ = self.hear();
        self.on_head.set(None);
        self.head_press(at, count);
        let row = self.row_at(at);
        let count = self.state.borrow_mut().click_of(row, count);
        self.press.set(row.map(|_| Press { modifiers, count }));
        self.changed();
    }

    fn release(&self, at: (f64, f64)) {
        let Some(press) = self.press.take() else {
            return;
        };
        self.changed();
        let _ = self.hear();
        let row = self.row_at(at);
        // Not on a control in its cells either. That reads the rows too.
        let is_own = (self.host.get()).is_none_or(|host| (host.is_own)((at.0 as f32, at.1 as f32)));
        let mut state = self.state.borrow_mut();
        if !is_own || !state.released_on(row) {
            return;
        }
        let also = state.click_activates(press.modifiers, press.count);
        let Some(click) = state.keep_click(press.modifiers, press.count) else {
            return;
        };
        drop(state);
        (self.tell)(selects(self.id, click));
        if also {
            (self.tell)(activates(self.id, click));
        }
    }

    /// A finger tapped it for the `count`th time. What it does before that may be a
    /// scroll, so no row looks pressed.
    pub(crate) fn tapped(&self, at: (f32, f32), count: u32) -> Result<()> {
        if !self.is_enabled.get() {
            return Ok(());
        }
        self.take_focus()?;
        let at = (f64::from(at.0), f64::from(at.1));
        // There a finger presses as the mouse does.
        if self.is_in_head(at) {
            return Ok(());
        }
        self.press(at, self.pointer.finger_keys(), count);
        self.release(at);
        Ok(())
    }

    /// The pointer is at `at`, or not over the table.
    fn hover(&self, at: Option<(f64, f64)>) {
        self.over.set(at);
        self.head_hover(at);
        let row = at.and_then(|at| self.row_at(at));
        if self.state.borrow().hovered != row {
            self.changed();
        }
    }

    /// The row under the pointer, whatever has moved meanwhile.
    pub(super) fn hovered(&self) -> Option<u32> {
        self.over.get().and_then(|at| self.row_at(at))
    }

    /// The row that is pressed.
    pub(super) fn pressed(&self) -> Option<u32> {
        let row = self.state.borrow().clicked_now();
        row.filter(|_| self.press.get().is_some())
    }

    /// What is under way ends, and nothing comes of it.
    pub(super) fn end_press(&self, hidden: bool) {
        self.pointer.cancel(hidden);
    }

    /// A key while the table has the focus. Whether it is the table's.
    pub(crate) fn key(&self, key: Key, modifiers: Modifiers) -> Result<bool> {
        let _ = self.hear();
        if let Some(used) = self.head_key(key, modifiers)? {
            return Ok(used);
        }
        let now = self.born.elapsed().as_millis() as u64;
        let outcome = {
            let mut state = self.state.borrow_mut();
            let line = f64::from(state.estimate());
            state.key(self.id, key, modifiers, now, line)
        };
        match outcome {
            KeyOutcome::Pass => return Ok(false),
            KeyOutcome::Send(event) => {
                // A row is to be in view now: the wheel is not to take it out again.
                self.scroll.stop();
                (self.tell)(event);
            }
            KeyOutcome::ScrollSideways(by) => {
                self.scroll.stop();
                let mut state = self.state.borrow_mut();
                let to = state.sideways() + by;
                if state.scroll_sideways_to(to) {
                    drop(state);
                    self.changed();
                }
            }
        }
        Ok(true)
    }

    /// The turn of `event`, one of the table's: as the core gets it. `may`: nothing
    /// came between, and the user can still do something with the table.
    pub(crate) fn told(&self, event: Event, may: bool) -> Option<Event> {
        if let Event::RowPressed { id, row, .. } = event {
            if !may || !self.offers(AccessibilityAction::Press) {
                return None;
            }
            // Where it is now, if it is there and enabled.
            let key = RowKey {
                index: row.index,
                id: row.id,
            };
            let (revision, row) = table_reading::pressable(&self.state.borrow(), key)?;
            return Some(Event::RowPressed { id, revision, row });
        }
        let Some(number) = undecided(&event) else {
            return may.then_some(event);
        };
        let mut state = self.state.borrow_mut();
        let is_last = matches!(event, Event::RowsActivated { .. });
        let click = match is_last {
            true => state.take_click(number),
            false => state.kept_click(number),
        };
        let click = click?;
        if !may || !click.activates {
            state.take_click(number);
        }
        // The app may have moved it, or taken it away.
        let index = click.row.filter(|_| may)?;
        if is_last {
            let row = RowRef::new(index, state.row(index).map(|row| row.id));
            return Some(Event::RowsActivated {
                id: self.id,
                revision: state.revision,
                targets: ActivationTargets::Row(row),
            });
        }
        let selection = state.click_selection(self.id, index, click.modifiers);
        drop(state);
        self.changed();
        Some(selection)
    }

    /// The menu of the table that is asked for at `at`, or by the keyboard.
    pub(crate) fn menu(&self, at: Option<(f32, f32)>) -> Event {
        let _ = self.hear();
        let state = self.state.borrow();
        let at = at.map(|(x, y)| (f64::from(x), f64::from(y)));
        let (row, (x, y)) = plan::menu_at(&state, self.header(), at);
        Event::RowMenuRequested {
            id: self.id,
            revision: state.revision,
            row: row.map(|row| RowRef::new(row, state.row(row).map(|row| row.id))),
            x: x as f32,
            y: y as f32,
        }
    }

    /// Who has the keyboard, after each turn. `tab`: Tab was the last thing the user
    /// did, and whether that was back.
    pub(crate) fn has_focus(&self, has: bool, tab: Option<bool>) {
        if self.is_focused.replace(has) != has {
            self.is_stale.set(true);
            // Only the user's Tab brings it to the header, also when it comes back.
            if !has {
                self.on_head.set(None);
            }
            if let Some(back) = tab.filter(|_| has) {
                self.enter(back);
            }
        }
    }
}
