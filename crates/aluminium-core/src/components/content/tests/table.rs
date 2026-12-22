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

// ---------------------------------------------------------------------------
// §3.3: every behaviour's default and its override

use super::{gnome, windows};
use crate::components::content::{
    Activation, AfterReorder, Insertion, ListSizing, Overscan, RowHeight, RowInfo, Separators,
    SortMode, SortOrder, TableColumnWidth, TableLayout,
};
use crate::protocol::{
    ColumnId, Event, RowActivation, RowQuery, RowSeparators, RowStep, SelectIntent, SortDirection,
    TableSelection,
};

use crate::theme::{Length, Theme};

/// Mount `table(vms(n))` under `theme` in a 480×400 window.
fn mount_with(
    theme: Theme,
    n: u32,
    table: impl Fn(Table<Vm, u32>) -> Table<Vm, u32> + 'static,
) -> (HeadlessUi, WidgetId, Signal<Vec<Vm>>) {
    let items = signal(vms(n));
    let ui = run(theme, 480.0, 400.0, move || table(vm_table(items)).into());
    let id = the_table(&ui);
    (ui, id, items)
}

fn mount(
    n: u32,
    table: impl Fn(Table<Vm, u32>) -> Table<Vm, u32> + 'static,
) -> (HeadlessUi, WidgetId, Signal<Vec<Vm>>) {
    mount_with(macos(), n, table)
}

#[test]
fn a_table_builds_visible_rows_by_default_and_every_row_with_all() {
    let (mut ui, table, _) = mount(300, |t| t);
    let (rows, visible) = built(&ui, table);
    assert!((rows as u32) < 300 && rows as u32 <= 2 * visible + 8);

    let (mut all, id, _) = mount(300, |t| t.build_rows(BuildRows::All));
    assert_eq!(built(&all, id).0, 300, "All puts every row");
    // Scrolling releases nothing.
    all.scroll_table_to(id, 250);
    assert_eq!(built(&all, id).0, 300);
    ui.scroll_table_to(table, 250);
    assert!(ui.table(table).row(0).is_none());
}

#[test]
fn rows_not_built_take_their_state_from_the_row_closure_or_row_info() {
    // Every third row is disabled. Select All never built most of them.
    let disabled = |vm: &Vm| vm.id % 3 == 0;
    for with_info in [false, true] {
        let selection: Signal<Vec<u32>> = signal(Vec::new());
        let (mut ui, table, _) = mount(3_000, move |t| {
            let t = t.multi_selection(selection);
            if with_info {
                t.row_info(move |vm: &Vm| RowInfo::new(vm.name.as_str()).enabled(!disabled(vm)))
            } else {
                t.disabled(disabled)
            }
        });
        ui.focus(table);
        ui.select_intent(table, SelectIntent::All);
        let keys = selection.get();
        assert_eq!(keys.len(), 2_000, "with row_info: {with_info}");
        assert!(keys.iter().all(|k| k % 3 != 0));
        assert_eq!(ui.table(table).selection.len(), 1_000);
        // Shift-End from row 1 extends over unbuilt rows, skipping the
        // disabled ones.
        ui.click_row(table, 1);
        ui.select_intent(
            table,
            SelectIntent::Move {
                step: RowStep::End,
                extend: true,
            },
        );
        let keys = selection.get();
        assert_eq!(keys.first(), Some(&1));
        assert_eq!(keys.last(), Some(&2_999));
        assert!(keys.iter().all(|k| k % 3 != 0));
        // An arrow from row 2 jumps the disabled row 3.
        ui.click_row(table, 2);
        ui.select_intent(
            table,
            SelectIntent::Move {
                step: RowStep::Down,
                extend: false,
            },
        );
        assert_eq!(selection.get(), vec![4]);
    }
}

