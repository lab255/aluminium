//! What assistive technology does with the rows of a composed list
//! (`Prop::AccessibilityActions`).

use super::list::{list_widget, row_widget};
use crate::components::content::{
    BuildRows, Cell, List, ListRow, Selection, SelectionMode, Table, TableColumn,
};
use crate::headless::HeadlessUi;
use crate::protocol::{
    AccessibilityAction as Action, AccessibilityActions as Actions, AccessibilityRange,
    Capabilities, Event, Prop,
};
use crate::reactive::{signal, Signal};
use crate::theme::Theme;
use crate::view::{
    show_modal_overlay, Button, Column, ElementBuilder, OverlayHandle, OverlayPlacement, Surface,
    Text, View,
};
use crate::{App, Window};
use std::cell::RefCell;
use std::rc::Rc;

type Activated = Rc<RefCell<Vec<Vec<u32>>>>;

const ALL: [Action; 4] = [
    Action::Press,
    Action::Select,
    Action::AddToSelection,
    Action::RemoveFromSelection,
];

/// A list, or a table drawn as one, of `items`: 3 is disabled.
fn rows(
    table: bool,
    items: Signal<Vec<u32>>,
    selection: Selection<u32>,
    activated: Option<Activated>,
) -> HeadlessUi {
    let list = move || -> View {
        let activate = activated.clone();
        let activate = activate.map(|to| move |keys| to.borrow_mut().push(keys));
        if table {
            let mut table = Table::new(move || items.get(), |n: &u32| *n)
                .column(TableColumn::new("n", "N", |n: &u32| {
                    Cell::text(n.to_string())
                }))
                .disabled(|n| *n == 3);
            table = match selection {
                Selection::None => table,
                Selection::Single(one) => table.selection(one),
                Selection::Multiple(many) => table.multi_selection(many),
            };
            return match activate {
                Some(f) => table.on_activate(f).into(),
                None => table.into(),
            };
        }
        let row = |n: &u32| ListRow::new(n.to_string()).disabled(*n == 3);
        let mut list = List::new(move || items.get(), |n| *n, row).build_rows(BuildRows::All);
        list = match selection {
            Selection::None => list,
            Selection::Single(one) => list.selection(one),
            Selection::Multiple(many) => list.multi_selection(many),
        };
        match activate {
            Some(f) => list.on_activate(f).into(),
            None => list.into(),
        }
    };
    let view = move || {
        let cover = Button::new("Cover").on_click(|| {
            let over = || Text::new("Over").into();
            SHOWN.set(Some(show_modal_overlay(OverlayPlacement::Center, over)));
        });
        View::from(Column::new().child(cover).child(list()))
    };
    let app = App::new().window(Window::new("t", view).size(400.0, 600.0));
    let capabilities = Capabilities {
        tables: false,
        ..crate::headless::headless_capabilities()
    };
    HeadlessUi::with_capabilities(app.theme(Theme::macos()), capabilities)
}

fn offered(ui: &HeadlessUi, title: &str) -> Actions {
    ui.widget(row_widget(ui, title)).wave6.actions
}

fn assist(ui: &mut HeadlessUi, title: &str, action: Action) -> Result<(), String> {
    let id = row_widget(ui, title);
    ui.perform_accessibility(id, action)
}

/// A row offers what its list does: no `on_activate`, no press; no selection,
/// none of that; and one at a time, no adding.
#[test]
fn a_row_offers_what_its_list_does() {
    for table in [false, true] {
        for mode in [
            SelectionMode::None,
            SelectionMode::Single,
            SelectionMode::Multiple,
        ] {
            for activates in [false, true] {
                let (selection, selects) = match mode {
                    SelectionMode::None => (Selection::None, Actions::NONE),
                    SelectionMode::Single => (Selection::Single(signal(None)), Actions::SELECT),
                    _ => (
                        Selection::Multiple(signal(vec![])),
                        Actions::SELECT | Actions::EXTEND,
                    ),
                };
                let log = activates.then(Activated::default);
                let ui = rows(table, signal(vec![1, 2, 3]), selection, log);
                let press = match activates {
                    true => Actions::PRESS,
                    false => Actions::NONE,
                };
                let case = format!("table: {table}, {mode:?}, activates: {activates}");
                assert_eq!(offered(&ui, "1"), press | selects, "{case}");
                assert_eq!(offered(&ui, "3"), Actions::NONE, "{case}: disabled");
            }
        }
    }
}

