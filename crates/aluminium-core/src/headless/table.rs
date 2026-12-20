//! The headless reference for `WidgetKind::Table` (`WAVE6.md` §2.1, W6-A2):
//! the rows a table holds and their heights, the shifts of `Splice`, `Move`
//! and `Reset`, the scroll anchor, the selection as the backend holds it,
//! hosts, and the row step's outer dispatcher. Native backends match what
//! this file does; appendix A's traces run against it.
//!
//! Headless runs the dispatcher after every batch and every input, so it
//! never draws a placeholder the row step could have filled.

use super::{FakeWidget, HeadlessUi};
use crate::inspect::{PresentedFrame, PresentedRow, TableRowSnapshot, TableSelectionSnapshot};
use crate::protocol::*;
use crate::rows::{map_index, map_ranges, normalize, Mapped};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The row step's budget: rounds per frame.
pub const ROW_STEP_ROUNDS: u32 = 3;

/// What a headless table holds: everything a native backend keeps.
#[derive(Clone, Debug, Default)]
pub struct HeadlessTable {
    /// `None` until the first `TableModel`.
    pub model: Option<TableModel>,
    pub look: Option<TableLook>,
    pub activates: bool,
    /// The revision reached; 0 with no rows.
    pub revision: u64,
    /// The row count.
    pub count: u32,
    /// The rows it was given and has not released, by index.
    rows: BTreeMap<u32, TableRow>,
    /// The heights it was given, by index, also for released rows: the
    /// exceptions to the estimate.
    heights: BTreeMap<u32, f32>,
    /// The selection as the backend holds it, at `revision`.
    pub selection: Vec<RowRange>,
    pub lead: Option<u32>,
    /// The viewport's top edge, from the top of the first row.
    offset: f64,
    /// The anchor: a row and the distance from the viewport's top edge to
    /// that row's top. Never sent.
    anchor: Option<(u32, f64)>,
    /// The viewport's height: the widget's frame.
    viewport: f64,
    /// The last `RowsVisible` sent: its revision and range.
    last_sent: Option<(u64, RowRange)>,
    /// Rows an accessibility client or a scroll needs that are not held.
    wanted: VecDeque<u32>,
    /// `LocateRow` requests waiting to be sent.
    locates: VecDeque<(u64, RowQuery)>,
    /// `RowLocated` answers by request.
    located: BTreeMap<u64, (u64, Option<RowRef>)>,
    /// A `ScrollToRow` to align again once the row step has the real
    /// heights.
    pending_scroll: Option<(u32, RowAlign)>,
    /// Placeholders drawn or read: rows a callback looked for and did not
    /// hold.
    pub misses: u64,
    /// Rows the platform holds (`RowHeld`), as reported.
    pub platform_held: BTreeSet<RowId>,
    frames: Vec<PresentedFrame>,
    dirty: bool,
    /// Requests the dispatcher sent, by kind, for tests.
    pub sent: Vec<Event>,
}

/// A core bug: the reference panics (native backends log once and ignore
/// the message).
#[track_caller]
fn core_bug(table: WidgetId, what: impl std::fmt::Display) -> ! {
    panic!("core bug in table {table}: {what}")
}

impl HeadlessTable {
    fn estimate(&self) -> f32 {
        self.model.as_ref().map_or(0.0, |m| m.row_height)
    }

    fn gap(&self) -> f32 {
        self.model.as_ref().map_or(0.0, |m| m.row_gap)
    }

    /// The height of row `index`: the one it was given, else the estimate.
    pub fn height_of(&self, index: u32) -> f32 {
        self.heights
            .get(&index)
            .copied()
            .unwrap_or_else(|| self.estimate())
    }

    /// The top of row `index` (or the end, for `count`), from the top of
    /// the first row, in `f64`.
    pub fn top_of(&self, index: u32) -> f64 {
        let (estimate, gap) = (f64::from(self.estimate()), f64::from(self.gap()));
        let known: f64 = self
            .heights
            .range(..index)
            .map(|(_, h)| f64::from(*h) - estimate)
            .sum();
        f64::from(index) * (estimate + gap) + known
    }

