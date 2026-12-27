//! [`RowStore`]: large data that changes in place, where an update costs
//! what changed and not the length (`WAVE6.md` §3.2).
//!
//! Each edit is recorded as a splice, a move or a changed row, and handed
//! to every list or table that shows the store, which turns it into one
//! `EditRows` (or one `PutRows` for a changed row it has built, and
//! nothing for one it has not). The store is UI-thread only; from another
//! thread an app uses `UiHandle::run_on_ui`, as for any signal.

use crate::reactive::{signal, Signal};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ops::{Bound, Range, RangeBounds};
use std::rc::{Rc, Weak};

/// One recorded edit of a [`RowStore`], as a table reads it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum StoreEdit {
    /// `removed` rows at `at` replaced by `inserted` new ones.
    Splice {
        at: usize,
        removed: usize,
        inserted: usize,
    },
    /// `count` rows from `from` to `to` (counted after the removal).
    Move {
        from: usize,
        count: usize,
        to: usize,
    },
    /// The row at `index` has new content and the same key.
    Changed(usize),
    /// Every row replaced: keys that stay keep their rows.
    All,
}

/// One edit as a reader keeps it: a splice's new keys and a reset's keys
/// are read when the edit is made, so a batch of edits replays against
/// the rows each edit saw, not the final ones.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum KeyedEdit<K> {
    Splice {
        at: usize,
        removed: usize,
        keys: Vec<K>,
    },
    Move {
        from: usize,
        count: usize,
        to: usize,
    },
    Changed(usize),
    All(Vec<K>),
}

/// Something that reads a store's edits as they are made.
pub(crate) trait StoreReader<T> {
    /// `edit` was just made; `items` are the rows after it.
    fn edit(&self, edit: &StoreEdit, items: &[T]);
}

/// Edits waiting for one reader, with their keys.
pub(crate) struct Inbox<T, K> {
    key: Rc<dyn Fn(&T) -> K>,
    queue: RefCell<VecDeque<KeyedEdit<K>>>,
}

impl<T, K> Inbox<T, K> {
    pub(crate) fn drain(&self) -> Vec<KeyedEdit<K>> {
        self.queue.borrow_mut().drain(..).collect()
    }

    pub(crate) fn clear(&self) {
        self.queue.borrow_mut().clear();
    }
}

impl<T, K> StoreReader<T> for Inbox<T, K> {
    fn edit(&self, edit: &StoreEdit, items: &[T]) {
        let keyed = match *edit {
            StoreEdit::Splice {
                at,
                removed,
                inserted,
            } => KeyedEdit::Splice {
                at,
                removed,
                keys: items[at..at + inserted]
                    .iter()
                    .map(|t| (self.key)(t))
                    .collect(),
            },
            StoreEdit::Move { from, count, to } => KeyedEdit::Move { from, count, to },
            StoreEdit::Changed(i) => KeyedEdit::Changed(i),
            StoreEdit::All => KeyedEdit::All(items.iter().map(|t| (self.key)(t)).collect()),
        };
        self.queue.borrow_mut().push_back(keyed);
    }
}

struct Inner<T> {
    items: Vec<T>,
    readers: Vec<Weak<dyn StoreReader<T>>>,
}

/// Rows of `T` that change in place: `RowStore<T>` is cheap to clone (a
/// handle), UI thread only. Give it to [`Table::from_store`] or
/// [`List::from_store`]; each edit then costs what it changed.
///
/// [`Table::from_store`]: crate::components::content::Table::from_store
/// [`List::from_store`]: crate::components::content::List::from_store
///
/// ```
/// use aluminium_core::rows::RowStore;
///
/// let store = RowStore::new(vec![1, 2, 3]);
/// store.update(1, |n| *n = 20);
/// store.splice(0..1, [10, 11]);
/// assert_eq!(store.with(|rows| rows.to_vec()), [10, 11, 20, 3]);
/// ```
pub struct RowStore<T: 'static> {
    inner: Rc<RefCell<Inner<T>>>,
    /// Raised on every edit: what a reader's effect tracks.
    version: Signal<u64>,
}

impl<T: 'static> RowStore<T> {
    /// Tells this store, and its clones, from every other.
    pub(crate) fn model(&self) -> crate::controls::Model {
        crate::controls::Model::Signal(self.version.key())
    }
}

impl<T: 'static> Clone for RowStore<T> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            version: self.version,
        }
    }
}

fn bounds(range: impl RangeBounds<usize>, len: usize) -> Range<usize> {
    let start = match range.start_bound() {
        Bound::Included(s) => *s,
        Bound::Excluded(s) => s + 1,
        Bound::Unbounded => 0,
    };
    let end = match range.end_bound() {
        Bound::Included(e) => e + 1,
        Bound::Excluded(e) => *e,
        Bound::Unbounded => len,
    };
    assert!(
        start <= end && end <= len,
        "RowStore: range {start}..{end} out of 0..{len}"
    );
    start..end
}