/// Selecting is alone, and leaves the keyboard focus. A press is a click that
/// activates: it selects, and the list has the focus.
#[test]
fn select_and_press_do_what_a_native_row_does() {
    for table in [false, true] {
        let (one, log) = (signal(None), Activated::default());
        let selection = Selection::Single(one);
        let mut ui = rows(table, signal(vec![1, 2, 3]), selection, Some(log.clone()));
        assist(&mut ui, "2", Action::Select).unwrap();
        assert_eq!(one.get(), Some(2));
        assert_eq!(ui.focused(), None, "the focus stays");
        assert!(log.borrow().is_empty());
        for refused in [Action::AddToSelection, Action::RemoveFromSelection] {
            assist(&mut ui, "1", refused).unwrap_err();
            assert_eq!(one.get(), Some(2), "nothing is replaced");
        }
        assist(&mut ui, "1", Action::Press).unwrap();
        assert_eq!(one.get(), Some(1));
        assert_eq!(*log.borrow(), [[1]]);
        assert_eq!(ui.focused(), Some(list_widget(&ui)));
        for action in ALL {
            assist(&mut ui, "3", action).unwrap_err();
        }
        assert_eq!((one.get(), log.borrow().len()), (Some(1), 1), "disabled");
    }
}

#[test]
fn a_press_activates_where_nothing_is_selected() {
    let log = Activated::default();
    let mut ui = rows(
        false,
        signal(vec![1, 2]),
        Selection::None,
        Some(log.clone()),
    );
    assist(&mut ui, "2", Action::Press).unwrap();
    assert_eq!(*log.borrow(), [[2]]);
}

/// Adding keeps the list's order, and what is so already changes nothing.
#[test]
fn rows_are_added_and_removed_one_by_one() {
    let many = signal(vec![4]);
    let mut ui = rows(
        false,
        signal(vec![1, 2, 3, 4]),
        Selection::Multiple(many),
        None,
    );
    let mut then = |title, action, selected: &[u32]| {
        assist(&mut ui, title, action).unwrap();
        assert_eq!(many.get(), selected, "{title} {action:?}");
    };
    then("1", Action::AddToSelection, &[1, 4]);
    then("2", Action::AddToSelection, &[1, 2, 4]);
    then("2", Action::AddToSelection, &[1, 2, 4]);
    then("1", Action::RemoveFromSelection, &[2, 4]);
    then("1", Action::RemoveFromSelection, &[2, 4]);
    then("4", Action::Select, &[4]);
}

/// An action that comes late, for a row that has gone or was disabled: nobody
/// else's, as a row's widget is never another's.
#[test]
fn a_late_action_is_no_other_rows() {
    let (items, one, log) = (signal(vec![1, 2]), signal(None), Activated::default());
    let mut ui = rows(false, items, Selection::Single(one), Some(log.clone()));
    let gone = row_widget(&ui, "2");
    items.set(vec![1, 5, 6]);
    ui.flush();
    for title in ["1", "5", "6"] {
        assert_ne!(row_widget(&ui, title), gone, "{title}");
    }
    for action in ALL {
        ui.deliver(Event::AccessibilityAction { id: gone, action });
    }
    // Nor one that the row does not offer, or the core does not know.
    let there = row_widget(&ui, "5");
    for action in [Action::AddToSelection, Action::Unknown] {
        ui.deliver(Event::AccessibilityAction { id: there, action });
    }
    assert_eq!((one.get(), log.borrow().len()), (None, 0));
}

thread_local! {
    static SHOWN: RefCell<Option<OverlayHandle>> = const { RefCell::new(None) };
}

/// Behind a dialog no row does anything.
#[test]
fn a_row_behind_a_dialog_refuses() {
    let (one, log) = (signal(None), Activated::default());
    let mut ui = rows(
        false,
        signal(vec![1, 2]),
        Selection::Single(one),
        Some(log.clone()),
    );
    ui.click("Cover");
    for action in [Action::Press, Action::Select] {
        assist(&mut ui, "1", action).unwrap_err();
    }
    SHOWN.take().expect("it is shown").close();
    ui.flush();
    assist(&mut ui, "1", Action::Press).unwrap();
    assert_eq!((one.get(), log.borrow().len()), (Some(1), 1));
}

