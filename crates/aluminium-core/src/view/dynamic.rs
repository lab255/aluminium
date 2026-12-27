//! Dynamic structure: `Dyn`, `show`, `list`, `list_keyed` and
//! `list_keyed_with`.

use super::{Column, DynView, KeyedDriver, KeyedView, ScopedView, View, ViewNode};
use crate::reactive::{create_scope, dispose_scope, effect, signal, Memo, Scope, Signal};
use crate::style::{Align, Style};
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;

// ---------------------------------------------------------------------------
// Dynamic structure

/// A reactive subtree: `builder` re-runs when signals it reads change, and
/// the previous subtree (widgets, effects, nested state) is torn down and
/// replaced.
pub struct Dyn {
    view: DynView,
}

impl Dyn {
    pub fn new(builder: impl Fn() -> View + 'static) -> Self {
        Self {
            view: DynView {
                builder: Rc::new(builder),
                style: Box::new(Style::default()),
                transparent: false,
                inline: None,
                roots: Default::default(),
            },
        }
    }
    /// Style of the container hosting the rebuilt subtree.
    pub fn container_style(mut self, style: Style) -> Self {
        self.view.style = Box::new(style);
        self
    }
    /// Let the dynamic container grow to fill available space.
    pub fn grow(mut self) -> Self {
        self.view.style.flex_grow = 1.0;
        self.view.style.align_self = Some(Align::Stretch);
        self
    }
}

impl From<Dyn> for View {
    fn from(d: Dyn) -> View {
        View {
            place: None,
            node: ViewNode::Dyn(d.view),
        }
    }
}

/// Conditionally show a view. Sugar over [`Dyn`]: when `cond()` flips, the
/// subtree is built or torn down.
pub fn show(cond: impl Fn() -> bool + 'static, then: impl Fn() -> View + 'static) -> View {
    Dyn::new(move || {
        if cond() {
            then()
        } else {
            Column::new().into() // empty placeholder
        }
    })
    .into()
}

/// Build one view per item of a reactive list. Sugar over [`Dyn`] with a
/// column container: the builder re-runs when `items()` changes and the
/// runtime reconciles the new rows against the old ones *positionally* —
/// row `i` keeps its native widgets when its element kinds still match.
/// Rows are not tracked by identity; for reorder-heavy lists or rows with
/// native-local state (inputs, focus), use [`list_keyed`].
pub fn list<T: Clone + 'static>(
    items: impl Fn() -> Vec<T> + 'static,
    render: impl Fn(usize, &T) -> View + 'static,
) -> View {
    Dyn::new(move || {
        let mut col = Column::new();
        for (i, item) in items().iter().enumerate() {
            col = col.child(render(i, item));
        }
        col.into()
    })
    .into()
}

/// One view per item of a reactive list, **keyed**: across re-runs, a row
/// whose key is unchanged keeps its subtree — native widgets, focus, input
/// state — through filters, insertions, removals, and reorders. A reorder
/// moves only the rows outside the longest run that kept its order: each
/// moved row's native widgets get a `Mutation::Reorder` (no `Create` or
/// `Destroy`), so native sibling order — and with it Tab order and the
/// accessibility tree — follows the list, and rows whose position changed
/// get new frames. Widgets are never re-parented.
///
/// `key` must produce a value that is unique per item and stable across
/// runs. Duplicate keys are tolerated (they pair up in order; surplus rows
/// mount fresh) but defeat identity tracking — don't rely on them.
pub fn list_keyed<T, K>(
    items: impl Fn() -> Vec<T> + 'static,
    key: impl Fn(&T) -> K + 'static,
    render: impl Fn(usize, &T) -> View + 'static,
) -> View
where
    T: 'static,
    K: Eq + std::hash::Hash + Clone + 'static,
{
    View {
        place: None,
        node: ViewNode::Keyed(KeyedView {
            driver: Rc::new(std::cell::RefCell::new(ListDriver {
                items,
                key,
                render,
                prev: Rc::default(),
            })),
        }),
    }
}