#[test]
fn the_long_list_warning_follows_the_matrix() {
    let list = |n: u32, f: fn(List<u32, Vm>) -> List<u32, Vm>| {
        let items = signal(vms(n));
        let ui = run(macos(), 480.0, 400.0, move || {
            f(List::new(
                move || items.get(),
                |vm: &Vm| vm.id,
                |vm| ListRow::new(vm.name.clone()),
            )
            .label("Virtual machines"))
            .into()
        });
        (ui, items)
    };
    take_rows_warnings();
    // Not set: silent at 500, once at 501, not again at 600.
    let (mut ui, items) = list(500, |l| l);
    assert!(take_rows_warnings().is_empty());
    items.set(vms(501));
    ui.flush();
    let warnings = take_rows_warnings();
    assert_eq!(warnings.len(), 1);
    assert_eq!(
        warnings[0],
        "aluminium: the list \"Virtual machines\" builds all of its 501 rows, which is slow.\n\
         Add `.build_rows(BuildRows::Visible)` to build only the rows on screen, or\n\
         `.build_rows(BuildRows::All)` to keep this and silence the warning."
    );
    items.set(vms(600));
    ui.flush();
    assert!(take_rows_warnings().is_empty());
    // All: the author chose.
    list(2_140, |l| l.build_rows(BuildRows::All));
    assert!(take_rows_warnings().is_empty());
    // Visible, native: none.
    list(2_140, |l| l.build_rows(BuildRows::Visible));
    assert!(take_rows_warnings().is_empty());
    // Visible with FitContent: at mount, whatever the count.
    let (ui, _) = list(3, |l| {
        l.build_rows(BuildRows::Visible)
            .sizing(ListSizing::FitContent)
    });
    let warnings = take_rows_warnings();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("ListSizing::Fill"), "{}", warnings[0]);
    assert!(!ui.widgets.values().any(|w| w.kind == WidgetKind::Table));

    // Without tables: Visible lists and tables warn above 500, naming the
    // backend; All stays silent.
    let off = |view: fn() -> crate::view::View| {
        without_tables(App::new().window(Window::new("t", view)).theme(macos()))
    };
    off(|| {
        List::new(
            || vms(501),
            |vm: &Vm| vm.id,
            |vm| ListRow::new(vm.name.clone()),
        )
        .build_rows(BuildRows::Visible)
        .into()
    });
    let warnings = take_rows_warnings();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("this backend has no native table"));
    off(|| vm_table(signal(vms(501))).into());
    assert_eq!(take_rows_warnings().len(), 1);
    off(|| vm_table(signal(vms(501))).build_rows(BuildRows::All).into());
    off(|| vm_table(signal(vms(500))).into());
    assert!(take_rows_warnings().is_empty());
}

#[test]
fn options_that_need_visible_rows_warn_on_a_composed_list() {
    take_rows_warnings();
    let items = signal(vms(10));
    run(macos(), 480.0, 400.0, move || {
        List::new(
            move || items.get(),
            |vm: &Vm| vm.id,
            |vm| ListRow::new(vm.name.clone()),
        )
        .overscan(Overscan::Rows(2))
        .into()
    });
    let warnings = take_rows_warnings();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("`.overscan(..)`") && warnings[0].contains("BuildRows::Visible"));
}

#[test]
fn overscan_is_half_a_viewport_by_default_and_a_row_count_when_set() {
    let (mut ui, table, _) = mount(10_000, |t| t);
    ui.scroll_table_to(table, 5_000);
    let t = ui.table(table);
    let visible = t.visible().unwrap();
    let extra = (visible.count / 2).max(4);
    let held: Vec<u32> = t.rows().map(|r| r.index).collect();
    assert_eq!(held.first(), Some(&(visible.first - extra)));
    assert_eq!(
        held.last(),
        Some(&(visible.first + visible.count - 1 + extra))
    );

    let (mut ui, table, _) = mount(10_000, |t| t.overscan(Overscan::Rows(1)));
    ui.scroll_table_to(table, 5_000);
    let t = ui.table(table);
    let visible = t.visible().unwrap();
    let held: Vec<u32> = t.rows().map(|r| r.index).collect();
    assert_eq!(held.first(), Some(&(visible.first - 1)));
    assert_eq!(held.last(), Some(&(visible.first + visible.count)));
}

