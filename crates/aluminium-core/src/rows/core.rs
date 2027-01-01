//! The rows core of one list or table (`WAVE6.md` §2.1 and §3): a state
//! machine that turns the app's edits and the backend's requests into the
//! table's mutations.
//!
//! It knows the keys ([`RowKeys`]), the revision ([`EditLog`]), what the
//! backend holds, the heights it was given, the rows that are pinned, the
//! selection ([`SelectionModel`]) and, for rows nobody has built, whether
//! each is enabled ([`RowSource::info`]). It never runs app code itself
//! but through its [`RowSource`], and it never borrows the UI: the
//! component that owns it applies its [`Out`]put in order and runs the
//! app's callbacks once the core is released.

use super::heights::MeasuredHeights;
use super::keys::RowKeys;
use super::selection::{ActivationOutcome, EditLog, SelectionModel, SelectionOutcome};
use super::{map_index, normalize, Mapped};
use crate::protocol::*;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::hash::Hash;

/// How many rows asked for only by `RowWanted` stay built: the 33rd
/// releases the oldest (`WAVE6.md` §3.6).
pub const WANTED_KEPT: usize = 32;

/// Rows kept built beyond the viewport, on each side.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum Overscan {
    /// Half a viewport on each side, at least 4 rows.
    #[default]
    Automatic,
    /// This many rows on each side.
    Rows(u32),
}

impl Overscan {
    /// The rows kept on each side of `visible` rows in view.
    pub fn rows(self, visible: u32) -> u32 {
        match self {
            Overscan::Automatic => (visible / 2).max(4),
            Overscan::Rows(n) => n,
        }
    }
}

/// What one row is, as its source builds it.
#[derive(Clone, PartialEq, Debug)]
pub struct RowContent {
    pub cells: Vec<TableCell>,
    pub height: f32,
    pub enabled: bool,
    pub label: String,
    pub help: String,
    pub identifier: String,
}

/// What the rows core knows of a row nobody has built (`RowInfo`).
#[derive(Clone, PartialEq, Debug)]
pub struct Info {
    pub enabled: bool,
    pub search: String,
}

/// Where the rows come from: the component's items and closures.
pub trait RowSource {
    /// Build row `index`, whose id is `id` (its whole content, its exact
    /// height). A row built again replaces what was built for `id`.
    fn build(&self, index: u32, id: RowId) -> RowContent;
    /// Whether row `index` is enabled, and its search text, cheaply if the
    /// app gave `row_info`.
    fn info(&self, index: u32) -> Info;
    /// The test identifier of row `index`.
    fn identifier(&self, index: u32) -> String;
}

/// One step of the core's output, applied in order.
#[derive(Clone, PartialEq, Debug)]
pub enum Out {
    Mutation(Mutation),
    /// Build the hosted content of `cell`, which is in row `index`: after
    /// the row's `PutRows`, which comes before.
    Mount {
        cell: CellKey,
        index: u32,
    },
    /// Build the hosted content of `cell`, which is in row `index`, again and
    /// match it with what the cell shows: what is still there keeps its
    /// widgets. After the row's `PutRows`, as for a mount.
    Refresh {
        cell: CellKey,
        index: u32,
    },
    /// End the hosted content of `cell`: before the release or edit that
    /// ends its row, which comes after.
    Unmount(CellKey),
    /// These rows are no longer built (released or removed): what their
    /// building made (a reactive scope) can go.
    Released(Vec<RowId>),
}

/// What an event asks the component to do once the core is released.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Effects {
    /// The selection changed: write the app's signal.
    pub selection_changed: bool,
    /// Activate these rows, in list order.
    pub activate: Vec<u32>,
    /// The user asked for this column's sort.
    pub sort: Option<ColumnId>,
    /// The user resized or moved a column.
    pub columns_changed: bool,
    /// A context menu was asked for: what it acts on.
    pub menu: Option<MenuTarget>,
}

/// What a context menu acts on (`docs/COMPONENTS.md`, List, "Context
/// menu").
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuTarget {
    /// No menu: a disabled row, or one that is gone.
    None,
    /// The selection (perhaps just made of the row, or empty).
    Selection,
    /// This row alone, outside the selection, which is left as it is.
    Row(u32),
}

/// Why a row stays built whatever is in view.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum Pin {
    /// The platform said so (`RowHeld`).
    Platform,
    /// A hosted widget has the focus.
    Focus,
    /// A hosted widget has marked text.
    Marked,
    /// A hosted widget holds the pointer.
    Pointer,
    /// A popover is anchored in the row.
    Popover,
}

/// What a row whose height follows its hosted views needs.
struct Grown {
    /// The height its text needs.
    own: f32,
    /// The height each hosted view does.
    cells: Vec<(ColumnId, f32)>,
}

impl Grown {
    fn height(&self) -> f32 {
        self.cells.iter().fold(self.own, |h, (_, c)| h.max(*c))
    }
}

/// The rows core of one table.
pub struct RowsCore<K> {
    table: Option<WidgetId>,
    keys: RowKeys<K>,
    log: EditLog,
    /// Every row the backend holds: id to index.
    held: BTreeMap<RowId, u32>,
    /// The content last put, by row.
    sent: HashMap<RowId, TableRow>,
    /// Heights measured, kept after release: the exceptions to the
    /// estimate. By position, and moved with every edit of the keys.
    heights: MeasuredHeights,
    /// Some of `heights` is of a released row whose views made it taller:
    /// it holds at the widths the columns had then.
    heights_by_width: bool,
    /// An edit since the last [`RowsCore::prune_grown`] removed rows.
    removed_rows: bool,
    pins: HashMap<RowId, Vec<Pin>>,
    /// Pinned rows whose hosted cells an items change would have built
    /// again: built when the last pin goes, if still held.
    stale: HashSet<RowId>,
    /// Stale rows whose last pin went: built again at [`RowsCore::settle`],
    /// once the change that unpinned them has settled (focus moving to a
    /// control of the same row pins it again first).
    settling: Vec<RowId>,
    /// The rows in view the backend last reported (at the current
    /// revision, shifted by edits since).
    visible: Option<RowRange>,
    /// Rows built because an accessibility client or a scroll asked:
    /// newest last.
    wanted: VecDeque<RowId>,
    overscan: Overscan,
    /// Build every row and release none (`BuildRows::All` on a table).
    build_all: bool,
    /// A context click on a row outside the selection selects it (a
    /// sidebar's source list acts on it and leaves the selection).
    menu_selects: bool,
    selection: SelectionModel,
    /// Enabled bits of rows asked about: 0 unknown, 1 enabled, 2 disabled.
    enabled: Vec<u8>,
    /// The hosts of each held row's cells, and the next mount number.
    hosts: HashMap<RowId, Vec<CellKey>>,
    next_mount: u32,
    /// The model's columns, in order: cell `i` of a row is in column
    /// `columns[i]`.
    columns: Vec<ColumnId>,
    /// The rows whose height follows their hosted views, kept while the row
    /// is built.
    grown: HashMap<RowId, Grown>,
    /// Widgets hosted in rows, to the row: what pins their row.
    hosted_widgets: HashMap<WidgetId, RowId>,
    /// The hosted widget each such pin is for, as last set.
    holders: HashMap<(RowId, Pin), WidgetId>,
    /// Whether Return would activate a row now (`TableActivates`), as
    /// last sent.
    activates: bool,
    /// Whether the app has an activation handler.
    can_activate: bool,
    /// Counts for the gating tests.
    pub stats: Stats,
}

/// What the core did, for the gating counts of `WAVE6.md` §3.8.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Stats {
    /// Rows built (`RowSource::build` calls).
    pub built: u64,
    /// `RowSource::info` calls.
    pub infos: u64,
    pub put_rows: u64,
    pub release_rows: u64,
}

fn range(first: u32, count: u32) -> RowRange {
    RowRange::new(first, count).expect("a range within u32")
}

impl<K: Eq + Hash + Clone> RowsCore<K> {
    pub fn new(selection: TableSelection, overscan: Overscan, build_all: bool) -> Self {
        Self {
            table: None,
            keys: RowKeys::new(),
            log: EditLog::new(),
            held: BTreeMap::new(),
            sent: HashMap::new(),
            heights: MeasuredHeights::default(),
            heights_by_width: false,
            removed_rows: false,
            pins: HashMap::new(),
            stale: HashSet::new(),
            settling: Vec::new(),
            visible: None,
            wanted: VecDeque::new(),
            overscan,
            build_all,
            menu_selects: true,
            selection: SelectionModel::new(selection),
            enabled: Vec::new(),
            hosts: HashMap::new(),
            next_mount: 0,
            columns: vec![ColumnId(1)],
            grown: HashMap::new(),
            hosted_widgets: HashMap::new(),
            holders: HashMap::new(),
            activates: false,
            can_activate: false,
            stats: Stats::default(),
        }
    }

    // ---- reading -------------------------------------------------------

    pub fn table(&self) -> Option<WidgetId> {
        self.table
    }

