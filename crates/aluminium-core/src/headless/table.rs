//! The headless reference for `WidgetKind::Table` (`WAVE6.md` §2.1, W6-A2):
//! what stands for the control round the shared model
//! ([`TableState`]: rows, heights, edits, the anchor, the selection), that is
//! hosts, clicks and keys, and the row step's outer dispatcher. Native
//! backends match what this file does; appendix A's traces run against it.
//!
//! Headless runs the dispatcher after every batch and every input, so it
//! never draws a placeholder the row step could have filled.

use super::{FakeWidget, HeadlessUi};
use crate::inspect::{PresentedFrame, TableSelectionSnapshot};
use crate::protocol::*;
use crate::rows::{KeyOutcome, TablePolicy, TableState};
use std::collections::BTreeSet;

pub use crate::rows::ROW_STEP_ROUNDS;

/// A headless table: the model every native table uses (it derefs to its
/// [`TableState`]), and what the reference has instead of a control.
#[derive(Clone, Debug)]
pub struct HeadlessTable {
    state: TableState,
    /// The widget's frame height.
    frame_height: f64,
    /// The header's height in the theme at the table, once known
    /// ([`crate::theme::table_header_height`]).
    header_height: f64,
    /// How often it was told to forget the heights.
    forgotten: usize,
    /// Rows the platform holds (`RowHeld`), as reported.
    pub platform_held: BTreeSet<RowId>,
    /// Requests the dispatcher sent, for tests.
    pub sent: Vec<Event>,
}

/// An empty table, with the keyboard of the platform this runs on.
impl Default for HeadlessTable {
    fn default() -> Self {
        Self::new(TablePolicy::headless(crate::runtime::host_platform()))
    }
}

impl std::ops::Deref for HeadlessTable {
    type Target = TableState;
    fn deref(&self) -> &TableState {
        &self.state
    }
}

impl std::ops::DerefMut for HeadlessTable {
    fn deref_mut(&mut self) -> &mut TableState {
        &mut self.state
    }
}

/// A core bug: the reference panics (native backends log once and ignore
/// the message).
#[track_caller]
fn core_bug(table: WidgetId, what: impl std::fmt::Display) -> ! {
    panic!("core bug in table {table}: {what}")
}

impl HeadlessTable {
    fn new(policy: TablePolicy) -> Self {
        Self {
            state: TableState::new(policy),
            frame_height: 0.0,
            header_height: 0.0,
            forgotten: 0,
            platform_held: BTreeSet::new(),
            sent: Vec::new(),
        }
    }

    /// The rows' viewport height: the frame, less a shown header.
    pub fn viewport(&self) -> f64 {
        self.state.viewport().1
    }

    /// The leading edge of `column`, from the first column's.
    fn column_x(&self, column: ColumnId) -> f32 {
        let columns = self.model.iter().flat_map(|m| &m.columns);
        columns
            .take_while(|c| c.id != column)
            .map(|c| c.width)
            .sum()
    }

    /// Readback for [`crate::inspect::BackendTestDriver::table_selection`].
    pub fn snapshot_selection(&self) -> TableSelectionSnapshot {
        TableSelectionSnapshot::new(self.revision, self.selection.clone(), self.lead)
    }

    /// How often it was told to forget the heights (`ForgetRowHeights`).
    #[cfg(test)]
    pub(crate) fn forgotten(&self) -> usize {
        self.forgotten
    }

    /// The viewport from the frame, less the header if one is shown. The
    /// reference does not scroll sideways: it has no width.
    fn fit_viewport(&mut self) {
        let height = (self.frame_height - self.shown_header()).max(0.0);
        self.state.set_viewport(0.0, height);
    }

    /// The height the header takes; 0 without one.
    fn shown_header(&self) -> f64 {
        match self.model.as_ref() {
            Some(m) if m.header => self.header_height,
            _ => 0.0,
        }
    }
}

/// How the dispatcher's last run went, for tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowStepReport {
    /// Rounds that sent at least one request.
    pub rounds: u32,
    /// Requests sent.
    pub requests: u32,
    /// Work was left for the next frame.
    pub left_over: bool,
}

