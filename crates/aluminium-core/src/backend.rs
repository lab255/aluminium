//! The backend trait implemented by each platform crate.

use crate::error::AluError;
use crate::protocol::{Event, MenuItemId, Mutation, RowId, StatusItemId, WidgetId};
use crate::runtime::UiCore;

/// A platform backend: owns the native event loop and applies mutation
/// batches from the [`UiCore`]. See `docs/BACKEND_CONTRACT.md`.
pub trait Backend {
    /// Take over the current thread, drive the UI until quit.
    ///
    /// Implementations must, in order:
    /// 1. call [`UiCore::set_measurer`] with a platform text measurer,
    /// 2. call [`UiCore::init`] and apply the returned mutations,
    /// 3. show the created window(s),
    /// 4. run the native event loop, translating user interactions into
    ///    [`crate::protocol::Event`]s, feeding each to
    ///    [`UiCore::handle_event`], and applying the returned mutations —
    ///    until a `Mutation::Quit` is applied.
    fn run(self, core: UiCore) -> Result<(), AluError>;
}

/// The menu updates (`SetMenuBar`, `SetStatusItem`, `SetMenuItemState`) a
/// backend holds while a menu is open: an open menu is a snapshot (see
/// "Menus" in the contract). It applies them, in order, once the menu has
/// closed and its choice was reported.
#[derive(Default, Debug)]
pub struct HeldMenuUpdates(Vec<Mutation>);

impl HeldMenuUpdates {
    /// Hold `update`, dropping the one it supersedes: only the latest bar,
    /// status item or item state matters. The state of an item of a held
    /// menu goes into that menu; any other is kept only if `applied` says
    /// that the item is in a menu the backend has applied. So what is held
    /// grows with the menus there are, not with the updates.
    pub fn hold(&mut self, update: Mutation, applied: impl FnOnce(MenuItemId) -> bool) {
        if let Mutation::SetMenuItemState {
            item,
            enabled,
            checked,
        } = update
        {
            let mut menus = self.0.iter_mut().flat_map(|held| match held {
                Mutation::SetMenuBar {
                    menus: Some(menus), ..
                } => menus.as_mut_slice(),
                Mutation::SetStatusItem {
                    item: Some(status), ..
                } => status.menu.as_mut_slice(),
                _ => &mut [],
            });
            if menus.any(|menu| menu.set_item_state(item, enabled, checked)) || !applied(item) {
                return;
            }
        }
        self.0.retain(|held| match (held, &update) {
            (Mutation::SetMenuBar { .. }, Mutation::SetMenuBar { .. }) => false,
            (Mutation::SetStatusItem { id: a, .. }, Mutation::SetStatusItem { id: b, .. }) => {
                a != b
            }
            (
                Mutation::SetMenuItemState { item: a, .. },
                Mutation::SetMenuItemState { item: b, .. },
            ) => a != b,
            _ => true,
        });
        self.0.push(update);
    }

    /// Status item `id` was removed, which is never held: neither is what
    /// waited for it.
    pub fn forget_status_item(&mut self, id: StatusItemId) {
        self.0.retain(
            |held| !matches!(held, Mutation::SetStatusItem { id: held, .. } if *held == id),
        );
    }

