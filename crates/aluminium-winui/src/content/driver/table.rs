//! What a table holds and shows, and its rows by the real pointer and wheel.

use std::rc::Rc;

use aluminium_core::inspect::{PresentedFrame, TableRowSnapshot, TableSelectionSnapshot};
use aluminium_core::protocol::{Modifiers, PointerButton, WidgetId, WindowId};
use aluminium_core::rows::TableState;

use super::WinUiTestDriver;
use crate::content::widgets::Widget;
use crate::kinds::table::Table;

/// What one notch of the wheel is for Windows.
const NOTCH: f64 = 120.0;
/// How far a table is thought to go for one, until it has gone that far.
const FIRST: f64 = 48.0;
/// As much as one message can say.
const MOST: f64 = i16::MAX as f64;
/// So many turns of the wheel bring a table to a row, or none does.
const TURNS: usize = 64;

impl WinUiTestDriver {
    fn table<R>(&self, id: WidgetId, act: impl FnOnce(&Table) -> Option<R>) -> Result<R, String> {
        let widget: Rc<Widget> = self.widget(id)?;
        let table = widget.control.as_table();
        let table = table.ok_or_else(|| format!("{id} is not a table of WinUI's"))?;
        act(table).ok_or_else(|| format!("table {id} is in the middle of a change"))
    }

    fn state<R>(&self, id: WidgetId, act: impl FnOnce(&mut TableState) -> R) -> Result<R, String> {
        self.table(id, |table| table.with(act))
    }

    pub(super) fn rows_of(&self, id: WidgetId) -> Result<Vec<TableRowSnapshot>, String> {
        self.state(id, |table| table.snapshot_rows())
    }

    pub(super) fn selection_of(&self, id: WidgetId) -> Result<TableSelectionSnapshot, String> {
        self.state(id, |table| {
            TableSelectionSnapshot::new(table.revision, table.selection.clone(), table.lead)
        })
    }

    pub(super) fn in_view_of(&self, id: WidgetId) -> Result<Vec<u32>, String> {
        self.state(id, |table| table.rows_in_view())
    }

    pub(super) fn frames_of(&self, id: WidgetId) -> Result<Vec<PresentedFrame>, String> {
        self.state(id, |table| table.take_frames())
    }

    /// The pointer on row `index`, in the middle of what shows of it and near its
    /// beginning, where a cell has nothing of its own.
    pub(super) fn click_row(
        &mut self,
        id: WidgetId,
        index: u32,
        modifiers: Modifiers,
    ) -> Result<(), String> {
        let header = self.table(id, |table| Some(table.header()))?;
        let y = self.state(id, |table| {
            if !table.rows_in_view().contains(&index) {
                let count = table.count;
                return Err(format!("row {index} of the {count} in {id} is not in view"));
            }
            let top = table.top_of(index) - table.offset();
            let bottom = top + f64::from(table.height_of(index));
            Ok((top.max(0.0) + bottom.min(table.viewport().1)) / 2.0)
        })??;
        let (window, at) = self.in_its_window(id, (12.0, (header + y) as f32))?;
        let button = PointerButton::Primary;
        self.press_pointer(window, at, button, modifiers)?;
        self.release_pointer(window, at, button, modifiers)
    }

    /// Where the wheel has to be for the rows of table `id`.
    fn over_rows(&self, id: WidgetId) -> Result<(WindowId, (f32, f32)), String> {
        let header = self.table(id, |table| Some(table.header()))?;
        let (width, height) = self.state(id, |table| table.viewport())?;
        let at = ((width / 2.0) as f32, (header + height / 2.0) as f32);
        self.in_its_window(id, at)
    }

    /// Turn the wheel over table `id` until row `top` is the first one in view, or the
    /// table is at its end and cannot bring it there.
    pub(super) fn scroll_to_row(&mut self, id: WidgetId, top: u32) -> Result<(), String> {
        let mut notch = FIRST;
        let mut stays = 0;
        for _ in 0..TURNS {
            let (is_there, at, left) = self.state(id, |table| {
                let (at, most) = (table.offset(), table.max_offset());
                // A bit of the one above it would be the first in view.
                let edge = table.top_of(top) + if top > 0 { 0.5 } else { 0.0 };
                let to = edge.min(most);
                let is_first = table.rows_in_view().first() == Some(&top);
                let is_last = edge > most && (at - most).abs() < 0.5;
                (is_first || is_last, at, to - at)
            })?;
            if is_there {
                return Ok(());
            }
            let turn = (-left / notch * NOTCH).clamp(-MOST, MOST);
            let turn = match turn.abs() < 1.0 {
                true => turn.signum(),
                false => turn.round(),
            };
            let (window, place) = self.over_rows(id)?;
            self.turn_wheel(window, place, turn as i32)?;
            let gone = (self.state(id, |table| table.offset())? - at).abs();
            stays = if gone > 0.0 { 0 } else { stays + 1 };
            if stays == 3 {
                break;
            }
            // At an end it goes less far than it would.
            if gone > 0.0 {
                notch = (gone / turn.abs() * NOTCH).max(1.0);
            }
        }
        let now = self.state(id, |table| {
            let rows = table.rows_in_view();
            let (at, most) = (table.offset(), table.max_offset());
            format!("at {at:.1} of {most:.1}, from row {:?}", rows.first())
        })?;
        Err(format!("the wheel does not bring {id} to row {top}: {now}"))
    }
}