/// A primary press on a row of a table, until its release.
#[derive(Clone, Copy, Debug)]
pub(super) struct RowPress {
    table: WidgetId,
    modifiers: Modifiers,
    /// Which click of a series on this row it is; 0 for none.
    count: u32,
}

impl HeadlessUi {
    /// Table `id`'s state.
    ///
    /// # Panics
    ///
    /// If `id` is not a table.
    pub fn table(&self, id: WidgetId) -> &HeadlessTable {
        self.tables
            .get(&id)
            .unwrap_or_else(|| panic!("{id} is not a table"))
    }

    fn table_mut(&mut self, id: WidgetId) -> &mut HeadlessTable {
        self.tables
            .get_mut(&id)
            .unwrap_or_else(|| panic!("{id} is not a table"))
    }

    /// Whether the table has `id` (a table that was destroyed has not).
    pub fn has_table(&self, id: WidgetId) -> bool {
        self.tables.contains_key(&id)
    }

    /// The live hosted widgets of row `row` of table `table`.
    fn hosts_of(&self, table: WidgetId, row: RowId) -> Vec<WidgetId> {
        self.hosted_cells(table)
            .into_iter()
            .filter(|p| matches!(p, NativeParent::TableCell(key) if key.row == row))
            .flat_map(|p| self.native_children(p))
            .collect()
    }

    /// The cells of table `table` that host widgets, in reading order: by
    /// row, then by column.
    pub(super) fn hosted_cells(&self, table: WidgetId) -> Vec<NativeParent> {
        let Some(state) = self.tables.get(&table) else {
            return Vec::new();
        };
        let hosts = |parent: &NativeParent| match parent {
            NativeParent::TableCell(key) if key.table == table => Some(*key),
            _ => None,
        };
        let mut cells: Vec<CellKey> = self
            .children
            .iter()
            .filter(|(_, children)| !children.is_empty())
            .filter_map(|(parent, _)| hosts(parent))
            .collect();
        cells.sort_by_key(|key| {
            (
                state.index_of(key.row),
                state.column_at(key.column),
                key.mount,
            )
        });
        cells.into_iter().map(NativeParent::TableCell).collect()
    }

    /// Whether `id` is in a table's row that is in view, if only in part, or
    /// in no table.
    pub(super) fn row_in_view(&self, id: WidgetId) -> bool {
        let mut parent = self.widgets[&id].parent;
        loop {
            if let NativeParent::TableCell(key) = parent {
                let shown = self.tables.get(&key.table).is_some_and(|table| {
                    let at = table.index_of(key.row).zip(table.visible());
                    at.is_some_and(|(at, view)| at >= view.first && at - view.first < view.count)
                });
                if !shown {
                    return false;
                }
            }
            match parent.container() {
                Some(id) => parent = self.widgets[&id].parent,
                None => return true,
            }
        }
    }

    /// `table`'s rows in `a11y_tree` (`WAVE6.md` §3.6): each built row with
    /// its name, ` row=i/n` and its state, then its cells (a table's) with
    /// their text and their hosted views, then one line for the rows not
    /// built.
    pub(super) fn a11y_table_rows(&self, table: WidgetId, depth: usize, out: &mut String) {
        use std::fmt::Write as _;
        let Some(state) = self.tables.get(&table) else {
            return;
        };
        let list = state
            .model
            .as_ref()
            .is_none_or(|m| m.semantics == TableSemantics::List);
        let columns: Vec<ColumnId> = state
            .model
            .iter()
            .flat_map(|m| m.columns.iter().map(|c| c.id))
            .collect();
        let pad = |depth: usize| "  ".repeat(depth);
        for row in state.rows() {
            let role = if list { "list-item" } else { "row" };
            let _ = write!(
                out,
                "{}{role} {:?} row={}/{}",
                pad(depth),
                row.label,
                row.index + 1,
                state.count
            );
            if !row.help.is_empty() {
                let _ = write!(out, " help={:?}", row.help);
            }
            if !row.identifier.is_empty() {
                let _ = write!(out, " id={:?}", row.identifier);
            }
            if state.selection.iter().any(|r| r.contains(row.index)) {
                let _ = write!(out, " selected");
            }
            if !row.enabled {
                let _ = write!(out, " disabled");
            }
            out.push('\n');
            for (i, cell) in row.cells.iter().enumerate() {
                // A list's row is its one cell: its hosted views are the
                // row's children.
                let inner = if list {
                    depth + 1
                } else {
                    let _ = write!(out, "{}cell", pad(depth + 1));
                    if !cell.text.is_empty() {
                        let _ = write!(out, " {:?}", cell.text);
                    }
                    if !cell.detail.is_empty() {
                        let _ = write!(out, " description={:?}", cell.detail);
                    }
                    out.push('\n');
                    depth + 2
                };
                if let (Some(hosted), Some(column)) = (cell.hosted, columns.get(i)) {
                    let key = CellKey::new(table, row.id, *column, hosted.mount);
                    self.a11y_children(NativeParent::TableCell(key), inner, out);
                }
            }
        }
        let more = (state.count as usize).saturating_sub(state.held());
        if more > 0 {
            let _ = writeln!(out, "{}… {more} more rows", pad(depth));
        }
    }