    pub fn len(&self) -> u32 {
        self.keys.len() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn revision(&self) -> u64 {
        self.log.revision()
    }

    pub fn keys(&self) -> &RowKeys<K> {
        &self.keys
    }

    pub fn selection(&self) -> &SelectionModel {
        &self.selection
    }

    pub fn visible(&self) -> Option<RowRange> {
        self.visible
    }

    /// The rows the backend holds, in index order.
    pub fn held(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.held.values().copied().collect();
        v.sort_unstable();
        v
    }

    pub fn is_held(&self, id: RowId) -> bool {
        self.held.contains_key(&id)
    }

    pub fn pinned(&self, id: RowId) -> bool {
        self.pins.get(&id).is_some_and(|p| !p.is_empty())
    }

    /// Where `id` is now.
    pub fn index_of_id(&self, id: RowId) -> Option<u32> {
        self.held
            .get(&id)
            .copied()
            .or_else(|| self.keys.position(id))
    }

    /// Whether row `index` is enabled, asking the source only once.
    pub fn is_enabled(&mut self, index: u32, source: &dyn RowSource) -> bool {
        let i = index as usize;
        if self.enabled.len() < self.keys.len() {
            self.enabled.resize(self.keys.len(), 0);
        }
        match self.enabled.get(i).copied() {
            Some(1) => true,
            Some(2) => false,
            Some(_) => {
                self.stats.infos += 1;
                let on = source.info(index).enabled;
                self.enabled[i] = if on { 1 } else { 2 };
                on
            }
            None => false,
        }
    }

    /// Forget what is known of every row's enabled state (the items ran
    /// again, a signal the info read changed).
    pub fn forget_info(&mut self) {
        self.enabled.iter_mut().for_each(|b| *b = 0);
    }

    /// Forget what is known of row `index` (a store changed it).
    pub fn forget_info_of(&mut self, index: u32) {
        if let Some(b) = self.enabled.get_mut(index as usize) {
            *b = 0;
        }
    }

    pub fn set_menu_selects(&mut self, selects: bool) {
        self.menu_selects = selects;
    }

    pub fn set_can_activate(&mut self, can: bool) {
        self.can_activate = can;
    }

    pub fn set_overscan(&mut self, overscan: Overscan) {
        self.overscan = overscan;
    }

    // ---- mounting --------------------------------------------------------

    /// The table is mounted as `table` with the keys `keys`: the first
    /// edit and, for `BuildRows::All`, every row.
    pub fn mount(
        &mut self,
        table: WidgetId,
        keys: Vec<K>,
        taken_over: bool,
        source: &dyn RowSource,
        out: &mut Vec<Out>,
    ) {
        self.table = Some(table);
        if taken_over {
            // The backend holds the previous core's rows: every row is new,
            // with an id the previous core never gave.
            self.keys = RowKeys::continuing(self.keys.last_id());
            let edit = self.keys.reset(keys, &|_| false);
            self.held.clear();
            self.sent.clear();
            self.record(edit, AnchorRule::KeepOffset, out);
            self.push_selection(out);
        } else if !keys.is_empty() {
            let edits = self.keys.diff(keys, &|_| false);
            for edit in edits {
                self.record(edit, AnchorRule::KeepTop, out);
            }
        }
        if self.build_all {
            let all: Vec<u32> = (0..self.len()).collect();
            self.put(&all, source, out);
        }
        self.prune_grown();
        self.sync_activates(source, out);
    }

    /// The table was remounted on a widget that a previous core drove:
    /// carry on from its revision, with every row new to the backend.
    pub fn take_over(&mut self, carried: Carried) {
        self.log.continue_from(carried.revision);
        self.keys = RowKeys::continuing(carried.last_id.max(self.keys.last_id()));
    }

    /// The table is to be mounted again, on a new widget (it was in no
    /// window for a while), which has none of what this core sent: it starts
    /// again from its keys. Those of the rows as they are now.
    pub fn start_over(&mut self) -> Vec<K> {
        let fresh = Self {
            keys: RowKeys::continuing(self.keys.last_id()),
            next_mount: self.next_mount,
            columns: std::mem::take(&mut self.columns),
            menu_selects: self.menu_selects,
            can_activate: self.can_activate,
            stats: self.stats,
            ..Self::new(self.selection.mode(), self.overscan, self.build_all)
        };
        std::mem::replace(self, fresh).keys.keys().to_vec()
    }

    /// What a core that takes the widget over carries on from.
    pub fn carried(&self) -> Carried {
        Carried {
            revision: self.revision(),
            last_id: self.keys.last_id(),
        }
    }

    fn id(&self) -> WidgetId {
        self.table.expect("the rows core of a mounted table")
    }

    // ---- edits -------------------------------------------------------------

    /// Record one edit made to the keys and tell the backend.
    fn record(&mut self, edit: RowEdit, anchor: AnchorRule, out: &mut Vec<Out>) {
        self.shift_heights(&edit);
        let Some(id) = self.table else {
            let _ = self.log.record(edit);
            return;
        };
        self.shift(&edit);
        let revision = self.log.record(edit.clone());
        out.push(Out::Mutation(Mutation::EditRows {
            id,
            revision,
            edit,
            anchor,
        }));
    }

    /// The heights measured go where `edit` took their rows, or with them.
    fn shift_heights(&mut self, edit: &RowEdit) {
        match *edit {
            RowEdit::Splice {
                at,
                removed,
                inserted,
            } => self.heights.splice(at, removed, inserted),
            RowEdit::Move { from, count, to } => self.heights.move_rows(from, count, to),
            RowEdit::Reset { .. } => {
                let ids = self.keys.take_before_reset();
                let mut kept: Vec<(u32, f32)> = self
                    .heights
                    .iter()
                    .filter_map(|(i, h)| Some((self.keys.position(*ids.get(i as usize)?)?, h)))
                    .collect();
                kept.sort_unstable_by_key(|(i, _)| *i);
                self.heights = kept.into_iter().collect();
            }
        }
    }

    /// Shift what the core keeps by position across `edit`. Before it is
    /// recorded; `self.keys` is already the new order.
    fn shift(&mut self, edit: &RowEdit) {
        if matches!(
            edit,
            RowEdit::Reset { .. } | RowEdit::Splice { removed: 1.., .. }
        ) {
            self.removed_rows = true;
        }
        match edit {
            RowEdit::Reset { held, .. } => {
                let kept: HashMap<RowId, u32> = held.iter().copied().collect();
                self.held.retain(|id, _| kept.contains_key(id));
                for (id, index) in self.held.iter_mut() {
                    *index = kept[id];
                }
                self.enabled = vec![0; self.keys.len()];
                self.visible = self.visible.and_then(|v| {
                    let count = (self.keys.len() as u32)
                        .saturating_sub(v.first)
                        .min(v.count);
                    RowRange::new(v.first, count).filter(|r| r.count > 0)
                });
            }
            _ => {
                let mut removed = Vec::new();
                for (id, index) in self.held.iter_mut() {
                    match map_index(edit, *index) {
                        Mapped::Index(i) => *index = i,
                        _ => removed.push(*id),
                    }
                }
                for id in removed {
                    self.held.remove(&id);
                    self.sent.remove(&id);
                }
                match *edit {
                    RowEdit::Splice {
                        at,
                        removed,
                        inserted,
                    } => {
                        let (a, r) = (at as usize, removed as usize);
                        let end = (a + r).min(self.enabled.len());
                        if a <= self.enabled.len() {
                            self.enabled
                                .splice(a..end, std::iter::repeat_n(0, inserted as usize));
                        }
                    }
                    RowEdit::Move { from, count, to } => {
                        let (f, c) = (from as usize, count as usize);
                        if f + c <= self.enabled.len() {
                            let moved: Vec<u8> = self.enabled.drain(f..f + c).collect();
                            let to = (to as usize).min(self.enabled.len());
                            self.enabled.splice(to..to, moved);
                        }
                    }
                    _ => {}
                }
                // Split by a move, the range in view is where most of it
                // went (the viewport stays with it); never one range
                // spanning the pieces, which would build all between.
                self.visible = self.visible.and_then(|v| {
                    let mapped = super::map_ranges(edit, &[v])?;
                    mapped
                        .iter()
                        .copied()
                        .reduce(|a, b| if b.count > a.count { b } else { a })
                });
            }
        }
        self.enabled.resize(self.keys.len(), 0);
    }

    /// The keys are now `new` (the items closure ran again): the diff's
    /// edits, the changed content of every built row, the holes of the
    /// range in view, and the selection.
    pub fn set_keys(
        &mut self,
        new: Vec<K>,
        anchor: impl Fn(&RowEdit) -> AnchorRule,
        source: &dyn RowSource,
        out: &mut Vec<Out>,
    ) -> bool {
        let selected = self.selected_ids();
        let original = (self.selection.ranges().to_vec(), self.selection.lead());
        let reset = self.diff_keys(new, &anchor, out);
        self.forget_info();
        let before = (self.selection.ranges().to_vec(), self.selection.lead());
        if reset {
            self.reselect(&selected.0, selected.1, source);
        }
        // A selected row the update disabled leaves the selection.
        let pruned = self.prune_disabled(source);
        // Every built row again: the ones whose content differs are sent.
        let built: Vec<u32> = self.held();
        self.refresh(&built, true, source, out);
        self.prune_grown();
        self.fill_visible(source, out);
        let now = (self.selection.ranges().to_vec(), self.selection.lead());
        if reset || pruned || before != now {
            self.push_selection(out);
        }
        self.sync_activates(source, out);
        reset || pruned || original != now
    }

    /// The keys part of [`RowsCore::set_keys`]: the diff's edits, recorded,
    /// and the selection moved with them (but across a `Reset`, which the
    /// caller answers by selecting the same ids again). Reads no row.
    /// Returns whether the diff was a `Reset`.
    fn diff_keys(
        &mut self,
        new: Vec<K>,
        anchor: &dyn Fn(&RowEdit) -> AnchorRule,
        out: &mut Vec<Out>,
    ) -> bool {
        let held: HashSet<RowId> = self.held.keys().copied().collect();
        // The held rows whose keys go. Only the middle the old and new keys
        // do not share can lose any: a set of its keys, not of every key.
        let gone: Vec<RowId> = {
            let old = self.keys.keys();
            let (n, m) = (old.len(), new.len());
            let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
            let suffix = old[prefix..]
                .iter()
                .rev()
                .zip(new[prefix..].iter().rev())
                .take_while(|(a, b)| a == b)
                .count();
            let (mid, new_mid) = (prefix..n - suffix, &new[prefix..m - suffix]);
            let candidates: Vec<(RowId, u32)> = self
                .held
                .iter()
                .filter(|(_, i)| mid.contains(&(**i as usize)))
                .map(|(id, i)| (*id, *i))
                .collect();
            if candidates.is_empty() {
                Vec::new()
            } else {
                let keep: HashSet<&K> = new_mid.iter().collect();
                candidates
                    .into_iter()
                    .filter(|(_, i)| self.keys.key(*i).is_none_or(|k| !keep.contains(k)))
                    .map(|(id, _)| id)
                    .collect()
            }
        };
        // What the removed rows host goes before the edit that ends them.
        self.end_rows(&gone, out);
        let edits = self
            .keys
            .diff(new, &|id| held.contains(&id) && !gone.contains(&id));
        let reset = edits.iter().any(|e| matches!(e, RowEdit::Reset { .. }));
        for edit in edits {
            let rule = anchor(&edit);
            match &edit {
                RowEdit::Reset { .. } => {}
                _ => self.selection.apply_edit(&edit),
            }
            self.record(edit, rule, out);
        }
        reset
    }

    /// Take the selected rows that are disabled now out of the selection.
    /// Returns whether any went.
    fn prune_disabled(&mut self, source: &dyn RowSource) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        let mut model = std::mem::take(&mut self.selection);
        let pruned = model.drop_disabled(&mut |i| self.is_enabled(i, source));
        self.selection = model;
        pruned
    }

