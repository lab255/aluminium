//! `Table`, and `List` with `BuildRows::Visible`, over the rows core and
//! the headless reference table (`WAVE6.md` §3).

use super::{list, macos, run};
use crate::components::content::{
    take_rows_warnings, BuildRows, Cell, List, ListRow, RowStore, Table, TableColumn,
};
use crate::headless::{headless_capabilities, HeadlessUi};
use crate::protocol::{Capabilities, Key, Modifiers, RowRange, WidgetId, WidgetKind};
use crate::reactive::{signal, Signal};
use crate::{App, Window};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, PartialEq, Debug)]
pub(super) struct Vm {
    pub id: u32,
    pub name: String,
    pub cpu: u32,
}

pub(super) fn vms(n: u32) -> Vec<Vm> {
    (0..n)
        .map(|id| Vm {
            id,
            name: format!("vm {id}"),
            cpu: (id * 7) % 100,
        })
        .collect()
}

/// A two-column table of `items`.
pub(super) fn vm_table(items: Signal<Vec<Vm>>) -> Table<Vm, u32> {
    Table::new(move || items.get(), |vm: &Vm| vm.id)
        .label("Machines")
        .column(TableColumn::new("name", "Name", |vm: &Vm| {
            Cell::text(vm.name.clone())
        }))
        .column(TableColumn::new("cpu", "CPU", |vm: &Vm| {
            Cell::number(vm.cpu.to_string())
        }))
}

/// The one table widget in `ui`.
pub(super) fn the_table(ui: &HeadlessUi) -> WidgetId {
    let tables: Vec<WidgetId> = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == WidgetKind::Table)
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(tables.len(), 1, "one table: {tables:?}");
    tables[0]
}

/// Rows the backend holds, and the visible range's length.
fn built(ui: &HeadlessUi, table: WidgetId) -> (usize, u32) {
    let t = ui.table(table);
    (t.rows().count(), t.visible().map_or(0, |r| r.count))
}

fn without_tables(app: App) -> HeadlessUi {
    HeadlessUi::with_capabilities(
        app,
        Capabilities {
            tables: false,
            ..headless_capabilities()
        },
    )
}

#[test]
fn a_table_mounts_a_native_table_and_builds_only_rows_near_the_viewport() {
    take_rows_warnings();
    for n in [1_000, 100_000] {
        let items = signal(vms(n));
        let mut ui = run(macos(), 480.0, 400.0, move || vm_table(items).into());
        let table = the_table(&ui);
        let t = ui.table(table);
        assert_eq!(t.count, n);
        let model = t.model.as_ref().unwrap();
        assert_eq!(model.columns.len(), 2);
        let (rows, visible) = built(&ui, table);
        assert!(visible > 0);
        assert!(
            rows as u32 <= 2 * visible + 8,
            "{n} rows: {rows} built for {visible} visible"
        );
        // A scroll far down builds there and lets the top go.
        ui.scroll_table_to(table, n / 2);
        let (rows, visible) = built(&ui, table);
        assert!(
            rows as u32 <= 2 * visible + 8,
            "after scroll: {rows} for {visible}"
        );
        let t = ui.table(table);
        assert!(t.row(n / 2).is_some());
        assert!(t.row(0).is_none());
    }
    assert!(take_rows_warnings().is_empty());
}

#[test]
fn a_click_selects_and_a_double_click_activates_by_key() {
    let items = signal(vms(50));
    let selection: Signal<Option<u32>> = signal(None);
    let activated = Rc::new(RefCell::new(Vec::new()));
    let log = activated.clone();
    let mut ui = run(macos(), 480.0, 400.0, move || {
        let log = log.clone();
        vm_table(items)
            .selection(selection)
            .on_activate(move |keys| log.borrow_mut().push(keys))
            .into()
    });
    let table = the_table(&ui);
    ui.click_row(table, 3);
    assert_eq!(selection.get(), Some(3));
    assert_eq!(
        ui.table(table).selection,
        vec![RowRange { first: 3, count: 1 }]
    );
    ui.double_click_row(table, 4);
    assert_eq!(selection.get(), Some(4));
    assert_eq!(*activated.borrow(), vec![vec![4]]);
    // The app's selection reaches the table.
    selection.set(Some(10));
    ui.flush();
    assert_eq!(
        ui.table(table).selection,
        vec![RowRange {
            first: 10,
            count: 1
        }]
    );
    // Return activates the selected row.
    assert!(ui.press_return_in_table(table));
    assert_eq!(activated.borrow().last(), Some(&vec![10]));
}

#[test]
fn a_list_without_build_rows_is_composed_and_with_visible_is_a_table() {
    let items = signal(vms(20));
    let ui = run(macos(), 480.0, 400.0, move || {
        List::new(
            move || items.get(),
            |vm: &Vm| vm.id,
            |vm| ListRow::new(vm.name.clone()),
        )
        .into()
    });
    assert!(!ui.widgets.values().any(|w| w.kind == WidgetKind::Table));

    let items = signal(vms(20));
    let ui = run(macos(), 480.0, 400.0, move || {
        List::new(
            move || items.get(),
            |vm: &Vm| vm.id,
            |vm| ListRow::new(vm.name.clone()),
        )
        .build_rows(BuildRows::Visible)
        .into()
    });
    let table = the_table(&ui);
    let t = ui.table(table);
    assert_eq!(t.count, 20);
    assert_eq!(t.model.as_ref().unwrap().columns.len(), 1);
    assert_eq!(t.row(0).unwrap().cells[0].text, "vm 0");
}

#[test]
fn with_tables_off_a_table_is_composed_and_still_selects_and_activates() {
    let items = signal(vms(30));
    let selection: Signal<Option<u32>> = signal(None);
    let activated = Rc::new(RefCell::new(Vec::new()));
    let log = activated.clone();
    let mut ui = without_tables(
        App::new()
            .window(Window::new("t", move || {
                let log = log.clone();
                vm_table(items)
                    .selection(selection)
                    .on_activate(move |keys| log.borrow_mut().push(keys))
                    .into()
            }))
            .theme(macos()),
    );
    assert!(!ui.widgets.values().any(|w| w.kind == WidgetKind::Table));
    list::click(&mut ui, "vm 3", Modifiers::NONE, 1);
    assert_eq!(selection.get(), Some(3));
    list::key(&mut ui, Key::Enter, Modifiers::NONE);
    assert_eq!(*activated.borrow(), vec![vec![3]]);
    list::click(&mut ui, "vm 5", Modifiers::NONE, 2);
    assert_eq!(selection.get(), Some(5));
    assert_eq!(activated.borrow().last(), Some(&vec![5]));
}

#[test]
fn row_store_edits_reach_the_table_in_place() {
    let store = RowStore::new(vms(1_000));
    let s = store.clone();
    let mut ui = run(macos(), 480.0, 400.0, move || {
        Table::from_store(&s, |vm: &Vm| vm.id)
            .column(TableColumn::new("name", "Name", |vm: &Vm| {
                Cell::text(vm.name.clone())
            }))
            .into()
    });
    let table = the_table(&ui);
    let before = ui.table(table).revision;
    store.update(2, |vm| vm.name = "renamed".into());
    ui.flush();
    assert_eq!(ui.table(table).row(2).unwrap().cells[0].text, "renamed");
    store.insert(
        0,
        Vm {
            id: 5_000,
            name: "new".into(),
            cpu: 1,
        },
    );
    ui.flush();
    let t = ui.table(table);
    assert_eq!(t.count, 1_001);
    assert!(t.revision > before);
    assert_eq!(t.row(0).unwrap().cells[0].text, "new");
}