    /// Where cell `key`'s content box starts, in its table's coordinates:
    /// the column's leading edge and the row's top, less the scroll offset,
    /// under the header.
    pub(super) fn cell_origin(&self, key: CellKey) -> (f32, f32) {
        let Some(table) = self.tables.get(&key.table) else {
            return (0.0, 0.0);
        };
        let x = table.column_x(key.column);
        let y = table
            .index_of(key.row)
            .map_or(0.0, |i| table.top_of(i) - table.offset());
        (x, (table.shown_header() + y) as f32)
    }

    /// The height of table `id`'s header; 0 without one, and for any other
    /// widget. A row scrolled up goes under it, out of the pointer's reach.
    pub(super) fn header_of(&self, id: WidgetId) -> f32 {
        let table = self.tables.get(&id);
        table.map_or(0.0, |t| t.shown_header() as f32)
    }

    /// A table prop: true if `prop` was one (and is consumed).
    pub(super) fn table_prop(&mut self, id: WidgetId, prop: &Prop) -> bool {
        let Some(table) = self.tables.get_mut(&id) else {
            return false;
        };
        match prop {
            Prop::TableModel(model) => {
                table.set_model(id, (**model).clone());
                // A header shown or hidden changes the viewport.
                table.fit_viewport();
            }
            Prop::TableLook(look) => {
                table.set_look(look.as_deref().cloned());
            }
            Prop::TableActivates(on) => table.activates = *on,
            _ => return false,
        }
        true
    }

    /// A widget was created: a table starts empty, and a host's key must
    /// name a row the table holds.
    pub(super) fn table_created(&mut self, id: WidgetId, kind: WidgetKind, parent: NativeParent) {
        if kind == WidgetKind::Table {
            let policy = TablePolicy::headless(self.core.keyboard_platform());
            self.tables.insert(id, HeadlessTable::new(policy));
        }
        if let NativeParent::TableCell(key) = parent {
            let table = self
                .tables
                .get(&key.table)
                .unwrap_or_else(|| panic!("widget {id} created in unknown table {}", key.table));
            if table.index_of(key.row).is_none() {
                core_bug(
                    key.table,
                    format!("host {key:?} created for a row the table does not hold"),
                );
            }
        }
    }

    /// A widget's frame changed: a table's viewport follows it.
    pub(super) fn table_frame(&mut self, id: WidgetId, frame: Rect) {
        let header = self.header_height(id);
        if let Some(table) = self.tables.get_mut(&id) {
            table.frame_height = f64::from(frame.height);
            if let Some(header) = header {
                table.header_height = header;
            }
            table.fit_viewport();
        }
    }

    /// The height of table `id`'s header in the theme there (the contract
    /// every backend sizes its header to); `None` while the core cannot
    /// say.
    fn header_height(&self, id: WidgetId) -> Option<f64> {
        let snapshot = self.core.theme_at(crate::theme::ThemePlace::Widget(id))?;
        let body = snapshot.type_style(crate::theme::TextRole::Body);
        Some(f64::from(crate::theme::table_header_height(
            snapshot.theme(),
            &body,
        )))
    }