    /// A batch of a store's edits (`RowStore`), in the order they were
    /// made. The keys of each edit are those it saw, so the batch replays
    /// edit by edit; no row is read until the last, and then against the
    /// final rows: the changed rows that are built, the rows now in view,
    /// the selection and `TableActivates`. `anchor` is the anchor rule of
    /// an edit; `reorder` that of the edits of every key read again
    /// (`StoreKeys::All`: a filter, or a new order).
    ///
    /// Returns whether the selection changed.
    pub fn store_edits(
        &mut self,
        edits: Vec<StoreKeys<K>>,
        anchor: impl Fn(&RowEdit) -> AnchorRule,
        reorder: impl Fn(&RowEdit) -> AnchorRule,
        source: &dyn RowSource,
        out: &mut Vec<Out>,
    ) -> bool {
        let before = (self.selection.ranges().to_vec(), self.selection.lead());
        // The selection's ids before the first reset, selected again after.
        let mut reselect: Option<(Vec<RowId>, Option<RowId>)> = None;
        let mut changed: Vec<RowId> = Vec::new();
        let mut rebuild_all = false;
        for edit in edits {
            match edit {
                StoreKeys::Splice { at, removed, keys } => {
                    // The rows that end: removed, and not inserted again.
                    let staying: HashSet<&K> = keys.iter().collect();
                    // The rows that stay: their value is the new one.
                    let survivors: Vec<RowId> = (at..at + removed)
                        .filter(|i| self.keys.key(*i).is_some_and(|k| staying.contains(k)))
                        .filter_map(|i| self.keys.id(i))
                        .collect();
                    let survives = !survivors.is_empty();
                    let gone: Vec<RowId> = (at..at + removed)
                        .filter(|i| self.keys.key(*i).is_none_or(|k| !staying.contains(k)))
                        .filter_map(|i| self.keys.id(i))
                        .filter(|id| self.held.contains_key(id))
                        .collect();
                    drop(staying);
                    self.end_rows(&gone, out);
                    let held: HashSet<RowId> = self.held.keys().copied().collect();
                    // Only a splice that keeps keys can be a reset.
                    let selected = if survives {
                        self.selected_ids()
                    } else {
                        Default::default()
                    };
                    let edits = self.keys.splice_keeping(at, removed, keys, &|id| {
                        held.contains(&id) && !gone.contains(&id)
                    });
                    for edit in edits {
                        if matches!(edit, RowEdit::Reset { .. }) {
                            if reselect.is_none() {
                                reselect = Some(selected.clone());
                            }
                        } else {
                            self.selection.apply_edit(&edit);
                        }
                        let anchor = anchor(&edit);
                        self.record(edit, anchor, out);
                    }
                    for id in survivors {
                        if let Some(index) = self.keys.position(id) {
                            self.forget_info_of(index);
                        }
                        changed.push(id);
                    }
                }
                StoreKeys::Move { from, count, to } => {
                    let edit = self.keys.move_rows(from, count, to);
                    self.selection.apply_edit(&edit);
                    let anchor = anchor(&edit);
                    self.record(edit, anchor, out);
                }
                StoreKeys::Changed(index) => {
                    self.forget_info_of(index);
                    if let Some(id) = self.keys.id(index) {
                        changed.push(id);
                    }
                }
                StoreKeys::All(keys) => {
                    let selected = self.selected_ids();
                    if self.diff_keys(keys, &reorder, out) && reselect.is_none() {
                        reselect = Some(selected);
                    }
                    self.forget_info();
                    rebuild_all = true;
                }
            }
        }
        let was_reset = reselect.is_some();
        if let Some((ids, lead)) = reselect {
            self.reselect(&ids, lead, source);
        }
        // A selected row the batch disabled leaves the selection.
        let disabled = rebuild_all
            || changed.iter().any(|id| {
                self.keys
                    .position(*id)
                    .is_some_and(|i| self.selection.contains(i) && !self.is_enabled(i, source))
            });
        if disabled {
            self.prune_disabled(source);
        }
        let rebuild: Vec<u32> = if rebuild_all {
            self.held()
        } else {
            changed
                .iter()
                .filter_map(|id| self.held.get(id).copied())
                .collect()
        };
        self.refresh(&rebuild, true, source, out);
        self.prune_grown();
        self.fill_visible(source, out);
        let now = (self.selection.ranges().to_vec(), self.selection.lead());
        let selection_changed = before != now;
        if selection_changed || was_reset {
            self.push_selection(out);
        }
        self.sync_activates(source, out);
        selection_changed
    }

    /// Something built rows `ids` read changed, or (`info`) something the
    /// row info of rows not built read: build those rows again, sending the
    /// ones that differ, and take rows that are disabled now out of the
    /// selection. Returns whether the selection changed.
    pub fn rows_changed(
        &mut self,
        ids: &[RowId],
        info: bool,
        source: &dyn RowSource,
        out: &mut Vec<Out>,
    ) -> bool {
        if info {
            self.forget_info();
        }
        let rows: Vec<u32> = ids
            .iter()
            .filter_map(|id| self.held.get(id).copied())
            .collect();
        self.refresh(&rows, true, source, out);
        let pruned = self.prune_disabled(source);
        if pruned {
            self.push_selection(out);
        }
        self.sync_activates(source, out);
        pruned
    }

    /// Rebuild `rows` (built rows) and send those whose content differs.
    /// Where their items changed (`items`), rows with hosted cells are sent
    /// too, and their cells built again: what a cell's builder captured is
    /// not in the row to compare. A cell stays, with the controls that are
    /// still in it. A pinned row's is left alone until it is not. A row
    /// named twice (two updates in one batch) is built once.
    fn refresh(&mut self, rows: &[u32], items: bool, source: &dyn RowSource, out: &mut Vec<Out>) {
        self.refresh_as(rows, items, false, source, out);
    }

    /// [`Self::refresh`], of rows that may be of something else now
    /// (`other`): then the cells do not stay.
    fn refresh_as(
        &mut self,
        rows: &[u32],
        items: bool,
        other: bool,
        source: &dyn RowSource,
        out: &mut Vec<Out>,
    ) {
        let mut put = Vec::new();
        let mut seen = HashSet::new();
        for &index in rows {
            let Some(id) = self.keys.id(index) else {
                continue;
            };
            if !seen.insert(id) {
                continue;
            }
            let row = self.make_row(index, id, source);
            let same = self.sent.get(&id).is_some_and(|sent| {
                let mut sent = sent.clone();
                sent.index = index;
                sent == row
            });
            let hosts = items && self.hosts.contains_key(&id);
            let rebuild = hosts && !self.pinned(id);
            if hosts && !rebuild {
                self.stale.insert(id);
            }
            if !same || rebuild {
                put.push(row);
            }
        }
        if !put.is_empty() {
            self.emit_put(put, other, out);
        }
    }

    fn make_row(&mut self, index: u32, id: RowId, source: &dyn RowSource) -> TableRow {
        self.stats.built += 1;
        let content = source.build(index, id);
        if let Some(b) = self.enabled.get_mut(index as usize) {
            *b = if content.enabled { 1 } else { 2 };
        }
        let mut row = TableRow::new(id, index, content.height, content.cells);
        row.enabled = content.enabled;
        row.label = content.label;
        row.help = content.help;
        row.identifier = content.identifier;
        if let Some(grown) = self.grown.get_mut(&id) {
            grown.own = row.height;
            row.height = grown.height();
        }
        self.stamp_mounts(&mut row);
        row
    }