/// A keyed list whose rows are reactive, in the style of Solid's `<For>`:
/// `render` gets each item as a [`Memo`]. When an item's value changes but
/// its key does not, its row's memo updates and only what reads it
/// re-renders: a reactive prop (`Text::dynamic(move || row.get()...)`)
/// updates in place, and a row that reads the memo while it builds is
/// rebuilt on its own, like a [`Dyn`] (it is one). Other rows are not
/// touched, no widget is created or destroyed, and no lookup by key is
/// needed in the row.
///
/// The list's structure (which keys, in what order) follows the same rules
/// as [`list_keyed`]: rows whose key leaves are destroyed, new keys always
/// mount fresh rows (never another key's widgets), and a reorder moves
/// widgets rather than rebuilding them. On such a change, `render` runs
/// again for the rows that stay and the result is patched onto their
/// widgets, so keep state that must outlive it (a draft, say) outside
/// `render`, keyed by the item.
///
/// A row's memo lives until the row's views are torn down: cleanups
/// registered in `render` may still read it.
///
/// Duplicate keys are tolerated: the n-th item with a key is matched with
/// the previous n-th item with that key.
///
/// ```
/// use aluminium_core::prelude::*;
///
/// #[derive(Clone, PartialEq)]
/// struct Job { id: u32, name: String, done: bool }
///
/// fn jobs_view(jobs: Signal<Vec<Job>>) -> View {
///     list_keyed_with(
///         move || jobs.get(),
///         |job: &Job| job.id,
///         |job: Memo<Job>| {
///             Text::dynamic(move || job.with(|j| {
///                 format!("{} {}", if j.done { "✓" } else { "…" }, j.name)
///             }))
///             .into()
///         },
///     )
/// }
/// ```
pub fn list_keyed_with<T, K>(
    items: impl Fn() -> Vec<T> + 'static,
    key: impl Fn(&T) -> K + 'static,
    render: impl Fn(Memo<T>) -> View + 'static,
) -> View
where
    T: Clone + PartialEq + 'static,
    K: Eq + Hash + Clone + 'static,
{
    View {
        place: None,
        node: ViewNode::Scoped(ScopedView {
            shape: crate::view::ViewShape::Unknown,
            // Runs at mount, in the list's own reactive scope: the row
            // state lives there, outside the keyed host's rebuild scope,
            // so it survives the host's rebuilds and dies with the list.
            build: Box::new(move || {
                let rows: Rc<RefCell<Rows<K, T>>> = Rc::default();
                let retired: Rc<RefCell<Vec<Scope>>> = Rc::default();
                let doomed: Rc<RefCell<Vec<Scope>>> = Rc::default();
                let sweep = signal(0u64);
                let keys = signal(Vec::<(K, usize)>::new());
                // Disposes the rows the driver hands over. The driver bumps
                // `sweep` while the keyed host's effect is running, so this
                // runs once that effect has finished: after reconciliation
                // has destroyed the rows' widgets and dropped their
                // handlers, whose destructors may still read the memo.
                effect({
                    let doomed = doomed.clone();
                    move || {
                        let _ = sweep.get(); // subscribe
                        let scopes = std::mem::take(&mut *doomed.borrow_mut());
                        for scope in scopes {
                            dispose_scope(scope);
                        }
                    }
                });
                // Created before the keyed host below, so on every change
                // it runs first: rows exist before the host renders them.
                effect({
                    let (rows, retired) = (rows.clone(), retired.clone());
                    move || sync_rows(items(), &key, &rows, &retired, keys)
                });
                View {
                    place: None,
                    node: ViewNode::Keyed(KeyedView {
                        driver: Rc::new(RefCell::new(RowsDriver {
                            keys,
                            rows,
                            retired,
                            doomed,
                            sweep,
                            render: Rc::new(render),
                            prev: Rc::default(),
                        })),
                    }),
                }
            }),
            scope: None,
            control: None,
            inline: None,
        }),
    }
}

