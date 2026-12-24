//! The table's `GListModel` (`WAVE6.md` §3.4's GTK column): a model of
//! [`RowItem`]s that makes an object for a position when GTK asks for one,
//! and gives out the same object while it is referenced. It holds no row
//! content: a bound cell reads its row from the table's state by the
//! item's index, which follows the row through every edit.
//!
//! `items-changed` is emitted only when an edit is applied
//! ([`RowsModel::splice`], [`RowsModel::move_rows`], [`RowsModel::reset`]),
//! never from a query, so GTK's count always equals the table state's. A
//! `Reset` keeps the objects of the rows it keeps, at their new index.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use aluminium_core::protocol::RowId;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;

/// The index of an item whose row left the model.
pub(super) const GONE: u32 = u32::MAX;

mod item_imp {
    use super::*;

    #[derive(Default)]
    pub struct RowItem {
        pub(super) index: Cell<u32>,
        /// The cell widgets bound to this item, one per column (GTK binds
        /// and unbinds them; [`super::RowItem::bind_cell`]).
        pub(super) cells: RefCell<Vec<glib::WeakRef<gtk4::Widget>>>,
        /// The list item (a `GtkListItem` or `GtkColumnViewRow`) bound to
        /// it, for the row's own accessibility and selectability.
        pub(super) row: RefCell<Option<glib::WeakRef<glib::Object>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RowItem {
        const NAME: &'static str = "AluminiumTableRow";
        type Type = super::RowItem;
    }

    impl ObjectImpl for RowItem {}
}

glib::wrapper! {
    /// One position of the model. See the module documentation.
    pub struct RowItem(ObjectSubclass<item_imp::RowItem>);
}

impl RowItem {
    fn new(index: u32) -> Self {
        let item: Self = glib::Object::new();
        item.imp().index.set(index);
        item
    }

    /// The row's index now, or [`GONE`].
    pub(crate) fn index(&self) -> u32 {
        self.imp().index.get()
    }

    /// A cell widget was bound to this item.
    pub(crate) fn bind_cell(&self, cell: &gtk4::Widget) {
        let mut cells = self.imp().cells.borrow_mut();
        cells.retain(|w| w.upgrade().is_some_and(|w| &w != cell));
        cells.push(cell.downgrade());
    }

    /// A cell widget was unbound from this item.
    pub(crate) fn unbind_cell(&self, cell: &gtk4::Widget) {
        self.imp()
            .cells
            .borrow_mut()
            .retain(|w| w.upgrade().is_some_and(|w| &w != cell));
    }

    /// The cell widgets bound to this item now.
    pub(crate) fn cells(&self) -> Vec<gtk4::Widget> {
        self.imp()
            .cells
            .borrow()
            .iter()
            .filter_map(|w| w.upgrade())
            .collect()
    }

    pub(crate) fn set_row(&self, row: Option<&glib::Object>) {
        self.imp().row.replace(row.map(|r| r.downgrade()));
    }

    /// The list item or column-view row bound to this item.
    pub(crate) fn row(&self) -> Option<glib::Object> {
        self.imp().row.borrow().as_ref()?.upgrade()
    }
}

mod model_imp {
    use super::*;