#[test]
fn row_height_is_the_platforms_by_default_and_fixed_when_set() {
    let theme = macos();
    let platform = theme
        .layout
        .row_height(crate::protocol::ControlSize::Regular);
    let (ui, table, _) = mount(10, |t| t);
    let model = ui.table(table).model.clone().unwrap();
    assert!(model.row_height >= platform);
    assert_eq!(ui.table(table).row(0).unwrap().height, model.row_height);

    let (ui, table, _) = mount(10, |t| t.row_height(RowHeight::Fixed(Length::Points(50.0))));
    assert_eq!(ui.table(table).model.as_ref().unwrap().row_height, 50.0);
    assert_eq!(ui.table(table).row(3).unwrap().height, 50.0);
}

#[test]
fn text_is_one_line_with_an_end_ellipsis_by_default_and_as_set_per_cell() {
    let (ui, table, _) = mount(3, |t| t);
    let cell = &ui.table(table).row(0).unwrap().cells[0];
    assert_eq!((cell.text_lines, cell.detail_lines), (1, 1));
    assert_eq!(cell.truncation, crate::protocol::Truncation::End);

    let items = signal(vms(3));
    let ui = run(macos(), 480.0, 400.0, move || {
        Table::new(move || items.get(), |vm: &Vm| vm.id)
            .column(TableColumn::new("name", "Name", |vm: &Vm| {
                Cell::text(vm.name.clone())
                    .lines(3)
                    .truncation(crate::protocol::Truncation::Middle)
            }))
            .into()
    });
    let table = the_table(&ui);
    let cell = &ui.table(table).row(0).unwrap().cells[0];
    assert_eq!(cell.text_lines, 3);
    assert_eq!(cell.truncation, crate::protocol::Truncation::Middle);
}

#[test]
fn a_double_click_activates_by_default_and_one_click_with_single_click() {
    for (activation, clicks_to_activate) in [
        (None, 2),
        (Some(Activation::DoubleClick), 2),
        (Some(Activation::SingleClick), 1),
    ] {
        let activated = Rc::new(RefCell::new(Vec::<Vec<u32>>::new()));
        let log = activated.clone();
        let (mut ui, table, _) = mount(10, move |t| {
            let log = log.clone();
            let t = t.on_activate(move |keys| log.borrow_mut().push(keys));
            match activation {
                Some(a) => t.activation(a),
                None => t,
            }
        });
        let model = ui.table(table).model.clone().unwrap();
        let expected = if clicks_to_activate == 1 {
            RowActivation::SingleClick
        } else {
            RowActivation::DoubleClick
        };
        assert_eq!(model.activation, expected);
        ui.click_row(table, 2);
        assert_eq!(activated.borrow().len(), 2 - clicks_to_activate);
        ui.double_click_row(table, 3);
        assert_eq!(activated.borrow().last(), Some(&vec![3]));
        // Return activates whenever there is an `on_activate`.
        assert!(ui.press_return_in_table(table));
    }
}

#[test]
fn selection_is_none_single_or_multiple_by_the_signal_given() {
    let (ui, table, _) = mount(5, |t| t);
    assert_eq!(
        ui.table(table).model.as_ref().unwrap().selection,
        TableSelection::None
    );
    let one: Signal<Option<u32>> = signal(None);
    let (ui, table, _) = mount(5, move |t| t.selection(one));
    assert_eq!(
        ui.table(table).model.as_ref().unwrap().selection,
        TableSelection::Single
    );
    let many: Signal<Vec<u32>> = signal(Vec::new());
    let (mut ui, table, _) = mount(5, move |t| t.multi_selection(many));
    assert_eq!(
        ui.table(table).model.as_ref().unwrap().selection,
        TableSelection::Multiple
    );
    ui.click_row(table, 1);
    ui.click_row_with(table, 3, Modifiers::SHIFT);
    assert_eq!(many.get(), vec![1, 2, 3]);
}

#[test]
fn separators_follow_the_platform_on_a_table_and_are_none_on_a_list() {
    for (theme, expected) in [
        (macos(), RowSeparators::None),
        (windows(), RowSeparators::None),
        (gnome(), RowSeparators::Lines),
    ] {
        let (ui, table, _) = mount_with(theme.clone(), 3, |t| t);
        assert_eq!(ui.table(table).model.as_ref().unwrap().separators, expected);
        let items = signal(vms(3));
        let ui = run(theme, 480.0, 400.0, move || {
            List::new(
                move || items.get(),
                |vm: &Vm| vm.id,
                |vm| ListRow::new(vm.name.clone()),
            )
            .build_rows(BuildRows::Visible)
            .into()
        });
        let list = the_table(&ui);
        assert_eq!(
            ui.table(list).model.as_ref().unwrap().separators,
            RowSeparators::None
        );
    }
    let (ui, table, _) = mount_with(gnome(), 3, |t| t.separators(Separators::Alternating));
    assert_eq!(
        ui.table(table).model.as_ref().unwrap().separators,
        RowSeparators::Alternating
    );
}