/// A surface may have a range and actions: each is asked for by itself, in
/// whatever order they were given.
#[test]
fn a_surface_hears_of_its_range_and_of_its_actions() {
    for range_first in [false, true] {
        let heard: Rc<RefCell<Vec<String>>> = Rc::default();
        let (adjusted, acted) = (heard.clone(), heard.clone());
        let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
            let (adjusted, acted) = (adjusted.clone(), acted.clone());
            let range = |s: Surface| {
                s.a11y_range(
                    || AccessibilityRange::new(0.0, 0.0, 9.0, 1.0),
                    move |v| adjusted.borrow_mut().push(v.to_string()),
                )
            };
            let actions = |s: Surface| {
                let hear = move |a| acted.borrow_mut().push(format!("{a:?}"));
                s.a11y_actions(|| Actions::PRESS, hear)
            };
            let surface = Surface::new().test_id("both");
            match range_first {
                true => actions(range(surface)).into(),
                false => range(actions(surface)).into(),
            }
        })));
        let is = |w: &crate::headless::FakeWidget| w.a11y_identifier.as_deref() == Some("both");
        let id = *ui.widgets.iter().find(|(_, w)| is(w)).expect("it").0;
        ui.adjust_accessibility(id, 3.0);
        ui.perform_accessibility(id, Action::Press).unwrap();
        assert_eq!(*heard.borrow(), ["3", "Press"], "{range_first}");
    }
}

/// A backend that cannot offer the actions is not sent them.
#[test]
fn a_backend_without_them_is_sent_none() {
    for able in [false, true] {
        let capabilities = Capabilities {
            accessibility_actions: able,
            ..crate::headless::headless_capabilities()
        };
        let own = || {
            let own = Surface::new().test_id("own");
            own.a11y_actions(|| Actions::PRESS, |_| {}).into()
        };
        let app = App::new().window(Window::new("t", own));
        let ui = HeadlessUi::with_capabilities(app, capabilities);
        let is = |w: &&crate::headless::FakeWidget| w.a11y_identifier.as_deref() == Some("own");
        let sent = ui.widgets.values().find(is).expect("it").wave6.actions;
        assert_eq!(sent == Actions::PRESS, able);
    }
}

/// The row left the list, or was disabled, and the change is not on the
/// screen yet: the core has it before it hands the action on.
#[test]
fn a_row_on_its_way_out_does_nothing() {
    for leaves in [true, false] {
        let (items, off) = (signal(vec![1, 2]), signal(0u32));
        let (one, log) = (signal(None), Activated::default());
        let activated = log.clone();
        let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
            let activated = activated.clone();
            let row = move |n: &u32| {
                let n = *n;
                ListRow::new(n.to_string()).disabled(off.get() == n)
            };
            List::new(move || items.get(), |n| *n, row)
                .build_rows(BuildRows::All)
                .selection(one)
                .on_activate(move |keys| activated.borrow_mut().push(keys))
                .into()
        })));
        let id = row_widget(&ui, "2");
        match leaves {
            true => items.set(vec![1]),
            false => off.set(2),
        }
        for action in [Action::Select, Action::Press] {
            ui.deliver(Event::AccessibilityAction { id, action });
        }
        let after = (one.get(), log.borrow().len());
        assert_eq!(after, (None, 0), "leaves: {leaves}");
    }
}

/// The rows of a list of buttons are pressed as the buttons they are.
#[test]
fn a_row_that_is_a_button_offers_its_click_alone() {
    let clicks = signal(0);
    let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
        List::new(|| vec![1u32], |n| *n, |n| ListRow::new(n.to_string()))
            .build_rows(BuildRows::All)
            .selection(signal(None))
            .invoke(move || clicks.update(|n| *n += 1))
            .into()
    })));
    assert_eq!(offered(&ui, "1"), Actions::NONE);
    assist(&mut ui, "1", Action::Select).unwrap_err();
    assist(&mut ui, "1", Action::Press).unwrap();
    assert_eq!(clicks.get(), 1);
}

/// A disabled surface of an app's own does nothing, whatever it offers.
#[test]
fn a_disabled_surface_does_nothing() {
    let (on, heard) = (signal(true), signal(0));
    let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
        let mut own = Surface::new().test_id("own");
        own.el_mut().push_dynamic(Prop::Enabled, move || on.get());
        own.a11y_actions(|| Actions::PRESS, move |_| heard.update(|n| *n += 1))
            .into()
    })));
    let is = |w: &crate::headless::FakeWidget| w.a11y_identifier.as_deref() == Some("own");
    let id = *ui.widgets.iter().find(|(_, w)| is(w)).expect("it").0;
    let action = Action::Press;
    for (enabled, times) in [(true, 1), (false, 1), (true, 2)] {
        on.set(enabled);
        ui.flush();
        ui.deliver(Event::AccessibilityAction { id, action });
        assert_eq!(heard.get(), times, "{enabled}");
    }
}
