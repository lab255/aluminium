//! The key index of a list or table (`WAVE6.md` §2.1, "Identity and
//! position", and §3.2): the keys in order, one [`RowId`] per key, and the
//! diff that turns a new order of keys into the edits a backend applies.
//!
//! - **An id lasts as long as its key is in the model.** A move, a sort, a
//!   filter that keeps the key and a reset that keeps it all keep the id; a
//!   key removed and added again later gets a new one. Ids are never
//!   reused.
//! - **The diff** trims the common prefix and suffix first, then diffs the
//!   middle by key. Kept keys in the same relative order become splices
//!   (at most [`MAX_SPLICES`] of them); anything else (a sort, a large
//!   change) becomes one `Reset`. The edits never send a kept key as a
//!   removal and an insertion.
//!
//! Memory: two words a row (the key, if it is a `u64`, and its id). Ids
//! are handed out in ascending order, so while no move or reset has
//! reordered them a position is a binary search; only then is the map from
//! id to position built, when first asked for, and dropped at the next
//! edit (`WAVE6.md` §3.8: 64 bytes a row).

use crate::protocol::{RowEdit, RowId};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

/// The most splices one diff sends before it sends a `Reset` instead: the
/// edit log maps late events through its last
/// [`EDIT_LOG_LEN`](super::EDIT_LOG_LEN) edits, so more would make every
/// late event unmappable anyway.
pub const MAX_SPLICES: usize = super::EDIT_LOG_LEN;

/// The keys of a row model in order, and their ids.
#[derive(Debug)]
pub struct RowKeys<K> {
    keys: Vec<K>,
    ids: Vec<RowId>,
    next_id: u64,
    /// Where each id is, built when first asked for after an edit, if the
    /// ids are not in ascending order.
    positions: RefCell<Option<HashMap<RowId, u32>>>,
    /// Whether the ids are in ascending order, found when first asked for
    /// after an edit.
    sorted: std::cell::Cell<Option<bool>>,
    /// The ids splices removed since [`RowKeys::take_removed`]; `None`
    /// once a reset removed some, which it does not list.
    removed: Option<Vec<RowId>>,
    /// The ids in the order they had before the last reset, until taken.
    before_reset: Vec<RowId>,
}

impl<K> Default for RowKeys<K> {
    fn default() -> Self {
        Self {
            keys: Vec::new(),
            ids: Vec::new(),
            next_id: 0,
            positions: RefCell::new(None),
            sorted: std::cell::Cell::new(None),
            removed: Some(Vec::new()),
            before_reset: Vec::new(),
        }
    }
}

impl<K: Eq + Hash + Clone> RowKeys<K> {
    pub fn new() -> Self {
        Self::default()
    }

    /// No rows, with ids going on after `last`: a core that takes over a
    /// widget never gives an id the backend had for another key.
    pub fn continuing(last: u64) -> Self {
        Self {
            next_id: last,
            ..Self::default()
        }
    }