    /// What was held, oldest first; nothing is held any more.
    pub fn take(&mut self) -> Vec<Mutation> {
        std::mem::take(&mut self.0)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// The sliders in the cells of tables that the pointer drags, for a backend
/// that reports them (`Event::RowHeld`). A drag ends with its release, or
/// with its slider: the core may take that away in the middle of it, and a
/// slider that is gone may never say that it was released. Each call returns
/// what to report.
#[derive(Default, Debug)]
pub struct SliderDrags(Vec<(WidgetId, WidgetId, RowId)>);

impl SliderDrags {
    /// `slider`, in row `row` of `table`, is dragged.
    pub fn begin(&mut self, slider: WidgetId, table: WidgetId, row: RowId) -> Option<Event> {
        if self.0.iter().any(|(s, ..)| *s == slider) {
            return None;
        }
        let known = self.holds(table, row);
        self.0.push((slider, table, row));
        (!known).then_some(Event::RowHeld {
            id: table,
            row,
            held: true,
        })
    }

    /// `slider` was let go, or is being destroyed.
    pub fn end(&mut self, slider: WidgetId) -> Option<Event> {
        let at = self.0.iter().position(|(s, ..)| *s == slider)?;
        let (_, table, row) = self.0.remove(at);
        (!self.holds(table, row)).then_some(Event::RowHeld {
            id: table,
            row,
            held: false,
        })
    }

    /// The pointer let go of whatever it had in `table`.
    pub fn end_in(&mut self, table: WidgetId) -> Vec<Event> {
        let of = self.0.iter().filter(|(_, t, _)| *t == table);
        let sliders: Vec<_> = of.map(|(slider, ..)| *slider).collect();
        sliders.into_iter().filter_map(|s| self.end(s)).collect()
    }

    fn holds(&self, table: WidgetId, row: RowId) -> bool {
        self.0.iter().any(|(_, t, r)| (*t, *r) == (table, row))
    }
}

/// Report a protocol value a backend does not handle.
///
/// Every protocol enum is `#[non_exhaustive]`, so a backend's `match` on one
/// needs a wildcard arm. That arm calls this macro: in debug builds it prints
/// one line to stderr the first time each `(backend, category, variant)` is
/// seen; in release builds it does nothing. Unsupported features must also be
/// declared through [`Capabilities`](crate::protocol::Capabilities) so apps
/// and tests can see them.
///
/// ```ignore
/// match mutation {
///     Mutation::Quit => quit(),
///     other => aluminium_core::unhandled!("appkit", "Mutation", &other),
/// }
/// ```
#[macro_export]
macro_rules! unhandled {
    ($backend:expr, $category:expr, $value:expr) => {
        if cfg!(debug_assertions) {
            $crate::backend::log_unhandled_once($backend, $category, $value);
        }
    };
}

/// Implementation of [`unhandled!`]; call the macro instead so the
/// debug-build check uses the calling crate's profile.
#[doc(hidden)]
pub fn log_unhandled_once(backend: &str, category: &str, value: &dyn std::fmt::Debug) {
    if let Some(message) = first_unhandled_report(backend, category, value) {
        eprintln!("{message}");
    }
}

/// The report line for the first sighting of a `(backend, category,
/// variant)`; `None` once it has been reported. The variant is the leading
/// identifier of the value's `Debug` output, so payloads don't matter.
fn first_unhandled_report(
    backend: &str,
    category: &str,
    value: &dyn std::fmt::Debug,
) -> Option<String> {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    static SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

    let debug = format!("{value:?}");
    let variant: String = debug
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    let key = format!("{backend}/{category}/{variant}");
    let mut seen = SEEN
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    seen.insert(key).then(|| {
        format!("aluminium {backend}: unhandled {category} `{variant}` ignored (reported once per variant)")
    })
}

#[cfg(test)]
mod tests {
    use super::{first_unhandled_report, HeldMenuUpdates, SliderDrags};
    use crate::protocol::{
        Event, MenuItemId, Mutation, NativeMenu, NativeMenuEntry, NativeMenuItem, Prop, RowId,
        StatusItemId, WidgetId,
    };

    /// A slider that goes in the middle of its drag lets go of its row, and
    /// the next drag in that row is reported again.
    #[test]
    fn a_drag_ends_with_its_release_or_with_its_slider() {
        let (table, other) = (WidgetId(1), WidgetId(2));
        let (old, new, beside) = (WidgetId(3), WidgetId(4), WidgetId(5));
        let row = RowId(7);
        let held = |id, held| Event::RowHeld { id, row, held };
        let mut drags = SliderDrags::default();
        assert_eq!(drags.begin(old, table, row), Some(held(table, true)));
        assert_eq!(drags.begin(old, table, row), None, "said once");
        assert_eq!(drags.end(beside), None, "another slider went");
        assert_eq!(drags.end(old), Some(held(table, false)));
        assert_eq!(drags.end(old), None, "its release, late");
        assert_eq!(drags.end_in(table), []);
        // The slider there is now.
        assert_eq!(drags.begin(new, table, row), Some(held(table, true)));
        // One more in the row holds it too, one in another table that.
        assert_eq!(drags.begin(beside, table, row), None);
        assert_eq!(drags.begin(old, other, row), Some(held(other, true)));
        assert_eq!(drags.end(new), None);
        assert_eq!(drags.end_in(table), [held(table, false)]);
        assert_eq!(drags.end_in(other), [held(other, false)]);
    }

    #[test]
    fn held_menu_updates_keep_the_latest_of_each_in_order() {
        let state = |item, enabled| Mutation::SetMenuItemState {
            item: MenuItemId(item),
            enabled,
            checked: None,
        };
        let status = |id| Mutation::SetStatusItem {
            id: StatusItemId(id),
            item: None,
        };
        let bar = || Mutation::SetMenuBar {
            menus: None,
            presentation: crate::protocol::MenuPresentation::Native,
        };
        let mut held = HeldMenuUpdates::default();
        for update in [
            state(1, false),
            bar(),
            status(1),
            state(2, false),
            bar(),
            status(2),
            state(1, true),
        ] {
            held.hold(update, |_| true);
        }
        let expected = [status(1), state(2, false), bar(), status(2), state(1, true)];
        assert_eq!(held.take(), expected);
        assert!(held.is_empty());
    }

    /// A menu held open while the app rebuilds its bar and updates each new
    /// item: one bar is held, as it reads now.
    #[test]
    fn held_menu_updates_do_not_grow_with_rebuilds() {
        let bar = |n, enabled| {
            let mut item = NativeMenuItem::new(MenuItemId(n), "Run");
            item.enabled = enabled;
            let mut menu = NativeMenu::default();
            let mut more = NativeMenu::default();
            more.entries.push(NativeMenuEntry::Item(item));
            menu.entries.push(NativeMenuEntry::Submenu(more));
            Mutation::SetMenuBar {
                menus: Some(vec![menu]),
                presentation: crate::protocol::MenuPresentation::Native,
            }
        };
        let off = |n| Mutation::SetMenuItemState {
            item: MenuItemId(n),
            enabled: false,
            checked: None,
        };
        let mut held = HeldMenuUpdates::default();
        for n in 1..=4096 {
            held.hold(bar(n, true), |_| false);
            held.hold(off(n), |_| false);
            // Of a bar replaced since, or of a menu held elsewhere.
            held.hold(off(n - 1), |_| false);
        }
        assert_eq!(held.take(), [bar(4096, false)]);
    }

    #[test]
    fn unhandled_reports_each_variant_once_regardless_of_payload() {
        let first = first_unhandled_report("probe", "Prop", &Prop::Text("a".into()));
        assert!(first.is_some_and(|m| m.contains("unhandled Prop `Text`")));
        assert_eq!(
            first_unhandled_report("probe", "Prop", &Prop::Text("b".into())),
            None
        );
        // A different variant, category or backend is reported separately.
        assert!(first_unhandled_report("probe", "Prop", &Prop::Enabled(true)).is_some());
        assert!(first_unhandled_report("probe", "WidgetId", &WidgetId(1)).is_some());
        assert!(first_unhandled_report("other", "Prop", &Prop::Text("a".into())).is_some());
    }
}