    /// The height of every row and gap.
    pub fn content_height(&self) -> f64 {
        if self.count == 0 {
            return 0.0;
        }
        self.top_of(self.count) - f64::from(self.gap())
    }

    /// The row whose box (with the gap after it) holds `y`.
    fn index_at(&self, y: f64) -> u32 {
        if self.count == 0 {
            return 0;
        }
        let (mut lo, mut hi) = (0u32, self.count - 1);
        while lo < hi {
            let mid = lo + (hi - lo).div_ceil(2);
            if self.top_of(mid) <= y {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        lo
    }

    /// The scroll offset of the viewport's top edge.
    pub fn offset(&self) -> f64 {
        self.offset
    }

    /// The anchor: a row and its top's distance from the viewport's top.
    pub fn anchor(&self) -> Option<(u32, f64)> {
        self.anchor
    }

    fn max_offset(&self) -> f64 {
        (self.content_height() - self.viewport).max(0.0)
    }

    /// The rows in view now: each one any part of which is inside the
    /// viewport.
    pub fn visible(&self) -> Option<RowRange> {
        if self.count == 0 || self.viewport <= 0.0 || self.model.is_none() {
            return None;
        }
        let first = self.index_at(self.offset);
        let bottom = self.offset + self.viewport;
        let gap = f64::from(self.gap());
        let mut y = self.top_of(first);
        let mut n = 0;
        let mut i = first;
        while i < self.count && y < bottom {
            let h = f64::from(self.height_of(i));
            if y + h > self.offset {
                n += 1;
            }
            y += h + gap;
            i += 1;
        }
        RowRange::new(first, n.max(1))
    }

    /// Take the topmost row in view as the anchor, at its place.
    fn anchor_from_offset(&mut self) {
        self.anchor = self.visible().map(|r| {
            let first = r.first;
            (first, self.top_of(first) - self.offset)
        });
    }

    /// Set the offset so the anchor has not moved, clamped to the content.
    fn restore_anchor(&mut self) {
        if let Some((row, distance)) = self.anchor {
            if row < self.count {
                self.offset = self.top_of(row) - distance;
            }
        }
        self.offset = self.offset.clamp(0.0, self.max_offset());
    }

    fn ensure_anchor(&mut self) {
        if self.anchor.is_none() {
            self.anchor_from_offset();
        }
    }

    /// The row held at `index`, if any.
    pub fn row(&self, index: u32) -> Option<&TableRow> {
        self.rows.get(&index)
    }

    /// The index of held row `id`.
    pub fn index_of(&self, id: RowId) -> Option<u32> {
        self.rows.values().find(|r| r.id == id).map(|r| r.index)
    }

    /// Every held row, in index order.
    pub fn rows(&self) -> impl Iterator<Item = &TableRow> {
        self.rows.values()
    }

    /// The answer to `LocateRow` `request`, once it came.
    pub fn located(&self, request: u64) -> Option<(u64, Option<RowRef>)> {
        self.located.get(&request).cloned()
    }

    /// Readback for [`crate::inspect::BackendTestDriver::table_rows`].
    pub fn snapshot_rows(&self) -> Vec<TableRowSnapshot> {
        self.rows
            .values()
            .map(|r| {
                TableRowSnapshot::new(
                    r.index,
                    r.id,
                    self.height_of(r.index),
                    r.cells.first().map(|c| c.text.clone()).unwrap_or_default(),
                )
            })
            .collect()
    }

    /// Readback for [`crate::inspect::BackendTestDriver::table_selection`].
    pub fn snapshot_selection(&self) -> TableSelectionSnapshot {
        TableSelectionSnapshot::new(self.revision, self.selection.clone(), self.lead)
    }

    /// Take the frames drawn since the last call.
    pub fn take_frames(&mut self) -> Vec<PresentedFrame> {
        std::mem::take(&mut self.frames)
    }

    /// Draw a frame: each visible row's content, or a placeholder.
    fn present(&mut self) -> PresentedFrame {
        let mut frame = PresentedFrame::default();
        if let Some(range) = self.visible() {
            for index in range.first..range.first + range.count {
                let row = self.rows.get(&index);
                if row.is_none() {
                    self.misses += 1;
                }
                frame.rows.push(PresentedRow::new(
                    index,
                    row.map(|r| r.id),
                    self.top_of(index) - self.offset,
                    self.height_of(index),
                    row.and_then(|r| r.cells.first())
                        .map(|c| c.text.clone())
                        .unwrap_or_default(),
                ));
            }
        }
        frame
    }

    // ---- mutations -----------------------------------------------------

    fn set_model(&mut self, id: WidgetId, model: TableModel) {
        if model.columns.is_empty() {
            core_bug(id, "a TableModel with no columns");
        }
        let estimate_changed = self.model.as_ref().map(|m| (m.row_height, m.row_gap))
            != Some((model.row_height, model.row_gap));
        if estimate_changed {
            self.ensure_anchor();
        }
        self.model = Some(model);
        if estimate_changed {
            self.restore_anchor();
        }
        self.dirty = true;
    }

    fn edit(&mut self, id: WidgetId, revision: u64, edit: RowEdit, rule: AnchorRule) {
        if revision != self.revision + 1 {
            core_bug(
                id,
                format!(
                    "EditRows to revision {revision} at revision {}",
                    self.revision
                ),
            );
        }
        let at_start = self.offset <= 0.0;
        self.ensure_anchor();
        if let AnchorRule::KeepRow(row) = rule {
            if let Some(index) = self.index_of(row) {
                self.anchor = Some((index, self.top_of(index) - self.offset));
            }
        }
        match &edit {
            RowEdit::Splice {
                at,
                removed,
                inserted,
            } => {
                let (at, removed, inserted) = (*at, *removed, *inserted);
                if at.checked_add(removed).is_none_or(|end| end > self.count) {
                    core_bug(id, format!("{edit:?} of {} rows", self.count));
                }
                self.anchor = self.anchor.map(|(a, d)| {
                    if a < at {
                        (a, d)
                    } else if a >= at + removed {
                        (a - removed + inserted, d)
                    } else if at + removed < self.count {
                        // Removed: the nearest surviving row below, at its
                        // place on screen.
                        (at + inserted, self.top_of(at + removed) - self.offset)
                    } else if at > 0 {
                        (at - 1, self.top_of(at - 1) - self.offset)
                    } else {
                        (0, 0.0)
                    }
                });
                let shift = |i: u32| -> Option<u32> {
                    if i < at {
                        Some(i)
                    } else if i < at + removed {
                        None
                    } else {
                        Some(i - removed + inserted)
                    }
                };
                self.rows = std::mem::take(&mut self.rows)
                    .into_values()
                    .filter_map(|mut r| {
                        shift(r.index).map(|i| {
                            r.index = i;
                            (i, r)
                        })
                    })
                    .collect();
                self.heights = std::mem::take(&mut self.heights)
                    .into_iter()
                    .filter_map(|(i, h)| shift(i).map(|i| (i, h)))
                    .collect();
                self.count = self.count - removed + inserted;
                self.shift_selection(&edit);
            }
            RowEdit::Move { from, count, to } => {
                let (from, n, to) = (*from, *count, *to);
                let fits = from.checked_add(n).is_some_and(|e| e <= self.count)
                    && to.checked_add(n).is_some_and(|e| e <= self.count);
                if !fits {
                    core_bug(id, format!("{edit:?} of {} rows", self.count));
                }
                let moved = |i: u32| match map_index(&edit, i) {
                    Mapped::Index(i) => i,
                    _ => unreachable!("a move keeps every row"),
                };
                self.anchor = self.anchor.map(|(a, d)| (moved(a), d));
                self.rows = std::mem::take(&mut self.rows)
                    .into_values()
                    .map(|mut r| {
                        r.index = moved(r.index);
                        (r.index, r)
                    })
                    .collect();
                self.heights = std::mem::take(&mut self.heights)
                    .into_iter()
                    .map(|(i, h)| (moved(i), h))
                    .collect();
                self.shift_selection(&edit);
            }
            RowEdit::Reset { count, held } => {
                let count = *count;
                for (row, index) in held {
                    if *index >= count {
                        core_bug(id, format!("Reset keeps {row:?} at {index} of {count}"));
                    }
                    if self.index_of(*row).is_none() {
                        core_bug(
                            id,
                            format!("Reset keeps {row:?}, which the table does not hold"),
                        );
                    }
                }
                // The anchor: the old one if it stays, else the nearest
                // old successor that stays, else the nearest predecessor,
                // each at its place; else the old offset, clamped.
                let new_index = |row: RowId| held.iter().find(|(r, _)| *r == row).map(|(_, i)| *i);
                let mut anchor = None;
                if let Some((a, d)) = self.anchor {
                    let staying: Vec<(u32, u32)> = self
                        .rows
                        .values()
                        .filter_map(|r| new_index(r.id).map(|n| (r.index, n)))
                        .collect();
                    if let Some(&(_, n)) = staying.iter().find(|(old, _)| *old == a) {
                        anchor = Some((n, d));
                    } else if let Some(&(old, n)) = staying.iter().find(|(old, _)| *old > a) {
                        anchor = Some((n, self.top_of(old) - self.offset));
                    } else if let Some(&(old, n)) = staying.iter().rev().find(|(old, _)| *old < a) {
                        anchor = Some((n, self.top_of(old) - self.offset));
                    }
                }
                let old_rows = std::mem::take(&mut self.rows);
                let old_heights = std::mem::take(&mut self.heights);
                for mut r in old_rows.into_values() {
                    if let Some(n) = new_index(r.id) {
                        if let Some(h) = old_heights.get(&r.index) {
                            self.heights.insert(n, *h);
                        }
                        r.index = n;
                        self.rows.insert(n, r);
                    }
                }
                self.count = count;
                self.selection.clear();
                self.lead = None;
                self.anchor = anchor;
            }
        }
        self.revision = revision;
        match rule {
            AnchorRule::Start => {
                self.offset = 0.0;
                self.anchor_from_offset();
            }
            AnchorRule::StartIfAtStart if at_start => {
                self.offset = 0.0;
                self.anchor_from_offset();
            }
            AnchorRule::KeepOffset => {
                self.offset = self.offset.clamp(0.0, self.max_offset());
                self.anchor_from_offset();
            }
            _ => {
                if self.anchor.is_none() {
                    self.offset = self.offset.clamp(0.0, self.max_offset());
                    self.anchor_from_offset();
                }
                self.restore_anchor();
            }
        }
        self.dirty = true;
    }

    /// A `Splice` or `Move` shifts the selection; removed rows leave it.
    fn shift_selection(&mut self, edit: &RowEdit) {
        self.selection = map_ranges(edit, &self.selection).unwrap_or_default();
        self.lead = self.lead.and_then(|l| match map_index(edit, l) {
            Mapped::Index(i) => Some(i),
            _ => None,
        });
    }

    fn put(&mut self, id: WidgetId, rows: Vec<TableRow>) {
        let Some(model) = &self.model else {
            core_bug(id, "PutRows before TableModel");
        };
        let columns = model.columns.len();
        self.ensure_anchor();
        for row in rows {
            if row.index >= self.count {
                core_bug(id, format!("PutRows row {} of {}", row.index, self.count));
            }
            if row.cells.len() != columns {
                core_bug(
                    id,
                    format!(
                        "row {} has {} cells for {columns} columns",
                        row.index,
                        row.cells.len()
                    ),
                );
            }
            if let Some(other) = self.index_of(row.id).filter(|i| *i != row.index) {
                core_bug(
                    id,
                    format!("{:?} put at {} while held at {other}", row.id, row.index),
                );
            }
            self.heights.insert(row.index, row.height);
            self.rows.insert(row.index, row);
        }
        self.restore_anchor();
        self.dirty = true;
    }

    fn release(&mut self, rows: &[RowId]) {
        self.rows.retain(|_, r| !rows.contains(&r.id));
        self.dirty = true;
    }

    fn forget_heights(&mut self) {
        self.ensure_anchor();
        self.heights.clear();
        self.restore_anchor();
        self.dirty = true;
    }

    fn select(&mut self, id: WidgetId, ranges: Vec<RowRange>, lead: Option<u32>) {
        for r in &ranges {
            if r.end().is_none_or(|end| end > self.count) {
                core_bug(id, format!("SelectRows {r:?} of {} rows", self.count));
            }
        }
        if lead.is_some_and(|l| l >= self.count) {
            core_bug(
                id,
                format!("SelectRows lead {lead:?} of {} rows", self.count),
            );
        }
        self.selection = normalize(ranges);
        self.lead = lead;
        self.dirty = true;
    }

    /// The offset that shows row `index` as `align` asks, by the heights
    /// known now.
    fn offset_for(&self, index: u32, align: RowAlign) -> f64 {
        let top = self.top_of(index);
        let height = f64::from(self.height_of(index));
        let target = match align {
            RowAlign::Start => top,
            RowAlign::End => top + height - self.viewport,
            RowAlign::Center => top + height / 2.0 - self.viewport / 2.0,
            _ => {
                if top < self.offset {
                    top
                } else if top + height > self.offset + self.viewport {
                    top + height - self.viewport
                } else {
                    self.offset
                }
            }
        };
        target.clamp(0.0, self.max_offset())
    }

    fn scroll_to_row(&mut self, id: WidgetId, index: u32, align: RowAlign) {
        if index >= self.count {
            core_bug(id, format!("ScrollToRow {index} of {} rows", self.count));
        }
        self.offset = self.offset_for(index, align);
        self.anchor_from_offset();
        self.pending_scroll = Some((index, align));
        self.dirty = true;
    }

    /// The user scrolled: the topmost row in view is the anchor.
    pub(super) fn scroll_to_offset(&mut self, offset: f64) {
        self.offset = offset.clamp(0.0, self.max_offset());
        self.anchor_from_offset();
        self.pending_scroll = None;
        self.dirty = true;
    }

    fn set_viewport(&mut self, height: f64) {
        if (height - self.viewport).abs() > f64::EPSILON {
            self.ensure_anchor();
            self.viewport = height;
            self.restore_anchor();
            self.dirty = true;
        }
    }

    // ---- the row step --------------------------------------------------

    /// The next request of this round, if any: a pending `LocateRow`, then
    /// a `RowWanted`, then `RowsVisible` if the range or the revision
    /// differs from the last one sent.
    fn next_request(&mut self, id: WidgetId, sent_visible: &mut bool) -> Option<Event> {
        if let Some((request, query)) = self.locates.pop_front() {
            return Some(Event::LocateRow { id, request, query });
        }
        while let Some(index) = self.wanted.pop_front() {
            if index < self.count && !self.rows.contains_key(&index) {
                return Some(Event::RowWanted {
                    id,
                    revision: self.revision,
                    index,
                });
            }
        }
        if !*sent_visible {
            if let Some(range) = self.visible() {
                if self.last_sent != Some((self.revision, range)) {
                    *sent_visible = true;
                    self.last_sent = Some((self.revision, range));
                    return Some(Event::RowsVisible {
                        id,
                        revision: self.revision,
                        rows: range,
                    });
                }
            }
        }
        None
    }

    /// After a reply: align a pending scroll again with the real heights.
    fn refresh(&mut self) {
        if let Some((index, align)) = self.pending_scroll {
            if index < self.count {
                self.offset = self.offset_for(index, align);
                self.anchor_from_offset();
                if self.rows.contains_key(&index) {
                    self.pending_scroll = None;
                }
            } else {
                self.pending_scroll = None;
            }
        }
    }

    /// Whether the row step has something to send now.
    fn has_pending(&self) -> bool {
        !self.locates.is_empty()
            || self
                .wanted
                .iter()
                .any(|i| *i < self.count && !self.rows.contains_key(i))
            || self
                .visible()
                .is_some_and(|r| self.last_sent != Some((self.revision, r)))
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
        let mut out: Vec<(u64, WidgetId)> = self
            .widgets
            .iter()
            .filter_map(|(id, w)| match w.parent {
                NativeParent::TableCell(key) if key.table == table && key.row == row => {
                    Some((w.order, *id))
                }
                _ => None,
            })
            .collect();
        out.sort();
        out.into_iter().map(|(_, id)| id).collect()
    }

    /// A table prop: true if `prop` was one (and is consumed).
    pub(super) fn table_prop(&mut self, id: WidgetId, prop: &Prop) -> bool {
        let Some(table) = self.tables.get_mut(&id) else {
            return false;
        };
        match prop {
            Prop::TableModel(model) => table.set_model(id, (**model).clone()),
            Prop::TableLook(look) => {
                table.look = look.as_deref().cloned();
                table.dirty = true;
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
            self.tables.insert(id, HeadlessTable::default());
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
        if let Some(table) = self.tables.get_mut(&id) {
            table.set_viewport(f64::from(frame.height));
        }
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
        if let NativeParent::TableCell(key) = removed.parent {
            if was_focused && self.widgets.contains_key(&key.table) {
                self.focused = Some(key.table);
                self.table_focus.push(key.table);
            }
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
            Mutation::PutRows { id, rows } => self.table_mut(*id).put(*id, rows.clone()),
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
            Mutation::ForgetRowHeights { id } => self.table_mut(*id).forget_heights(),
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
                self.table_mut(*id)
                    .located
                    .insert(*request, (*revision, *row));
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
                .rows
                .range(*at..at.saturating_add(*removed))
                .map(|(_, r)| r.id)
                .collect(),
            RowEdit::Reset { held, .. } => table
                .rows
                .values()
                .map(|r| r.id)
                .filter(|id| !held.iter().any(|(h, _)| h == id))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Where a widget hosted in a table cell is: its frame in the table's
    /// coordinates (the row's place plus the frame in its cell), and
    /// whether it is inside the table's clip. A host whose row is out of
    /// view stays mapped and is moved outside the clip.
    pub fn host_placement(&self, id: WidgetId) -> Option<(Rect, bool)> {
        let w = self.widgets.get(&id)?;
        let NativeParent::TableCell(key) = w.parent else {
            return None;
        };
        let table = self.tables.get(&key.table)?;
        let index = table.index_of(key.row)?;
        let y = table.top_of(index) - table.offset;
        let h = f64::from(table.height_of(index));
        let inside =
            table.visible().is_some_and(|r| r.contains(index)) && y + h > 0.0 && y < table.viewport;
        let mut frame = w.frame;
        frame.y += y as f32;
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
        let offset = table.offset + dy;
        table.scroll_to_offset(offset);
        self.run_row_step();
    }

    /// An accessibility client or a scroll needs row `index`: it is asked
    /// for with `RowWanted` in the row step.
    pub fn want_row(&mut self, id: WidgetId, index: u32) {
        self.table_mut(id).wanted.push_back(index);
        self.run_row_step();
    }

    /// Look a row up (`LocateRow`); the answer is
    /// [`HeadlessTable::located`] with the returned request id.
    pub fn locate_row(&mut self, id: WidgetId, query: RowQuery) -> u64 {
        self.next_request += 1;
        let request = self.next_request;
        self.table_mut(id).locates.push_back((request, query));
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
        table.wanted.push_back(index);
        if self.dispatching || self.apply_depth > 0 {
            return None;
        }
        self.run_row_step();
        self.tables.get(&id).and_then(|t| t.row(index).cloned())
    }

    /// The user clicks row `index` (a native selection, reported as
    /// `RowSelectionChanged`). In a table that does not select, the ranges
    /// are empty and the lead names the row.
    pub fn click_row(&mut self, id: WidgetId, index: u32) {
        let table = self.table_mut(id);
        assert!(
            index < table.count,
            "click on row {index} of {}",
            table.count
        );
        let selects = table
            .model
            .as_ref()
            .is_some_and(|m| m.selection != TableSelection::None);
        let ranges = if selects {
            RowRange::new(index, 1).into_iter().collect()
        } else {
            Vec::new()
        };
        table.selection = ranges.clone();
        table.lead = Some(index);
        let event = Event::RowSelectionChanged {
            id,
            revision: table.revision,
            ranges,
            lead: Some(RowRef::new(index, table.row(index).map(|r| r.id))),
        };
        self.event(event);
    }

    /// The user clicks row `index` holding `modifiers`, as a native table
    /// takes it: Shift extends from the lead row to `index`, the platform's
    /// primary modifier (⌘, Ctrl elsewhere) adds or removes `index`, both
    /// only in a multiple selection; anything else is a plain click
    /// ([`HeadlessUi::click_row`]). The table reports the result as
    /// `RowSelectionChanged`, with `index` as the lead.
    pub fn click_row_with(&mut self, id: WidgetId, index: u32, modifiers: Modifiers) {
        let table = self.table(id);
        let multiple = table
            .model
            .as_ref()
            .is_some_and(|m| m.selection == TableSelection::Multiple);
        let extend = modifiers.contains(Modifiers::SHIFT) && table.lead.is_some();
        let toggle = modifiers.contains(Modifiers::PRIMARY);
        if !multiple || !(extend || toggle) {
            return self.click_row(id, index);
        }
        assert!(
            index < table.count,
            "click on row {index} of {}",
            table.count
        );
        let ranges = if extend {
            let from = table.lead.unwrap_or(index);
            let (first, last) = (from.min(index), from.max(index));
            RowRange::new(first, last - first + 1).into_iter().collect()
        } else if table.selection.iter().any(|r| r.contains(index)) {
            let mut kept = Vec::new();
            for r in &table.selection {
                if !r.contains(index) {
                    kept.push(*r);
                    continue;
                }
                kept.extend(RowRange::new(r.first, index - r.first));
                kept.extend(RowRange::new(index + 1, r.first + r.count - index - 1));
            }
            kept
        } else {
            let mut all = table.selection.clone();
            all.extend(RowRange::new(index, 1));
            normalize(all)
        };
        let table = self.table_mut(id);
        table.selection = ranges.clone();
        table.lead = Some(index);
        let event = Event::RowSelectionChanged {
            id,
            revision: table.revision,
            ranges,
            lead: Some(RowRef::new(index, table.row(index).map(|r| r.id))),
        };
        self.event(event);
    }

    /// The user double-clicks row `index`: a click, then the activation.
    pub fn double_click_row(&mut self, id: WidgetId, index: u32) {
        self.click_row(id, index);
        let table = self.table(id);
        let event = Event::RowsActivated {
            id,
            revision: table.revision,
            targets: ActivationTargets::Row(RowRef::new(index, table.row(index).map(|r| r.id))),
        };
        self.event(event);
    }

    /// The user presses Return in focused table `id`: it activates the
    /// selection (or the row last clicked) only while `TableActivates` is
    /// true. Returns whether the table claimed the key.
    pub fn press_return_in_table(&mut self, id: WidgetId) -> bool {
        let table = self.table(id);
        if !table.activates {
            return false;
        }
        let one = table.selection.len() == 1 && table.selection[0].count == 1;
        let targets = match (table.selection.is_empty(), one, table.lead) {
            (true, _, Some(lead)) | (false, true, Some(lead)) => {
                ActivationTargets::Row(RowRef::new(lead, table.row(lead).map(|r| r.id)))
            }
            (true, _, None) => return false,
            _ => ActivationTargets::Ranges(table.selection.clone()),
        };
        let event = Event::RowsActivated {
            id,
            revision: table.revision,
            targets,
        };
        self.event(event);
        true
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

    /// The frames of table or grid `id` drawn since the last call.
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
        report.left_over = self.tables.values().any(HeadlessTable::has_pending);
        self.row_step = report;
        // The frame.
        let mut drew = false;
        for table in self.tables.values_mut() {
            if table.dirty && table.model.is_some() {
                let frame = table.present();
                table.frames.push(frame);
                table.dirty = false;
                drew = true;
            }
        }
        drew |= self.present_grids();
        if drew {
            self.frame_clock += 1;
            self.frame_times.push(crate::inspect::FrameTime::new(
                std::time::Duration::ZERO,
                std::time::Duration::from_millis(16 * self.frame_clock),
            ));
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