    /// A widget was destroyed. A focused host gives the focus to its
    /// table, silently for the host.
    pub(super) fn table_destroyed(
        &mut self,
        id: WidgetId,
        removed: &FakeWidget,
        was_focused: bool,
    ) {
        self.tables.remove(&id);
        self.grids.remove(&id);
        if !was_focused {
            return;
        }
        // The cell it was in, directly or inside other hosted widgets: what
        // is destroyed goes leaf first, so those are still there.
        if let Some(key) = self.cell_around(removed.parent) {
            if self.widgets.contains_key(&key.table) {
                self.focused = Some(key.table);
                self.table_focus.push(key.table);
            }
        }
    }

    /// The table cell `parent` is or is inside of, at any depth: the
    /// innermost, for a table inside a table's cell.
    fn cell_around(&self, mut parent: NativeParent) -> Option<CellKey> {
        loop {
            if let NativeParent::TableCell(key) = parent {
                return Some(key);
            }
            parent = self.widgets.get(&parent.container()?)?.parent;
        }
    }

    /// Apply a table mutation; false if `m` is not one.
    pub(super) fn apply_table(&mut self, m: &Mutation) -> bool {
        match m {
            Mutation::EditRows {
                id,
                revision,
                edit,
                anchor,
            } => {
                // Rows that end must hold no host: the core destroys the
                // hosted subtree first.
                let ending = self.ending_rows(*id, edit);
                for row in ending {
                    let hosts = self.hosts_of(*id, row);
                    if !hosts.is_empty() {
                        core_bug(
                            *id,
                            format!("{edit:?} ends {row:?}, which still hosts {hosts:?}"),
                        );
                    }
                }
                self.table_mut(*id)
                    .edit(*id, *revision, edit.clone(), *anchor);
            }
            Mutation::PutRows { id, rows } => {
                self.table_mut(*id).put(*id, rows.clone());
            }
            Mutation::ReleaseRows { id, rows } => {
                for row in rows {
                    let hosts = self.hosts_of(*id, *row);
                    if !hosts.is_empty() {
                        core_bug(
                            *id,
                            format!("ReleaseRows {row:?}, which still hosts {hosts:?}"),
                        );
                    }
                }
                self.table_mut(*id).release(rows);
            }
            Mutation::ForgetRowHeights { id } => {
                let table = self.table_mut(*id);
                table.forgotten += 1;
                table.forget_heights();
            }
            Mutation::SelectRows { id, ranges, lead } => {
                self.table_mut(*id).select(*id, ranges.clone(), *lead)
            }
            Mutation::ScrollToRow { id, index, align } => {
                self.table_mut(*id).scroll_to_row(*id, *index, *align)
            }
            Mutation::RowLocated {
                id,
                request,
                revision,
                row,
            } => {
                self.table_mut(*id).set_located(*request, *revision, *row);
            }
            _ => return false,
        }
        true
    }