    /// Give `row`'s hosted cells the mount and size they already have.
    fn stamp_mounts(&self, row: &mut TableRow) {
        let Some(keys) = self.hosts.get(&row.id) else {
            return;
        };
        let sent = self.sent.get(&row.id);
        for (i, cell) in row.cells.iter_mut().enumerate() {
            let Some(column) = self.columns.get(i) else {
                continue;
            };
            let Some(hosted) = cell.hosted.as_mut() else {
                continue;
            };
            if let Some(key) = keys.iter().find(|k| k.column == *column) {
                hosted.mount = key.mount;
            }
            let before = sent.and_then(|s| s.cells.get(i)?.hosted);
            if let Some(before) = before.filter(|b| b.mount == hosted.mount) {
                hosted.width = before.width;
                hosted.height = before.height;
            }
        }
    }

    /// The height row `row` has now that its hosted views need `needs`
    /// (none where the height does not follow them). [`Self::cells_sized`]
    /// then puts the row again with it.
    pub fn height_with(&mut self, row: RowId, needs: Option<&[(ColumnId, f32)]>) -> Option<f32> {
        let sent = self.sent.get(&row)?;
        let Some(needs) = needs else {
            return Some(sent.height);
        };
        let grown = self.grown.entry(row).or_insert_with(|| Grown {
            own: sent.height,
            cells: Vec::new(),
        });
        for (column, need) in needs {
            match grown.cells.iter_mut().find(|(c, _)| c == column) {
                Some((_, h)) => *h = *need,
                None => grown.cells.push((*column, *need)),
            }
        }
        Some(grown.height())
    }

    /// The hosted cells of row `row` are laid out at `sizes`, in a row
    /// `height` tall: it is put again, once, unless it was sent so.
    pub fn cells_sized(
        &mut self,
        row: RowId,
        height: f32,
        sizes: &[(CellKey, (f32, f32))],
        out: &mut Vec<Out>,
    ) {
        let (Some(&index), Some(sent)) = (self.held.get(&row), self.sent.get(&row)) else {
            return;
        };
        let mut row = sent.clone();
        row.index = index;
        row.height = height;
        for (cell, size) in sizes {
            let i = self.columns.iter().position(|c| *c == cell.column);
            let hosted = i.and_then(|i| row.cells.get_mut(i)?.hosted.as_mut());
            if let Some(h) = hosted.filter(|h| h.mount == cell.mount) {
                (h.width, h.height) = *size;
            }
        }
        if self.sent.get(&row.id) == Some(&row) {
            return;
        }
        self.heights.set(row.index, row.height);
        self.sent.insert(row.id, row.clone());
        self.stats.put_rows += 1;
        out.push(Out::Mutation(Mutation::PutRows {
            id: self.id(),
            rows: vec![row],
        }));
    }

    /// The model's columns changed (`SetProp TableModel`): rows are put
    /// again with their cells in the new order.
    pub fn set_columns(
        &mut self,
        columns: Vec<ColumnId>,
        source: &dyn RowSource,
        out: &mut Vec<Out>,
    ) {
        if columns == self.columns {
            return;
        }
        self.columns = columns;
        let built = self.held();
        self.refresh(&built, false, source, out);
    }