impl<T: 'static> RowStore<T> {
    /// A store holding `items`.
    pub fn new(items: Vec<T>) -> Self {
        Self {
            inner: Rc::new(RefCell::new(Inner {
                items,
                readers: Vec::new(),
            })),
            version: signal(0),
        }
    }

    fn record(&self, edit: StoreEdit) {
        let readers: Vec<Rc<dyn StoreReader<T>>> = {
            let mut inner = self.inner.borrow_mut();
            inner.readers.retain(|r| r.strong_count() > 0);
            inner.readers.iter().filter_map(Weak::upgrade).collect()
        };
        {
            let inner = self.inner.borrow();
            for reader in &readers {
                reader.edit(&edit, &inner.items);
            }
        }
        self.version.update(|v| *v += 1);
    }

    /// A new reader: it receives every edit made from now on, keyed by
    /// `key` as it is made.
    pub(crate) fn subscribe<K: 'static>(&self, key: Rc<dyn Fn(&T) -> K>) -> Rc<Inbox<T, K>> {
        let inbox = Rc::new(Inbox {
            key,
            queue: RefCell::default(),
        });
        let reader: Rc<dyn StoreReader<T>> = inbox.clone();
        self.inner.borrow_mut().readers.push(Rc::downgrade(&reader));
        inbox
    }

    /// Tracks every edit (for a reader's effect).
    pub(crate) fn track(&self) {
        self.version.get();
    }

    pub fn len(&self) -> usize {
        self.inner.borrow().items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// A clone of the row at `index`.
    pub fn get(&self, index: usize) -> Option<T>
    where
        T: Clone,
    {
        self.inner.borrow().items.get(index).cloned()
    }

    /// Read the rows. Not tracked: the lists that show the store follow it
    /// on their own.
    pub fn with<R>(&self, f: impl FnOnce(&[T]) -> R) -> R {
        f(&self.inner.borrow().items)
    }

    /// Read row `index`, if there is one.
    pub(crate) fn with_row<R>(&self, index: usize, f: impl FnOnce(&T) -> R) -> Option<R> {
        self.inner.borrow().items.get(index).map(f)
    }

    pub fn push(&self, item: T) {
        let at = self.len();
        self.inner.borrow_mut().items.push(item);
        self.record(StoreEdit::Splice {
            at,
            removed: 0,
            inserted: 1,
        });
    }

    pub fn extend(&self, items: impl IntoIterator<Item = T>) {
        let at = self.len();
        self.inner.borrow_mut().items.extend(items);
        let inserted = self.len() - at;
        if inserted > 0 {
            self.record(StoreEdit::Splice {
                at,
                removed: 0,
                inserted,
            });
        }
    }

    pub fn insert(&self, index: usize, item: T) {
        self.inner.borrow_mut().items.insert(index, item);
        self.record(StoreEdit::Splice {
            at: index,
            removed: 0,
            inserted: 1,
        });
    }

    pub fn remove(&self, index: usize) -> T {
        let item = self.inner.borrow_mut().items.remove(index);
        self.record(StoreEdit::Splice {
            at: index,
            removed: 1,
            inserted: 0,
        });
        item
    }

    /// Replace the rows in `range` with `items`.
    pub fn splice(&self, range: impl RangeBounds<usize>, items: impl IntoIterator<Item = T>) {
        let range = bounds(range, self.len());
        let before = self.len();
        let removed = range.len();
        drop(self.inner.borrow_mut().items.splice(range.clone(), items));
        let inserted = self.len() + removed - before;
        if removed > 0 || inserted > 0 {
            self.record(StoreEdit::Splice {
                at: range.start,
                removed,
                inserted,
            });
        }
    }

    /// Change row `index` in place. Its key must stay the same; the lists
    /// showing it rebuild that row only, and only if they have built it.
    pub fn update(&self, index: usize, f: impl FnOnce(&mut T)) {
        {
            let mut inner = self.inner.borrow_mut();
            let len = inner.items.len();
            let item = inner
                .items
                .get_mut(index)
                .unwrap_or_else(|| panic!("RowStore::update: row {index} of {len}"));
            f(item);
        }
        self.record(StoreEdit::Changed(index));
    }

    /// Move `count` rows from `from` to `to`, where `to` counts after the
    /// rows are taken out.
    pub fn move_row(&self, from: usize, count: usize, to: usize) {
        if count == 0 {
            return;
        }
        {
            let mut inner = self.inner.borrow_mut();
            let moved: Vec<T> = inner.items.drain(from..from + count).collect();
            assert!(to <= inner.items.len(), "RowStore::move_row: to {to}");
            inner.items.splice(to..to, moved);
        }
        if from != to {
            self.record(StoreEdit::Move { from, count, to });
        }
    }

    /// Replace every row: keys that stay keep their rows' state and
    /// selection (one `Reset`).
    pub fn set_all(&self, items: Vec<T>) {
        self.inner.borrow_mut().items = items;
        self.record(StoreEdit::All);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_edit_reaches_every_reader_in_order_with_the_keys_it_saw() {
        let store = RowStore::new(vec![1, 2, 3]);
        let key: Rc<dyn Fn(&i32) -> i32> = Rc::new(|n| *n);
        let a = store.subscribe(key.clone());
        store.push(4);
        let b = store.subscribe(key);
        store.update(0, |n| *n = 10);
        store.move_row(0, 1, 3);
        store.splice(1..=2, [7]);
        // Removed before anyone reads: the push still saw its key.
        store.remove(2);
        store.set_all(vec![]);
        assert_eq!(
            a.drain(),
            [
                KeyedEdit::Splice {
                    at: 3,
                    removed: 0,
                    keys: vec![4]
                },
                KeyedEdit::Changed(0),
                KeyedEdit::Move {
                    from: 0,
                    count: 1,
                    to: 3
                },
                KeyedEdit::Splice {
                    at: 1,
                    removed: 2,
                    keys: vec![7]
                },
                KeyedEdit::Splice {
                    at: 2,
                    removed: 1,
                    keys: vec![]
                },
                KeyedEdit::All(vec![]),
            ]
        );
        assert_eq!(b.drain().len(), 5);
        drop(a);
        store.push(1);
        assert_eq!(store.inner.borrow().readers.len(), 1);
    }
}
