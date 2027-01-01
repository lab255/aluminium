//! What a table holds and shows, and its rows by the real pointer.

use std::rc::Rc;

use aluminium_core::inspect::{PresentedFrame, TableRowSnapshot, TableSelectionSnapshot};
use aluminium_core::protocol::{Modifiers, PointerButton, WidgetId};
use aluminium_core::rows::TableState;
use windows_core::Interface;

use super::act::{pattern, peer};
use super::{said, WinUiTestDriver};
use crate::bindings::{
    IAutomationPeerOverrides, IInvokeProvider, IScrollProvider, PatternInterface,
};
use crate::content::widgets::Widget;
use crate::kinds::table::Table;

/// So many times it is asked to go to a row, at most.
const TURNS: usize = 8;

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

    /// The press that another program makes, of the row's own pattern.
    pub(super) fn press_row(&mut self, id: WidgetId, index: u32) -> Result<(), String> {
        let peer = self.table(id, |table| Some(table.peer_of_row(index)))?;
        let peer = peer.and_then(|peer| peer.cast::<IAutomationPeerOverrides>());
        let peer = peer.map_err(said)?;
        let row = pattern::<IInvokeProvider>(&peer, PatternInterface::Invoke);
        let row = row.ok_or_else(|| format!("row {index} of {id} offers no press"))?;
        let done = row.Invoke().map_err(said);
        done.map_err(|why| format!("row {index} of {id}: its press is refused: {why}"))?;
        self.settle();
        Ok(())
    }

    /// By the way of another program, which goes there at once: the wheel goes in many
    /// steps, and the core builds the rows of each. `content_probe` turns the wheel.
    /// When the table is at its end before row `top` is the first one, it stays there.
    pub(super) fn scroll_to_row(&mut self, id: WidgetId, top: u32) -> Result<(), String> {
        let peer = peer(&self.widget(id)?.element).map_err(said)?;
        let bars = pattern::<IScrollProvider>(&peer, PatternInterface::Scroll);
        let bars = bars.ok_or_else(|| format!("{id} does not scroll"))?;
        // Rows that it had not seen yet may be higher than it thought.
        for _ in 0..TURNS {
            let (is_there, to) = self.state(id, |table| {
                let (at, most) = (table.offset(), table.max_offset());
                let edge = table.top_of(top);
                let is_first = table.rows_in_view().first() == Some(&top);
                let is_last = edge > most && (at - most).abs() < 0.5;
                // A bit of the one above it would be the first in view.
                let to = if top > 0 { edge + 0.1 } else { 0.0 };
                (is_first || is_last, (to / most.max(1.0) * 100.0).min(100.0))
            })?;
            if is_there {
                return Ok(());
            }
            let across = -1.0;
            bars.SetScrollPercent(across, to).map_err(said)?;
            self.settle();
        }
        let rows = self.in_view_of(id)?;
        Err(format!(
            "{id} does not scroll to row {top}: it shows {rows:?}"
        ))
    }
}