    /// Put `rows` (indexes); each one is then held.
    fn put(&mut self, rows: &[u32], source: &dyn RowSource, out: &mut Vec<Out>) {
        if rows.is_empty() {
            return;
        }
        let made: Vec<TableRow> = rows
            .iter()
            .filter_map(|&i| Some((i, self.keys.id(i)?)))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|(i, id)| self.make_row(i, id, source))
            .collect();
        self.emit_put(made, false, out);
    }

    /// Put `rows`. The cells with a view that a row has already stay, and
    /// what is in them is built again, unless the row is pinned; where the
    /// rows are of something else (`other`), they are other cells.
    fn emit_put(&mut self, mut rows: Vec<TableRow>, other: bool, out: &mut Vec<Out>) {
        let id = self.id();
        // What is built, after the rows; what goes does so first.
        let mut mounts = Vec::new();
        for row in &mut rows {
            let fresh = !self.held.contains_key(&row.id);
            if !fresh && !self.pinned(row.id) {
                let old = self.hosts.remove(&row.id).unwrap_or_default();
                let columns = &self.columns;
                let (kept, gone): (Vec<_>, Vec<_>) = old.into_iter().partition(|key| {
                    let i = columns.iter().position(|c| *c == key.column);
                    let cell = i.and_then(|i| row.cells.get(i));
                    !other && cell.is_some_and(|c| c.hosted.is_some())
                });
                if !(kept.is_empty() && gone.is_empty()) {
                    // Its new views are measured as they are mounted: until
                    // then those still in it need what they did.
                    if let Some(grown) = self.grown.get_mut(&row.id) {
                        let columns = &self.columns;
                        grown.cells.retain(|(column, _)| {
                            let i = columns.iter().position(|c| c == column);
                            i.and_then(|i| row.cells.get(i))
                                .is_some_and(|c| c.hosted.is_some())
                        });
                        row.height = grown.height();
                        if grown.cells.is_empty() {
                            self.grown.remove(&row.id);
                        }
                    }
                    self.hosted_widgets.retain(|_, r| *r != row.id);
                }
                out.extend(gone.into_iter().map(Out::Unmount));
                mounts.extend(kept.iter().map(|&cell| Out::Refresh {
                    cell,
                    index: row.index,
                }));
                if !kept.is_empty() {
                    self.hosts.insert(row.id, kept);
                }
            }
            self.held.insert(row.id, row.index);
            self.heights.set(row.index, row.height);
            if !self.pinned(row.id) || !self.hosts.contains_key(&row.id) {
                // The cells that get a view, by the column they are in.
                let there = self.hosts.get(&row.id);
                let has = |c: &ColumnId| there.is_some_and(|t| t.iter().any(|k| k.column == *c));
                let hosted: Vec<(usize, ColumnId)> = row
                    .cells
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.hosted.is_some())
                    .filter_map(|(i, _)| Some((i, *self.columns.get(i)?)))
                    .filter(|(_, column)| !has(column))
                    .collect();
                if !hosted.is_empty() {
                    self.next_mount += 1;
                    let mount = self.next_mount;
                    let mut cells = Vec::with_capacity(hosted.len());
                    for (i, column) in hosted {
                        if let Some(h) = row.cells[i].hosted.as_mut() {
                            h.mount = mount;
                        }
                        cells.push(CellKey::new(id, row.id, column, mount));
                    }
                    mounts.extend(cells.iter().map(|&cell| Out::Mount {
                        cell,
                        index: row.index,
                    }));
                    self.hosts.entry(row.id).or_default().extend(cells);
                }
            }
            self.sent.insert(row.id, row.clone());
        }
        self.stats.put_rows += 1;
        out.push(Out::Mutation(Mutation::PutRows { id, rows }));
        out.extend(mounts);
    }

    /// End the hosted content of `rows` (before the edit or release that
    /// ends them) and forget them as held.
    /// Their controls are unmounted before their rows' scopes go.
    fn end_rows(&mut self, rows: &[RowId], out: &mut Vec<Out>) {
        for id in rows {
            if let Some(cells) = self.hosts.remove(id) {
                out.extend(cells.into_iter().map(Out::Unmount));
            }
            self.hosted_widgets.retain(|_, r| r != id);
            if let Some(grown) = self.grown.remove(id) {
                self.heights_by_width |= grown.height() > grown.own;
            }
            self.pins.remove(id);
            self.stale.remove(id);
            self.settling.retain(|s| s != id);
            self.sent.remove(id);
            self.wanted.retain(|w| w != id);
        }
        if !rows.is_empty() {
            out.push(Out::Released(rows.to_vec()));
        }
    }

    /// Release the held rows outside what is kept.
    fn release_excess(&mut self, out: &mut Vec<Out>) {
        if self.build_all {
            return;
        }
        let keep = self.kept();
        let excess: Vec<RowId> = self
            .held
            .iter()
            .filter(|(id, index)| {
                !keep.is_some_and(|(a, b)| **index >= a && **index < b)
                    && !self.pinned(**id)
                    && !self.wanted.contains(id)
            })
            .map(|(id, _)| *id)
            .collect();
        if excess.is_empty() {
            return;
        }
        self.end_rows(&excess, out);
        for id in &excess {
            self.held.remove(id);
        }
        self.stats.release_rows += 1;
        out.push(Out::Mutation(Mutation::ReleaseRows {
            id: self.id(),
            rows: excess,
        }));
    }

    /// The rows kept around the range in view: `first..end`; every row
    /// under `BuildRows::All`.
    fn kept(&self) -> Option<(u32, u32)> {
        if self.build_all {
            return Some((0, self.len()));
        }
        let v = self.visible?;
        let over = self.overscan.rows(v.count);
        Some((
            v.first.saturating_sub(over),
            (v.first + v.count).saturating_add(over).min(self.len()),
        ))
    }

    /// Forget what rows that are gone needed for their views (once a batch
    /// of edits that removed rows).
    fn prune_grown(&mut self) {
        // The ids splices removed, without an index of every row; after a
        // reset, every row is looked up.
        let removed = self.keys.take_removed();
        if !std::mem::take(&mut self.removed_rows) || self.grown.is_empty() {
            return;
        }
        match removed {
            Some(ids) => ids.iter().for_each(|id| drop(self.grown.remove(id))),
            None => {
                let keys = &self.keys;
                self.grown.retain(|id, _| keys.position(*id).is_some());
            }
        }
    }

    /// Put what is missing of the rows kept around the range in view.
    fn fill_visible(&mut self, source: &dyn RowSource, out: &mut Vec<Out>) {
        let Some((first, end)) = self.kept() else {
            return;
        };
        let missing: Vec<u32> = (first..end)
            .filter(|i| {
                self.keys
                    .id(*i)
                    .is_some_and(|id| !self.held.contains_key(&id))
            })
            .collect();
        self.put(&missing, source, out);
    }

    // ---- selection ---------------------------------------------------------

    /// The selected rows' ids and the lead's.
    fn selected_ids(&self) -> (Vec<RowId>, Option<RowId>) {
        let ids = self
            .selection
            .ranges()
            .iter()
            .flat_map(|r| r.first..r.first + r.count)
            .filter_map(|i| self.keys.id(i))
            .collect();
        (ids, self.selection.lead().and_then(|l| self.keys.id(l)))
    }

    /// Select `ids` again where they are now (after a reset).
    fn reselect(&mut self, ids: &[RowId], lead: Option<RowId>, source: &dyn RowSource) {
        let ranges: Vec<RowRange> = ids
            .iter()
            .filter_map(|id| self.keys.position(*id))
            .map(|i| range(i, 1))
            .collect();
        let lead = lead.and_then(|l| self.keys.position(l));
        let mut model = std::mem::take(&mut self.selection);
        model.set(normalize(ranges), lead, &mut |i| self.is_enabled(i, source));
        self.selection = model;
    }

    /// The selected rows, as indexes in list order.
    pub fn selected(&self) -> Vec<u32> {
        self.selection
            .ranges()
            .iter()
            .flat_map(|r| r.first..r.first + r.count)
            .collect()
    }

    /// The app set the selection to `rows` (indexes), with `lead`.
    pub fn select(
        &mut self,
        rows: Vec<RowRange>,
        lead: Option<u32>,
        source: &dyn RowSource,
        out: &mut Vec<Out>,
    ) {
        let before = (self.selection.ranges().to_vec(), self.selection.lead());
        let lead = lead.or(self.selection.lead());
        let mut model = std::mem::take(&mut self.selection);
        model.set(rows, lead, &mut |i| self.is_enabled(i, source));
        self.selection = model;
        if before != (self.selection.ranges().to_vec(), self.selection.lead()) {
            self.push_selection(out);
        }
        self.sync_activates(source, out);
    }

    fn push_selection(&mut self, out: &mut Vec<Out>) {
        if let Some(id) = self.table {
            out.push(Out::Mutation(Mutation::SelectRows {
                id,
                ranges: self.selection.ranges().to_vec(),
                lead: self.selection.lead(),
            }));
        }
    }

    /// Send `TableActivates` if it changed: there is a handler, and the
    /// selection (or, in a table that does not select, the lead) holds an
    /// enabled row.
    fn sync_activates(&mut self, source: &dyn RowSource, out: &mut Vec<Out>) {
        let Some(id) = self.table else {
            return;
        };
        let now = self.can_activate
            && match self.selection.mode() {
                TableSelection::None => self
                    .selection
                    .lead()
                    .filter(|l| *l < self.len())
                    .is_some_and(|l| self.is_enabled(l, source)),
                _ => {
                    let ranges = self.selection.ranges().to_vec();
                    // Disabled rows never stay selected: one range is
                    // enough, but check its first row.
                    ranges
                        .first()
                        .is_some_and(|r| self.is_enabled(r.first, source))
                }
            };
        if now != self.activates {
            self.activates = now;
            out.push(Out::Mutation(Mutation::SetProp {
                id,
                prop: Prop::TableActivates(now),
            }));
        }
    }

    /// Whether `TableActivates` was last sent true.
    pub fn activates(&self) -> bool {
        self.activates
    }

    // ---- pins ----------------------------------------------------------------

    /// Pin row `id` for `why`, or unpin it; unpinning may release it, or,
    /// if its items changed while pinned, leave it to [`RowsCore::settle`]
    /// to build its hosted cells again.
    pub fn pin(&mut self, id: RowId, why: Pin, on: bool, out: &mut Vec<Out>) {
        let pins = self.pins.entry(id).or_default();
        if on {
            if !pins.contains(&why) {
                pins.push(why);
            }
            return;
        }
        pins.retain(|p| *p != why);
        if pins.is_empty() {
            self.pins.remove(&id);
            self.release_excess(out);
            if self.held.contains_key(&id) && self.stale.remove(&id) {
                self.settling.push(id);
            }
        }
    }

    /// Pin the row of hosted widget `widget` for it, or unpin it.
    fn hold(&mut self, widget: WidgetId, why: Pin, on: bool, out: &mut Vec<Out>) {
        if let Some(row) = self.row_of_widget(widget) {
            self.holders.insert((row, why), widget);
            self.pin(row, why, on, out);
        }
    }

    /// Unpin the rows pinned for widgets that are gone (not `there`): a
    /// destroyed widget sends no event that would.
    pub fn unpin_gone(&mut self, there: impl Fn(WidgetId) -> bool, out: &mut Vec<Out>) {
        let mut gone: Vec<_> = self.holders.extract_if(|_, w| !there(*w)).collect();
        gone.sort_unstable();
        for ((row, why), _) in gone {
            self.pin(row, why, false, out);
        }
    }

    /// Whether rows wait for [`RowsCore::settle`].
    pub fn has_settling(&self) -> bool {
        !self.settling.is_empty()
    }

    /// Build again the stale rows unpinned since: not inside the event
    /// that unpinned them, whose focus change may be on its way to a
    /// control of the row (a row pinned again by then waits on).
    pub fn settle(&mut self, source: &dyn RowSource, out: &mut Vec<Out>) {
        let mut rows = Vec::new();
        for id in std::mem::take(&mut self.settling) {
            if self.pinned(id) {
                self.stale.insert(id);
            } else if let Some(index) = self.held.get(&id).copied() {
                rows.push(index);
            }
        }
        self.refresh(&rows, true, source, out);
    }

    /// The rows, which the caller has as they are by now, are of something
    /// else than before. A pin is for a control of what the row was: the
    /// hosted cells it kept from being built again are now, and that control
    /// goes, the one with the focus or under the pointer too.
    pub fn of_another(&mut self, source: &dyn RowSource, out: &mut Vec<Out>) {
        let mut waiting: HashSet<RowId> = self.pins.drain().map(|(id, _)| id).collect();
        waiting.extend(self.stale.drain());
        waiting.extend(self.settling.drain(..));
        self.holders.clear();
        let mut rows: Vec<u32> = waiting
            .iter()
            .filter_map(|id| self.held.get(id).copied())
            .collect();
        rows.sort_unstable();
        self.refresh_as(&rows, true, true, source, out);
        self.release_excess(out);
    }

    /// Widget `widget` is hosted in row `row` (its events pin the row).
    pub fn hosted_widget(&mut self, widget: WidgetId, row: RowId, on: bool) {
        if on {
            self.hosted_widgets.insert(widget, row);
        } else {
            self.hosted_widgets.remove(&widget);
        }
    }

    /// Where in its cell the content of `cell` goes, if it is still there.
    pub fn hosted_slot(&self, cell: CellKey) -> Option<crate::protocol::HostedPlacement> {
        let row = self.sent.get(&cell.row)?;
        let i = self.columns.iter().position(|c| *c == cell.column)?;
        let hosted = row.cells.get(i)?.hosted?;
        (hosted.mount == cell.mount).then_some(hosted.placement)
    }

    pub fn row_of_widget(&self, widget: WidgetId) -> Option<RowId> {
        self.hosted_widgets.get(&widget).copied()
    }

    // ---- events ----------------------------------------------------------------

    /// Answer an event of the table (or of a widget hosted in it).
    pub fn event(&mut self, event: &Event, source: &dyn RowSource, out: &mut Vec<Out>) -> Effects {
        let mut fx = Effects::default();
        let current = self.revision();
        let Some(table) = self.table else {
            return fx;
        };
        match event {
            Event::RowsVisible { revision, rows, .. } => {
                if *revision != current {
                    return fx;
                }
                self.visible = Some(*rows).filter(|r| r.count > 0);
                self.fill_visible(source, out);
                self.release_excess(out);
            }
            Event::RowWanted {
                revision, index, ..
            } => {
                if *revision != current || *index >= self.len() {
                    return fx;
                }
                let id = self.keys.id(*index).expect("a row");
                self.wanted.retain(|w| *w != id);
                self.wanted.push_back(id);
                if !self.held.contains_key(&id) {
                    self.put(&[*index], source, out);
                }
                if self.wanted.len() > WANTED_KEPT {
                    self.wanted.pop_front();
                    self.release_excess(out);
                }
            }
            Event::LocateRow { request, query, .. } => {
                let row = self.locate(query, source);
                out.push(Out::Mutation(Mutation::RowLocated {
                    id: table,
                    request: *request,
                    revision: current,
                    row,
                }));
            }
            Event::RowSelectionChanged {
                revision,
                ranges,
                lead,
                ..
            } => {
                let keys = &self.keys;
                let outcome = self
                    .log
                    .resolve_selection(*revision, ranges, *lead, |id| keys.position(id));
                let before = (self.selection.ranges().to_vec(), self.selection.lead());
                match outcome {
                    // A click on a disabled row takes nothing, as on the
                    // composed list: the selection stays as it was.
                    SelectionOutcome::Mapped { lead: Some(l), .. }
                        if !self.is_enabled(l, source) =>
                    {
                        self.push_selection(out)
                    }
                    SelectionOutcome::Mapped { ranges, lead } => {
                        let mut model = std::mem::take(&mut self.selection);
                        let differs =
                            model.native(ranges, lead, &mut |i| self.is_enabled(i, source));
                        self.selection = model;
                        if differs || *revision != current {
                            self.push_selection(out);
                        }
                    }
                    SelectionOutcome::Rejected => self.push_selection(out),
                }
                fx.selection_changed =
                    before != (self.selection.ranges().to_vec(), self.selection.lead());
            }
            Event::RowSelectIntent { intent, .. } => {
                let count = self.len();
                let mut model = std::mem::take(&mut self.selection);
                let outcome = model.intent(*intent, count, &mut |i| self.is_enabled(i, source));
                self.selection = model;
                if outcome.changed {
                    self.push_selection(out);
                }
                if let Some(index) = outcome.scroll_to {
                    out.push(Out::Mutation(Mutation::ScrollToRow {
                        id: table,
                        index,
                        align: RowAlign::Nearest,
                    }));
                }
                fx.selection_changed = outcome.changed;
            }
            Event::RowsActivated {
                revision, targets, ..
            } => {
                let keys = &self.keys;
                if let ActivationOutcome::Rows(ranges) =
                    self.log
                        .resolve_activation(*revision, targets, |id| keys.position(id))
                {
                    let rows: Vec<u32> = ranges
                        .iter()
                        .flat_map(|r| r.first..r.first + r.count)
                        .collect();
                    fx.activate = rows
                        .into_iter()
                        .filter(|i| self.is_enabled(*i, source))
                        .collect();
                }
            }
            // Assistive technology pressed a row, and the table has the focus:
            // the rest of a click that activates it.
            Event::RowPressed { revision, row, .. } => {
                let (keys, targets) = (&self.keys, ActivationTargets::Row(*row));
                let pressed = self
                    .log
                    .resolve_activation(*revision, &targets, |id| keys.position(id));
                let pressed = match pressed {
                    ActivationOutcome::Rows(ranges) => ranges.first().map(|r| r.first),
                    _ => None,
                };
                if let Some(i) = pressed.filter(|i| self.is_enabled(*i, source)) {
                    let before = (self.selection.ranges().to_vec(), self.selection.lead());
                    let rows = match self.selection.mode() {
                        TableSelection::None => Vec::new(),
                        _ => vec![range(i, 1)],
                    };
                    self.select(rows, Some(i), source, out);
                    fx.selection_changed =
                        before != (self.selection.ranges().to_vec(), self.selection.lead());
                    fx.activate = vec![i];
                }
            }
            Event::RowMenuRequested { revision, row, .. } => {
                // On the empty area: the selection. On a row: none for a
                // disabled row or one that is gone; the selection when the
                // row is in it; otherwise the row, selected first unless
                // the list does not select or is a source list.
                let target = match row {
                    None => MenuTarget::Selection,
                    Some(row) => {
                        let index = match row.id {
                            Some(id) => self.keys.position(id),
                            None => match self.log.map_index(*revision, row.index) {
                                Mapped::Index(i) => Some(i),
                                _ => None,
                            },
                        };
                        match index {
                            None => MenuTarget::None,
                            Some(i) if !self.is_enabled(i, source) => MenuTarget::None,
                            Some(i) if self.selection.contains(i) => MenuTarget::Selection,
                            Some(i)
                                if self.selection.mode() != TableSelection::None
                                    && self.menu_selects =>
                            {
                                self.select(vec![range(i, 1)], Some(i), source, out);
                                fx.selection_changed = true;
                                MenuTarget::Selection
                            }
                            Some(i) => MenuTarget::Row(i),
                        }
                    }
                };
                fx.menu = Some(target);
            }
            Event::RowHeld { row, held, .. } => {
                if self.keys.position(*row).is_some() {
                    self.pin(*row, Pin::Platform, *held, out);
                }
            }
            Event::TableTypeSelect { text, .. } => {
                if let Some(i) = self.type_select(text, source) {
                    self.select(vec![range(i, 1)], Some(i), source, out);
                    out.push(Out::Mutation(Mutation::ScrollToRow {
                        id: table,
                        index: i,
                        align: RowAlign::Nearest,
                    }));
                    fx.selection_changed = true;
                }
            }
            Event::SortRequested { column, .. } => fx.sort = Some(*column),
            Event::ColumnResized { .. } | Event::ColumnMoved { .. } => fx.columns_changed = true,
            // What the hosted widgets report pins their rows.
            Event::FocusChanged { id, focused } => {
                self.hold(*id, Pin::Focus, *focused, out);
            }
            Event::TextEdited(edit) => {
                self.hold(edit.id, Pin::Marked, edit.composing, out);
            }
            Event::Pointer(e) => match e.phase {
                PointerPhase::Down => self.hold(e.id, Pin::Pointer, true, out),
                PointerPhase::Up | PointerPhase::Cancel => {
                    self.hold(e.id, Pin::Pointer, false, out)
                }
                _ => {}
            },
            _ => {}
        }
        if fx.selection_changed {
            self.sync_activates(source, out);
        }
        fx
    }

    /// `LocateRow`: an id, or the next row after `after` whose name or
    /// identifier is the whole text.
    pub fn locate(&mut self, query: &RowQuery, source: &dyn RowSource) -> Option<RowRef> {
        let at = |i: u32, keys: &RowKeys<K>| RowRef::new(i, keys.id(i));
        match query {
            RowQuery::Id(id) => self.keys.position(*id).map(|i| RowRef::new(i, Some(*id))),
            RowQuery::Name { text, after } => {
                let start = after
                    .and_then(|a| self.keys.position(a))
                    .map_or(0, |i| i + 1);
                (start..self.len())
                    .find(|i| {
                        self.stats.infos += 1;
                        source.info(*i).search == *text
                    })
                    .map(|i| at(i, &self.keys))
            }
            RowQuery::Identifier { text, after } => {
                let start = after
                    .and_then(|a| self.keys.position(a))
                    .map_or(0, |i| i + 1);
                (start..self.len())
                    .find(|i| source.identifier(*i) == *text)
                    .map(|i| at(i, &self.keys))
            }
        }
    }

    /// The row type-to-select lands on: the first enabled row from the
    /// lead (the lead itself while it still matches, so typing more
    /// letters stays on it), wrapping around, whose search text starts
    /// with `text`, ignoring case.
    pub fn type_select(&mut self, text: &str, source: &dyn RowSource) -> Option<u32> {
        let count = self.len();
        if count == 0 || text.is_empty() {
            return None;
        }
        let mut needle = text.to_lowercase();
        let lead = self.selection.lead().filter(|l| *l < count);
        // A growing prefix may still match the lead; one letter repeated
        // steps past it through the rows that start with it, as on the
        // composed list.
        let mut chars = needle.chars();
        let first = chars.next();
        let repeated = needle.chars().count() > 1 && first.is_some_and(|f| chars.all(|c| c == f));
        let start = match (repeated, lead) {
            (true, Some(l)) => (l + 1) % count,
            _ => lead.unwrap_or(0),
        };
        if repeated {
            needle = first.map(String::from).unwrap_or_default();
        }
        (0..count).map(|k| (start + k) % count).find(|i| {
            self.stats.infos += 1;
            let info = source.info(*i);
            info.enabled && info.search.to_lowercase().starts_with(&needle)
        })
    }

    /// Forget every height (a font, scale or width change): one
    /// `ForgetRowHeights`, then the held rows again with their heights.
    pub fn forget_heights(&mut self, source: &dyn RowSource, out: &mut Vec<Out>) {
        let Some(id) = self.table else {
            return;
        };
        self.heights.clear();
        self.heights_by_width = false;
        out.push(Out::Mutation(Mutation::ForgetRowHeights { id }));
        let rows = self.held();
        self.sent.clear();
        let made: Vec<TableRow> = rows
            .iter()
            .filter_map(|&i| Some((i, self.keys.id(i)?)))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|(i, id)| self.make_row(i, id, source))
            .collect();
        if !made.is_empty() {
            self.emit_put(made, false, out);
        }
    }

    /// A column is wider or narrower: the measured heights of released rows
    /// are estimates again, if a view made any of them (the held ones are
    /// measured by the caller). The backend keeps the topmost row where it
    /// is. A live resize pays for this once, not at each step: until such a
    /// row is released again there is nothing to forget, and then what it
    /// costs is by the rows held, not by all that were measured.
    pub fn widths_changed(&mut self, out: &mut Vec<Out>) {
        let Some(id) = self.table else {
            return;
        };
        if !std::mem::take(&mut self.heights_by_width) {
            return;
        }
        let mut rows: Vec<TableRow> = Vec::with_capacity(self.held.len());
        for (id, index) in &self.held {
            if let Some(sent) = self.sent.get(id) {
                let mut row = sent.clone();
                row.index = *index;
                rows.push(row);
            }
        }
        rows.sort_unstable_by_key(|row| row.index);
        self.heights = rows.iter().map(|row| (row.index, row.height)).collect();
        out.push(Out::Mutation(Mutation::ForgetRowHeights { id }));
        if !rows.is_empty() {
            self.stats.put_rows += 1;
            out.push(Out::Mutation(Mutation::PutRows { id, rows }));
        }
    }

    /// Scroll so row `index` shows, aligned as `align` says.
    pub fn scroll_to(&self, index: u32, align: RowAlign, out: &mut Vec<Out>) {
        if let Some(id) = self.table {
            if index < self.len() {
                out.push(Out::Mutation(Mutation::ScrollToRow { id, index, align }));
            }
        }
    }

    /// The table goes: every hosted cell ends.
    pub fn unmount(&mut self, out: &mut Vec<Out>) {
        let rows: Vec<RowId> = self
            .held
            .keys()
            .chain(self.hosts.keys())
            .copied()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        self.end_rows(&rows, out);
        self.table = None;
        self.held.clear();
    }

    /// The rows' total height, gaps between them, as the backend works it
    /// out: `top_of` the end, less the last gap.
    pub fn total_height(&self, estimate: f32, gap: f32) -> f64 {
        match self.len() {
            0 => 0.0,
            n => self.top_of(n, estimate, gap) - f64::from(gap),
        }
    }

    /// The height last measured for `id`.
    pub fn height_of(&self, id: RowId) -> Option<f32> {
        self.heights.get(self.keys.position(id)?)
    }

    /// The top of row `index` from the top of the first row, as the
    /// backend works it out: `estimate` (the model's row height) and `gap`
    /// for each row before, corrected by the heights it was given. It costs
    /// the same however many those are, but for the first question after one
    /// changed (see `heights.rs`).
    pub fn top_of(&self, index: u32, estimate: f32, gap: f32) -> f64 {
        let known = self.heights.before(index);
        let known = known.height - known.count as f64 * f64::from(estimate);
        f64::from(index) * (f64::from(estimate) + f64::from(gap)) + known
    }
}

