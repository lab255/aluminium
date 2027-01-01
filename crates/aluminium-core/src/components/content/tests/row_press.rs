//! Assistive technology presses a row of a native table or list
//! (`Event::RowPressed`). What it shares with the rows of a composed list, and
//! what comes before its second turn, is in `assist.rs`.

use crate::components::content::{BuildRows, Cell, List, ListRow, Selection, Table, TableColumn};
use crate::headless::{headless_capabilities, HeadlessUi};
use crate::protocol::{
    AccessibilityAction as Action, AccessibilityActions as Actions, Capabilities, Event,
    PointerButton, RowRef, WidgetId, WidgetKind, WindowId,
};
use crate::reactive::{signal, Signal};
use crate::view::{
    show_modal_overlay, Button, Column, OverlayHandle, OverlayPlacement, Surface, Text, TextInput,
    View,
};
use crate::{App, Window};
use std::cell::RefCell;
use std::rc::Rc;

const W: WindowId = WindowId(1);

thread_local! {
    static ACTIVATED: RefCell<Vec<Vec<u32>>> = const { RefCell::new(Vec::new()) };
    static SHOWN: RefCell<Option<OverlayHandle>> = const { RefCell::new(None) };
}

/// A native table, or a native list, of `items`: 3 is disabled. It writes what
/// it activates to `ACTIVATED`, if `activates`.
fn rows(table: bool, items: Signal<Vec<u32>>, of: Selection<u32>, activates: bool) -> View {
    let heard = |keys: Vec<u32>| ACTIVATED.with_borrow_mut(|all| all.push(keys));
    if table {
        let column = |n: &u32| Cell::text(n.to_string());
        let mut table = Table::new(move || items.get(), |n: &u32| *n)
            .column(TableColumn::new("n", "N", column))
            .disabled(|n| *n == 3);
        table = match of {
            Selection::None => table,
            Selection::Single(one) => table.selection(one),
            Selection::Multiple(many) => table.multi_selection(many),
        };
        match activates {
            true => table.on_activate(heard).into(),
            false => table.into(),
        }
    } else {
        let row = |n: &u32| ListRow::new(n.to_string()).disabled(*n == 3);
        let mut list = List::new(move || items.get(), |n| *n, row).build_rows(BuildRows::Visible);
        list = match of {
            Selection::None => list,
            Selection::Single(one) => list.selection(one),
            Selection::Multiple(many) => list.multi_selection(many),
        };
        match activates {
            true => list.on_activate(heard).into(),
            false => list.into(),
        }
    }
}

fn start(view: impl Fn() -> View + 'static, capabilities: Capabilities) -> HeadlessUi {
    ACTIVATED.take();
    HeadlessUi::with_capabilities(App::new().window(Window::new("t", view)), capabilities)
}

fn show(table: bool, of: Selection<u32>, activates: bool) -> (HeadlessUi, WidgetId) {
    let items = signal(vec![1u32, 2, 3]);
    let view = move || rows(table, items, of, activates);
    let ui = start(view, headless_capabilities());
    let id = ui.only(WidgetKind::Table);
    (ui, id)
}

/// The press of the row at `index` as the table shows it now.
fn press(ui: &HeadlessUi, id: WidgetId, index: u32) -> Event {
    let table = ui.table(id);
    let (revision, row) = (table.revision, table.row(index).map(|r| r.id));
    let row = RowRef::new(index, row);
    Event::RowPressed { id, revision, row }
}

/// A table says that its rows may be pressed where that does something, to a
/// backend that knows it.
#[test]
fn a_table_that_activates_offers_a_press() {
    for table in [false, true] {
        for activates in [false, true] {
            let offers = |ui: &HeadlessUi, id: WidgetId| ui.widgets[&id].wave6.actions;
            let of = Selection::Single(signal(None));
            let (mut ui, id) = show(table, of, activates);
            let expected = if activates {
                Actions::PRESS
            } else {
                Actions::NONE
            };
            assert_eq!(offers(&ui, id), expected, "table: {table}");
            assert_eq!(ui.press_table_row(id, 0).is_ok(), activates);
            assert_eq!(ACTIVATED.take().len(), usize::from(activates));
            // One that comes though it is not offered is nothing.
            if !activates {
                ui.event(press(&ui, id, 0));
                assert_eq!(ui.focused(), None);
            }

            let mut capabilities = headless_capabilities();
            capabilities.accessibility_actions = false;
            let items = signal(vec![1]);
            let ui = start(move || rows(table, items, of, activates), capabilities);
            let id = ui.only(WidgetKind::Table);
            assert_eq!(offers(&ui, id), Actions::NONE, "the backend has none");
        }
    }
}

