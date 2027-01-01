//! What a native table holds, for every backend (`WAVE6.md` §2.1, §3.4):
//! the row count, the rows it was given and their heights, the shifts of
//! `Splice`, `Move` and `Reset`, the scroll anchor, the selection as the
//! table holds it, the row clicked last, the typed prefix, and the
//! requests the row step sends.
//!
//! The headless reference's table (`headless/table.rs`) holds the same. The
//! height index stays fast at a million rows, and the tests run appendix
//! A's traces. What differs by platform is small and named:
//!
//! - [`TablePolicy`] says which keys and modifiers select.
//! - A backend whose control makes the selection reports it with
//!   [`TableState::native_selection`] (AppKit, GTK); one that draws its
//!   rows asks for it with [`TableState::click_selection`] (Win32).
//! - A backend that reads back what its control shows records it with
//!   [`TableState::push_frame`]; one that draws, with
//!   [`TableState::presented`].
//!
//! Geometry is in logical points, offsets in `f64` (§2.1: offsets can pass
//! 16 million points). `NSTableView` and GTK estimate the heights of rows
//! they have not shown from those they have, so their offsets far from the
//! viewport differ from these; those backends map the two through the
//! anchor (a row and its distance from the top edge), where both agree.
//! Win32 converts to pixels when it paints.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::heights::MeasuredHeights;
use super::{click, map_index, map_ranges, normalize, Mapped};
use crate::inspect::{PresentedFrame, PresentedRow, TableRowSnapshot};
use crate::protocol::{
    ActivationTargets, AnchorRule, ColumnId, Event, Key, Modifiers, RowAlign, RowEdit, RowId,
    RowQuery, RowRange, RowRef, RowStep, SelectIntent, TableLook, TableModel, TableRow,
    TableSelection, WidgetId,
};
use crate::theme::Platform;

/// How long a pause in typing ends the typed prefix: the toolkit's
/// interval on every platform. AppKit's type select (turned off: the core
/// searches) has no setting of its own, GTK's list views have none, and
/// Windows' list view has no system setting for it.
pub const TYPE_SELECT_PAUSE_MS: u64 = crate::components::content::TYPEAHEAD_TIMEOUT_MS;

/// What the platform's convention says about a table's input (`WAVE6.md`
/// §3.5).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TablePolicy {
    /// The backend, in the log of a core bug.
    pub backend: &'static str,
    /// A core bug panics, as the headless reference has it. A native table
    /// logs it once and ignores the message.
    pub bugs_panic: bool,
    /// Selects every row with A, and with a click adds or removes the row.
    pub primary: Modifiers,
    /// Ctrl-Space toggles the lead row. Not on macOS, where it switches the
    /// input source.
    pub control_space: bool,
    /// How many drawn frames wait for [`TableState::take_frames`] at most;
    /// then the oldest go. Every one in the headless reference. In an app
    /// nothing takes a native table's.
    pub frames_kept: usize,
}

/// A few seconds of a native table's frames.
const NATIVE_FRAMES: usize = 4096;

impl TablePolicy {
    /// The headless reference's, with `platform`'s keyboard.
    pub fn headless(platform: Platform) -> Self {
        let keys = match platform {
            Platform::MacOS => Self::APPKIT,
            Platform::Windows => Self::WIN32,
            _ => Self::GTK,
        };
        Self {
            backend: "headless",
            bugs_panic: true,
            frames_kept: usize::MAX,
            ..keys
        }
    }

    pub const APPKIT: Self = Self {
        backend: "aluminium-macos",
        bugs_panic: false,
        primary: Modifiers::META,
        control_space: false,
        frames_kept: NATIVE_FRAMES,
    };
    pub const GTK: Self = Self {
        backend: "aluminium-gtk",
        bugs_panic: false,
        primary: Modifiers::CONTROL,
        control_space: true,
        frames_kept: NATIVE_FRAMES,
    };
    pub const WIN32: Self = Self {
        backend: "aluminium-windows",
        bugs_panic: false,
        primary: Modifiers::CONTROL,
        control_space: true,
        frames_kept: NATIVE_FRAMES,
    };
}

/// The heights a table was given that differ from the estimate, with their
/// sums: the top of any row costs the same however many rows there are and
/// however many were measured, but for the first one asked for after a
/// change (see `heights.rs`).
#[derive(Clone, Debug, Default)]
struct Heights {
    /// Only where it is not the estimate.
    known: MeasuredHeights,
    estimate: f32,
}

impl Heights {
    fn set_estimate(&mut self, estimate: f32) {
        self.estimate = estimate;
        self.known.retain(|h| h != estimate);
    }

    fn get(&self, index: u32) -> f32 {
        self.known.get(index).unwrap_or(self.estimate)
    }

    fn set(&mut self, index: u32, height: f32) {
        if height == self.estimate {
            self.known.remove(index);
        } else {
            self.known.set(index, height);
        }
    }

