//! The core's selection of a list or table, and the mapping of late
//! events (`WAVE6.md` §2.1, "Late events" and "Selection, activation and
//! the rest").
//!
//! - [`SelectionModel`] holds the selected ranges, the lead and the anchor.
//!   It decides what a key asks for ([`SelectIntent`]), since only the core
//!   knows whether a row nobody has built is enabled, and it takes disabled
//!   rows out of a selection the platform made with the pointer.
//! - [`EditLog`] keeps the last [`EDIT_LOG_LEN`] edits of the row model, so
//!   a position an event carries from an older revision can be mapped to
//!   the current one. A `Reset` cannot be mapped through.
//! - [`EditLog::resolve_selection`] and [`EditLog::resolve_activation`]
//!   apply §2.1's table of what happens to an event whose positions cannot
//!   be mapped.
//!
//! [`map_index`] and [`map_ranges`] are the shifts of one `Splice` or
//! `Move`, as the headless reference defines them.

use crate::protocol::{
    ActivationTargets, RowEdit, RowId, RowRange, RowRef, RowStep, SelectIntent, TableSelection,
};
use std::collections::VecDeque;

/// How many edits an [`EditLog`] keeps.
pub const EDIT_LOG_LEN: usize = 8;

/// Where one position went across edits.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mapped {
    /// It is this index now.
    Index(u32),
    /// Its row was removed.
    Removed,
    /// It cannot be mapped: a `Reset` came between, or the log no longer
    /// holds every edit since its revision.
    Unmappable,
}

/// Where index `index` goes across one edit. A `Reset` maps nothing:
/// [`Mapped::Unmappable`].
pub fn map_index(edit: &RowEdit, index: u32) -> Mapped {
    match *edit {
        RowEdit::Splice {
            at,
            removed,
            inserted,
        } => {
            if index < at {
                Mapped::Index(index)
            } else if (index as u64) < at as u64 + removed as u64 {
                Mapped::Removed
            } else {
                Mapped::Index(index - removed + inserted)
            }
        }
        RowEdit::Move { from, count, to } => {
            let end = from as u64 + count as u64;
            if index >= from && (index as u64) < end {
                return Mapped::Index(to + (index - from));
            }
            let without = if index as u64 >= end {
                index - count
            } else {
                index
            };
            Mapped::Index(if without >= to {
                without + count
            } else {
                without
            })
        }
        RowEdit::Reset { .. } => Mapped::Unmappable,
    }
}

/// `ranges` across one edit, as ranges: removed rows leave them, and rows
/// inserted inside one are not part of it. `None` across a `Reset`. The
/// result is [`normalize`]d.
pub fn map_ranges(edit: &RowEdit, ranges: &[RowRange]) -> Option<Vec<RowRange>> {
    // Every edit maps a range piecewise contiguously between these cuts.
    let cuts: Vec<u64> = match *edit {
        RowEdit::Splice { at, removed, .. } => vec![at as u64, at as u64 + removed as u64],
        RowEdit::Move { from, count, to } => {
            let end = from as u64 + count as u64;
            // `to` counts after the removal: in old indexes, the rows from
            // `to` on that are not moved shift.
            let to_old = if (to as u64) < from as u64 {
                to as u64
            } else {
                to as u64 + count as u64
            };
            vec![from as u64, end, to_old]
        }
        RowEdit::Reset { .. } => return None,
    };
    let mut out = Vec::new();
    for range in ranges {
        let (first, end) = (range.first as u64, range.first as u64 + range.count as u64);
        let mut points: Vec<u64> = cuts
            .iter()
            .copied()
            .filter(|c| *c > first && *c < end)
            .collect();
        points.push(first);
        points.push(end);
        points.sort_unstable();
        points.dedup();
        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if let Mapped::Index(start) = map_index(edit, a as u32) {
                out.push(RowRange {
                    first: start,
                    count: (b - a) as u32,
                });
            }
        }
    }
    Some(normalize(out))
}