/// The rows of a [`list_keyed_with`], by key and occurrence of that key.
type Rows<K, T> = HashMap<(K, usize), ReactiveRow<T>>;

/// One row of a [`list_keyed_with`]: its item's value, and the scope that
/// owns it (a child of the list's scope).
struct ReactiveRow<T> {
    value: Signal<Option<T>>,
    memo: Memo<T>,
    scope: Scope,
}

/// Bring the rows in line with `items`: write each surviving row whose item
/// changed, make rows for new keys, retire rows whose key left, and publish
/// the key sequence when it changed. A value-only change leaves `keys`
/// alone, so the keyed host does not re-run.
///
/// A retired row's scope is disposed once the host has torn down the row's
/// views: their cleanups, and the destructors of their handlers, may read
/// its memo (see [`RowsDriver::plan`]).
fn sync_rows<T, K>(
    items: Vec<T>,
    key: &impl Fn(&T) -> K,
    rows: &RefCell<Rows<K, T>>,
    retired: &RefCell<Vec<Scope>>,
    keys: Signal<Vec<(K, usize)>>,
) where
    T: PartialEq + 'static,
    K: Eq + Hash + Clone + 'static,
{
    let mut old = std::mem::take(&mut *rows.borrow_mut());
    let mut next = HashMap::with_capacity(items.len());
    let mut slots = Vec::with_capacity(items.len());
    let mut seen: HashMap<K, usize> = HashMap::new();
    for item in items {
        let k = key(&item);
        let n = seen.entry(k.clone()).or_insert(0);
        let slot = (k, *n);
        *n += 1;
        let row = match old.remove(&slot) {
            Some(row) => {
                if row.value.with_untracked(|v| v.as_ref() != Some(&item)) {
                    row.value.set(Some(item));
                }
                row
            }
            None => {
                // The effect runs with the list's scope current, so the
                // row's scope is a child of it.
                let (scope, value) = create_scope(|| signal(Some(item)));
                ReactiveRow {
                    value,
                    memo: Memo::from_signal(value),
                    scope,
                }
            }
        };
        next.insert(slot.clone(), row);
        slots.push(slot);
    }
    *rows.borrow_mut() = next;
    retired
        .borrow_mut()
        .extend(old.into_values().map(|row| row.scope));
    if keys.with_untracked(|current| *current != slots) {
        keys.set(slots);
    }
}

/// The [`KeyedDriver`] behind [`list_keyed_with`]. Each row is its own
/// [`Dyn`] over `render(memo)`, so reads while a row builds subscribe that
/// row alone, never the keyed host (which tracks only the key sequence).
/// The row's `Dyn` host is layout-transparent: the row lays out against
/// the list exactly as under [`list_keyed`].
struct RowsDriver<K, T> {
    keys: Signal<Vec<(K, usize)>>,
    rows: Rc<RefCell<Rows<K, T>>>,
    retired: Rc<RefCell<Vec<Scope>>>,
    /// Retired rows handed to the sweeper effect, which disposes them.
    doomed: Rc<RefCell<Vec<Scope>>>,
    /// Bumped to run the sweeper.
    sweep: Signal<u64>,
    render: Rc<dyn Fn(Memo<T>) -> View>,
    prev: Rc<RowKeys<K>>,
}

/// The keys of a [`list_keyed_with`]'s rows, each with its occurrence. A type
/// of its own, as [`ListKeys`] is: the keys of one list are none of the
/// other's, whatever they are.
struct RowKeys<K>(Vec<(K, usize)>);

impl<K> Default for RowKeys<K> {
    fn default() -> Self {
        RowKeys(Vec::new())
    }
}