/// While nobody listens for the activation a row offers no press.
#[test]
fn it_follows_who_listens() {
    let listens = signal(false);
    let view = move || {
        Table::new(|| vec![1u32], |n: &u32| *n)
            .column(TableColumn::new("n", "N", |n: &u32| {
                Cell::text(n.to_string())
            }))
            .on_activate(|keys| ACTIVATED.with_borrow_mut(|all| all.push(keys)))
            .activates_while(Rc::new(move || listens.get()))
            .into()
    };
    let mut ui = start(view, headless_capabilities());
    let id = ui.only(WidgetKind::Table);
    for on in [false, true, false] {
        listens.set(on);
        ui.flush();
        assert_eq!(ui.press_table_row(id, 0).is_ok(), on);
        assert_eq!(ACTIVATED.take().len(), usize::from(on));
    }
}

/// A press selects that row alone, activates it and takes the focus, as a
/// click does.
#[test]
fn a_press_selects_and_activates_one_row() {
    for table in [false, true] {
        let (one, many) = (signal(Some(1u32)), signal(vec![1u32, 2]));
        let (mut ui, id) = show(table, Selection::Single(one), true);
        ui.press_table_row(id, 1).unwrap();
        assert_eq!((one.get(), ACTIVATED.take()), (Some(2), vec![vec![2]]));
        assert_eq!(ui.focused(), Some(id));
        // Again, with nothing to change.
        ui.press_table_row(id, 1).unwrap();
        assert_eq!((one.get(), ACTIVATED.take()), (Some(2), vec![vec![2]]));

        let (mut ui, id) = show(table, Selection::Multiple(many), true);
        ui.press_table_row(id, 1).unwrap();
        assert_eq!((many.get(), ACTIVATED.take()), (vec![2], vec![vec![2]]));
        assert_eq!(ui.table(id).lead, Some(1), "the keyboard goes on from it");

        // One that does not select remembers the row for Return.
        let (mut ui, id) = show(table, Selection::None, true);
        ui.press_table_row(id, 1).unwrap();
        assert_eq!(ACTIVATED.take(), [[2]]);
        let of = ui.table(id);
        assert!(of.selection.is_empty() && of.lead == Some(1));
    }
}

/// A press is of the row that was pressed, by its id or as the table was then.
#[test]
fn a_late_press_is_no_other_rows() {
    for table in [false, true] {
        for known in [true, false] {
            let (items, one) = (signal(vec![1u32, 2, 3]), signal(None));
            let view = move || rows(table, items, Selection::Single(one), true);
            let mut ui = start(view, headless_capabilities());
            let id = ui.only(WidgetKind::Table);
            let pressed = |ui: &HeadlessUi, index| match press(ui, id, index) {
                Event::RowPressed { id, revision, row } if !known => {
                    let row = RowRef::new(row.index, None);
                    Event::RowPressed { id, revision, row }
                }
                event => event,
            };
            let (first, second) = (pressed(&ui, 0), pressed(&ui, 1));
            items.set(vec![9, 2, 3]);
            ui.flush();
            ui.event(first);
            assert_eq!((one.get(), ACTIVATED.take()), (None, vec![]), "it is gone");
            items.set(vec![8, 9, 2, 3]);
            ui.flush();
            ui.event(second);
            assert_eq!((one.get(), ACTIVATED.take()), (Some(2), vec![vec![2]]));
            // The third is disabled.
            let disabled = pressed(&ui, 3);
            ui.event(disabled);
            assert_eq!((one.get(), ACTIVATED.take()), (Some(2), vec![]));
            assert!(ui.press_table_row(id, 3).is_err());
        }
    }
}