/// `ranges` sorted, without empty ranges, overlaps merged and adjacent
/// ranges joined.
pub fn normalize(mut ranges: Vec<RowRange>) -> Vec<RowRange> {
    ranges.retain(|r| r.count > 0);
    ranges.sort_by_key(|r| r.first);
    let mut out: Vec<RowRange> = Vec::with_capacity(ranges.len());
    for r in ranges {
        let end = r.first as u64 + r.count as u64;
        if let Some(last) = out.last_mut() {
            let last_end = last.first as u64 + last.count as u64;
            if r.first as u64 <= last_end {
                last.count = (end.max(last_end) - last.first as u64) as u32;
                continue;
            }
        }
        out.push(r);
    }
    out
}

fn range(first: u32, count: u32) -> RowRange {
    RowRange { first, count }
}

/// The last [`EDIT_LOG_LEN`] edits of a row model, and its revision.
#[derive(Clone, Debug, Default)]
pub struct EditLog {
    revision: u64,
    /// `(revision it made, edit)`, oldest first.
    edits: VecDeque<(u64, RowEdit)>,
}

impl EditLog {
    /// A model at revision 0, with no rows.
    pub fn new() -> Self {
        Self::default()
    }

    /// The current revision.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Carry on from `revision`, with no edit to map through: a table
    /// mounted on a widget another rows core drove.
    pub fn continue_from(&mut self, revision: u64) {
        self.revision = revision;
        self.edits.clear();
    }

    /// Record one edit; returns the revision it made.
    pub fn record(&mut self, edit: RowEdit) -> u64 {
        self.revision += 1;
        self.edits.push_back((self.revision, edit));
        while self.edits.len() > EDIT_LOG_LEN {
            self.edits.pop_front();
        }
        self.revision
    }

    /// The edits made after `revision`, oldest first, if the log still has
    /// every one of them.
    fn since(&self, revision: u64) -> Option<impl Iterator<Item = &RowEdit>> {
        if revision > self.revision {
            return None;
        }
        let needed = (self.revision - revision) as usize;
        if needed > self.edits.len() {
            return None;
        }
        Some(
            self.edits
                .iter()
                .skip(self.edits.len() - needed)
                .map(|(_, e)| e),
        )
    }

    /// Where index `index` at `revision` is now.
    pub fn map_index(&self, revision: u64, index: u32) -> Mapped {
        let Some(edits) = self.since(revision) else {
            return Mapped::Unmappable;
        };
        let mut index = index;
        for edit in edits {
            match map_index(edit, index) {
                Mapped::Index(i) => index = i,
                other => return other,
            }
        }
        Mapped::Index(index)
    }

    /// `ranges` at `revision`, now; `None` if they cannot be mapped.
    pub fn map_ranges(&self, revision: u64, ranges: &[RowRange]) -> Option<Vec<RowRange>> {
        let edits = self.since(revision)?;
        let mut ranges = normalize(ranges.to_vec());
        for edit in edits {
            ranges = map_ranges(edit, &ranges)?;
        }
        Some(ranges)
    }

    /// A selection the backend reported at `revision`, now, by §2.1:
    ///
    /// - one row whose lead has an id: that row, where the id is now
    ///   (`live`), wherever it went; rejected if the id is gone;
    /// - any other selection: mapped through the edits, or rejected.
    ///
    /// A rejected selection is answered with the core's `SelectRows`.
    pub fn resolve_selection(
        &self,
        revision: u64,
        ranges: &[RowRange],
        lead: Option<RowRef>,
        live: impl Fn(RowId) -> Option<u32>,
    ) -> SelectionOutcome {
        let ranges = normalize(ranges.to_vec());
        let one = match ranges.as_slice() {
            [r] if r.count == 1 => Some(r.first),
            _ => None,
        };
        let lead_id = lead.and_then(|l| l.id);
        if let (Some(row), Some(lead)) = (one, lead) {
            if let Some(id) = lead.id.filter(|_| lead.index == row) {
                return match live(id) {
                    Some(now) => SelectionOutcome::Mapped {
                        ranges: vec![range(now, 1)],
                        lead: Some(now),
                    },
                    None => SelectionOutcome::Rejected,
                };
            }
        }
        // A lead that names a row which is gone: the event is a no-op.
        if let Some(id) = lead_id {
            if live(id).is_none() {
                return SelectionOutcome::Rejected;
            }
        }
        let Some(mapped) = self.map_ranges(revision, &ranges) else {
            return SelectionOutcome::Rejected;
        };
        let lead = match lead {
            None => None,
            Some(RowRef { id: Some(id), .. }) => live(id),
            Some(RowRef { index, id: None }) => match self.map_index(revision, index) {
                Mapped::Index(i) => Some(i),
                Mapped::Removed => None,
                Mapped::Unmappable => return SelectionOutcome::Rejected,
            },
        };
        SelectionOutcome::Mapped {
            ranges: mapped,
            lead,
        }
    }