impl<K, T> KeyedDriver for RowsDriver<K, T>
where
    K: Eq + Hash + Clone + 'static,
    T: 'static,
{
    fn rows_are_boundaries(&self) -> bool {
        true
    }

    fn keys(&self) -> Rc<dyn Any> {
        self.prev.clone()
    }

    fn go_on_from(&mut self, keys: Rc<dyn Any>) {
        if let Ok(keys) = keys.downcast() {
            self.prev = keys;
        }
    }

    fn plan(&mut self) -> Vec<(Option<usize>, View)> {
        // The rows whose key left are still referenced by their old views:
        // the host has run those views' cleanups (it disposed its previous
        // subtree before planning), but reconciliation, after this plan,
        // destroys their widgets and drops their handlers. Hand the rows to
        // the sweeper, which runs after this effect.
        let retired = std::mem::take(&mut *self.retired.borrow_mut());
        if !retired.is_empty() {
            self.doomed.borrow_mut().extend(retired);
            self.sweep.update(|n| *n = n.wrapping_add(1));
        }
        let slots = self.keys.get(); // tracked: re-fires the host effect
        let plan = {
            let previous: HashMap<&(K, usize), usize> = self
                .prev
                .0
                .iter()
                .enumerate()
                .map(|(i, k)| (k, i))
                .collect();
            let rows = self.rows.borrow();
            slots
                .iter()
                .map(|slot| {
                    let view = match rows.get(slot) {
                        Some(row) => {
                            let (render, memo) = (self.render.clone(), row.memo);
                            Dyn::new(move || render(memo)).into()
                        }
                        // Unreachable: `sync_rows` makes a row for every
                        // key before publishing it.
                        None => Column::new().into(),
                    };
                    (previous.get(slot).copied(), view)
                })
                .collect()
        };
        self.prev = Rc::new(RowKeys(slots));
        plan
    }
}

/// The [`KeyedDriver`] behind [`list_keyed`]: remembers the previous run's
/// keys and maps each new item to the old position holding the same key.
struct ListDriver<K, I, KF, R> {
    items: I,
    key: KF,
    render: R,
    prev: Rc<ListKeys<K>>,
}

/// The keys of a [`list_keyed`]'s rows (see [`RowKeys`]).
struct ListKeys<K>(Vec<K>);

impl<K> Default for ListKeys<K> {
    fn default() -> Self {
        ListKeys(Vec::new())
    }
}

impl<T, K, I, KF, R> KeyedDriver for ListDriver<K, I, KF, R>
where
    K: Eq + std::hash::Hash + Clone + 'static,
    I: Fn() -> Vec<T>,
    KF: Fn(&T) -> K,
    R: Fn(usize, &T) -> View,
{
    fn keys(&self) -> Rc<dyn Any> {
        self.prev.clone()
    }

    fn go_on_from(&mut self, keys: Rc<dyn Any>) {
        if let Ok(keys) = keys.downcast() {
            self.prev = keys;
        }
    }

    fn plan(&mut self) -> Vec<(Option<usize>, View)> {
        let items = (self.items)(); // tracked read: re-fires the host effect
        let keys: Vec<K> = items.iter().map(|item| (self.key)(item)).collect();
        let plan = {
            // First unclaimed previous position per key; duplicates pair up
            // in order and any surplus mounts fresh.
            let mut pool: std::collections::HashMap<&K, std::collections::VecDeque<usize>> =
                std::collections::HashMap::new();
            for (i, k) in self.prev.0.iter().enumerate() {
                pool.entry(k).or_default().push_back(i);
            }
            items
                .iter()
                .zip(&keys)
                .enumerate()
                .map(|(i, (item, k))| {
                    let from = pool.get_mut(k).and_then(|q| q.pop_front());
                    (from, (self.render)(i, item))
                })
                .collect()
        };
        self.prev = Rc::new(ListKeys(keys));
        plan
    }
}