    /// The sum of `height - estimate` over the known rows before `index`.
    fn delta_before(&self, index: u32) -> f64 {
        let known = self.known.before(index);
        known.height - known.count as f64 * f64::from(self.estimate)
    }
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

/// A click that is over and whose turn has not come ([`TableState::keep_click`]).
#[derive(Clone, Copy, Debug)]
struct KeptClick {
    number: u32,
    row: ClickedRow,
    modifiers: Modifiers,
    activates: bool,
}

/// What a click is when its turn comes ([`TableState::kept_click`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DueClick {
    /// Where its row is now; `None` if it is gone.
    pub row: Option<u32>,
    pub modifiers: Modifiers,
    /// It activates the row after it selected it.
    pub activates: bool,
}

/// What a key does in a focused table (`WAVE6.md` §3.5).
#[derive(Clone, Debug, PartialEq)]
pub enum KeyOutcome {
    /// Not the table's: it goes on (to the default button, say).
    Pass,
    /// The table takes it and sends this.
    Send(Event),
    /// Scroll sideways by this many points (Left and Right).
    ScrollSideways(f64),
}

/// Everything a native table keeps.
#[derive(Clone, Debug)]
pub struct TableState {
    pub policy: TablePolicy,
    /// `None` until the first `TableModel`.
    pub model: Option<TableModel>,
    pub look: Option<TableLook>,
    pub activates: bool,
    /// The revision reached; 0 with no rows.
    pub revision: u64,
    pub count: u32,
    /// The rows it was given and has not released, by index.
    rows: BTreeMap<u32, TableRow>,
    /// Held rows by id, to their index.
    ids: BTreeMap<RowId, u32>,
    heights: Heights,
    /// The selection as the table holds it, at `revision`.
    pub selection: Vec<RowRange>,
    pub lead: Option<u32>,
    /// Where a Shift-click extends from: the row of the last plain or
    /// toggling click (W6-C).
    pub selection_anchor: Option<u32>,
    /// The viewport's top edge, from the top of the first row.
    offset: f64,
    /// How far the columns are scrolled sideways.
    sideways: f64,
    /// A row and the distance from the viewport's top edge to its top.
    anchor: Option<(u32, f64)>,
    /// The rows' viewport: its height and width, points.
    viewport: f64,
    viewport_width: f64,
    last_sent: Option<(u64, RowRange)>,
    anchor_for_one_edit: bool,
    wanted: VecDeque<u32>,
    asking: Option<(u64, u32)>,
    retry: Vec<u32>,
    locates: VecDeque<(u64, RowQuery)>,
    located: BTreeMap<u64, (u64, Option<RowRef>)>,
    pending_scroll: Option<(u32, RowAlign)>,
    clicked: Option<ClickedRow>,
    /// The clicks that wait for their turn, in their order, and the last number.
    kept_clicks: VecDeque<KeptClick>,
    last_kept: u32,
    /// Placeholders drawn or read.
    pub misses: u64,
    /// The typed prefix and the time of its last character, ms.
    typed: (String, u64),
    /// Frames drawn since the driver last asked.
    frames: Vec<PresentedFrame>,
    /// Something drawn changed since the last frame.
    pub dirty: bool,
    /// The row under the pointer.
    pub hovered: Option<u32>,
    /// Requests the row step sent.
    pub sent: u64,
    pub puts: u64,
    pub put_rows: u64,
    pub releases: u64,
    pub released_rows: u64,
    /// Core bugs seen (logged once each, then ignored).
    pub bugs: Vec<String>,
    /// An edit was refused: the core is ahead, and what it sends means
    /// other rows than these. A `Reset` brings the table back.
    out_of_step: bool,
    /// Rows put while out of step, which the core takes for held, one at an
    /// index: where the core has them, past the edits refused since.
    waiting: BTreeMap<RowId, TableRow>,
}

/// A core bug: the reference panics; a native table logs it once and
/// ignores the message (`BACKEND_CONTRACT.md`, "A core bug"). What follows a
/// refused edit is of that bug, and not logged again.
#[track_caller]
fn bug(state: &mut TableState, table: WidgetId, what: String) {
    let what = format!("core bug in table {table}: {what}");
    if state.policy.bugs_panic {
        panic!("{what}");
    }
    if !state.out_of_step && !state.bugs.contains(&what) {
        eprintln!("{}: {what}", state.policy.backend);
        state.bugs.push(what);
    }
}

impl TableState {
    pub fn new(policy: TablePolicy) -> Self {
        Self {
            policy,
            model: None,
            look: None,
            activates: false,
            revision: 0,
            count: 0,
            rows: BTreeMap::new(),
            ids: BTreeMap::new(),
            heights: Heights::default(),
            selection: Vec::new(),
            lead: None,
            selection_anchor: None,
            offset: 0.0,
            sideways: 0.0,
            anchor: None,
            viewport: 0.0,
            viewport_width: 0.0,
            last_sent: None,
            anchor_for_one_edit: false,
            wanted: VecDeque::new(),
            asking: None,
            retry: Vec::new(),
            locates: VecDeque::new(),
            located: BTreeMap::new(),
            pending_scroll: None,
            clicked: None,
            kept_clicks: VecDeque::new(),
            last_kept: 0,
            misses: 0,
            typed: (String::new(), 0),
            frames: Vec::new(),
            dirty: false,
            hovered: None,
            sent: 0,
            puts: 0,
            put_rows: 0,
            releases: 0,
            released_rows: 0,
            bugs: Vec::new(),
            out_of_step: false,
            waiting: BTreeMap::new(),
        }
    }