#[test]
fn a_table_shows_its_header_unless_told_not_to() {
    let (ui, table, _) = mount(3, |t| t);
    assert!(ui.table(table).model.as_ref().unwrap().header);
    let (ui, table, _) = mount(3, |t| t.header(false));
    let model = ui.table(table).model.clone().unwrap();
    assert!(!model.header);
    // Still a table, not a list.
    assert_eq!(model.semantics, crate::protocol::TableSemantics::Table);
}

#[test]
fn columns_are_flexible_and_resizable_by_default_and_as_set() {
    let (ui, table, _) = mount(3, |t| t);
    let model = ui.table(table).model.clone().unwrap();
    assert!(model.columns.iter().all(|c| c.resizable && c.max.is_none()));
    assert!(!model.reorderable_columns);
    // `min` fits the title and the sort mark.
    assert!(model
        .columns
        .iter()
        .all(|c| c.min > 0.0 && c.width >= c.min));

    let items = signal(vms(3));
    let ui = run(macos(), 480.0, 400.0, move || {
        Table::new(move || items.get(), |vm: &Vm| vm.id)
            .column(
                TableColumn::new("name", "Name", |vm: &Vm| Cell::text(vm.name.clone()))
                    .width(TableColumnWidth::Fixed(Length::Points(120.0)))
                    .resizable(false),
            )
            .reorderable_columns(true)
            .into()
    });
    let table = the_table(&ui);
    let model = ui.table(table).model.clone().unwrap();
    assert_eq!(model.columns[0].width, 120.0);
    assert!(!model.columns[0].resizable);
    assert!(model.reorderable_columns);
}

#[test]
fn column_changes_are_forgotten_by_default_and_kept_in_a_layout() {
    let layout = signal(TableLayout::default());
    let (mut ui, table, _) = mount(3, move |t| t.reorderable_columns(true).layout(layout));
    ui.deliver(Event::ColumnResized {
        id: table,
        column: ColumnId(2),
        width: 90.0,
    });
    ui.deliver(Event::ColumnMoved {
        id: table,
        column: ColumnId(2),
        to: 0,
    });
    ui.flush();
    assert_eq!(layout.get().widths, vec![("cpu".to_string(), 90.0)]);
    assert_eq!(
        layout.get().order,
        vec!["cpu".to_string(), "name".to_string()]
    );
    let model = ui.table(table).model.clone().unwrap();
    assert_eq!(model.columns[0].id, ColumnId(2));
    assert_eq!(model.columns[0].width, 90.0);
    // A stored layout is applied at mount.
    let stored = signal(TableLayout {
        widths: vec![("name".into(), 77.0)],
        order: vec!["cpu".into()],
    });
    let (ui, table, _) = mount(3, move |t| t.layout(stored));
    let model = ui.table(table).model.clone().unwrap();
    assert_eq!(model.columns[0].id, ColumnId(2));
    assert_eq!(model.columns[1].width, 77.0);

    // Without a layout nothing is kept, and nothing fails.
    let (mut ui, table, _) = mount(3, |t| t);
    ui.deliver(Event::ColumnResized {
        id: table,
        column: ColumnId(1),
        width: 90.0,
    });
}

fn names(ui: &HeadlessUi, table: WidgetId, n: u32) -> Vec<String> {
    (0..n)
        .map(|i| ui.table(table).row(i).unwrap().cells[0].text.clone())
        .collect()
}

