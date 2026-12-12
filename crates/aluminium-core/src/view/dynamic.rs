//! Dynamic structure: `Dyn`, `show`, `list` and `list_keyed`.

use super::{Column, DynView, KeyedDriver, KeyedView, View, ViewNode};
use crate::style::{Align, Style};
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
                style: Style::default(),
            },
        }
    }
    /// Style of the container hosting the rebuilt subtree.
    pub fn container_style(mut self, style: Style) -> Self {
        self.view.style = style;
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
        node: ViewNode::Keyed(KeyedView {
            driver: Rc::new(std::cell::RefCell::new(ListDriver {
                items,
                key,
                render,
                prev: Vec::new(),
            })),
            style: Style::default(),
        }),
    }
}

/// The [`KeyedDriver`] behind [`list_keyed`]: remembers the previous run's
/// keys and maps each new item to the old position holding the same key.
struct ListDriver<K, I, KF, R> {
    items: I,
    key: KF,
    render: R,
    prev: Vec<K>,
}

impl<T, K, I, KF, R> KeyedDriver for ListDriver<K, I, KF, R>
where
    K: Eq + std::hash::Hash + Clone,
    I: Fn() -> Vec<T>,
    KF: Fn(&T) -> K,
    R: Fn(usize, &T) -> View,
{
    fn plan(&mut self) -> Vec<(Option<usize>, View)> {
        let items = (self.items)(); // tracked read: re-fires the host effect
        let keys: Vec<K> = items.iter().map(|item| (self.key)(item)).collect();
        let plan = {
            // First unclaimed previous position per key; duplicates pair up
            // in order and any surplus mounts fresh.
            let mut pool: std::collections::HashMap<&K, std::collections::VecDeque<usize>> =
                std::collections::HashMap::new();
            for (i, k) in self.prev.iter().enumerate() {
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
        self.prev = keys;
        plan
    }
}