    pub fn estimate(&self) -> f32 {
        self.model.as_ref().map_or(0.0, |m| m.row_height)
    }

    pub fn gap(&self) -> f32 {
        self.model.as_ref().map_or(0.0, |m| m.row_gap)
    }

    /// The height of row `index`: the one it was given, else the estimate.
    pub fn height_of(&self, index: u32) -> f32 {
        self.heights.get(index)
    }

    /// The top of row `index` (or the end, for `count`), from the top of
    /// the first row.
    pub fn top_of(&self, index: u32) -> f64 {
        let (estimate, gap) = (f64::from(self.estimate()), f64::from(self.gap()));
        f64::from(index) * (estimate + gap) + self.heights.delta_before(index)
    }

    pub fn content_height(&self) -> f64 {
        if self.count == 0 {
            return 0.0;
        }
        self.top_of(self.count) - f64::from(self.gap())
    }

    /// The row whose box (with the gap after it) holds `y`.
    pub fn index_at(&self, y: f64) -> u32 {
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

    /// The row at `y` points below the viewport's top edge; none in a gap
    /// or below the last row.
    pub fn row_at(&self, y: f64) -> Option<u32> {
        if self.count == 0 || self.model.is_none() {
            return None;
        }
        let y = y + self.offset;
        let index = self.index_at(y);
        let top = self.top_of(index);
        (index < self.count && (top..top + f64::from(self.height_of(index))).contains(&y))
            .then_some(index)
    }

    pub fn offset(&self) -> f64 {
        self.offset
    }

    pub fn sideways(&self) -> f64 {
        self.sideways
    }

    pub fn viewport(&self) -> (f64, f64) {
        (self.viewport_width, self.viewport)
    }

    pub fn anchor(&self) -> Option<(u32, f64)> {
        self.anchor
    }

    pub fn max_offset(&self) -> f64 {
        (self.content_height() - self.viewport).max(0.0)
    }

    /// The width of every column.
    pub fn columns_width(&self) -> f64 {
        (0..self.column_count())
            .map(|i| f64::from(self.width_of(i)))
            .sum()
    }

    fn column_count(&self) -> usize {
        self.model.as_ref().map_or(0, |m| m.columns.len())
    }

    /// Column `i`'s width as drawn: the model's, or for a column 0 points
    /// wide (a list's one column), an equal share of what the others leave
    /// of the viewport.
    pub fn width_of(&self, i: usize) -> f32 {
        let Some(columns) = self.model.as_ref().map(|m| &m.columns) else {
            return 0.0;
        };
        let Some(c) = columns.get(i) else {
            return 0.0;
        };
        if c.width > 0.0 {
            return c.width;
        }
        let fixed: f64 = columns.iter().map(|c| f64::from(c.width.max(0.0))).sum();
        let filling = columns.iter().filter(|c| c.width <= 0.0).count().max(1);
        let share = (self.viewport_width - fixed).max(0.0) / filling as f64;
        (share as f32).max(c.min)
    }

    pub fn max_sideways(&self) -> f64 {
        (self.columns_width() - self.viewport_width).max(0.0)
    }

    fn top_row(&self) -> Option<u32> {
        if self.count == 0 || self.viewport <= 0.0 || self.model.is_none() {
            return None;
        }
        let at = self.index_at(self.offset);
        (at..self.count)
            .find(|i| self.top_of(*i) + f64::from(self.height_of(*i)) > self.offset)
            .or(Some(self.count - 1))
    }

    /// The rows any part of which is inside the viewport.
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

    fn anchor_from_offset(&mut self) {
        self.anchor = self
            .top_row()
            .map(|first| (first, self.top_of(first) - self.offset));
        self.anchor_for_one_edit = false;
    }

    fn restore_anchor(&mut self) {
        if let Some((row, distance)) = self.anchor {
            if row < self.count {
                self.offset = self.top_of(row) - distance;
            }
        }
        self.offset = self.offset.clamp(0.0, self.max_offset());
    }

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

    pub fn row(&self, index: u32) -> Option<&TableRow> {
        self.rows.get(&index)
    }

    /// Every row held, in index order.
    pub fn rows(&self) -> impl Iterator<Item = &TableRow> {
        self.rows.values()
    }

    pub fn index_of(&self, id: RowId) -> Option<u32> {
        self.ids.get(&id).copied()
    }

    pub fn held(&self) -> usize {
        self.rows.len()
    }

    fn reindex(&mut self) {
        self.ids = self.rows.values().map(|r| (r.id, r.index)).collect();
    }

    fn clicked_row(&self) -> Option<u32> {
        self.row_of(self.clicked?)
    }

    fn row_of(&self, clicked: ClickedRow) -> Option<u32> {
        if let Some(index) = clicked.id.and_then(|id| self.index_of(id)) {
            return Some(index);
        }
        let index = clicked.index?;
        let another = clicked.id.is_some() && self.rows.contains_key(&index);
        (!another).then_some(index)
    }

    pub fn selects(&self) -> TableSelection {
        self.model.as_ref().map(|m| m.selection).unwrap_or_default()
    }

    pub fn is_selected(&self, index: u32) -> bool {
        self.selection.iter().any(|r| r.contains(index))
    }

    /// The rows a page holds: those wholly in view, at least one.
    pub fn page(&self) -> u32 {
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

    pub fn column_at(&self, column: ColumnId) -> Option<usize> {
        let columns = &self.model.as_ref()?.columns;
        columns.iter().position(|c| c.id == column)
    }

    /// The leading edge of `column`, from the first column's.
    pub fn column_x(&self, column: ColumnId) -> f64 {
        let before = self.column_at(column).unwrap_or(self.column_count());
        (0..before).map(|i| f64::from(self.width_of(i))).sum()
    }

    pub fn located(&self, request: u64) -> Option<(u64, Option<RowRef>)> {
        self.located.get(&request).cloned()
    }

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

    /// The rows in view, top to bottom.
    pub fn rows_in_view(&self) -> Vec<u32> {
        self.visible()
            .map(|r| (r.first..r.first + r.count).collect())
            .unwrap_or_default()
    }

    /// The frames recorded since the last call: at most the last
    /// [`TablePolicy::frames_kept`], and never fewer than three quarters of
    /// that once some have gone.
    pub fn take_frames(&mut self) -> Vec<PresentedFrame> {
        std::mem::take(&mut self.frames)
    }

    fn keep_frame(&mut self, frame: PresentedFrame) {
        if self.frames.len() >= self.policy.frames_kept {
            self.frames.drain(..self.policy.frames_kept / 4);
        }
        self.frames.push(frame);
    }

    /// Record a frame the table drew: each visible row's content, or a
    /// placeholder. A row it does not hold is a miss.
    pub fn presented(&mut self) -> &PresentedFrame {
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
        self.keep_frame(frame);
        self.frames.last().expect("just pushed")
    }

    /// Record a frame the platform drew, read back from the rows it shows:
    /// a row without an id is a placeholder, and a miss.
    pub fn push_frame(&mut self, frame: PresentedFrame) {
        self.misses += frame.rows.iter().filter(|r| r.id.is_none()).count() as u64;
        self.keep_frame(frame);
    }

    // ---- mutations -----------------------------------------------------

    pub fn set_model(&mut self, id: WidgetId, model: TableModel) {
        if model.columns.is_empty() {
            return bug(self, id, "a TableModel with no columns".into());
        }
        let estimate_changed = self.model.as_ref().map(|m| (m.row_height, m.row_gap))
            != Some((model.row_height, model.row_gap));
        if estimate_changed {
            self.ensure_anchor();
            // The rows held keep the heights they were given, those given
            // at the old estimate too: only what differs from it is stored.
            let held: Vec<(u32, f32)> = self
                .rows
                .keys()
                .map(|i| (*i, self.heights.get(*i)))
                .collect();
            self.heights.set_estimate(model.row_height);
            for (i, height) in held {
                self.heights.set(i, height);
            }
        }
        self.model = Some(model);
        if estimate_changed {
            self.restore_anchor();
        }
        self.sideways = self.sideways.clamp(0.0, self.max_sideways());
        self.dirty = true;
    }

    pub fn set_look(&mut self, look: Option<TableLook>) {
        self.look = look;
        self.dirty = true;
    }

    /// Why an `EditRows` cannot be applied, if it cannot. Costs by the edit
    /// and the rows it names, never by the rows of the table.
    fn refuses(&self, revision: u64, edit: &RowEdit) -> Option<String> {
        // Out of step, a `Reset` may skip any number of revisions: it says
        // everything itself.
        let resets = self.out_of_step && matches!(edit, RowEdit::Reset { .. });
        if revision != self.revision + 1 && !(resets && revision > self.revision) {
            return Some(format!(
                "EditRows to revision {revision} at revision {}",
                self.revision
            ));
        }
        let within = |first: u32, count: u32| {
            let end = first.checked_add(count);
            end.is_some_and(|end| end <= self.count)
        };
        let fits = match edit {
            RowEdit::Splice {
                at,
                removed,
                inserted,
            } => within(*at, *removed) && (self.count - removed).checked_add(*inserted).is_some(),
            RowEdit::Move { from, count, to } => within(*from, *count) && within(*to, *count),
            RowEdit::Reset { count, held } => {
                let mut ids = BTreeSet::new();
                let mut places = BTreeSet::new();
                for (row, index) in held {
                    let known = self.ids.contains_key(row) || self.waiting.contains_key(row);
                    if !known || *index >= *count || !ids.insert(*row) || !places.insert(*index) {
                        return Some(format!("Reset keeps {row:?} at {index} of {count}"));
                    }
                }
                true
            }
        };
        (!fits).then(|| format!("{edit:?} of {} rows", self.count))
    }

    /// One `EditRows`, whole or not at all. Returns the ids of the held rows it ended.
    ///
    /// A refused one leaves the table out of step: it shows the rows it has,
    /// and refuses every edit but the one it missed or a later `Reset`,
    /// which brings it back.
    pub fn edit(
        &mut self,
        id: WidgetId,
        revision: u64,
        edit: RowEdit,
        rule: AnchorRule,
    ) -> Vec<RowId> {
        if let Some(what) = self.refuses(revision, &edit) {
            if revision > self.revision {
                self.move_waiting(&edit);
            }
            bug(self, id, what);
            self.out_of_step = true;
            return Vec::new();
        }
        self.out_of_step = false;
        let mut waiting = std::mem::take(&mut self.waiting);
        let at_start = self.offset <= 0.0;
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
        self.pending_scroll = self
            .pending_scroll
            .and_then(|(i, align)| self.follow(&edit, i).map(|i| (i, align)));
        let follow = |c: ClickedRow| ClickedRow {
            index: c.index.and_then(|i| self.follow(&edit, i)),
            ..c
        };
        let kept: VecDeque<_> = (self.kept_clicks.iter())
            .map(|click| KeptClick {
                row: follow(click.row),
                ..*click
            })
            .collect();
        self.clicked = self.clicked.map(follow);
        self.kept_clicks = kept;
        self.hovered = None;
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
        let mut ended = Vec::new();
        match &edit {
            RowEdit::Splice {
                at,
                removed,
                inserted,
            } => {
                let (at, removed, inserted) = (*at, *removed, *inserted);
                // An emptied table has no row to keep in its place.
                if removed == self.count && inserted == 0 {
                    self.anchor = None;
                }
                self.anchor = self.anchor.map(|(a, d)| {
                    if a < at {
                        (a, d)
                    } else if a >= at + removed {
                        (a - removed + inserted, d)
                    } else if at + removed < self.count {
                        (at + inserted, self.top_of(at + removed) - self.offset)
                    } else if at > 0 {
                        (at - 1, self.top_of(at - 1) - self.offset)
                    } else {
                        (0, 0.0)
                    }
                });
                let shift = move |i: u32| -> Option<u32> {
                    if i < at {
                        Some(i)
                    } else if i < at + removed {
                        None
                    } else {
                        Some(i - removed + inserted)
                    }
                };
                let rows = std::mem::take(&mut self.rows);
                for (_, mut r) in rows {
                    match shift(r.index) {
                        Some(i) => {
                            r.index = i;
                            self.rows.insert(i, r);
                        }
                        None => ended.push(r.id),
                    }
                }
                self.heights.known.splice(at, removed, inserted);
                self.count = self.count - removed + inserted;
                self.shift_selection(&edit);
            }
            RowEdit::Move { from, count, to } => {
                let edit_copy = edit.clone();
                let moved = move |i: u32| match map_index(&edit_copy, i) {
                    Mapped::Index(i) => i,
                    _ => i,
                };
                self.anchor = self.anchor.map(|(a, d)| (moved(a), d));
                self.rows = std::mem::take(&mut self.rows)
                    .into_values()
                    .map(|mut r| {
                        r.index = moved(r.index);
                        (r.index, r)
                    })
                    .collect();
                self.heights.known.move_rows(*from, *count, *to);
                self.shift_selection(&edit);
            }
            RowEdit::Reset { count, held } => {
                let count = *count;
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
                let old_heights: Vec<(u32, f32)> = old_rows
                    .keys()
                    .map(|i| (*i, self.heights.get(*i)))
                    .collect();
                self.heights.known.clear();
                for mut r in old_rows.into_values() {
                    match new_index(r.id) {
                        Some(n) => {
                            if let Some((_, h)) = old_heights.iter().find(|(i, _)| *i == r.index) {
                                self.heights.set(n, *h);
                            }
                            r.index = n;
                            self.rows.insert(n, r);
                        }
                        None => ended.push(r.id),
                    }
                }
                // As the core put them last.
                for (row, mut r) in std::mem::take(&mut waiting) {
                    if let Some(n) = new_index(row) {
                        r.index = n;
                        self.heights.set(n, r.height);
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
        self.reindex();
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
        // The edit it had missed, after all.
        if !waiting.is_empty() {
            self.put(id, waiting.into_values().collect());
        }
        ended
    }

    /// The core made this edit, refused here: the rows waiting go with it.
    fn move_waiting(&mut self, edit: &RowEdit) {
        self.waiting.retain(|id, row| {
            let index = match edit {
                RowEdit::Reset { held, .. } => held.iter().find(|(r, _)| r == id).map(|h| h.1),
                // Unchecked, as it was refused: it may be out of all range.
                RowEdit::Splice { inserted: n, .. } | RowEdit::Move { to: n, .. }
                    if n.checked_add(row.index).is_none() =>
                {
                    None
                }
                RowEdit::Move { count, to, .. }
                    if count.checked_add((*to).max(row.index)).is_none() =>
                {
                    None
                }
                _ => match map_index(edit, row.index) {
                    Mapped::Index(i) => Some(i),
                    _ => None,
                },
            };
            index.inspect(|i| row.index = *i).is_some()
        });
    }

    fn go_to_start(&mut self) {
        self.offset = 0.0;
        self.pending_scroll = None;
        self.anchor_from_offset();
    }

    fn shift_selection(&mut self, edit: &RowEdit) {
        self.selection = map_ranges(edit, &self.selection).unwrap_or_default();
        let map = |i: Option<u32>| {
            i.and_then(|i| match map_index(edit, i) {
                Mapped::Index(i) => Some(i),
                _ => None,
            })
        };
        self.lead = map(self.lead);
        self.selection_anchor = map(self.selection_anchor);
    }

    /// Why a `PutRows` cannot be applied, if it cannot. Costs by its rows.
    fn refuses_put(&self, rows: &[TableRow]) -> Option<String> {
        let Some(model) = &self.model else {
            return Some("PutRows before TableModel".into());
        };
        let columns = model.columns.len();
        let (mut ids, mut places) = (BTreeSet::new(), BTreeSet::new());
        for row in rows {
            let (at, cells) = (row.index, row.cells.len());
            if at >= self.count && !self.out_of_step {
                return Some(format!("PutRows row {at} of {}", self.count));
            }
            if cells != columns {
                return Some(format!("row {at} has {cells} cells for {columns} columns"));
            }
            if !ids.insert(row.id) {
                return Some(format!("PutRows names {:?} twice", row.id));
            }
            if !places.insert(at) {
                return Some(format!("PutRows has two rows at {at}"));
            }
        }
        if self.out_of_step {
            return None;
        }
        // A row held elsewhere, unless another takes that place now.
        rows.iter().find_map(|row| {
            let other = self.index_of(row.id).filter(|i| *i != row.index)?;
            (!places.contains(&other))
                .then(|| format!("{:?} put at {} while held at {other}", row.id, row.index))
        })
    }

    /// One `PutRows`, whole or not at all. Out of step it waits for the
    /// `Reset`.
    pub fn put(&mut self, id: WidgetId, rows: Vec<TableRow>) {
        if let Some(what) = self.refuses_put(&rows) {
            return bug(self, id, what);
        }
        self.puts += 1;
        self.put_rows += rows.len() as u64;
        if self.out_of_step {
            let places: BTreeSet<u32> = rows.iter().map(|r| r.index).collect();
            self.waiting.retain(|_, r| !places.contains(&r.index));
            self.waiting.extend(rows.into_iter().map(|r| (r.id, r)));
            return;
        }
        self.ensure_anchor();
        for row in rows {
            self.heights.set(row.index, row.height);
            self.rows.insert(row.index, row);
        }
        self.reindex();
        self.restore_anchor();
        self.dirty = true;
    }

    pub fn release(&mut self, rows: &[RowId]) {
        self.releases += 1;
        self.released_rows += rows.len() as u64;
        for id in rows {
            self.waiting.remove(id);
            if let Some(index) = self.ids.remove(id) {
                self.rows.remove(&index);
            }
        }
        self.dirty = true;
    }

    pub fn forget_heights(&mut self) {
        let estimate = self.estimate();
        self.waiting.values_mut().for_each(|r| r.height = estimate);
        self.ensure_anchor();
        self.heights.known.clear();
        self.restore_anchor();
        self.dirty = true;
    }

    pub fn select(&mut self, id: WidgetId, ranges: Vec<RowRange>, lead: Option<u32>) {
        for r in &ranges {
            if r.end().is_none_or(|end| end > self.count) {
                return bug(self, id, format!("SelectRows {r:?} of {} rows", self.count));
            }
        }
        if lead.is_some_and(|l| l >= self.count) {
            return bug(
                self,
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

    pub fn scroll_to_row(&mut self, id: WidgetId, index: u32, align: RowAlign) {
        if index >= self.count {
            return bug(
                self,
                id,
                format!("ScrollToRow {index} of {} rows", self.count),
            );
        }
        self.offset = self.offset_for(index, align);
        self.anchor_from_offset();
        self.pending_scroll = Some((index, align));
        self.dirty = true;
    }

    pub fn set_located(&mut self, request: u64, revision: u64, row: Option<RowRef>) {
        self.located.insert(request, (revision, row));
        // Answers nobody reads again stay bounded.
        while self.located.len() > 256 {
            let first = *self.located.keys().next().expect("not empty");
            self.located.remove(&first);
        }
    }

    /// The user scrolled: the topmost row in view is the anchor. Returns
    /// whether the offset moved.
    pub fn scroll_to_offset(&mut self, offset: f64) -> bool {
        let before = self.offset;
        self.offset = offset.clamp(0.0, self.max_offset());
        self.anchor_from_offset();
        self.pending_scroll = None;
        self.dirty = true;
        self.offset != before
    }

    /// Scroll the columns sideways. Returns whether they moved.
    pub fn scroll_sideways_to(&mut self, x: f64) -> bool {
        let before = self.sideways;
        self.sideways = x.clamp(0.0, self.max_sideways());
        self.dirty |= self.sideways != before;
        self.sideways != before
    }

    pub fn set_viewport(&mut self, width: f64, height: f64) {
        if (height - self.viewport).abs() > f64::EPSILON {
            self.ensure_anchor();
            self.viewport = height;
            self.restore_anchor();
            self.dirty = true;
        }
        if (width - self.viewport_width).abs() > f64::EPSILON {
            self.viewport_width = width;
            self.sideways = self.sideways.clamp(0.0, self.max_sideways());
            self.dirty = true;
        }
    }

    /// An accessibility client or a scroll needs row `index`.
    pub fn want(&mut self, index: u32) {
        if !self.wanted.contains(&index) {
            self.wanted.push_back(index);
        }
    }

    pub fn locate(&mut self, request: u64, query: RowQuery) {
        self.locates.push_back((request, query));
    }

    // ---- input -----------------------------------------------------------

    /// Before a click dispatches anything (the focus first): remember the
    /// row it is of.
    pub fn set_clicked(&mut self, index: u32) {
        if index < self.count {
            self.clicked = Some(ClickedRow {
                index: Some(index),
                id: self.row(index).map(|r| r.id),
            });
        }
    }

    /// The `count`th press of a series is on the row at `index`: remember
    /// it ([`Self::set_clicked`]), and return which press of a series on
    /// this row it is. One on no row (`None`) forgets the row pressed
    /// before.
    ///
    /// A platform counts by place and time, but a double click is two
    /// clicks of one row. So this is 0 if the press before was not on this
    /// row: it was on blank space, or its handlers moved its row away or
    /// removed it.
    pub fn click_of(&mut self, index: impl Into<Option<u32>>, count: u32) -> u32 {
        let (index, before) = (index.into(), self.clicked_now());
        self.clicked = None;
        let Some(index) = index else { return 0 };
        self.set_clicked(index);
        click::count_on_row(before == Some(index), count)
    }

    pub fn forget_clicked(&mut self) {
        self.clicked = None;
    }

    /// Where the row clicked last is now; `None` if it is gone.
    pub fn clicked_now(&self) -> Option<u32> {
        self.clicked_row()
    }

    /// Whether a release on `row` (`None`: on none) ends a click of the row
    /// pressed: it is on that row, which is still there. A release on
    /// another row is no click; back on the row pressed it is one, as with
    /// a button.
    pub fn released_on(&self, row: Option<u32>) -> bool {
        click::ends_click(self.clicked_now(), row)
    }

    /// Whether the `count`th click with `modifiers` activates.
    pub fn click_activates(&self, modifiers: Modifiers, count: u32) -> bool {
        let on = self.model.as_ref().map(|m| m.activation);
        on.is_some_and(|on| click::activates(on, modifiers, count))
    }

    /// The row clicked last got its click, the `count`th, with `modifiers`, in a
    /// backend that decides it when its turn among the events comes. Until then
    /// there may be more clicks, so each is kept with its own row, under a number.
    pub fn keep_click(&mut self, modifiers: Modifiers, count: u32) -> Option<u32> {
        let row = self.clicked?;
        self.last_kept = self.last_kept.wrapping_add(1);
        self.kept_clicks.push_back(KeptClick {
            number: self.last_kept,
            row,
            modifiers,
            activates: self.click_activates(modifiers, count),
        });
        Some(self.last_kept)
    }

    /// The turn of the click that was kept as `number`. One that was kept before it
    /// had its turn, or will have none: it is forgotten.
    pub fn kept_click(&mut self, number: u32) -> Option<DueClick> {
        let at = (self.kept_clicks.iter()).position(|click| click.number == number)?;
        self.kept_clicks.drain(..at);
        let click = *self.kept_clicks.front()?;
        Some(DueClick {
            row: self.row_of(click.row),
            modifiers: click.modifiers,
            activates: click.activates,
        })
    }

    /// The same for the last time.
    pub fn take_click(&mut self, number: u32) -> Option<DueClick> {
        let click = self.kept_click(number)?;
        self.kept_clicks.pop_front();
        Some(click)
    }

    /// The native selection changed (a click or a drag, which the
    /// platform's control handles): kept here, and reported (`WAVE6.md`
    /// §2.1). `extends` says whether it was extended from the anchor, by a
    /// click with Shift down: then the anchor stays, else it is `lead`.
    /// The caller knows, from the press; the ranges do not tell.
    /// Only a multiple selection extends. In a table that does not select,
    /// the clicked row is the lead of empty ranges.
    pub fn native_selection(
        &mut self,
        id: WidgetId,
        ranges: Vec<RowRange>,
        lead: Option<u32>,
        extends: bool,
    ) -> Event {
        let ranges = if self.selects() == TableSelection::None {
            Vec::new()
        } else {
            normalize(ranges)
        };
        self.selection = ranges.clone();
        if let Some(lead) = lead {
            let extended = extends
                && self.selects() == TableSelection::Multiple
                && self.selection_anchor.is_some();
            if !extended {
                self.selection_anchor = Some(lead);
            }
        }
        self.lead = lead;
        self.dirty = true;
        Event::RowSelectionChanged {
            id,
            revision: self.revision,
            ranges,
            lead: lead.map(|i| RowRef::new(i, self.row(i).map(|r| r.id))),
        }
    }

    /// A click of row `index` with `modifiers`: the native selection, kept
    /// here and reported (`WAVE6.md` §2.1). Shift extends from the
    /// selection anchor, the primary modifier adds or removes the
    /// row, both only in a multiple selection.
    pub fn click_selection(&mut self, id: WidgetId, index: u32, modifiers: Modifiers) -> Event {
        let multiple = self.selects() == TableSelection::Multiple;
        let from = self.selection_anchor.or(self.lead);
        let extend = modifiers.contains(Modifiers::SHIFT) && from.is_some();
        let toggle = modifiers.contains(self.policy.primary);
        let ranges = if !multiple || !(extend || toggle) {
            let selects = self.selects() != TableSelection::None;
            self.selection_anchor = Some(index);
            if selects {
                RowRange::new(index, 1).into_iter().collect()
            } else {
                Vec::new()
            }
        } else if extend {
            let from = from.unwrap_or(index);
            let (first, last) = (from.min(index), from.max(index));
            RowRange::new(first, last - first + 1).into_iter().collect()
        } else {
            self.selection_anchor = Some(index);
            if self.is_selected(index) {
                let mut kept = Vec::new();
                for r in &self.selection {
                    if !r.contains(index) {
                        kept.push(*r);
                        continue;
                    }
                    kept.extend(RowRange::new(r.first, index - r.first));
                    kept.extend(RowRange::new(index + 1, r.first + r.count - index - 1));
                }
                normalize(kept)
            } else {
                let mut all = self.selection.clone();
                all.extend(RowRange::new(index, 1));
                normalize(all)
            }
        };
        self.selection = ranges.clone();
        self.lead = Some(index);
        self.dirty = true;
        Event::RowSelectionChanged {
            id,
            revision: self.revision,
            ranges,
            lead: Some(RowRef::new(index, self.row(index).map(|r| r.id))),
        }
    }

    /// The targets plain Return activates now, if the table claims it.
    pub fn return_targets(&self) -> Option<ActivationTargets> {
        if !self.activates {
            return None;
        }
        let row = |i: u32| ActivationTargets::Row(RowRef::new(i, self.row(i).map(|r| r.id)));
        match (self.selection.as_slice(), self.lead) {
            ([one], _) if one.count == 1 => Some(row(one.first)),
            ([], Some(lead)) if self.selects() == TableSelection::None => Some(row(lead)),
            ([], _) => None,
            (ranges, _) => Some(ActivationTargets::Ranges(ranges.to_vec())),
        }
    }

    /// A key pressed while the table has the focus (`WAVE6.md` §3.5), at
    /// `now_ms` on the platform's clock, with `line` points for one step
    /// sideways.
    pub fn key(
        &mut self,
        id: WidgetId,
        key: Key,
        modifiers: Modifiers,
        now_ms: u64,
        line: f64,
    ) -> KeyOutcome {
        let multiple = self.selects() == TableSelection::Multiple;
        let extend = modifiers == Modifiers::SHIFT;
        let typing =
            !self.typed.0.is_empty() && now_ms.saturating_sub(self.typed.1) < TYPE_SELECT_PAUSE_MS;
        let step = match key {
            Key::Enter if modifiers.is_empty() => {
                return match self.return_targets() {
                    Some(targets) => KeyOutcome::Send(Event::RowsActivated {
                        id,
                        revision: self.revision,
                        targets,
                    }),
                    None => KeyOutcome::Pass,
                };
            }
            Key::Character('a' | 'A') if multiple && modifiers == self.policy.primary => {
                return KeyOutcome::Send(Event::RowSelectIntent {
                    id,
                    intent: SelectIntent::All,
                });
            }
            Key::Space
                if multiple && self.policy.control_space && modifiers == Modifiers::CONTROL =>
            {
                return KeyOutcome::Send(Event::RowSelectIntent {
                    id,
                    intent: SelectIntent::ToggleLead,
                });
            }
            // Space is taken only while a typed prefix is pending, as part
            // of it.
            Key::Space if modifiers.is_empty() && typing => {
                return self.typed_char(id, ' ', now_ms);
            }
            Key::Character(c) if (modifiers.is_empty() || extend) && !c.is_control() => {
                return self.typed_char(id, c, now_ms);
            }
            Key::ArrowLeft | Key::ArrowRight if modifiers.is_empty() => {
                if self.max_sideways() <= 0.0 {
                    return KeyOutcome::Pass;
                }
                let by = if key == Key::ArrowLeft { -line } else { line };
                return KeyOutcome::ScrollSideways(by);
            }
            _ if !(modifiers.is_empty() || extend) => return KeyOutcome::Pass,
            Key::ArrowUp => RowStep::Up,
            Key::ArrowDown => RowStep::Down,
            Key::PageUp => RowStep::PageUp(self.page()),
            Key::PageDown => RowStep::PageDown(self.page()),
            Key::Home => RowStep::Home,
            Key::End => RowStep::End,
            _ => return KeyOutcome::Pass,
        };
        KeyOutcome::Send(Event::RowSelectIntent {
            id,
            intent: SelectIntent::Move { step, extend },
        })
    }

    fn typed_char(&mut self, id: WidgetId, c: char, now_ms: u64) -> KeyOutcome {
        if now_ms.saturating_sub(self.typed.1) >= TYPE_SELECT_PAUSE_MS {
            self.typed.0.clear();
        }
        self.typed.0.push(c);
        self.typed.1 = now_ms;
        KeyOutcome::Send(Event::TableTypeSelect {
            id,
            text: self.typed.0.clone(),
        })
    }

    // ---- the row step --------------------------------------------------

    /// The next request of this round, if any: a pending `LocateRow`, then
    /// a `RowWanted`, then `RowsVisible` if the range or the revision
    /// differs from the last one sent.
    pub fn next_request(&mut self, id: WidgetId, sent_visible: &mut bool) -> Option<Event> {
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

    pub fn begin_round(&mut self) {
        self.refresh();
        self.wanted.extend(std::mem::take(&mut self.retry));
    }

    pub fn end_step(&mut self) {
        self.refresh();
        if self.anchor_for_one_edit {
            self.anchor_from_offset();
        }
    }

    pub fn refresh(&mut self) {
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

    pub fn has_pending(&self) -> bool {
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

#[cfg(test)]
mod tests;