#[test]
fn a_header_click_sorts_ascending_then_descending_or_leaves_it_to_the_app() {
    // A column without `sort_by` does not sort in the built-in mode.
    let (ui, table, _) = mount(4, |t| t);
    assert!(ui
        .table(table)
        .model
        .as_ref()
        .unwrap()
        .columns
        .iter()
        .all(|c| !c.sortable));

    // With `sort_by`, the rows follow.
    let items = signal(vec![
        Vm {
            id: 1,
            name: "b".into(),
            cpu: 0,
        },
        Vm {
            id: 2,
            name: "c".into(),
            cpu: 0,
        },
        Vm {
            id: 3,
            name: "a".into(),
            cpu: 0,
        },
    ]);
    let selection: Signal<Option<u32>> = signal(Some(2));
    let mut ui = run(macos(), 480.0, 400.0, move || {
        Table::new(move || items.get(), |vm: &Vm| vm.id)
            .selection(selection)
            .column(
                TableColumn::new("name", "Name", |vm: &Vm| Cell::text(vm.name.clone()))
                    .sort_by(|a, b| a.name.cmp(&b.name)),
            )
            .into()
    });
    let table = the_table(&ui);
    ui.click_table_header(table, ColumnId(1));
    assert_eq!(names(&ui, table, 3), ["a", "b", "c"]);
    // The selection is kept by key.
    assert_eq!(selection.get(), Some(2));
    assert_eq!(
        ui.table(table).selection,
        vec![RowRange { first: 2, count: 1 }]
    );
    ui.click_table_header(table, ColumnId(1));
    assert_eq!(names(&ui, table, 3), ["c", "b", "a"]);
    assert_eq!(
        ui.table(table)
            .model
            .as_ref()
            .unwrap()
            .sort
            .map(|s| s.direction),
        Some(SortDirection::Descending)
    );

    // App mode: only the signal changes.
    let sort = signal(None::<SortOrder>);
    let items = signal(vec![
        Vm {
            id: 1,
            name: "b".into(),
            cpu: 0,
        },
        Vm {
            id: 2,
            name: "a".into(),
            cpu: 0,
        },
    ]);
    let mut ui = run(macos(), 480.0, 400.0, move || {
        Table::new(move || items.get(), |vm: &Vm| vm.id)
            .sort(sort)
            .sort_mode(SortMode::App)
            .column(
                TableColumn::new("name", "Name", |vm: &Vm| Cell::text(vm.name.clone()))
                    .sort_by(|a, b| a.name.cmp(&b.name)),
            )
            .column(
                TableColumn::new("cpu", "CPU", |vm: &Vm| Cell::text(vm.cpu.to_string()))
                    .unsortable(),
            )
            .into()
    });
    let table = the_table(&ui);
    ui.click_table_header(table, ColumnId(1));
    assert_eq!(sort.get(), Some(SortOrder::ascending("name")));
    assert_eq!(names(&ui, table, 2), ["b", "a"]);
    assert!(!ui.table(table).model.as_ref().unwrap().columns[1].sortable);
    ui.click_table_header(table, ColumnId(2));
    assert_eq!(sort.get(), Some(SortOrder::ascending("name")));
}

#[test]
fn after_a_reorder_the_lead_stays_put_by_default_or_the_view_goes_to_the_top() {
    let reversed = |n: u32| {
        let mut v = vms(n);
        v.reverse();
        v
    };
    for after in [None, Some(AfterReorder::ScrollToTop)] {
        let selection: Signal<Option<u32>> = signal(None);
        let (mut ui, table, items) = mount(1_000, move |t| {
            let t = t.selection(selection);
            match after {
                Some(a) => t.after_reorder(a),
                None => t,
            }
        });
        ui.scroll_table_to(table, 500);
        ui.click_row(table, 505);
        let top = |ui: &HeadlessUi| ui.table(table).top_of(505) - ui.table(table).offset();
        let before = top(&ui);
        items.set(reversed(1_000));
        ui.flush();
        assert_eq!(selection.get(), Some(505));
        match after {
            None => {
                // Row 505 is now at index 494, where it was on screen.
                let now = ui.table(table).top_of(494) - ui.table(table).offset();
                assert!((now - before).abs() < 0.5, "{now} vs {before}");
            }
            Some(_) => assert_eq!(ui.table(table).offset(), 0.0),
        }
    }
}