    /// The last id given.
    pub fn last_id(&self) -> u64 {
        self.next_id
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn keys(&self) -> &[K] {
        &self.keys
    }

    pub fn ids(&self) -> &[RowId] {
        &self.ids
    }

    pub fn key(&self, index: u32) -> Option<&K> {
        self.keys.get(index as usize)
    }

    pub fn id(&self, index: u32) -> Option<RowId> {
        self.ids.get(index as usize).copied()
    }

    fn fresh(&mut self) -> RowId {
        self.next_id += 1;
        RowId(self.next_id)
    }

    fn edited(&mut self) {
        *self.positions.get_mut() = None;
        self.sorted.set(None);
    }

    /// The ids removed since the last call, or `None` if a reset removed
    /// some (any id may have gone); the log starts again.
    pub fn take_removed(&mut self) -> Option<Vec<RowId>> {
        self.removed.replace(Vec::new())
    }

    /// The ids as they were in order before the last reset, once.
    pub(super) fn take_before_reset(&mut self) -> Vec<RowId> {
        std::mem::take(&mut self.before_reset)
    }

    /// Whether an index of every row's position is built (tests: an edit
    /// of a few rows builds none).
    #[cfg(test)]
    pub(crate) fn indexed(&self) -> bool {
        self.positions.borrow().is_some()
    }

    /// Where `id` is now; `None` once its key has left.
    pub fn position(&self, id: RowId) -> Option<u32> {
        let sorted = self.sorted.get().unwrap_or_else(|| {
            let sorted = self.ids.windows(2).all(|w| w[0] < w[1]);
            self.sorted.set(Some(sorted));
            sorted
        });
        if sorted {
            return self.ids.binary_search(&id).ok().map(|i| i as u32);
        }
        let mut positions = self.positions.borrow_mut();
        let map = positions.get_or_insert_with(|| {
            self.ids
                .iter()
                .enumerate()
                .map(|(i, id)| (*id, i as u32))
                .collect()
        });
        map.get(&id).copied()
    }

    /// Where `key` is now. Linear: for the rare lookup by key.
    pub fn index_of(&self, key: &K) -> Option<u32> {
        self.keys.iter().position(|k| k == key).map(|i| i as u32)
    }

    /// Insert `keys` at `at`: one `Splice`.
    pub fn insert(&mut self, at: u32, keys: Vec<K>) -> RowEdit {
        self.splice(at, 0, keys)
    }

    /// Replace `removed` keys at `at` with `keys`: one `Splice`. Every key
    /// inserted gets a new id, even one that was removed here: a splice
    /// says the rows are new.
    pub fn splice(&mut self, at: u32, removed: u32, keys: Vec<K>) -> RowEdit {
        let (start, end) = (at as usize, at as usize + removed as usize);
        let inserted = keys.len() as u32;
        let ids: Vec<RowId> = (0..keys.len()).map(|_| self.fresh()).collect();
        self.keys.splice(start..end, keys);
        let gone = self.ids.splice(start..end, ids);
        match &mut self.removed {
            Some(removed) => removed.extend(gone),
            None => drop(gone),
        }
        self.edited();
        RowEdit::Splice {
            at,
            removed,
            inserted,
        }
    }

    /// Replace `removed` keys at `at` with `keys`, as a store's splice:
    /// a key both removed and inserted here keeps its id (and so its
    /// selection), as §2.1 asks of a key that stays. Without such a key it
    /// is one `Splice`; with them, the splices around the kept keys while
    /// they keep their order, and otherwise one `Reset`.
    pub fn splice_keeping(
        &mut self,
        at: u32,
        removed: u32,
        keys: Vec<K>,
        held: &dyn Fn(RowId) -> bool,
    ) -> Vec<RowEdit> {
        let (start, end) = (at as usize, at as usize + removed as usize);
        let old_index: HashMap<&K, usize> = self.keys[start..end]
            .iter()
            .enumerate()
            .map(|(i, k)| (k, start + i))
            .collect();
        let mut seen: HashSet<usize> = HashSet::new();
        let kept: Vec<Option<usize>> = keys
            .iter()
            .map(|k| old_index.get(k).copied().filter(|i| seen.insert(*i)))
            .collect();
        drop(old_index);
        if kept.iter().all(Option::is_none) {
            return vec![self.splice(at, removed, keys)];
        }
        let in_order = kept
            .iter()
            .flatten()
            .try_fold(None::<usize>, |last, &i| match last {
                Some(l) if i <= l => None,
                _ => Some(Some(i)),
            })
            .is_some();
        if in_order {
            if let Some(edits) = self.splices(&(start..end), &keys, &(0..keys.len()), &kept) {
                return edits;
            }
        }
        let mut all = self.keys.clone();
        all.splice(start..end, keys);
        vec![self.reset(all, held)]
    }

    /// Move `count` keys from `from` to `to` (counted after the removal):
    /// one `Move`; the keys keep their ids.
    pub fn move_rows(&mut self, from: u32, count: u32, to: u32) -> RowEdit {
        let (start, end) = (from as usize, from as usize + count as usize);
        let keys: Vec<K> = self.keys.drain(start..end).collect();
        let ids: Vec<RowId> = self.ids.drain(start..end).collect();
        self.keys.splice(to as usize..to as usize, keys);
        self.ids.splice(to as usize..to as usize, ids);
        self.edited();
        RowEdit::Move { from, count, to }
    }

    /// Make `new` the keys, by the diff (see the module). `held` is what
    /// the backend holds: a `Reset` names the new index of each of those
    /// that stays. Returns the edits, oldest first: none if nothing
    /// changed. Keys must be unique; a repeated key's later rows are new
    /// rows with ids of their own.
    pub fn diff(&mut self, new: Vec<K>, held: &dyn Fn(RowId) -> bool) -> Vec<RowEdit> {
        let (n, m) = (self.keys.len(), new.len());
        let prefix = self
            .keys
            .iter()
            .zip(&new)
            .take_while(|(a, b)| a == b)
            .count();
        let suffix = self.keys[prefix..]
            .iter()
            .rev()
            .zip(new[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let (old_mid, new_mid) = (prefix..n - suffix, prefix..m - suffix);
        if old_mid.is_empty() && new_mid.is_empty() {
            // Same keys, same order. Repeated keys could still differ in
            // count only if the lengths did, which they do not here.
            return Vec::new();
        }
        if old_mid.is_empty() || new_mid.is_empty() {
            let keys = new[new_mid.clone()].to_vec();
            return vec![self.splice(prefix as u32, old_mid.len() as u32, keys)];
        }
        // The middle, by key.
        let old_index: HashMap<&K, usize> = self.keys[old_mid.clone()]
            .iter()
            .enumerate()
            .map(|(i, k)| (k, i + prefix))
            .collect();
        let mut seen: HashSet<usize> = HashSet::with_capacity(new_mid.len());
        // For each new middle key, the old index it keeps, if any.
        let kept: Vec<Option<usize>> = new[new_mid.clone()]
            .iter()
            .map(|k| old_index.get(k).copied().filter(|i| seen.insert(*i)))
            .collect();
        let in_order = kept
            .iter()
            .flatten()
            .try_fold(None::<usize>, |last, &i| match last {
                Some(l) if i <= l => None,
                _ => Some(Some(i)),
            })
            .is_some();
        if in_order {
            if let Some(edits) = self.splices(&old_mid, &new, &new_mid, &kept) {
                return edits;
            }
        }
        // A sort or a large change: one reset that keeps each kept key's
        // id.
        let ids_by_old: HashMap<usize, RowId> =
            kept.iter().flatten().map(|&i| (i, self.ids[i])).collect();
        let mut ids: Vec<RowId> = Vec::with_capacity(m);
        ids.extend_from_slice(&self.ids[..prefix]);
        for k in &kept {
            let id = match k {
                Some(i) => ids_by_old[i],
                None => self.fresh(),
            };
            ids.push(id);
        }
        ids.extend_from_slice(&self.ids[n - suffix..]);
        let held: Vec<(RowId, u32)> = ids
            .iter()
            .enumerate()
            .filter(|(_, id)| held(**id))
            .map(|(i, id)| (*id, i as u32))
            .collect();
        self.keys = new;
        self.before_reset = std::mem::replace(&mut self.ids, ids);
        self.removed = None;
        self.edited();
        vec![RowEdit::Reset {
            count: m as u32,
            held,
        }]
    }

    /// The middle as splices, if its kept keys are in order and it takes
    /// at most [`MAX_SPLICES`]; `None` (and nothing changed) otherwise.
    fn splices(
        &mut self,
        old_mid: &std::ops::Range<usize>,
        new: &[K],
        new_mid: &std::ops::Range<usize>,
        kept: &[Option<usize>],
    ) -> Option<Vec<RowEdit>> {
        // Plan the runs first: (old start, removed, new start, inserted).
        let mut plan: Vec<(usize, usize, usize, usize)> = Vec::new();
        let (mut o, mut j) = (old_mid.start, 0usize);
        loop {
            let next_kept = kept[j..].iter().position(|k| k.is_some()).map(|p| p + j);
            let (old_to, new_to) = match next_kept {
                Some(p) => (kept[p].expect("kept"), p),
                None => (old_mid.end, kept.len()),
            };
            let (removed, inserted) = (old_to - o, new_to - j);
            if removed > 0 || inserted > 0 {
                plan.push((o, removed, new_mid.start + j, inserted));
                if plan.len() > MAX_SPLICES {
                    return None;
                }
            }
            match next_kept {
                Some(p) => {
                    o = old_to + 1;
                    j = p + 1;
                }
                None => break,
            }
        }
        // Apply them in order; each `at` is in the model as it is by then:
        // the earlier runs have made the old rows before it new ones.
        let mut shift: isize = 0;
        let mut edits = Vec::with_capacity(plan.len());
        for (old_start, removed, new_start, inserted) in plan {
            let at = (old_start as isize + shift) as u32;
            let keys = new[new_start..new_start + inserted].to_vec();
            edits.push(self.splice(at, removed as u32, keys));
            shift += inserted as isize - removed as isize;
        }
        Some(edits)
    }

    /// Replace every key with `new`, as one `Reset` that keeps the ids of
    /// the keys that stay. For a store's `set_all`.
    pub fn reset(&mut self, new: Vec<K>, held: &dyn Fn(RowId) -> bool) -> RowEdit {
        let old: HashMap<&K, RowId> = self
            .keys
            .iter()
            .zip(&self.ids)
            .map(|(k, id)| (k, *id))
            .collect();
        let mut used = HashSet::new();
        let kept: Vec<Option<RowId>> = new
            .iter()
            .map(|k| old.get(k).copied().filter(|id| used.insert(*id)))
            .collect();
        drop(old);
        let ids: Vec<RowId> = kept
            .into_iter()
            .map(|id| id.unwrap_or_else(|| self.fresh()))
            .collect();
        let held: Vec<(RowId, u32)> = ids
            .iter()
            .enumerate()
            .filter(|(_, id)| held(**id))
            .map(|(i, id)| (*id, i as u32))
            .collect();
        let count = new.len() as u32;
        self.keys = new;
        self.before_reset = std::mem::replace(&mut self.ids, ids);
        self.removed = None;
        self.edited();
        RowEdit::Reset { count, held }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A tiny deterministic generator: xorshift64*.
    pub(crate) struct Rng(u64);
    impl Rng {
        pub(crate) fn new(seed: u64) -> Self {
            Self(seed.max(1))
        }
        pub(crate) fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.0 = x;
            x.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }
        pub(crate) fn below(&mut self, n: usize) -> usize {
            if n == 0 {
                0
            } else {
                (self.next() % n as u64) as usize
            }
        }
    }

    /// The backend's side: a list of ids that applies the edits.
    fn apply(model: &mut Vec<Option<RowId>>, edit: &RowEdit) {
        match *edit {
            RowEdit::Splice {
                at,
                removed,
                inserted,
            } => {
                let at = at as usize;
                model.splice(at..at + removed as usize, (0..inserted).map(|_| None));
            }
            RowEdit::Move { from, count, to } => {
                let moved: Vec<_> = model
                    .drain(from as usize..(from + count) as usize)
                    .collect();
                model.splice(to as usize..to as usize, moved);
            }
            RowEdit::Reset { count, ref held } => {
                let mut fresh = vec![None; count as usize];
                for (id, at) in held {
                    fresh[*at as usize] = Some(*id);
                }
                *model = fresh;
            }
        }
    }

    #[test]
    fn trims_prefix_and_suffix_and_splices_the_middle() {
        let mut keys = RowKeys::new();
        assert_eq!(
            keys.diff(vec![1, 2, 3, 4, 5], &|_| false),
            [RowEdit::Splice {
                at: 0,
                removed: 0,
                inserted: 5
            }]
        );
        let before: Vec<RowId> = keys.ids().to_vec();
        // Replace 3 with 9: one splice in the middle; 1, 2, 4, 5 keep ids.
        let edits = keys.diff(vec![1, 2, 9, 4, 5], &|_| false);
        assert_eq!(
            edits,
            [RowEdit::Splice {
                at: 2,
                removed: 1,
                inserted: 1
            }]
        );
        assert_eq!(keys.ids()[..2], before[..2]);
        assert_eq!(keys.ids()[3..], before[3..]);
        assert_ne!(keys.ids()[2], before[2]);
        // Two holes: two splices, positions as the model is by then.
        let edits = keys.diff(vec![0, 1, 2, 4, 6, 5], &|_| false);
        assert_eq!(
            edits,
            [
                RowEdit::Splice {
                    at: 0,
                    removed: 0,
                    inserted: 1
                },
                RowEdit::Splice {
                    at: 3,
                    removed: 1,
                    inserted: 0
                },
                RowEdit::Splice {
                    at: 4,
                    removed: 0,
                    inserted: 1
                },
            ]
        );
        assert_eq!(keys.keys(), [0, 1, 2, 4, 6, 5]);
    }

    #[test]
    fn a_sort_is_one_reset_that_keeps_every_id_and_names_the_held_rows() {
        let mut keys = RowKeys::new();
        keys.diff((0..10).collect(), &|_| false);
        let ids: Vec<RowId> = keys.ids().to_vec();
        let held = [ids[3], ids[7]];
        let edits = keys.diff((0..10).rev().collect(), &|id| held.contains(&id));
        assert_eq!(
            edits,
            [RowEdit::Reset {
                count: 10,
                held: vec![(ids[7], 2), (ids[3], 6)]
            }]
        );
        let mut reversed = ids.clone();
        reversed.reverse();
        assert_eq!(keys.ids(), reversed);
        assert_eq!(keys.position(ids[0]), Some(9));
    }

    #[test]
    fn a_key_removed_and_added_again_later_gets_a_new_id() {
        let mut keys = RowKeys::new();
        keys.diff(vec!["a", "b"], &|_| false);
        let b = keys.id(1).unwrap();
        keys.diff(vec!["a"], &|_| false);
        keys.diff(vec!["a", "b"], &|_| false);
        assert_ne!(keys.id(1), Some(b));
        assert_eq!(keys.position(b), None);
    }

    /// 10,000 random edits: the backend's model, fed only the edits, keeps
    /// the id of every row it held where the core has it, and its length;
    /// and the core's ids follow the keys (a kept key keeps its id).
    #[test]
    fn ten_thousand_random_diffs_keep_the_backend_in_step() {
        let mut rng = Rng::new(0x5eed);
        let mut keys: RowKeys<u32> = RowKeys::new();
        let mut backend: Vec<Option<RowId>> = Vec::new();
        let mut current: Vec<u32> = Vec::new();
        let mut next_key = 0u32;
        let mut by_key: HashMap<u32, RowId> = HashMap::new();
        for round in 0..10_000 {
            let mut new = current.clone();
            match rng.below(6) {
                0 => {
                    let at = rng.below(new.len() + 1);
                    for _ in 0..1 + rng.below(4) {
                        next_key += 1;
                        new.insert(at, next_key);
                    }
                }
                1 if !new.is_empty() => {
                    let at = rng.below(new.len());
                    let n = (1 + rng.below(3)).min(new.len() - at);
                    new.drain(at..at + n);
                }
                2 if new.len() > 1 => {
                    let a = rng.below(new.len());
                    let b = rng.below(new.len());
                    new.swap(a, b);
                }
                3 => {
                    // Scattered changes.
                    for _ in 0..rng.below(12) {
                        if !new.is_empty() && rng.below(2) == 0 {
                            let at = rng.below(new.len());
                            new.remove(at);
                        } else {
                            next_key += 1;
                            new.insert(rng.below(new.len() + 1), next_key);
                        }
                    }
                }
                4 if round % 50 == 0 => new.sort_by_key(|k| std::cmp::Reverse(*k)),
                _ => {}
            }
            let held: HashSet<RowId> = backend.iter().flatten().copied().collect();
            let edits = keys.diff(new.clone(), &|id| held.contains(&id));
            for edit in &edits {
                apply(&mut backend, edit);
            }
            assert_eq!(backend.len(), new.len());
            assert_eq!(keys.keys(), new.as_slice());
            // Every row the backend still holds is the core's row there.
            for (i, slot) in backend.iter_mut().enumerate() {
                if let Some(id) = slot {
                    assert_eq!(keys.id(i as u32), Some(*id), "round {round} row {i}");
                }
                // Put some rows, as a RowsVisible answer would.
                if rng.below(3) == 0 {
                    *slot = keys.id(i as u32);
                }
            }
            // A kept key keeps its id; a key seen before but gone between
            // gets a new one.
            let present: HashSet<u32> = new.iter().copied().collect();
            for (i, k) in new.iter().enumerate() {
                let id = keys.id(i as u32).unwrap();
                if let Some(old) = by_key.get(k) {
                    assert_eq!(*old, id, "kept key {k} kept its id");
                }
                by_key.insert(*k, id);
            }
            by_key.retain(|k, _| present.contains(k));
            current = new;
        }
    }
}