/// A store's edit of the keys, for [`RowsCore::store_edits`].
/// The revision and the last row id a table's widget reached, carried to
/// the core that takes it over in a rebuild.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Carried {
    pub revision: u64,
    pub last_id: u64,
}

pub enum StoreKeys<K> {
    Splice {
        at: u32,
        removed: u32,
        keys: Vec<K>,
    },
    Move {
        from: u32,
        count: u32,
        to: u32,
    },
    /// The row at this index (then) has new content and the same key.
    Changed(u32),
    All(Vec<K>),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rows::{TablePolicy, TableState};

    /// Rows `index` tall.
    struct Source;

    impl RowSource for Source {
        fn build(&self, index: u32, _id: RowId) -> RowContent {
            RowContent {
                cells: vec![TableCell::text(index.to_string())],
                height: 20.0 + index as f32,
                enabled: true,
                label: String::new(),
                help: String::new(),
                identifier: String::new(),
            }
        }

        fn info(&self, _index: u32) -> Info {
            Info {
                enabled: true,
                search: String::new(),
            }
        }

        fn identifier(&self, _index: u32) -> String {
            String::new()
        }
    }

    /// A deleted row's measured height goes with it, built or released;
    /// a released row that stays keeps its height.
    #[test]
    fn a_deleted_row_drops_its_height() {
        let mut core: RowsCore<u32> =
            RowsCore::new(TableSelection::None, Overscan::Automatic, false);
        let mut out = Vec::new();
        core.mount(WidgetId(1), (0..100).collect(), false, &Source, &mut out);
        let visible = |core: &mut RowsCore<u32>, first: u32| {
            let event = Event::RowsVisible {
                id: WidgetId(1),
                revision: core.revision(),
                rows: RowRange::new(first, 10).unwrap(),
            };
            core.event(&event, &Source, &mut Vec::new());
        };
        visible(&mut core, 0);
        let (five, six) = (core.keys().id(5).unwrap(), core.keys().id(6).unwrap());
        assert_eq!(core.height_of(five), Some(25.0));
        // Released: the heights stay, the exceptions to the estimate.
        visible(&mut core, 80);
        assert!(!core.is_held(five), "released");
        assert_eq!(core.height_of(five), Some(25.0));
        // Deleted (the keys read again, and a store's splice).
        let keys: Vec<u32> = (0..100).filter(|k| *k != 5).collect();
        core.set_keys(keys, |_| AnchorRule::KeepTop, &Source, &mut out);
        assert_eq!(core.height_of(five), None);
        assert_eq!(core.height_of(six), Some(26.0), "a row that stays keeps it");
        core.store_edits(
            vec![StoreKeys::Splice {
                at: 5,
                removed: 1,
                keys: Vec::new(),
            }],
            |_| AnchorRule::KeepTop,
            |_| AnchorRule::KeepTop,
            &Source,
            &mut out,
        );
        assert_eq!(core.height_of(six), None);
    }

