//! The press of a row by assistive technology (`AccessibilityActions` on a
//! table): the action [`NAME`] on GTK's own row widget, which AT-SPI lists on
//! the row.
//!
//! GTK gives a row's widget to another row as the table scrolls, so the action
//! stays with the widget, and finds the row that is in it as it is asked for.
//! It is enabled, and only then listed, while the table offers the press and
//! that row is enabled; the cells and the column header have none.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use aluminium_core::protocol::{AccessibilityAction, AccessibilityActions, Event, RowRef};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;

use super::rows::GONE;
use super::{row_widget_of, Table};

const GROUP: &str = "row";
const ACTION: &str = "press";
/// What AT-SPI calls it.
pub(super) const NAME: &str = "row.press";

/// The actions of a table's row widgets.
#[derive(Default)]
pub(super) struct Presses {
    offered: Cell<bool>,
    /// By the widget's address, which a later one may have again.
    actions: RefCell<HashMap<usize, (glib::WeakRef<gtk4::Widget>, gio::SimpleAction)>>,
}

impl Presses {
    /// Nothing is offered, and nothing was.
    pub(super) fn is_idle(&self) -> bool {
        !self.offered.get() && self.actions.borrow().is_empty()
    }
}

impl Table {
    pub(super) fn offer_press(self: &Rc<Self>, actions: AccessibilityActions) {
        let offered = actions.offers(AccessibilityAction::Press);
        if self.presses.offered.replace(offered) != offered {
            self.sync_rows();
        }
    }

    /// Row widget `widget` has a row that is `enabled` or not.
    pub(super) fn sync_press(self: &Rc<Self>, widget: &gtk4::Widget, enabled: bool) {
        let on = enabled && self.presses.offered.get();
        let mut actions = self.presses.actions.borrow_mut();
        let at = widget.as_ptr() as usize;
        let its = actions.get(&at);
        let its = its.filter(|(of, _)| of.upgrade().as_ref() == Some(widget));
        if let Some((_, action)) = its {
            if action.is_enabled() != on {
                action.set_enabled(on);
            }
            return;
        }
        if !on {
            return;
        }
        actions.retain(|_, (of, _)| of.upgrade().is_some());
        let action = gio::SimpleAction::new(ACTION, None);
        let (table, of) = (Rc::downgrade(self), widget.downgrade());
        action.connect_activate(move |_, _| {
            if let Some((table, widget)) = table.upgrade().zip(of.upgrade()) {
                table.press(&widget);
            }
        });
        let group = gio::SimpleActionGroup::new();
        group.add_action(&action);
        widget.insert_action_group(GROUP, Some(&group));
        actions.insert(at, (widget.downgrade(), action));
    }

    /// The row in `widget` is pressed. (GTK activates only an enabled action,
    /// and the core judges the press again.)
    fn press(&self, widget: &gtk4::Widget) {
        let items = self.rows.live_items().into_iter();
        let mut items = items.filter(|item| item.index() != GONE);
        let item = items.find(|item| row_widget_of(item).as_ref() == Some(widget));
        let Some((item, shared)) = item.zip(self.shared()) else {
            return;
        };
        let pressed = {
            let Ok(inner) = self.inner.try_borrow() else {
                return;
            };
            let (state, index) = (&inner.state, item.index());
            Event::RowPressed {
                id: self.id,
                revision: state.revision,
                row: RowRef::new(index, state.row(index).map(|row| row.id)),
            }
        };
        crate::linux::dispatch(&shared, pressed);
    }
}