    /// The held rows an edit ends.
    fn ending_rows(&self, id: WidgetId, edit: &RowEdit) -> Vec<RowId> {
        let table = self.table(id);
        match edit {
            RowEdit::Splice { at, removed, .. } => table
                .rows()
                .filter(|r| (*at..at.saturating_add(*removed)).contains(&r.index))
                .map(|r| r.id)
                .collect(),
            RowEdit::Reset { held, .. } => table
                .rows()
                .map(|r| r.id)
                .filter(|id| !held.iter().any(|(h, _)| h == id))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Where a widget hosted in a table cell is, directly or inside other
    /// hosted widgets: its frame in the table's viewport, which starts under
    /// the header (the row's place plus the frame in its cell), and whether
    /// its row is inside the table's clip. A host whose row is out of view
    /// stays mapped and is moved outside the clip.
    pub fn host_placement(&self, id: WidgetId) -> Option<(Rect, bool)> {
        let key = self.cell_around(self.widgets.get(&id)?.parent)?;
        let table = self.tables.get(&key.table)?;
        let index = table.index_of(key.row)?;
        let y = table.top_of(index) - table.offset();
        let h = f64::from(table.height_of(index));
        let inside = table.visible().is_some_and(|r| r.contains(index))
            && y + h > 0.0
            && y < table.viewport();
        let mut frame = self.absolute_frame(id);
        let origin = self.absolute_frame(key.table);
        frame.x -= origin.x;
        frame.y -= origin.y + self.header_of(key.table);
        Some((frame, inside))
    }

    // ---- input -----------------------------------------------------------

    /// Scroll table `id` as the user would until row `top` is at the top
    /// edge of its viewport, then run the row step.
    pub fn scroll_table_to(&mut self, id: WidgetId, top: u32) {
        let table = self.table_mut(id);
        let offset = table.top_of(top);
        table.scroll_to_offset(offset);
        self.run_row_step();
    }

    /// Scroll table `id` until its viewport's top edge is `offset` points
    /// below the top of its first row, then run the row step.
    pub fn scroll_table_to_offset(&mut self, id: WidgetId, offset: f64) {
        self.table_mut(id).scroll_to_offset(offset);
        self.run_row_step();
    }

    /// Scroll table `id` by `dy` points (down for positive), then run the
    /// row step.
    pub fn scroll_table_by(&mut self, id: WidgetId, dy: f64) {
        let table = self.table_mut(id);
        let offset = table.offset() + dy;
        table.scroll_to_offset(offset);
        self.run_row_step();
    }

    /// An accessibility client or a scroll needs row `index`: it is asked
    /// for with `RowWanted` in the row step.
    pub fn want_row(&mut self, id: WidgetId, index: u32) {
        self.table_mut(id).want(index);
        self.run_row_step();
    }

    /// Look a row up (`LocateRow`); the answer is
    /// [`TableState::located`] with the returned request id.
    pub fn locate_row(&mut self, id: WidgetId, query: RowQuery) -> u64 {
        self.next_request += 1;
        let request = self.next_request;
        self.table_mut(id).locate(request, query);
        self.run_row_step();
        request
    }

    /// An accessibility client asks for row `index`. As its own message,
    /// with no dispatcher running and no batch applied, it starts the
    /// dispatcher and answers with the row; otherwise it gets what is held
    /// (`None` for a placeholder) and the row is asked for later.
    pub fn accessibility_row(&mut self, id: WidgetId, index: u32) -> Option<TableRow> {
        let held = self.table(id).row(index).cloned();
        if held.is_some() {
            return held;
        }
        let table = self.table_mut(id);
        table.misses += 1;
        table.want(index);
        if self.dispatching || self.apply_depth > 0 {
            return None;
        }
        self.run_row_step();
        self.tables.get(&id).and_then(|t| t.row(index).cloned())
    }

    /// Run `call` once, inside the next batch and after its last mutation,
    /// while it still counts as applied: where a platform's accessibility
    /// callback can land. The row step is not running there, so a lookup
    /// is answered from what is held and recorded for the step.
    pub fn during_next_batch(&mut self, call: impl FnOnce(&mut HeadlessUi) + 'static) {
        self.batch_calls.push(Box::new(call));
    }

    /// The user clicks row `index` (a native selection, reported as
    /// `RowSelectionChanged`). In a table that does not select, the ranges
    /// are empty and the lead names the row. With
    /// `RowActivation::SingleClick` the click then activates the row. The
    /// click focuses the table first, as a press on the row does.
    ///
    /// The click is of the row at `index` when it starts, whatever the
    /// handlers of the focus and the selection do: it follows a row they
    /// move, and ends with one they remove or replace.
    pub fn click_row(&mut self, id: WidgetId, index: u32) {
        self.click_named_row(id, index, Modifiers::NONE, 1);
    }

    /// The user clicks row `index` holding `modifiers`, as a native table
    /// takes it: Shift extends from the selection anchor (the row of the
    /// last plain or toggling click) to `index`, the platform's
    /// primary modifier (⌘, Ctrl elsewhere) adds or removes `index`, both
    /// only in a multiple selection; anything else is a plain click
    /// ([`HeadlessUi::click_row`]). The table reports the result as
    /// `RowSelectionChanged`, with `index` as the lead.
    pub fn click_row_with(&mut self, id: WidgetId, index: u32, modifiers: Modifiers) {
        self.click_named_row(id, index, modifiers, 1);
    }

    /// The user asks for a context menu on row `index` (`None`: the empty
    /// area below the rows): the rows core picks what it acts on, then the
    /// menu opens as for any widget. Returns whether the table has a menu.
    pub fn context_click_row(&mut self, id: WidgetId, index: Option<u32>) -> bool {
        let (revision, row, y) = {
            let t = self.table(id);
            let row = index.map(|i| RowRef::new(i, t.row(i).map(|r| r.id)));
            let y = index.map_or(t.top_of(t.count) as f32 + 1.0, |i| t.top_of(i) as f32 + 1.0)
                - t.offset() as f32
                + t.shown_header() as f32;
            (t.revision, row, y)
        };
        let w = &self.widgets[&id];
        if !w.context_menu || !w.enabled || self.is_hidden(id) {
            return false;
        }
        self.context_menu = None;
        self.event(Event::RowMenuRequested {
            id,
            revision,
            row,
            x: 4.0,
            y,
        });
        true
    }

    /// Assistive technology presses row `index` of table `id`
    /// (`Event::RowPressed`). `Err` where the row offers no press, or it may
    /// not be done now: the table or the row is disabled, or out of reach.
    pub fn press_table_row(&mut self, id: WidgetId, index: u32) -> Result<(), String> {
        let w = self.widgets.get(&id).ok_or(format!("{id} is gone"))?;
        if !w.wave6.actions.offers(AccessibilityAction::Press) {
            return Err(format!("the rows of {id} offer no press"));
        }
        let (enabled, table) = (w.enabled, self.table(id));
        if !enabled || table.row(index).is_some_and(|r| !r.enabled) {
            return Err(format!("row {index} of {id} is disabled"));
        }
        if index >= table.count {
            return Err(format!("{id} has no row {index}"));
        }
        if self.is_out_of_reach(id) {
            return Err(format!("{id} is hidden, or behind a modal surface"));
        }
        let (revision, row) = (table.revision, RowRef::new(index, self.row_id(id, index)));
        self.event(Event::RowPressed { id, revision, row });
        Ok(())
    }

    /// The user double-clicks row `index`: a click, then the activation of
    /// the row that was clicked, wherever the click's own handlers moved it.
    /// A row or a table they removed activates nothing. With
    /// `RowActivation::SingleClick` the first of the two clicks activates
    /// it, and the second does not again.
    pub fn double_click_row(&mut self, id: WidgetId, index: u32) {
        let count = match self.activation(id) {
            Some(RowActivation::SingleClick) => 1,
            _ => 2,
        };
        self.click_named_row(id, index, Modifiers::NONE, count);
    }

    /// A click of the row at `index` now, which must be there.
    fn click_named_row(&mut self, id: WidgetId, index: u32, modifiers: Modifiers, count: u32) {
        self.table(id);
        if !self.widgets[&id].enabled {
            return;
        }
        // Before the focus: its handler may edit the rows, or show a dialog.
        self.set_clicked(id, index);
        self.clicking = Some(id);
        self.focus(id);
        if self.clicking == Some(id) {
            self.click_row_counted(id, modifiers, count);
        }
        self.clicking = None;
    }

    fn set_clicked(&mut self, id: WidgetId, index: u32) {
        let table = self.table_mut(id);
        assert!(
            index < table.count,
            "click on row {index} of {}",
            table.count
        );
        table.set_clicked(index);
    }

    /// Whether `id` is a text field in a table's cell, which a press focuses
    /// on every platform.
    pub(super) fn is_hosted_text(&self, id: WidgetId) -> bool {
        let w = &self.widgets[&id];
        matches!(
            w.kind,
            WidgetKind::TextInput
                | WidgetKind::SecureInput
                | WidgetKind::TextArea
                | WidgetKind::NumberInput
        ) && self.cell_around(w.parent).is_some()
    }

    /// The row a press at `at` in the window starts on, if `id` is a table
    /// with a row there. The table remembers it, or that there was none.
    pub(super) fn row_press(
        &mut self,
        id: WidgetId,
        at: (f32, f32),
        modifiers: Modifiers,
        count: u32,
    ) -> Option<RowPress> {
        let index = self.row_under(id, at);
        let count = self.tables.get_mut(&id)?.click_of(index, count);
        index.map(|_| RowPress {
            table: id,
            modifiers,
            count,
        })
    }

    /// A press on a row ended at `at`, over its table: a click of the row,
    /// if it is still the one under the pointer. A double click is two
    /// clicks of one row: the second does not activate another row that the
    /// first click's handlers brought there, it only selects it.
    pub(super) fn release_row(&mut self, press: RowPress, at: (f32, f32)) {
        let RowPress { table, .. } = press;
        let row = self.row_under(table, at);
        if self.tables.get(&table).is_some_and(|t| t.released_on(row)) {
            self.click_row_counted(table, press.modifiers, press.count);
        }
    }

    /// The row of table `id` at `at` in the window; none in a gap, below
    /// the last row or on the header.
    fn row_under(&self, id: WidgetId, at: (f32, f32)) -> Option<u32> {
        let table = self.tables.get(&id)?;
        let y = f64::from(self.local(id, at.0, at.1).1) - table.shown_header();
        if y < 0.0 {
            return None;
        }
        table.row_at(y)
    }

    fn row_id(&self, id: WidgetId, index: u32) -> Option<RowId> {
        self.table(id).row(index).map(|r| r.id)
    }

    fn activation(&self, id: WidgetId) -> Option<RowActivation> {
        self.table(id).model.as_ref().map(|m| m.activation)
    }

    /// The `count`th click in a row (0: of no such series) on the table's
    /// clicked row, however it was made: it selects, then activates that row
    /// if the model activates on this click. One held with a modifier only
    /// selects. A disabled table takes no click.
    ///
    /// The row is looked up again after everything that dispatches: if it
    /// is gone, the click is over.
    fn click_row_counted(&mut self, id: WidgetId, modifiers: Modifiers, count: u32) {
        // A handler of the focus may have destroyed the table.
        if !self.widgets.get(&id).is_some_and(|w| w.enabled) {
            return;
        }
        let Some(index) = self.table(id).clicked_now() else {
            return;
        };
        let activates = self.table(id).click_activates(modifiers, count);
        // As the user saw it, before the selection's own handler runs: the
        // core maps it to where the row is by then.
        let revision = self.table(id).revision;
        let row = RowRef::new(index, self.row_id(id, index));
        let table = self.table_mut(id);
        // The primary modifier is the test's here: the host's.
        let mut held = Modifiers::NONE;
        if modifiers.contains(Modifiers::SHIFT) {
            held |= Modifiers::SHIFT;
        }
        if modifiers.contains(Modifiers::PRIMARY) {
            held |= table.policy.primary;
        }
        let selected = table.click_selection(id, index, held);
        // (`click_named_row` may have begun it: it has not been ended.)
        self.clicking = Some(id);
        self.event(selected);
        let goes_on = self.clicking.take() == Some(id);
        let stays = |t: &HeadlessTable| t.clicked_now().is_some();
        if goes_on && activates && self.tables.get(&id).is_some_and(stays) {
            self.event(Event::RowsActivated {
                id,
                revision,
                targets: ActivationTargets::Row(row),
            });
        }
    }

    /// The user presses Return in focused table `id`: while
    /// `TableActivates` is true it activates the selected rows, or the row
    /// last clicked in a table that does not select. Returns whether the
    /// table claimed the key.
    pub fn press_return_in_table(&mut self, id: WidgetId) -> bool {
        let table = self.table(id);
        if !self.widgets[&id].enabled {
            return false;
        }
        let Some(targets) = table.return_targets() else {
            return false;
        };
        let event = Event::RowsActivated {
            id,
            revision: table.revision,
            targets,
        };
        self.event(event);
        true
    }

    /// The user clicks the header of `column` in table `id`. The core sorts,
    /// never the table: it only asks. Nothing happens with no header, or on
    /// a column that is not sortable.
    pub fn click_table_header(&mut self, id: WidgetId, column: ColumnId) {
        let sorts =
            self.table(id).model.as_ref().is_some_and(|m| {
                m.header && m.columns.iter().any(|c| c.id == column && c.sortable)
            });
        if sorts && self.widgets[&id].enabled {
            self.event(Event::SortRequested { id, column });
        }
    }

    /// A key pressed while table `id` has the focus (`WAVE6.md` §3.5).
    /// Returns whether the table took it.
    pub(super) fn table_key(&mut self, id: WidgetId, key: Key, modifiers: Modifiers) -> bool {
        if key == Key::Enter && !self.widgets[&id].enabled {
            return false;
        }
        let now = self.chrome.clock_ms;
        let policy = TablePolicy::headless(self.core.keyboard_platform());
        let table = self.table_mut(id);
        table.policy = policy;
        // Left and Right are not its keys: it does not scroll sideways.
        if matches!(key, Key::ArrowLeft | Key::ArrowRight) {
            return false;
        }
        match table.key(id, key, modifiers, now, 0.0) {
            KeyOutcome::Send(event) => {
                self.event(event);
                true
            }
            _ => false,
        }
    }

    /// A key that moves or extends the selection, or Select All.
    pub fn select_intent(&mut self, id: WidgetId, intent: SelectIntent) {
        self.event(Event::RowSelectIntent { id, intent });
    }

    /// The platform holds (or lets go of) row `row`: a native interaction
    /// the core cannot see.
    pub fn hold_row(&mut self, id: WidgetId, row: RowId, held: bool) {
        let table = self.table_mut(id);
        if held {
            table.platform_held.insert(row);
        } else {
            table.platform_held.remove(&row);
        }
        self.event(Event::RowHeld { id, row, held });
    }

    /// The frames of table or grid `id` drawn since the last call, all of
    /// them.
    pub fn take_presented(&mut self, id: WidgetId) -> Vec<PresentedFrame> {
        if let Some(table) = self.tables.get_mut(&id) {
            return table.take_frames();
        }
        self.grids
            .get_mut(&id)
            .map(|g| std::mem::take(&mut g.frames))
            .unwrap_or_default()
    }

    /// How the dispatcher's last run went.
    pub fn last_row_step(&self) -> RowStepReport {
        self.row_step
    }

    // ---- the dispatcher --------------------------------------------------

    /// The outer dispatcher: the row step for each table (and a cell
    /// grid's requests), at most [`ROW_STEP_ROUNDS`] rounds, then a frame
    /// for each table or grid that changed. Runs after every batch and
    /// input, never nested: a request's reply is applied inside it and only
    /// records its work.
    pub(super) fn run_row_step(&mut self) {
        if self.dispatching || self.apply_depth > 0 {
            return;
        }
        self.dispatching = true;
        let mut report = RowStepReport::default();
        for _ in 0..ROW_STEP_ROUNDS {
            let mut sent_in_round = false;
            for table in self.tables.values_mut() {
                table.begin_round();
            }
            let tables: Vec<WidgetId> = self.tables.keys().copied().collect();
            for id in tables {
                let mut sent_visible = false;
                // Looked up again after each reply: the reply may have
                // destroyed it (its pending work goes with it).
                while let Some(table) = self.tables.get_mut(&id) {
                    let Some(request) = table.next_request(id, &mut sent_visible) else {
                        break;
                    };
                    table.sent.push(request.clone());
                    sent_in_round = true;
                    report.requests += 1;
                    let batch = self.core.handle_event(request);
                    self.apply(batch);
                    if let Some(table) = self.tables.get_mut(&id) {
                        table.refresh();
                    }
                }
            }
            sent_in_round |= self.grid_requests(&mut report);
            if !sent_in_round {
                break;
            }
            report.rounds += 1;
        }
        for table in self.tables.values_mut() {
            table.end_step();
        }
        // How far each table is scrolled, for the core's
        // `NativeGeometry::scroll_offset` (W6-C: an overlay anchored in a
        // hosted cell): from the widget's corner, so less its header.
        {
            let mut offsets = self.scroll_offsets.borrow_mut();
            for (id, table) in &self.tables {
                offsets.insert(*id, (0.0, (table.offset() - table.shown_header()) as f32));
            }
        }
        report.left_over = self.tables.values().any(|t| t.has_pending());
        self.row_step = report;
        // The frame.
        let mut drew = false;
        for table in self.tables.values_mut() {
            if table.dirty && table.model.is_some() {
                table.presented();
                table.dirty = false;
                drew = true;
            }
        }
        drew |= self.present_grids();
        if drew {
            // Synthetic: a count of frames in the shape of times, for their
            // order only. Nothing was timed (`BackendTestDriver::frame_times`).
            self.frame_clock += 1;
            self.frame_times
                .push(crate::inspect::FrameTime::sequence(self.frame_clock));
        }
        self.dispatching = false;
        // A host that lost its focus to its table says so to the table.
        for table in std::mem::take(&mut self.table_focus) {
            if self.widgets.contains_key(&table) {
                self.event(Event::FocusChanged {
                    id: table,
                    focused: true,
                });
            }
        }
    }
}
