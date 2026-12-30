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
    /// How often it was told to forget them.
    forgotten: usize,
    /// The selection as the backend holds it, at `revision`.
    pub selection: Vec<RowRange>,
    pub lead: Option<u32>,
    /// Where a Shift-click extends from: the row of the last plain or
    /// toggling click, which a Shift-click leaves where it is (W6-C). Edits
    /// shift it; a `SelectRows` that leaves it out of the selection moves
    /// it to the lead.
    pub selection_anchor: Option<u32>,
    /// The viewport's top edge, from the top of the first row.
    offset: f64,
    /// The anchor: a row and the distance from the viewport's top edge to
    /// that row's top. Never sent.
    anchor: Option<(u32, f64)>,
    /// The viewport's height: the widget's frame, less the header's
    /// height when the model shows one ([`crate::theme::table_header_height`]).
    viewport: f64,
    /// The widget's frame height.
    frame_height: f64,
    /// The header's height in the theme at the table, once known.
    header_height: f64,
    /// The last `RowsVisible` sent: its revision and range.
    last_sent: Option<(u64, RowRange)>,
    /// The anchor is the row an [`AnchorRule::KeepRow`] named: it holds for
    /// that edit and the heights that come with it, until the next edit or
    /// the frame.
    anchor_for_one_edit: bool,
    /// Rows an accessibility client or a scroll needs that are not held.
    /// Edits shift them.
    wanted: VecDeque<u32>,
    /// The `RowWanted` being answered, and the revision it was sent at.
    asking: Option<(u64, u32)>,
    /// Rows to ask for again in the next round: the model was edited while
    /// they were asked for, so the core discarded the request.
    retry: Vec<u32>,
    /// `LocateRow` requests waiting to be sent.
    locates: VecDeque<(u64, RowQuery)>,
    /// `RowLocated` answers by request.
    located: BTreeMap<u64, (u64, Option<RowRef>)>,
    /// A `ScrollToRow` to align again once the row step has the real
    /// heights. Edits shift its row.
    pending_scroll: Option<(u32, RowAlign)>,
    /// The row the user clicked last. Edits shift it.
    clicked: Option<ClickedRow>,
    /// Placeholders drawn or read: rows a callback looked for and did not
    /// hold.
    pub misses: u64,
    /// Rows the platform holds (`RowHeld`), as reported.
    pub platform_held: BTreeSet<RowId>,
    /// What has been typed to select a row, and the headless clock's time
    /// of the last character: a pause of the platform's interval clears it.
    typed: (String, u64),
    frames: Vec<PresentedFrame>,
    dirty: bool,
    /// Requests the dispatcher sent, by kind, for tests.
    pub sent: Vec<Event>,
    /// `PutRows` and `ReleaseRows` received, and the rows they named:
    /// the counts `WAVE6.md` §3.8 gates.
    pub puts: u64,
    pub put_rows: u64,
    pub releases: u64,
    pub released_rows: u64,
}

/// The row of a click, kept from before the click dispatches anything: any
/// handler may edit the rows.
#[derive(Clone, Copy, Debug)]
struct ClickedRow {
    /// Where the edits since took it; `None` once one removed it.
    index: Option<u32>,
    /// `None` if it was a placeholder.
    id: Option<RowId>,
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
    /// The rows' viewport height: the frame, less a shown header.
    pub fn viewport(&self) -> f64 {
        self.viewport
    }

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

    /// The topmost row whose bottom is below the viewport's top edge: past
    /// a row that ends above it when the edge is in the gap after one.
    fn top_row(&self) -> Option<u32> {
        if self.count == 0 || self.viewport <= 0.0 || self.model.is_none() {
            return None;
        }
        let at = self.index_at(self.offset);
        (at..self.count)
            .find(|i| self.top_of(*i) + f64::from(self.height_of(*i)) > self.offset)
            .or(Some(self.count - 1))
    }