    /// A key that counts its hashing.
    #[derive(Clone, PartialEq, Eq, Debug)]
    struct Counted(u32);

    thread_local! {
        static HASHED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }

    impl Hash for Counted {
        fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
            HASHED.with(|h| h.set(h.get() + 1));
            self.0.hash(state);
        }
    }

    /// The keys read again with one changed (§3.8's closure update) cost
    /// what changed, not the rows: no key of every row hashed, and no index
    /// of every row's position built, the measured heights pruned included.
    #[test]
    fn one_changed_key_in_a_hundred_thousand_hashes_no_row_it_keeps() {
        let n = 100_000u32;
        let mut core: RowsCore<Counted> =
            RowsCore::new(TableSelection::Multiple, Overscan::Automatic, false);
        let mut out = Vec::new();
        core.mount(
            WidgetId(1),
            (0..n).map(Counted).collect(),
            false,
            &Source,
            &mut out,
        );
        let event = Event::RowsVisible {
            id: WidgetId(1),
            revision: core.revision(),
            rows: RowRange::new(n / 2 - 5, 10).unwrap(),
        };
        core.event(&event, &Source, &mut out);
        for k in 1..=3 {
            let mut keys: Vec<Counted> = (0..n).map(Counted).collect();
            keys[(n / 2) as usize] = Counted(n + k);
            HASHED.with(|h| h.set(0));
            core.set_keys(keys, |_| AnchorRule::KeepTop, &Source, &mut out);
            let hashed = HASHED.with(|h| h.get());
            assert!(hashed < 100, "update {k}: {hashed} keys hashed");
            assert!(!core.keys().indexed(), "update {k}: every position indexed");
            assert_eq!(core.keys().key(n / 2), Some(&Counted(n + k)));
        }
    }

    /// The rows' total height, kept as heights change, is what `top_of`
    /// works out for the end, less a gap; deletions and a reset included.
    #[test]
    fn the_total_height_is_the_end_of_the_rows() {
        let mut core: RowsCore<u32> =
            RowsCore::new(TableSelection::None, Overscan::Automatic, false);
        let mut out = Vec::new();
        core.mount(WidgetId(1), (0..300).collect(), false, &Source, &mut out);
        let check = |core: &RowsCore<u32>| {
            let end = core.top_of(core.len(), 24.0, 2.0) - 2.0;
            assert_eq!(core.total_height(24.0, 2.0), end);
        };
        for first in [0, 100, 200, 50] {
            let event = Event::RowsVisible {
                id: WidgetId(1),
                revision: core.revision(),
                rows: RowRange::new(first, 10).unwrap(),
            };
            core.event(&event, &Source, &mut out);
            check(&core);
        }
        let keys: Vec<u32> = (0..300).filter(|k| k % 7 != 0).collect();
        core.set_keys(keys, |_| AnchorRule::KeepTop, &Source, &mut out);
        check(&core);
        core.set_keys(
            (500..520).collect(),
            |_| AnchorRule::KeepTop,
            &Source,
            &mut out,
        );
        check(&core);
    }

    /// Rows of random heights, others in every `round`.
    struct Uneven {
        round: std::cell::Cell<u64>,
        whole: bool,
    }

    impl RowSource for Uneven {
        fn build(&self, _index: u32, id: RowId) -> RowContent {
            let mixed = (id.0 + self.round.get() * 7919).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let height = 18.0 + (mixed >> 59) as f32;
            RowContent {
                height: if self.whole { height } else { height + 0.3 },
                ..Source.build(0, id)
            }
        }

        fn info(&self, index: u32) -> Info {
            Source.info(index)
        }

        fn identifier(&self, _index: u32) -> String {
            String::new()
        }
    }

    /// Where a row's top is, through random scrolling, edits, sorts, heights
    /// that change and are forgotten, and estimates: as it was worked out
    /// before, from the height of every row measured by its id.
    #[test]
    fn a_rows_top_is_the_sum_of_every_height_before_it() {
        const ID: WidgetId = WidgetId(1);
        let keep = |_: &RowEdit| AnchorRule::KeepTop;
        for seed in 0..24 {
            let mut rng = super::super::keys::tests::Rng::new(seed);
            let source = Uneven {
                round: std::cell::Cell::new(0),
                whole: seed % 2 == 0,
            };
            let mut core: RowsCore<u32> =
                RowsCore::new(TableSelection::None, Overscan::Automatic, false);
            let mut out = Vec::new();
            core.mount(ID, (0..1_500).collect(), false, &source, &mut out);
            let mut next = 1_500;
            let mut known: HashMap<RowId, f32> = HashMap::new();
            let mut most = 0;
            for step in 0..300 {
                let n = core.len() as usize;
                let at = rng.below(n + 1);
                let count = rng.below(40).min(n - at);
                let (row, count_of) = (at as u32, count as u32);
                match rng.below(12) {
                    0 => {
                        let keys: Vec<u32> = (0..rng.below(60) as u32).map(|k| next + k).collect();
                        next += keys.len() as u32;
                        let edit = StoreKeys::Splice {
                            at: row,
                            removed: count_of,
                            keys,
                        };
                        core.store_edits(vec![edit], keep, keep, &source, &mut out);
                    }
                    1 => {
                        let to = rng.below(n - count + 1) as u32;
                        let edit = StoreKeys::Move {
                            from: row,
                            count: count_of,
                            to,
                        };
                        // A move and a splice in one batch.
                        let gone = StoreKeys::Splice {
                            at: 0,
                            removed: 1,
                            keys: Vec::new(),
                        };
                        core.store_edits(vec![edit, gone], keep, keep, &source, &mut out);
                    }
                    2 => {
                        // A few rows go here and there, and one comes.
                        let mut keys = core.keys().keys().to_vec();
                        keys.retain(|_| rng.below(300) > 0);
                        keys.insert(rng.below(keys.len() + 1), next);
                        next += 1;
                        core.set_keys(keys, keep, &source, &mut out);
                    }
                    3 => {
                        // A sort, and rows that go with it.
                        let mut keys = core.keys().keys().to_vec();
                        let by = rng.next() | 1;
                        keys.sort_by_key(|k| u64::from(*k).wrapping_mul(by));
                        keys.truncate(n - n / 50);
                        core.set_keys(keys, keep, &source, &mut out);
                    }
                    4 => {
                        source.round.set(step);
                        let ids: Vec<RowId> = core.held.keys().copied().collect();
                        core.rows_changed(&ids, false, &source, &mut out);
                    }
                    5 if rng.below(8) == 0 => core.forget_heights(&source, &mut out),
                    6 if rng.below(8) == 0 => core.widths_changed(&mut out),
                    5..=7 => {
                        // A view in a row makes it taller, or no more so.
                        let ids: Vec<RowId> = core.held.keys().copied().collect();
                        if let Some(&id) = ids.get(rng.below(ids.len())) {
                            let need = [(ColumnId(1), 10.0 + rng.below(60) as f32)];
                            let height = core.height_with(id, Some(&need)).unwrap();
                            core.cells_sized(id, height, &[], &mut out);
                        }
                    }
                    _ => {
                        let event = Event::RowsVisible {
                            id: ID,
                            revision: core.revision(),
                            rows: RowRange::new(row, 30.min((n - at) as u32)).unwrap(),
                        };
                        core.event(&event, &source, &mut out);
                    }
                }
                for change in out.drain(..) {
                    match change {
                        Out::Mutation(Mutation::ForgetRowHeights { .. }) => known.clear(),
                        Out::Mutation(Mutation::PutRows { rows, .. }) => {
                            known.extend(rows.iter().map(|r| (r.id, r.height)));
                        }
                        _ => {}
                    }
                }
                known.retain(|id, _| core.keys().position(*id).is_some());
                most = most.max(known.len());
                let (estimate, gap) = ([24.0, 31.0, 22.0][rng.below(3)], rng.below(3) as f32);
                for index in [0, row, core.len() / 2, rng.below(n) as u32, core.len()] {
                    let index = index.min(core.len());
                    let before: f64 = known
                        .iter()
                        .filter(|(id, _)| core.keys().position(**id).is_some_and(|i| i < index))
                        .map(|(_, h)| f64::from(*h) - f64::from(estimate))
                        .sum();
                    let old = f64::from(index) * f64::from(estimate + gap) + before;
                    // For these some 1,500 rows; the more there are, the
                    // further off `old` is (see `heights.rs`).
                    let top = core.top_of(index, estimate, gap);
                    assert!((top - old).abs() < 0.01, "{seed}, {step}: {top} not {old}");
                    assert!(
                        !source.whole || top == old,
                        "{seed}, {step}: {top} not {old}"
                    );
                }
                for (id, height) in &known {
                    assert_eq!(core.height_of(*id), Some(*height));
                }
                assert_eq!(core.heights.iter().count(), known.len());
            }
            assert!(most > 500, "{most} rows measured");
        }
    }

    /// The core and what a backend holds of the table put a row at the same
    /// place, also far down with an estimate that is no whole number: a view
    /// in a cell is placed by the one, its row by the other.
    #[test]
    fn the_core_and_the_tables_model_put_a_row_at_the_same_place() {
        const ID: WidgetId = WidgetId(1);
        const ROWS: u32 = 1_000_000;
        for (estimate, gap) in [(31.1, 1.0), (24.0, 0.0), (22.7, 0.3), (28.0, 0.1)] {
            let mut core: RowsCore<u32> =
                RowsCore::new(TableSelection::None, Overscan::Automatic, false);
            let mut table = TableState::new(TablePolicy::GTK);
            let columns = vec![TableColumnSpec::new(ColumnId(1), "Name", 120.0)];
            let mut model = TableModel::new(columns, estimate);
            model.row_gap = gap;
            table.set_model(ID, model);
            let all = RowEdit::Splice {
                at: 0,
                removed: 0,
                inserted: ROWS,
            };
            table.edit(ID, 1, all, AnchorRule::KeepTop);
            // Some measured, a few of them as tall as the estimate.
            let measured = (0..ROWS).step_by(997).map(|i| {
                let more = (i % 5) as f32 * 7.3;
                (i, estimate + more)
            });
            core.heights = measured.clone().collect();
            let row = |(i, height)| {
                let cells = vec![TableCell::text("")];
                TableRow::new(RowId(u64::from(i) + 1), i, height, cells)
            };
            table.put(ID, measured.map(row).collect());
            for index in [0, 1, 998, 40_000, ROWS / 2, ROWS - 1, ROWS] {
                let (core, table) = (core.top_of(index, estimate, gap), table.top_of(index));
                assert!(
                    (core - table).abs() < 0.000_01,
                    "row {index}, {estimate} + {gap}: {core} in the core, {table} in the table"
                );
            }
        }
    }

    /// Once the sums are known, a row's top costs no more for the rows
    /// measured: walking them all takes 400 times as long for 400 times as
    /// many.
    #[test]
    fn a_rows_top_costs_the_same_however_many_rows_were_measured() {
        let best = |measured: u32| {
            let mut core: RowsCore<u32> =
                RowsCore::new(TableSelection::None, Overscan::Automatic, false);
            core.mount(
                WidgetId(1),
                (0..measured).collect(),
                false,
                &Source,
                &mut Vec::new(),
            );
            core.heights = (0..measured).map(|i| (i, 30.0)).collect();
            let batch = |_| {
                let start = std::time::Instant::now();
                for i in 1..50 {
                    std::hint::black_box(core.top_of(measured - i, 24.0, 0.0));
                }
                start.elapsed()
            };
            (0..40).map(batch).min().unwrap()
        };
        let (few, many) = (best(100), best(40_000));
        assert!(many < few * 40, "{many:?} for 40,000 rows, {few:?} for 100");
    }

    /// Rows with a view in the columns of `hosted`, and a text that changes.
    struct Hosting {
        text: std::cell::Cell<u32>,
        hosted: std::cell::RefCell<Vec<usize>>,
    }

    impl RowSource for Hosting {
        fn build(&self, _index: u32, _id: RowId) -> RowContent {
            let cell = |i: usize| {
                let mut cell = TableCell::text(self.text.get().to_string());
                let fill = HostedPlacement::Fill;
                let there = self.hosted.borrow().contains(&i);
                cell.hosted = there.then(|| HostedCell::new(0, 0.0, 0.0, fill));
                cell
            };
            RowContent {
                cells: vec![cell(0), cell(1)],
                ..Source.build(0, RowId(0))
            }
        }

        fn info(&self, index: u32) -> Info {
            Source.info(index)
        }

        fn identifier(&self, _index: u32) -> String {
            String::new()
        }
    }

    /// A row put again names the cells it had, whose views are built again
    /// in them. A view that goes ends its cell, one that comes has a new one,
    /// and rows of something else have none of those there were.
    #[test]
    fn a_changed_row_keeps_its_cells() {
        const ID: WidgetId = WidgetId(1);
        let (a, b) = (ColumnId(1), ColumnId(2));
        let source = Hosting {
            text: std::cell::Cell::new(0),
            hosted: std::cell::RefCell::new(vec![0]),
        };
        let mut core: RowsCore<u32> =
            RowsCore::new(TableSelection::None, Overscan::Automatic, false);
        core.set_columns(vec![a, b], &source, &mut Vec::new());
        core.mount(ID, vec![7], false, &source, &mut Vec::new());
        let event = Event::RowsVisible {
            id: ID,
            revision: core.revision(),
            rows: RowRange::new(0, 1).unwrap(),
        };
        core.event(&event, &source, &mut Vec::new());
        let row = core.keys().id(0).unwrap();
        let cell = |column, mount| CellKey::new(ID, row, column, mount);
        // What a change of the row does, in order: the mounts it is put
        // with, and what becomes of its cells.
        let change = |core: &mut RowsCore<u32>, hosted: &[usize], other: bool| {
            source.text.set(source.text.get() + 1);
            source.hosted.replace(hosted.to_vec());
            let mut out = Vec::new();
            match other {
                true => {
                    core.pin(row, Pin::Focus, true, &mut out);
                    core.of_another(&source, &mut out);
                }
                false => drop(core.rows_changed(&[row], true, &source, &mut out)),
            }
            let mounts = |rows: &[TableRow]| {
                let cells = rows[0].cells.iter();
                cells.map(|c| c.hosted.map(|h| h.mount)).collect::<Vec<_>>()
            };
            let mut put = Vec::new();
            out.retain(|o| match o {
                Out::Mutation(Mutation::PutRows { rows, .. }) => {
                    put.push(mounts(rows));
                    false
                }
                _ => true,
            });
            (put, out)
        };
        let mounted = |column, mount| Out::Mount {
            cell: cell(column, mount),
            index: 0,
        };
        let refreshed = |column, mount| Out::Refresh {
            cell: cell(column, mount),
            index: 0,
        };
        let gone = |column, mount| Out::Unmount(cell(column, mount));
        assert_eq!(
            change(&mut core, &[0], false),
            (vec![vec![Some(1), None]], vec![refreshed(a, 1)])
        );
        assert_eq!(
            change(&mut core, &[0, 1], false),
            (
                vec![vec![Some(1), Some(2)]],
                vec![refreshed(a, 1), mounted(b, 2)]
            )
        );
        assert_eq!(
            change(&mut core, &[1], false),
            (vec![vec![None, Some(2)]], vec![gone(a, 1), refreshed(b, 2)])
        );
        assert_eq!(
            change(&mut core, &[1], true),
            (vec![vec![None, Some(3)]], vec![gone(b, 2), mounted(b, 3)])
        );
    }
}