    /// The rows an activation reported at `revision` names now, in index
    /// order: one row by its live id (or, without one, its mapped index),
    /// or ranges mapped through the edits. Rows inserted inside a range
    /// since are not part of it; ranges that cannot be mapped activate
    /// nothing. The caller takes out disabled rows.
    pub fn resolve_activation(
        &self,
        revision: u64,
        targets: &ActivationTargets,
        live: impl Fn(RowId) -> Option<u32>,
    ) -> ActivationOutcome {
        match targets {
            ActivationTargets::Row(RowRef { id: Some(id), .. }) => match live(*id) {
                Some(i) => ActivationOutcome::Rows(vec![range(i, 1)]),
                None => ActivationOutcome::Gone,
            },
            ActivationTargets::Row(RowRef { index, id: None }) => {
                match self.map_index(revision, *index) {
                    Mapped::Index(i) => ActivationOutcome::Rows(vec![range(i, 1)]),
                    Mapped::Removed => ActivationOutcome::Gone,
                    Mapped::Unmappable => ActivationOutcome::Dropped,
                }
            }
            ActivationTargets::Ranges(ranges) => match self.map_ranges(revision, ranges) {
                Some(r) if r.is_empty() => ActivationOutcome::Gone,
                Some(r) => ActivationOutcome::Rows(r),
                None => ActivationOutcome::Dropped,
            },
        }
    }
}

/// What a late selection event comes to: [`EditLog::resolve_selection`].
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SelectionOutcome {
    /// The selection, now.
    Mapped {
        ranges: Vec<RowRange>,
        lead: Option<u32>,
    },
    /// Rejected: answer with the core's `SelectRows`.
    Rejected,
}

/// What a late activation comes to: [`EditLog::resolve_activation`].
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ActivationOutcome {
    /// These rows, now.
    Rows(Vec<RowRange>),
    /// Every target is gone: nothing happens.
    Gone,
    /// The ranges cannot be mapped: dropped. The core never activates
    /// anything else instead.
    Dropped,
}

/// What a key's intent did: [`SelectionModel::intent`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct IntentOutcome {
    /// The selection or the lead changed: answer with `SelectRows`.
    pub changed: bool,
    /// Scroll this row into view (`ScrollToRow`, `RowAlign::Nearest`).
    pub scroll_to: Option<u32>,
}

/// The core's selection of one list or table.
///
/// Positions are at the model's current revision; the owner shifts them
/// with [`SelectionModel::apply_edit`] as the model changes. `enabled`
/// answers whether a row may be selected, also for rows nobody has built.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct SelectionModel {
    mode: TableSelection,
    ranges: Vec<RowRange>,
    lead: Option<u32>,
    /// Where a Shift extension starts.
    anchor: Option<u32>,
}

impl SelectionModel {
    pub fn new(mode: TableSelection) -> Self {
        Self {
            mode,
            ..Self::default()
        }
    }

    pub fn mode(&self) -> TableSelection {
        self.mode
    }

    /// Change the mode, trimming the selection to fit: none for
    /// `TableSelection::None`, the lead row (or the first selected) for
    /// `Single`.
    pub fn set_mode(&mut self, mode: TableSelection) {
        self.mode = mode;
        match mode {
            TableSelection::None => self.ranges.clear(),
            TableSelection::Single => {
                let keep = self
                    .lead
                    .filter(|l| self.contains(*l))
                    .or_else(|| self.ranges.first().map(|r| r.first));
                self.ranges = keep.map(|k| vec![range(k, 1)]).unwrap_or_default();
            }
            TableSelection::Multiple => {}
        }
    }