#[test]
fn rows_added_above_keep_the_view_still_or_follow_the_top_with_stay_at_start() {
    for insertion in [None, Some(Insertion::StayAtStart)] {
        let (mut ui, table, items) = mount(100, move |t| match insertion {
            Some(i) => t.insertion(i),
            None => t,
        });
        // At the top, rows arrive above.
        let mut more = vec![Vm {
            id: 9_000,
            name: "new".into(),
            cpu: 0,
        }];
        more.extend(vms(100));
        items.set(more);
        ui.flush();
        let first = ui.table(table).visible().unwrap().first;
        match insertion {
            None => assert_eq!(first, 1, "the rows on screen did not move"),
            Some(_) => assert_eq!(first, 0, "the top is followed"),
        }
    }
}

#[test]
fn typing_selects_the_next_match_unless_type_select_is_off() {
    for on in [true, false] {
        let selection: Signal<Option<u32>> = signal(None);
        let (mut ui, table, _) = mount(10_000, move |t| t.selection(selection).type_select(on));
        ui.focus(table);
        ui.deliver(Event::TableTypeSelect {
            id: table,
            text: "VM 9876".into(),
        });
        ui.flush();
        if on {
            // Far out of view: found, selected and scrolled to.
            assert_eq!(selection.get(), Some(9_876));
            assert!(ui.table(table).visible().unwrap().contains(9_876));
        } else {
            assert_eq!(selection.get(), None);
        }
    }
}

#[test]
fn rows_scrolled_away_are_dropped_with_visible_and_kept_with_all() {
    let (mut ui, table, _) = mount(1_000, |t| t);
    ui.scroll_table_to(table, 900);
    assert!(ui.table(table).row(0).is_none());
    let (mut ui, table, _) = mount(1_000, |t| t.build_rows(BuildRows::All));
    ui.scroll_table_to(table, 900);
    assert!(ui.table(table).row(0).is_some());
}

#[test]
fn lookup_finds_rows_by_name_after_a_row_and_by_identifier() {
    let items = signal(vec![
        Vm {
            id: 1,
            name: "twin".into(),
            cpu: 0,
        },
        Vm {
            id: 2,
            name: "solo".into(),
            cpu: 0,
        },
        Vm {
            id: 3,
            name: "twin".into(),
            cpu: 0,
        },
    ]);
    let mut ui = run(macos(), 480.0, 400.0, move || {
        Table::new(move || items.get(), |vm: &Vm| vm.id)
            .column(TableColumn::new("name", "Name", |vm: &Vm| {
                Cell::text(vm.name.clone())
            }))
            .row_test_id(|vm| format!("vm-{}", vm.id))
            .into()
    });
    let table = the_table(&ui);
    let first = ui.table(table).row(0).unwrap().id;
    let r = ui.locate_row(
        table,
        RowQuery::Name {
            text: "twin".into(),
            after: None,
        },
    );
    ui.flush();
    assert_eq!(
        ui.table(table).located(r).unwrap().1.map(|r| r.index),
        Some(0)
    );
    let r = ui.locate_row(
        table,
        RowQuery::Name {
            text: "twin".into(),
            after: Some(first),
        },
    );
    ui.flush();
    assert_eq!(
        ui.table(table).located(r).unwrap().1.map(|r| r.index),
        Some(2)
    );
    let r = ui.locate_row(
        table,
        RowQuery::Identifier {
            text: "vm-2".into(),
            after: None,
        },
    );
    ui.flush();
    assert_eq!(
        ui.table(table).located(r).unwrap().1.map(|r| r.index),
        Some(1)
    );
    let r = ui.locate_row(
        table,
        RowQuery::Name {
            text: "none".into(),
            after: None,
        },
    );
    ui.flush();
    assert_eq!(ui.table(table).located(r).unwrap().1, None);
}

#[test]
fn row_readback_carries_enabled_and_the_identifier() {
    let (ui, table, _) = mount(5, |t| {
        t.disabled(|vm| vm.id == 2)
            .row_test_id(|vm| format!("vm-{}", vm.id))
    });
    let t = ui.table(table);
    assert!(t.row(1).unwrap().enabled);
    assert!(!t.row(2).unwrap().enabled);
    assert_eq!(t.row(3).unwrap().identifier, "vm-3");
}