    #[derive(Default)]
    pub struct RowsModel {
        pub(super) count: Cell<u32>,
        /// The items GTK holds, by index; dead ones are pruned as the map
        /// grows.
        pub(super) live: RefCell<BTreeMap<u32, glib::WeakRef<super::RowItem>>>,
        /// Items given out since the last prune.
        pub(super) since_prune: Cell<u32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RowsModel {
        const NAME: &'static str = "AluminiumTableRows";
        type Type = super::RowsModel;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for RowsModel {}

    impl ListModelImpl for RowsModel {
        fn item_type(&self) -> glib::Type {
            super::RowItem::static_type()
        }

        fn n_items(&self) -> u32 {
            self.count.get()
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            if position >= self.count.get() {
                return None;
            }
            if let Some(item) = self
                .live
                .borrow()
                .get(&position)
                .and_then(glib::WeakRef::upgrade)
            {
                return Some(item.upcast());
            }
            let item = super::RowItem::new(position);
            self.live.borrow_mut().insert(position, item.downgrade());
            let given = self.since_prune.get() + 1;
            self.since_prune.set(given);
            if given >= 256 {
                self.since_prune.set(0);
                self.live.borrow_mut().retain(|_, w| w.upgrade().is_some());
            }
            Some(item.upcast())
        }
    }
}

glib::wrapper! {
    /// The table's rows for GTK. See the module documentation.
    pub struct RowsModel(ObjectSubclass<model_imp::RowsModel>)
        @implements gio::ListModel;
}

impl Default for RowsModel {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl RowsModel {
    pub(crate) fn count(&self) -> u32 {
        self.imp().count.get()
    }

    /// The live item of row `index`, if GTK holds one.
    pub(crate) fn live(&self, index: u32) -> Option<RowItem> {
        self.imp()
            .live
            .borrow()
            .get(&index)
            .and_then(glib::WeakRef::upgrade)
    }

    /// Every live item, in index order.
    pub(crate) fn live_items(&self) -> Vec<RowItem> {
        self.imp()
            .live
            .borrow()
            .values()
            .filter_map(glib::WeakRef::upgrade)
            .collect()
    }

    /// Move each live item to the index `map` gives it, or mark it gone.
    fn remap(&self, map: impl Fn(u32) -> Option<u32>) {
        let old = std::mem::take(&mut *self.imp().live.borrow_mut());
        let mut live = BTreeMap::new();
        for (index, weak) in old {
            let Some(item) = weak.upgrade() else { continue };
            match map(index) {
                Some(to) => {
                    item.imp().index.set(to);
                    live.insert(to, weak);
                }
                None => item.imp().index.set(GONE),
            }
        }
        self.imp().live.replace(live);
    }

    /// `removed` rows at `at` replaced by `inserted` new ones.
    pub(crate) fn splice(&self, at: u32, removed: u32, inserted: u32) {
        self.remap(|i| {
            if i < at {
                Some(i)
            } else if i < at + removed {
                None
            } else {
                Some(i - removed + inserted)
            }
        });
        let count = self.count() - removed + inserted;
        self.imp().count.set(count);
        if removed > 0 || inserted > 0 {
            self.items_changed(at, removed, inserted);
        }
    }

    /// `count` rows at `from` moved to `to` (counted after their removal).
    /// GTK has no move: the span they cross is removed and added again,
    /// with the moved rows' objects at their new places.
    pub(crate) fn move_rows(&self, from: u32, count: u32, to: u32) {
        if count == 0 || from == to {
            return;
        }
        self.remap(|i| {
            Some(if i >= from && i < from + count {
                to + (i - from)
            } else {
                // Rows between shift by the moved span.
                let after_removal = if i >= from + count { i - count } else { i };
                if after_removal >= to {
                    after_removal + count
                } else {
                    after_removal
                }
            })
        });
        let first = from.min(to);
        let end = (from + count).max(to + count);
        self.items_changed(first, end - first, end - first);
    }

    /// Every row replaced: `count` rows, of which the `held` ones (the
    /// rows of `held_old`, old index to id) are at their new index.
    pub(crate) fn reset(&self, count: u32, keep: &BTreeMap<u32, u32>) {
        let old = self.count();
        self.remap(|i| keep.get(&i).copied());
        self.imp().count.set(count);
        if old > 0 || count > 0 {
            self.items_changed(0, old, count);
        }
    }
}

/// The old index of every held row a `Reset` keeps, to its new index.
pub(super) fn kept(
    held_before: &BTreeMap<RowId, u32>,
    held: &[(RowId, u32)],
) -> BTreeMap<u32, u32> {
    held.iter()
        .filter_map(|(id, to)| held_before.get(id).map(|from| (*from, *to)))
        .collect()
}
