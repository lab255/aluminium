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
    Move { from: usize, count: usize, to: usize },
    /// The row at `index` has new content and the same key.
    Changed(usize),
    /// Every row replaced: keys that stay keep their rows.
    All,
}

/// Edits waiting for one reader.
pub(crate) type Inbox = Rc<RefCell<VecDeque<StoreEdit>>>;

struct Inner<T> {
    items: Vec<T>,
    readers: Vec<Weak<RefCell<VecDeque<StoreEdit>>>>,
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
        {
            let mut inner = self.inner.borrow_mut();
            inner.readers.retain(|r| match r.upgrade() {
                Some(inbox) => {
                    inbox.borrow_mut().push_back(edit.clone());
                    true
                }
                None => false,
            });
        }
        self.version.update(|v| *v += 1);
    }

    /// A new reader: it receives every edit made from now on.
    pub(crate) fn subscribe(&self) -> Inbox {
        let inbox: Inbox = Rc::default();
        self.inner
            .borrow_mut()
            .readers
            .push(Rc::downgrade(&inbox));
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
    fn every_edit_reaches_every_reader_in_order() {
        let store = RowStore::new(vec![1, 2, 3]);
        let a = store.subscribe();
        store.push(4);
        let b = store.subscribe();
        store.update(0, |n| *n = 10);
        store.move_row(0, 1, 3);
        store.splice(1..=2, [7]);
        store.set_all(vec![]);
        assert_eq!(
            a.borrow().iter().cloned().collect::<Vec<_>>(),
            [
                StoreEdit::Splice {
                    at: 3,
                    removed: 0,
                    inserted: 1
                },
                StoreEdit::Changed(0),
                StoreEdit::Move {
                    from: 0,
                    count: 1,
                    to: 3
                },
                StoreEdit::Splice {
                    at: 1,
                    removed: 2,
                    inserted: 1
                },
                StoreEdit::All,
            ]
        );
        assert_eq!(b.borrow().len(), 4);
        drop(a);
        store.push(1);
        assert_eq!(store.inner.borrow().readers.len(), 1);
    }
}