/// Behind a dialog or hidden it does nothing.
#[test]
fn a_press_out_of_reach_does_nothing() {
    for table in [false, true] {
        let hidden = signal(false);
        let (items, one) = (signal(vec![1u32]), signal(None));
        let view = move || {
            let rows = rows(table, items, Selection::Single(one), true);
            let held = Column::new().child(rows).hidden(move || hidden.get());
            let open = Button::new("Open").on_click(|| {
                let over = || Text::new("Over").into();
                SHOWN.set(Some(show_modal_overlay(OverlayPlacement::Center, over)));
            });
            Column::new().child(open).child(held).into()
        };
        let mut ui = start(view, headless_capabilities());
        let id = ui.only(WidgetKind::Table);
        for case in ["hidden", "behind", "there"] {
            hidden.set(case == "hidden");
            ui.flush();
            if case == "behind" {
                ui.click("Open");
            }
            let late = press(&ui, id, 0);
            let refused = ui.press_table_row(id, 0).is_err();
            ui.event(late);
            let none = case != "there";
            assert_eq!(refused, none, "{case}");
            assert_eq!(ACTIVATED.take().is_empty(), none, "{case}");
            if let Some(shown) = SHOWN.take() {
                shown.close();
            }
            ui.flush();
        }
    }
}

/// While the pointer holds a press in the window, a press of a row is nothing.
#[test]
fn a_press_does_nothing_while_the_pointer_holds_one() {
    let (items, one) = (signal(vec![1u32]), signal(None));
    let view = move || {
        let pad = Surface::new().width(40.0).height(40.0).on_pointer(|_| {});
        let rows = rows(true, items, Selection::Single(one), true);
        Column::new().child(pad).child(rows).into()
    };
    let mut ui = start(view, headless_capabilities());
    let id = ui.only(WidgetKind::Table);
    ui.pointer_down(W, 10.0, 10.0, PointerButton::Primary);
    ui.press_table_row(id, 0).unwrap();
    assert_eq!((one.get(), ACTIVATED.take()), (None, vec![]));
    ui.pointer_up(W, 10.0, 10.0, PointerButton::Primary);
    ui.press_table_row(id, 0).unwrap();
    assert_eq!((one.get(), ACTIVATED.take()), (Some(1), vec![vec![1]]));
}

/// A press of a row waits for the focus, and what comes meanwhile in the
/// window after it: another row's, or what is asked of a surface.
#[test]
fn what_follows_a_press_waits_for_it() {
    let (items, acted) = (signal(vec![1u32, 2]), signal(0));
    let view = move || {
        let act = move |_| acted.set(ACTIVATED.with_borrow(Vec::len));
        let own = Surface::new().a11y_actions(|| Actions::SELECT, act);
        let rows = rows(true, items, Selection::None, true);
        Column::new()
            .child(TextInput::new())
            .child(own)
            .child(rows)
            .into()
    };
    let mut ui = start(view, headless_capabilities());
    let (id, field) = (ui.only(WidgetKind::Table), ui.only(WidgetKind::TextInput));
    ui.focus(field);
    let offers = |w: &crate::headless::FakeWidget| w.wave6.actions == Actions::SELECT;
    let own = *ui.widgets.iter().find(|(_, w)| offers(w)).expect("it").0;
    let core = ui.core().clone();
    core.handle_event(press(&ui, id, 1));
    core.handle_event(press(&ui, id, 0));
    let action = Action::Select;
    core.handle_event(Event::AccessibilityAction { id: own, action });
    assert_eq!(core.presses_waiting(), 1);
    assert_eq!((ACTIVATED.with_borrow(Vec::len), acted.get()), (0, 0));
    core.handle_event(Event::FocusChanged { id, focused: true });
    assert_eq!((ACTIVATED.take(), acted.get()), (vec![vec![2], vec![1]], 2));
    assert_eq!(core.presses_waiting(), 0);
}