    /// The selected rows, as sorted, disjoint ranges.
    pub fn ranges(&self) -> &[RowRange] {
        &self.ranges
    }

    /// The lead row: where the keyboard is, and the row Return activates
    /// in a table that does not select.
    pub fn lead(&self) -> Option<u32> {
        self.lead
    }

    pub fn contains(&self, index: u32) -> bool {
        self.ranges.iter().any(|r| r.contains(index))
    }

    /// How many rows are selected.
    pub fn len(&self) -> u64 {
        self.ranges.iter().map(|r| r.count as u64).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// Replace the selection as the app sets it: disabled rows are left
    /// out, and the mode is respected.
    pub fn set(
        &mut self,
        ranges: Vec<RowRange>,
        lead: Option<u32>,
        enabled: &mut dyn FnMut(u32) -> bool,
    ) {
        self.ranges = enabled_only(normalize(ranges), enabled);
        self.lead = lead;
        self.anchor = lead;
        self.fit_mode();
    }

    /// Take out the selected rows `enabled` now refuses (a row became
    /// disabled), keeping the lead and the anchor. Returns whether any
    /// went.
    pub fn drop_disabled(&mut self, enabled: &mut dyn FnMut(u32) -> bool) -> bool {
        let kept = enabled_only(self.ranges.clone(), enabled);
        let changed = kept != self.ranges;
        self.ranges = kept;
        changed
    }

    /// A selection the platform made with the pointer (already mapped to
    /// the current revision). Disabled rows are taken out. Returns whether
    /// the result differs from what was reported, in which case the core
    /// answers with `SelectRows` in the same step. A click in a table that
    /// does not select reports empty ranges with the clicked row as lead.
    pub fn native(
        &mut self,
        ranges: Vec<RowRange>,
        lead: Option<u32>,
        enabled: &mut dyn FnMut(u32) -> bool,
    ) -> bool {
        let reported = normalize(ranges);
        self.ranges = enabled_only(reported.clone(), enabled);
        self.lead = lead;
        // A Shift-click extends from the anchor and keeps it: it stays
        // while it is still selected.
        let kept = self
            .anchor
            .is_some_and(|a| self.ranges.iter().any(|r| r.contains(a)));
        if !kept {
            self.anchor = lead;
        }
        self.fit_mode();
        self.ranges != reported
    }

    fn fit_mode(&mut self) {
        match self.mode {
            TableSelection::None => self.ranges.clear(),
            TableSelection::Single => {
                if self.len() > 1 {
                    let keep = self
                        .lead
                        .filter(|l| self.contains(*l))
                        .unwrap_or(self.ranges[0].first);
                    self.ranges = vec![range(keep, 1)];
                }
            }
            TableSelection::Multiple => {}
        }
    }

    /// Do what a key asked, among `count` rows.
    pub fn intent(
        &mut self,
        intent: SelectIntent,
        count: u32,
        enabled: &mut dyn FnMut(u32) -> bool,
    ) -> IntentOutcome {
        let before = (self.ranges.clone(), self.lead);
        let mut scroll_to = None;
        match intent {
            SelectIntent::All => {
                if self.mode == TableSelection::Multiple && count > 0 {
                    self.ranges = enabled_only(vec![range(0, count)], enabled);
                }
            }
            SelectIntent::Move { step, extend } => {
                if let Some(target) = self.step_target(step, count, enabled) {
                    scroll_to = Some(target);
                    match self.mode {
                        TableSelection::None => {}
                        TableSelection::Multiple if extend => {
                            let anchor = self.anchor.or(self.lead).unwrap_or(target);
                            let (a, b) = (anchor.min(target), anchor.max(target));
                            self.ranges = enabled_only(vec![range(a, b - a + 1)], enabled);
                            self.anchor = Some(anchor);
                        }
                        _ => {
                            self.ranges = vec![range(target, 1)];
                            self.anchor = Some(target);
                        }
                    }
                    self.lead = Some(target);
                    if self.mode == TableSelection::None {
                        self.anchor = Some(target);
                    }
                }
            }
            SelectIntent::ToggleLead => {
                if let Some(lead) = self.lead.filter(|l| *l < count && enabled(*l)) {
                    match self.mode {
                        TableSelection::None => {}
                        TableSelection::Single => {
                            self.ranges = if self.contains(lead) {
                                Vec::new()
                            } else {
                                vec![range(lead, 1)]
                            };
                        }
                        TableSelection::Multiple => {
                            self.ranges = if self.contains(lead) {
                                remove_index(&self.ranges, lead)
                            } else {
                                let mut r = self.ranges.clone();
                                r.push(range(lead, 1));
                                normalize(r)
                            };
                        }
                    }
                    self.anchor = Some(lead);
                }
            }
        }
        IntentOutcome {
            changed: (self.ranges.clone(), self.lead) != before,
            scroll_to,
        }
    }

    /// The enabled row a step lands on, from the lead.
    fn step_target(
        &self,
        step: RowStep,
        count: u32,
        enabled: &mut dyn FnMut(u32) -> bool,
    ) -> Option<u32> {
        if count == 0 {
            return None;
        }
        let last = count - 1;
        let lead = self.lead.filter(|l| *l < count);
        // Down from a row, or up from it, to the nearest enabled one.
        let down =
            |from: u32, enabled: &mut dyn FnMut(u32) -> bool| (from..count).find(|i| enabled(*i));
        let up = |from: u32, enabled: &mut dyn FnMut(u32) -> bool| {
            (0..=from.min(last)).rev().find(|i| enabled(*i))
        };
        // Nothing enabled the way the key goes: it stays on the lead, unless
        // that is disabled itself (a click can leave the lead there); then
        // the nearest enabled row the other way.
        match (step, lead) {
            (RowStep::Home, _) | (RowStep::Down | RowStep::PageDown(_), None) => down(0, enabled),
            (RowStep::End, _) | (RowStep::Up | RowStep::PageUp(_), None) => up(last, enabled),
            (RowStep::Down, Some(l)) => {
                down(l.saturating_add(1), enabled).or_else(|| up(l, enabled))
            }
            (RowStep::Up, Some(l)) => match l {
                0 => None,
                _ => up(l - 1, enabled),
            }
            .or_else(|| down(l, enabled)),
            (RowStep::PageDown(n), Some(l)) => {
                let t = l.saturating_add(n.max(1)).min(last);
                down(t, enabled).or_else(|| up(t, enabled))
            }
            (RowStep::PageUp(n), Some(l)) => {
                let t = l.saturating_sub(n.max(1));
                up(t, enabled).or_else(|| down(t, enabled))
            }
        }
    }

    /// Shift the selection, lead and anchor for one `Splice` or `Move`;
    /// removed rows leave it silently. A `Reset` clears it: the owner
    /// re-selects the rows it keeps by id with [`SelectionModel::set`].
    pub fn apply_edit(&mut self, edit: &RowEdit) {
        let point = |p: Option<u32>| match p.map(|i| map_index(edit, i)) {
            Some(Mapped::Index(i)) => Some(i),
            _ => None,
        };
        match map_ranges(edit, &self.ranges) {
            Some(r) => {
                self.ranges = r;
                self.lead = point(self.lead);
                self.anchor = point(self.anchor);
            }
            None => {
                self.ranges.clear();
                self.lead = None;
                self.anchor = None;
            }
        }
    }
}

/// `ranges` without the rows `enabled` refuses. It is asked once for each row,
/// in order.
///
/// A run's start and its end have a loop each. In one loop for both, the branch
/// on `enabled` turns with every row where every second one is disabled, and
/// the speed of that hung on where the code happened to lie: on a Zen 5, the
/// same code moved by 16 bytes took 200 instead of 450 µs for 100,000 rows.
fn enabled_only(ranges: Vec<RowRange>, enabled: &mut dyn FnMut(u32) -> bool) -> Vec<RowRange> {
    let mut out = Vec::new();
    for r in ranges {
        let end = r.first as u64 + r.count as u64;
        let mut i = r.first as u64;
        loop {
            while i < end && !enabled(i as u32) {
                i += 1;
            }
            if i >= end {
                break;
            }
            let start = i;
            i += 1;
            while i < end && enabled(i as u32) {
                i += 1;
            }
            out.push(range(start as u32, (i - start) as u32));
            // The row at `i` has been asked, or is the end.
            i += 1;
        }
    }
    normalize(out)
}

fn remove_index(ranges: &[RowRange], index: u32) -> Vec<RowRange> {
    let mut out = Vec::new();
    for r in ranges {
        if r.contains(index) {
            out.push(range(r.first, index - r.first));
            let end = r.first as u64 + r.count as u64;
            out.push(range(index + 1, (end - index as u64 - 1) as u32));
        } else {
            out.push(*r);
        }
    }
    normalize(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(_: u32) -> bool {
        true
    }

    fn splice(at: u32, removed: u32, inserted: u32) -> RowEdit {
        RowEdit::Splice {
            at,
            removed,
            inserted,
        }
    }

    #[test]
    fn a_splice_above_inside_and_below_the_selection_shifts_it() {
        let sel = [range(10, 5)];
        // Above: everything moves down by the net insertion.
        assert_eq!(map_ranges(&splice(2, 1, 3), &sel), Some(vec![range(12, 5)]));
        // Inside: the removed rows leave, the inserted ones are not part
        // of it.
        assert_eq!(
            map_ranges(&splice(12, 1, 2), &sel),
            Some(vec![range(10, 2), range(14, 2)])
        );
        // Below: nothing moves.
        assert_eq!(map_ranges(&splice(20, 3, 0), &sel), Some(sel.to_vec()));
        // Over the whole selection: it is gone.
        assert_eq!(map_ranges(&splice(9, 7, 1), &sel), Some(vec![]));
    }

    #[test]
    fn a_move_carries_its_rows_and_shifts_the_rest() {
        // Rows 2..4 to after the removal's index 5: old 4..7 shift up.
        let edit = RowEdit::Move {
            from: 2,
            count: 2,
            to: 5,
        };
        let order: Vec<_> = (0..10).map(|i| map_index(&edit, i)).collect();
        let idx = |i: u32| Mapped::Index(i);
        assert_eq!(
            order,
            [0, 1, 5, 6, 2, 3, 4, 7, 8, 9].map(idx).to_vec(),
            "every row lands once"
        );
        assert_eq!(
            map_ranges(&edit, &[range(1, 4)]),
            Some(vec![range(1, 1), range(2, 1), range(5, 2)]).map(normalize)
        );
        // Up: rows 6..8 to 1.
        let edit = RowEdit::Move {
            from: 6,
            count: 2,
            to: 1,
        };
        let order: Vec<_> = (0..9).map(|i| map_index(&edit, i)).collect();
        assert_eq!(order, [0, 3, 4, 5, 6, 7, 1, 2, 8].map(idx).to_vec());
        assert_eq!(map_ranges(&edit, &[range(0, 9)]), Some(vec![range(0, 9)]));
    }

    #[test]
    fn a_reset_cannot_be_mapped_through() {
        let reset = RowEdit::Reset {
            count: 3,
            held: vec![],
        };
        assert_eq!(map_index(&reset, 0), Mapped::Unmappable);
        assert_eq!(map_ranges(&reset, &[range(0, 1)]), None);
    }

    #[test]
    fn the_log_maps_through_its_last_eight_edits_only() {
        let mut log = EditLog::new();
        log.record(splice(0, 0, 10));
        let at = log.revision();
        for _ in 0..EDIT_LOG_LEN {
            log.record(splice(0, 0, 1));
        }
        assert_eq!(log.map_index(at, 3), Mapped::Index(3 + EDIT_LOG_LEN as u32));
        log.record(splice(0, 0, 1));
        assert_eq!(log.map_index(at, 3), Mapped::Unmappable);
        assert_eq!(log.map_index(log.revision(), 3), Mapped::Index(3));
        assert_eq!(log.map_index(log.revision() + 1, 3), Mapped::Unmappable);
    }

    #[test]
    fn select_all_skips_disabled_rows_and_needs_multiple() {
        let mut enabled = |i: u32| i % 4 != 1;
        let mut s = SelectionModel::new(TableSelection::Multiple);
        let out = s.intent(SelectIntent::All, 8, &mut enabled);
        assert!(out.changed);
        assert_eq!(s.ranges(), [range(0, 1), range(2, 3), range(6, 2)]);
        let mut single = SelectionModel::new(TableSelection::Single);
        assert!(!single.intent(SelectIntent::All, 8, &mut enabled).changed);
    }

    #[test]
    fn arrows_skip_disabled_rows_and_shift_extends_from_the_anchor() {
        let mut enabled = |i: u32| i != 3;
        let mut s = SelectionModel::new(TableSelection::Multiple);
        let down = |extend| SelectIntent::Move {
            step: RowStep::Down,
            extend,
        };
        // No lead: Down starts at the first enabled row.
        assert_eq!(s.intent(down(false), 10, &mut enabled).scroll_to, Some(0));
        s.intent(down(false), 10, &mut enabled);
        s.intent(down(false), 10, &mut enabled);
        assert_eq!((s.ranges(), s.lead()), (&[range(2, 1)][..], Some(2)));
        // Down skips row 3.
        s.intent(down(false), 10, &mut enabled);
        assert_eq!(s.lead(), Some(4));
        // Shift-Down twice from 4, then Shift-Up three times past 4.
        s.intent(down(true), 10, &mut enabled);
        s.intent(down(true), 10, &mut enabled);
        assert_eq!(s.ranges(), [range(4, 3)]);
        let up = SelectIntent::Move {
            step: RowStep::Up,
            extend: true,
        };
        for _ in 0..3 {
            s.intent(up, 10, &mut enabled);
        }
        // The anchor is 4; the lead went 5, 4, 2 (skipping 3): rows 2 to 4
        // less the disabled 3.
        assert_eq!(s.lead(), Some(2));
        assert_eq!(s.ranges(), [range(2, 1), range(4, 1)]);
        // End and Home.
        let end = SelectIntent::Move {
            step: RowStep::End,
            extend: false,
        };
        assert_eq!(s.intent(end, 10, &mut all).scroll_to, Some(9));
        let page_up = SelectIntent::Move {
            step: RowStep::PageUp(4),
            extend: false,
        };
        s.intent(page_up, 10, &mut all);
        assert_eq!(s.ranges(), [range(5, 1)]);
    }

    #[test]
    fn a_table_that_does_not_select_moves_only_its_lead() {
        let mut s = SelectionModel::new(TableSelection::None);
        let out = s.intent(
            SelectIntent::Move {
                step: RowStep::Down,
                extend: true,
            },
            3,
            &mut all,
        );
        assert!(out.changed);
        assert!(s.is_empty());
        assert_eq!(s.lead(), Some(0));
    }

    #[test]
    fn toggle_lead_adds_and_removes_one_row() {
        let mut s = SelectionModel::new(TableSelection::Multiple);
        s.set(vec![range(0, 5)], Some(2), &mut all);
        s.intent(SelectIntent::ToggleLead, 5, &mut all);
        assert_eq!(s.ranges(), [range(0, 2), range(3, 2)]);
        s.intent(SelectIntent::ToggleLead, 5, &mut all);
        assert_eq!(s.ranges(), [range(0, 5)]);
    }

    #[test]
    fn a_native_selection_loses_its_disabled_rows_and_asks_for_an_answer() {
        let mut s = SelectionModel::new(TableSelection::Multiple);
        assert!(s.native(vec![range(0, 4)], Some(3), &mut |i| i != 2));
        assert_eq!(s.ranges(), [range(0, 2), range(3, 1)]);
        assert!(!s.native(vec![range(5, 1)], Some(5), &mut all));
        let mut single = SelectionModel::new(TableSelection::Single);
        assert!(single.native(vec![range(0, 3)], Some(1), &mut all));
        assert_eq!(single.ranges(), [range(1, 1)]);
    }

    #[test]
    fn the_selection_follows_edits() {
        let mut s = SelectionModel::new(TableSelection::Multiple);
        s.set(vec![range(4, 2)], Some(5), &mut all);
        s.apply_edit(&splice(0, 0, 1));
        assert_eq!((s.ranges(), s.lead()), (&[range(5, 2)][..], Some(6)));
        s.apply_edit(&splice(6, 1, 0));
        assert_eq!((s.ranges(), s.lead()), (&[range(5, 1)][..], None));
    }
}