    /// The rows in view now: each one any part of which is inside the
    /// viewport. `None` with no rows, and while the whole viewport is in
    /// the gap between two.
    pub fn visible(&self) -> Option<RowRange> {
        let first = self.top_row()?;
        let bottom = self.offset + self.viewport;
        let gap = f64::from(self.gap());
        let mut y = self.top_of(first);
        let mut i = first;
        while i < self.count && y < bottom {
            y += f64::from(self.height_of(i)) + gap;
            i += 1;
        }
        RowRange::new(first, i - first).filter(|r| r.count > 0)
    }

    /// Take the topmost row in view as the anchor, at its place (in a gap,
    /// the row below it).
    fn anchor_from_offset(&mut self) {
        self.anchor = self
            .top_row()
            .map(|first| (first, self.top_of(first) - self.offset));
        self.anchor_for_one_edit = false;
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

    /// Where row `index` went across `edit`, for the rows this table waits
    /// for by position. A `Reset` moves only the rows it names.
    fn follow(&self, edit: &RowEdit, index: u32) -> Option<u32> {
        match edit {
            RowEdit::Reset { held, .. } => {
                let id = self.rows.get(&index)?.id;
                held.iter().find(|(r, _)| *r == id).map(|(_, i)| *i)
            }
            _ => match map_index(edit, index) {
                Mapped::Index(i) => Some(i),
                _ => None,
            },
        }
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

    /// Where the row clicked last is now; `None` if it is gone. A row that
    /// was held is known by its id; the edits tell where a placeholder or a
    /// row released since went.
    pub(crate) fn clicked_row(&self) -> Option<u32> {
        let clicked = self.clicked?;
        if let Some(index) = clicked.id.and_then(|id| self.index_of(id)) {
            return Some(index);
        }
        let index = clicked.index?;
        let another = clicked.id.is_some() && self.rows.contains_key(&index);
        (!another).then_some(index)
    }

    fn selects(&self) -> TableSelection {
        self.model.as_ref().map(|m| m.selection).unwrap_or_default()
    }

    /// The rows a page holds: those wholly in view, at least one.
    fn page(&self) -> u32 {
        let bottom = self.offset + self.viewport;
        let whole = self.visible().map_or(0, |r| {
            (r.first..r.first + r.count)
                .filter(|i| {
                    let top = self.top_of(*i);
                    top >= self.offset && top + f64::from(self.height_of(*i)) <= bottom
                })
                .count()
        });
        whole.max(1) as u32
    }

    fn column_at(&self, column: ColumnId) -> Option<usize> {
        let columns = &self.model.as_ref()?.columns;
        columns.iter().position(|c| c.id == column)
    }

    /// The leading edge of `column`, from the first column's.
    fn column_x(&self, column: ColumnId) -> f32 {
        let columns = self.model.iter().flat_map(|m| &m.columns);
        columns
            .take_while(|c| c.id != column)
            .map(|c| c.width)
            .sum()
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
                .identifier(r.identifier.clone())
                .enabled(r.enabled)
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
            // Held rows given at the old estimate keep the height they
            // were given (only exceptions to the estimate are stored).
            if self.model.is_some() {
                let old = self.estimate();
                let held: Vec<u32> = self.rows.keys().copied().collect();
                for i in held {
                    self.heights.entry(i).or_insert(old);
                }
            }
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
        // An override was for the edit before this one.
        if self.anchor_for_one_edit {
            self.anchor_from_offset();
        }
        self.ensure_anchor();
        if let AnchorRule::KeepRow(row) = rule {
            if let Some(index) = self.index_of(row) {
                self.anchor = Some((index, self.top_of(index) - self.offset));
                self.anchor_for_one_edit = true;
            }
        }
        // What waits for a row by its position goes with the row.
        self.pending_scroll = self
            .pending_scroll
            .and_then(|(i, align)| self.follow(&edit, i).map(|i| (i, align)));
        self.clicked = self.clicked.map(|c| ClickedRow {
            index: c.index.and_then(|i| self.follow(&edit, i)),
            ..c
        });
        if !matches!(edit, RowEdit::Reset { .. }) {
            let wanted = std::mem::take(&mut self.wanted);
            self.wanted = wanted
                .into_iter()
                .filter_map(|i| self.follow(&edit, i))
                .collect();
            let retry = std::mem::take(&mut self.retry);
            self.retry = retry
                .into_iter()
                .filter_map(|i| self.follow(&edit, i))
                .collect();
            self.asking = self
                .asking
                .and_then(|(at, i)| self.follow(&edit, i).map(|i| (at, i)));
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
                self.selection_anchor = None;
                self.anchor = anchor;
            }
        }
        self.revision = revision;
        match rule {
            AnchorRule::Start => self.go_to_start(),
            AnchorRule::StartIfAtStart if at_start => self.go_to_start(),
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

    fn go_to_start(&mut self) {
        self.offset = 0.0;
        self.pending_scroll = None;
        self.anchor_from_offset();
    }

    /// A `Splice` or `Move` shifts the selection; removed rows leave it.
    fn shift_selection(&mut self, edit: &RowEdit) {
        self.selection = map_ranges(edit, &self.selection).unwrap_or_default();
        self.lead = self.lead.and_then(|l| match map_index(edit, l) {
            Mapped::Index(i) => Some(i),
            _ => None,
        });
        self.selection_anchor = self
            .selection_anchor
            .and_then(|a| match map_index(edit, a) {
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
            // Only the exceptions to the estimate: geometry stays O(log n)
            // in the rows given, however far the table has scrolled.
            if row.height == self.estimate() {
                self.heights.remove(&row.index);
            } else {
                self.heights.insert(row.index, row.height);
            }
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
        self.forgotten += 1;
        self.restore_anchor();
        self.dirty = true;
    }

    /// How often it was told to forget the heights (`ForgetRowHeights`).
    #[cfg(test)]
    pub(crate) fn forgotten(&self) -> usize {
        self.forgotten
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
        let anchored = self
            .selection_anchor
            .is_some_and(|a| self.selection.iter().any(|r| r.contains(a)));
        if !anchored {
            self.selection_anchor = lead;
        }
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

    /// The viewport from the frame, less the header if one is shown.
    fn fit_viewport(&mut self) {
        self.set_viewport((self.frame_height - self.shown_header()).max(0.0));
    }

    /// The height the header takes; 0 without one.
    fn shown_header(&self) -> f64 {
        match self.model.as_ref() {
            Some(m) if m.header => self.header_height,
            _ => 0.0,
        }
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
                self.asking = Some((self.revision, index));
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

    /// The next round begins: align a pending scroll with the heights the
    /// batch brought, and ask again for the rows whose requests were
    /// overtaken by an edit.
    fn begin_round(&mut self) {
        self.refresh();
        self.wanted.extend(std::mem::take(&mut self.retry));
    }

    /// The step is over and the frame is next: an anchor that was for one
    /// edit gives way to the topmost row in view.
    fn end_step(&mut self) {
        self.refresh();
        if self.anchor_for_one_edit {
            self.anchor_from_offset();
        }
    }

    /// After a reply: keep a wanted row the model's edit overtook for the
    /// next round, and align a pending scroll again with the real heights.
    fn refresh(&mut self) {
        if let Some((at, index)) = self.asking.take() {
            if at != self.revision && index < self.count && !self.rows.contains_key(&index) {
                self.retry.push(index);
            }
        }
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
                .chain(&self.retry)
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

/// A primary press on a row of a table, until its release.
#[derive(Clone, Copy, Debug)]
pub(super) struct RowPress {
    table: WidgetId,
    /// The revision, the index and, unless it was a placeholder, the id.
    row: (u64, u32, Option<RowId>),
    modifiers: Modifiers,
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
        for row in state.rows.values() {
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
        let more = (state.count as usize).saturating_sub(state.rows.len());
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
            .map_or(0.0, |i| table.top_of(i) - table.offset);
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
                let table = self.table_mut(*id);
                table.puts += 1;
                table.put_rows += rows.len() as u64;
                table.put(*id, rows.clone())
            }
            Mutation::ReleaseRows { id, rows } => {
                let table = self.table_mut(*id);
                table.releases += 1;
                table.released_rows += rows.len() as u64;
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

    /// Where a widget hosted in a table cell is, directly or inside other
    /// hosted widgets: its frame in the table's viewport, which starts under
    /// the header (the row's place plus the frame in its cell), and whether
    /// its row is inside the table's clip. A host whose row is out of view
    /// stays mapped and is moved outside the clip.
    pub fn host_placement(&self, id: WidgetId) -> Option<(Rect, bool)> {
        let key = self.cell_around(self.widgets.get(&id)?.parent)?;
        let table = self.tables.get(&key.table)?;
        let index = table.index_of(key.row)?;
        let y = table.top_of(index) - table.offset;
        let h = f64::from(table.height_of(index));
        let inside =
            table.visible().is_some_and(|r| r.contains(index)) && y + h > 0.0 && y < table.viewport;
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
        // Before the focus: its handler may edit the rows.
        self.set_clicked(id, index);
        self.focus(id);
        self.click_row_counted(id, modifiers, count);
    }

    fn set_clicked(&mut self, id: WidgetId, index: u32) {
        let row = self.row_id(id, index);
        let table = self.table_mut(id);
        assert!(
            index < table.count,
            "click on row {index} of {}",
            table.count
        );
        table.clicked = Some(ClickedRow {
            index: Some(index),
            id: row,
        });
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
    /// with a row there. A first click forgets the row clicked before it.
    pub(super) fn row_press(
        &mut self,
        id: WidgetId,
        at: (f32, f32),
        modifiers: Modifiers,
        count: u32,
    ) -> Option<RowPress> {
        let index = self.row_under(id, at)?;
        if count < 2 {
            self.table_mut(id).clicked = None;
        }
        Some(RowPress {
            table: id,
            row: (self.table(id).revision, index, self.row_id(id, index)),
            modifiers,
            count,
        })
    }

    /// A press on a row ended at `at`, over its table: a click of the row,
    /// if it is still the one under the pointer. A double click is two
    /// clicks of one row: the second does not activate another row that the
    /// first click's handlers brought there, it only selects it.
    pub(super) fn release_row(&mut self, press: RowPress, at: (f32, f32)) {
        let RowPress { table, row, .. } = press;
        let Some(index) = self.row_under(table, at) else {
            return;
        };
        // A row put or edited meanwhile is known by its id; a placeholder
        // only by its place at the same revision.
        let id = self.row_id(table, index);
        let same = match row {
            (_, _, Some(pressed)) => id == Some(pressed),
            (revision, pressed, None) => (revision, pressed) == (self.table(table).revision, index),
        };
        if same {
            let t = self.table(table);
            let another = press.count > 1 && t.clicked.is_some() && t.clicked_row() != Some(index);
            let count = if another { 0 } else { press.count };
            self.set_clicked(table, index);
            self.click_row_counted(table, press.modifiers, count);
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
        let y = y + table.offset;
        let index = table.index_at(y);
        let top = table.top_of(index);
        let inside =
            index < table.count && (top..top + f64::from(table.height_of(index))).contains(&y);
        inside.then_some(index)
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
        let Some(index) = self.table(id).clicked_row() else {
            return;
        };
        let activates = modifiers.is_empty()
            && match self.activation(id) {
                Some(RowActivation::SingleClick) => count == 1,
                Some(_) => count == 2,
                None => false,
            };
        // As the user saw it, before the selection's own handler runs: the
        // core maps it to where the row is by then.
        let revision = self.table(id).revision;
        let row = RowRef::new(index, self.row_id(id, index));
        self.select_by_click(id, index, modifiers);
        let stays = |t: &HeadlessTable| t.clicked_row().is_some();
        if activates && self.tables.get(&id).is_some_and(stays) {
            self.event(Event::RowsActivated {
                id,
                revision,
                targets: ActivationTargets::Row(row),
            });
        }
    }

    fn select_plainly(&mut self, id: WidgetId, index: u32) {
        let table = self.table_mut(id);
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
        table.selection_anchor = Some(index);
        let event = Event::RowSelectionChanged {
            id,
            revision: table.revision,
            ranges,
            lead: Some(RowRef::new(index, table.row(index).map(|r| r.id))),
        };
        self.event(event);
    }

    fn select_by_click(&mut self, id: WidgetId, index: u32, modifiers: Modifiers) {
        let table = self.table(id);
        let multiple = table
            .model
            .as_ref()
            .is_some_and(|m| m.selection == TableSelection::Multiple);
        let from = table.selection_anchor.or(table.lead);
        let extend = modifiers.contains(Modifiers::SHIFT) && from.is_some();
        let toggle = modifiers.contains(Modifiers::PRIMARY);
        if !multiple || !(extend || toggle) {
            return self.select_plainly(id, index);
        }
        let ranges = if extend {
            let from = from.unwrap_or(index);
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
            normalize(kept)
        } else {
            let mut all = table.selection.clone();
            all.extend(RowRange::new(index, 1));
            normalize(all)
        };
        let table = self.table_mut(id);
        table.selection = ranges.clone();
        table.lead = Some(index);
        if !extend {
            table.selection_anchor = Some(index);
        }
        let event = Event::RowSelectionChanged {
            id,
            revision: table.revision,
            ranges,
            lead: Some(RowRef::new(index, table.row(index).map(|r| r.id))),
        };
        self.event(event);
    }

    /// The user presses Return in focused table `id`: while
    /// `TableActivates` is true it activates the selected rows, or the row
    /// last clicked in a table that does not select. Returns whether the
    /// table claimed the key.
    pub fn press_return_in_table(&mut self, id: WidgetId) -> bool {
        let table = self.table(id);
        if !table.activates || !self.widgets[&id].enabled {
            return false;
        }
        let row = |i: u32| ActivationTargets::Row(RowRef::new(i, table.row(i).map(|r| r.id)));
        let targets = match (table.selection.as_slice(), table.lead) {
            ([one], _) if one.count == 1 => row(one.first),
            ([], Some(lead)) if table.selects() == TableSelection::None => row(lead),
            ([], _) => return false,
            (ranges, _) => ActivationTargets::Ranges(ranges.to_vec()),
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
        let table = self.table(id);
        let multiple = table.selects() == TableSelection::Multiple;
        let platform = self.core.keyboard_platform();
        let extend = modifiers == Modifiers::SHIFT;
        let step = match key {
            Key::Enter if modifiers.is_empty() => return self.press_return_in_table(id),
            Key::Character('a') if multiple && modifiers == Modifiers::primary_for(platform) => {
                self.select_intent(id, SelectIntent::All);
                return true;
            }
            Key::Space
                if multiple
                    && modifiers == Modifiers::CONTROL
                    && platform != crate::theme::Platform::MacOS =>
            {
                self.select_intent(id, SelectIntent::ToggleLead);
                return true;
            }
            // Typing collects a prefix until a pause, as the platforms
            // do, and sends all of it.
            Key::Character(c) if modifiers.is_empty() || extend => {
                let now = self.chrome.clock_ms;
                let pause = crate::components::content::TYPEAHEAD_TIMEOUT_MS;
                let typed = &mut self.table_mut(id).typed;
                if now.saturating_sub(typed.1) >= pause {
                    typed.0.clear();
                }
                typed.0.push(c);
                typed.1 = now;
                let text = typed.0.clone();
                self.event(Event::TableTypeSelect { id, text });
                return true;
            }
            _ if !(modifiers.is_empty() || extend) => return false,
            Key::ArrowUp => RowStep::Up,
            Key::ArrowDown => RowStep::Down,
            Key::PageUp => RowStep::PageUp(table.page()),
            Key::PageDown => RowStep::PageDown(table.page()),
            Key::Home => RowStep::Home,
            Key::End => RowStep::End,
            _ => return false,
        };
        self.select_intent(id, SelectIntent::Move { step, extend });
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
                offsets.insert(*id, (0.0, (table.offset - table.shown_header()) as f32));
            }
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
