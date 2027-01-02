//! `Table`, and `List` with `BuildRows::Visible`, over the rows core and
//! the headless reference table (`WAVE6.md` §3).

use super::{list, macos, run};
use crate::components::content::{
    take_rows_warnings, BuildRows, Cell, List, ListRow, RowStore, Table, TableColumn,
};
use crate::headless::{headless_capabilities, HeadlessUi};
use crate::protocol::{Capabilities, Key, Modifiers, Mutation, RowRange, WidgetId, WidgetKind};
use crate::reactive::{signal, Signal};
use crate::{App, Column, Text, View, Window};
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

/// A list's one column is sent 0 wide (it fills the table): its rows'
/// trailing views (a detail, an accessory) keep their own width rather
/// than being bounded to 0 (W6-F: the Win32 list showed no counts).
#[test]
fn a_lists_trailing_views_keep_their_width() {
    let items = signal(vms(5));
    let ui = run(macos(), 480.0, 400.0, move || {
        List::new(
            move || items.get(),
            |vm: &Vm| vm.id,
            |vm| ListRow::new(vm.name.clone()).detail("12"),
        )
        .build_rows(BuildRows::Visible)
        .into()
    });
    let hosts: Vec<_> = ui
        .widgets
        .values()
        .filter(|w| matches!(w.parent, crate::protocol::NativeParent::TableCell(_)))
        .collect();
    assert!(!hosts.is_empty(), "no hosted trailing views");
    for w in hosts {
        assert!(w.frame.width > 0.0, "{:?} is {:?}", w.kind, w.frame);
    }
}

/// A native list's detail, alone or before an accessory, is drawn by a
/// control over the row, in the colour the row itself draws its second
/// line in: on the accent while the list has the focus, on the grey one
/// without it, at rest (W6-BF: it stayed dark grey on the blue row).
#[test]
fn a_native_rows_detail_follows_the_rows_state() {
    use crate::protocol::Appearance;
    use crate::theme::Platform;
    for (platform, appearance) in [Platform::MacOS, Platform::Windows, Platform::Linux]
        .into_iter()
        .flat_map(|p| [(p, Appearance::Light), (p, Appearance::Dark)])
    {
        for accessory in [false, true] {
            let items = signal(vms(5));
            let selection = signal(Some(1u32));
            let mut ui = run(Theme::for_platform(platform), 480.0, 400.0, move || {
                Column::new()
                    .child(TextInput::new().test_id("elsewhere"))
                    .child(
                        List::new(
                            move || items.get(),
                            |vm: &Vm| vm.id,
                            move |vm| {
                                let row = ListRow::new(vm.name.clone())
                                    .detail(format!("detail {}", vm.id));
                                match accessory {
                                    true => row.accessory(Button::new("Go")),
                                    false => row,
                                }
                            },
                        )
                        .selection(selection)
                        .build_rows(BuildRows::Visible),
                    )
                    .into()
            });
            ui.set_appearance(appearance);
            ui.flush();
            let table = the_table(&ui);
            let colour = |ui: &HeadlessUi, id: u32| {
                let label = ui.find_by_text(&format!("detail {id}")).expect("detail");
                ui.widgets[&label].text_color.expect("a colour")
            };
            let look = |ui: &HeadlessUi| ui.table(table).look.expect("a look");
            let what = format!("{platform:?} {appearance:?}, accessory {accessory}");
            let of = |c: crate::protocol::ColorValue| c.placeholder_rgba();

            assert_eq!(
                colour(&ui, 1),
                of(look(&ui).selected_unfocused.detail),
                "{what}: selected, unfocused"
            );
            assert_eq!(colour(&ui, 2), of(look(&ui).row.detail), "{what}: at rest");
            ui.focus(table);
            ui.flush();
            assert_eq!(
                colour(&ui, 1),
                of(look(&ui).selected.detail),
                "{what}: selected, focused"
            );
            selection.set(Some(2));
            ui.flush();
            assert_eq!(colour(&ui, 1), of(look(&ui).row.detail), "{what}: left");
            assert_eq!(colour(&ui, 2), of(look(&ui).selected.detail), "{what}: new");
            // Text to act on elsewhere: the selection loses the accent.
            let field = ui.find_by_test_id("elsewhere").expect("the field");
            ui.focus(field);
            ui.flush();
            assert_eq!(
                colour(&ui, 2),
                of(look(&ui).selected_unfocused.detail),
                "{what}: focus gone"
            );
        }
    }
}

/// A list's table sits in the list's box, which draws the background,
/// border and corners as round the composed list's rows: the table's look
/// draws none of them, or a translucent card fill is laid twice (W6-F:
/// the Win32 `lists-virtual` rows were brighter than `lists`). A table
/// alone keeps them.
#[test]
fn a_lists_table_leaves_its_background_and_border_to_the_box() {
    use crate::theme::Platform;
    let theme = Theme::for_platform(Platform::Windows);
    let card = |theme: Theme, list: bool| {
        let items = signal(vms(5));
        let ui = run(theme, 480.0, 400.0, move || {
            if list {
                List::new(
                    move || items.get(),
                    |vm: &Vm| vm.id,
                    |vm| ListRow::new(vm.name.clone()),
                )
                .build_rows(BuildRows::Visible)
                .into()
            } else {
                vm_table(items).into()
            }
        });
        let table = the_table(&ui);
        ui.table(table).look.expect("a look on a macOS host")
    };
    let table = card(theme.clone(), false);
    assert!(
        table.background.placeholder_rgba().a > 0,
        "a table draws its own background"
    );
    assert!(table.border_width > 0.0, "and its border");
    let list = card(theme, true);
    assert_eq!(
        list.background.placeholder_rgba().a,
        0,
        "{:?}",
        list.background
    );
    assert_eq!(list.border_width, 0.0);
    assert_eq!(list.corner_radius, 0.0);
    assert_eq!(list.selected, table.selected, "the rows are still drawn");
}

/// An empty list's empty state falls where the composed list's does: the
/// rows' inset in the box pads the table alone (W6-F: the Win32
/// `lists-virtual` empty state sat 2pt below `lists`').
#[test]
fn an_empty_lists_empty_state_falls_where_the_composed_ones_does() {
    let place = |build: BuildRows| {
        let ui = run(macos(), 480.0, 120.0, move || {
            List::new(
                Vec::<Vm>::new,
                |vm: &Vm| vm.id,
                |vm| ListRow::new(vm.name.clone()),
            )
            // Taller than the box: it starts at the box's top.
            .empty(|| {
                crate::components::content::EmptyState::new("Nothing here")
                    .icon("tray")
                    .message("Items you add appear here.")
                    .action("Add Item", || {})
            })
            .build_rows(build)
            .into()
        });
        super::frame_of(&ui, "Nothing here")
    };
    assert_eq!(place(BuildRows::Visible), place(BuildRows::All));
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
    list::click(&mut ui, "vm 5", Modifiers::NONE, 1);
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
    let disabled = |vm: &Vm| vm.id.is_multiple_of(3);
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

/// The rows' viewport is the frame less the header's height (the theme's
/// `table_header_height`, the height every backend draws its header at),
/// so a table with a header shows fewer rows than one without (W6-F: the
/// reference agrees with a native table about the rows in view).
#[test]
fn a_shown_header_takes_its_height_from_the_rows_viewport() {
    let (ui, with, _) = mount(300, |t| t);
    let (bare, without, _) = mount(300, |t| t.header(false));
    let snapshot = ui
        .core()
        .theme_at(crate::theme::ThemePlace::Widget(with))
        .unwrap();
    let header = crate::theme::table_header_height(
        snapshot.theme(),
        &snapshot.type_style(crate::theme::TextRole::Body),
    );
    // AppKit's own header (`theme/table.rs`).
    assert_eq!(header, 28.0);
    let (a, b) = (ui.table(with), bare.table(without));
    assert_eq!(b.viewport() - a.viewport(), f64::from(header));
    let shown = |t: &crate::headless::HeadlessTable| t.visible().unwrap().count;
    assert!(
        shown(a) < shown(b),
        "{} rows with a header, {} without",
        shown(a),
        shown(b)
    );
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

/// The machines table with its CPU (number) column aligned as `align`
/// says (`None`: the default).
fn cpu_aligned(
    items: Signal<Vec<Vm>>,
    align: Option<crate::protocol::TextAlign>,
) -> crate::view::View {
    let mut cpu = TableColumn::new("cpu", "CPU", |vm: &Vm| Cell::number(vm.cpu.to_string()));
    if let Some(align) = align {
        cpu = cpu.align(align);
    }
    Table::new(move || items.get(), |vm: &Vm| vm.id)
        .label("Machines")
        .column(TableColumn::new("name", "Name", |vm: &Vm| {
            Cell::text(vm.name.clone())
        }))
        .column(cpu)
        .into()
}

#[test]
fn a_number_column_is_trailing_by_default_and_aligned_as_set() {
    use crate::protocol::TextAlign;
    // `Cell::number` cells make their column trailing, its header title
    // too (`WAVE6.md` §9.8 review: as Activity Monitor's are).
    let (ui, table, _) = mount(3, |t| t);
    let model = ui.table(table).model.clone().unwrap();
    assert_eq!(model.columns[0].align, TextAlign::Start, "text leads");
    assert_eq!(model.columns[1].align, TextAlign::End, "numbers trail");
    // An alignment of the column's own wins.
    for align in [TextAlign::Start, TextAlign::Center] {
        let items = signal(vms(3));
        let ui = run(macos(), 480.0, 400.0, move || {
            cpu_aligned(items, Some(align))
        });
        let model = ui.table(the_table(&ui)).model.clone().unwrap();
        assert_eq!(model.columns[1].align, align);
    }
}

#[test]
fn a_composed_number_column_is_trailing_by_default_and_aligned_as_set() {
    use crate::protocol::TextAlign;
    let frames = |align: Option<TextAlign>| {
        let items = signal(vms(3));
        let ui = without_tables(
            App::new()
                .window(Window::new("t", move || cpu_aligned(items, align)))
                .theme(macos()),
        );
        let frame = |text: &str| {
            let id = ui
                .widgets
                .iter()
                .find(|(_, w)| w.text == text)
                .map(|(id, _)| *id)
                .unwrap_or_else(|| panic!("no text {text:?}"));
            ui.absolute_frame(id)
        };
        // The header's title; vm 1's CPU (7) and vm 2's (14).
        (frame("CPU"), frame("7"), frame("14"))
    };
    let right = |f: crate::protocol::Rect| f.x + f.width;
    let (title, seven, fourteen) = frames(None);
    assert!(
        (right(seven) - right(fourteen)).abs() < 0.5,
        "numbers end alike: {seven:?}, {fourteen:?}"
    );
    let (end_title, _, _) = frames(Some(TextAlign::End));
    assert_eq!(title, end_title, "the title trails as the cells do");
    let (start_title, seven, fourteen) = frames(Some(TextAlign::Start));
    assert!(
        (seven.x - fourteen.x).abs() < 0.5,
        "set leading, numbers start alike"
    );
    assert!(start_title.x < title.x, "a leading title starts first");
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
    // The cells follow their columns.
    let row = ui.table(table).row(1).unwrap().clone();
    assert_eq!(
        (row.cells[0].text.as_str(), row.cells[1].text.as_str()),
        ("7", "vm 1")
    );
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

/// A filter (a splice of the keys read again) under `ScrollToTop` goes to
/// the top too, as a sort does; by default the rows on screen stay.
#[test]
fn a_filter_goes_to_the_top_under_scroll_to_top() {
    for after in [None, Some(AfterReorder::ScrollToTop)] {
        let (mut ui, table, items) = mount(1_000, move |t| match after {
            Some(a) => t.after_reorder(a),
            None => t,
        });
        ui.scroll_table_to(table, 500);
        let before = ui.table(table).offset();
        // The first 100 rows filtered out.
        items.set(vms(1_000).into_iter().skip(100).collect());
        ui.flush();
        let now = ui.table(table).offset();
        match after {
            None => assert!(now > 0.0 && now < before, "{now} after {before}"),
            Some(_) => assert_eq!(now, 0.0),
        }
        // The same filter of a store that is not sorted: its `set_all`.
        let store = RowStore::new(vms(1_000));
        let mut ui = run(macos(), 480.0, 400.0, {
            let store = store.clone();
            move || {
                let t = Table::from_store(&store, |vm: &Vm| vm.id).column(TableColumn::new(
                    "name",
                    "Name",
                    |vm: &Vm| Cell::text(vm.name.clone()),
                ));
                match after {
                    Some(a) => t.after_reorder(a),
                    None => t,
                }
                .into()
            }
        });
        let table = the_table(&ui);
        ui.scroll_table_to(table, 500);
        let before = ui.table(table).offset();
        store.set_all(vms(1_000).into_iter().skip(100).collect());
        ui.flush();
        let now = ui.table(table).offset();
        match after {
            None => assert!(now > 0.0 && now < before, "store: {now} after {before}"),
            Some(_) => assert_eq!(now, 0.0, "store"),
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
fn only_rows_in_view_answer_the_keys_of_their_buttons() {
    use crate::protocol::{ButtonRole, Shortcut, WindowId};
    use crate::Button;
    let pressed = signal(Vec::<u32>::new());
    let mut ui = run(macos(), 480.0, 200.0, move || {
        Table::new(|| (0..30u32).collect(), |i: &u32| *i)
            .build_rows(BuildRows::All)
            .column(TableColumn::new("go", "Go", move |i: &u32| {
                let i = *i;
                Cell::view(move || {
                    let button = Button::new("Go").role(ButtonRole::Default);
                    let button = button.shortcut(Shortcut::new(Key::F(5), Modifiers::NONE));
                    button.on_click(move || pressed.update(|all| all.push(i)))
                })
            }))
            .into()
    });
    let table = the_table(&ui);
    let mut first = |offset: f64| {
        ui.scroll_table_to_offset(table, offset);
        pressed.set(Vec::new());
        ui.press_key(WindowId(1), Key::F(5), Modifiers::NONE);
        ui.press_key(WindowId(1), Key::Enter, Modifiers::NONE);
        let row = |i| (ui.table(table).top_of(i), ui.table(table).height_of(i));
        (pressed.get_untracked(), row(3))
    };
    let (keys, (top, height)) = first(0.0);
    assert_eq!(keys, [0, 0]);
    assert_eq!(first(top).0, [3, 3]);
    // In part is in view.
    assert_eq!(first(top + f64::from(height) - 1.0).0, [3, 3]);
    assert_eq!(first(top + f64::from(height)).0, [4, 4]);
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

// ---------------------------------------------------------------------------
// Random edits, and the gating counts of §3.8

/// A small xorshift generator: the same edits every run.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

fn store_table(store: &RowStore<Vm>, selection: Signal<Vec<u32>>) -> crate::view::View {
    Table::from_store(store, |vm: &Vm| vm.id)
        .multi_selection(selection)
        .disabled(|vm| vm.cpu % 11 == 0)
        .column(TableColumn::new("name", "Name", |vm: &Vm| {
            Cell::text(vm.name.clone())
        }))
        .into()
}

/// What a table shows: its count, the rows in view (index, title,
/// enabled), its selection and lead.
fn shown(ui: &HeadlessUi, table: WidgetId) -> (u32, Vec<(u32, String, bool)>, Vec<RowRange>) {
    let t = ui.table(table);
    let rows = match t.visible() {
        Some(v) => (v.first..v.first + v.count)
            .map(|i| {
                let r = t
                    .row(i)
                    .unwrap_or_else(|| panic!("visible row {i} not held"));
                (i, r.cells[0].text.clone(), r.enabled)
            })
            .collect(),
        None => Vec::new(),
    };
    (t.count, rows, t.selection.clone())
}

/// Edits made between two flushes replay against the rows each one saw:
/// a row pushed and removed again before the table reads them.
#[test]
fn a_batch_that_pushes_and_removes_a_row_replays_against_each_edits_rows() {
    let store = RowStore::new(vms(3));
    let selection: Signal<Vec<u32>> = signal(Vec::new());
    let s = store.clone();
    let mut ui = run(macos(), 480.0, 400.0, move || store_table(&s, selection));
    let table = the_table(&ui);
    crate::reactive::batch(|| {
        store.push(Vm {
            id: 50,
            name: "new".into(),
            cpu: 0,
        });
        store.remove(3);
        store.insert(
            0,
            Vm {
                id: 60,
                name: "first".into(),
                cpu: 0,
            },
        );
        store.remove(1);
    });
    ui.flush();
    let t = ui.table(table);
    assert_eq!(t.count, 3);
    assert_eq!(
        (0..3)
            .map(|i| t.row(i).map(|r| r.cells[0].text.clone()))
            .collect::<Vec<_>>(),
        [
            Some("first".to_string()),
            Some("vm 1".into()),
            Some("vm 2".into())
        ]
    );
}

#[test]
fn ten_thousand_random_store_edits_leave_the_table_a_fresh_mount_shows() {
    let mut rng = Rng(0x5eed_1234_abcd);
    let store = RowStore::new(vms(200));
    let selection: Signal<Vec<u32>> = signal(Vec::new());
    let s = store.clone();
    let mut ui = run(macos(), 480.0, 400.0, move || store_table(&s, selection));
    let table = the_table(&ui);
    let mut next = 10_000;
    let mut fresh_vm = |rng: &mut Rng| {
        next += 1;
        Vm {
            id: next,
            name: format!("new {next}"),
            cpu: rng.below(100) as u32,
        }
    };
    // Edits come in batches of one to eight (`batch`), so the table reads
    // edits whose rows later edits of the batch moved or removed.
    let mut step = 0;
    let mut next_check = 500;
    while step < 10_000 {
        let pick = rng.below(9);
        let len = store.len();
        match pick {
            6 if len > 0 => {
                step += 1;
                let top = rng.below(len) as u32;
                ui.scroll_table_to(table, top);
            }
            7 if len > 0 => {
                step += 1;
                let row = rng.below(len) as u32;
                let t = ui.table(table);
                if t.visible().is_some_and(|v| v.contains(row)) {
                    let modifiers = if rng.below(2) == 0 {
                        Modifiers::SHIFT
                    } else {
                        Modifiers::NONE
                    };
                    ui.click_row_with(table, row, modifiers);
                }
            }
            6 | 7 => step += 1,
            _ => {
                let n = (1 + rng.below(8)).min(10_000 - step);
                step += n;
                crate::reactive::batch(|| {
                    for _ in 0..n {
                        random_store_edit(&mut rng, &store, &mut fresh_vm);
                    }
                });
            }
        }
        ui.flush();
        if step >= next_check || step == 10_000 {
            next_check += 500;
            // A fresh mount of the same rows, the same selection and the
            // same scroll shows the same.
            let items = store.with(|rows| rows.to_vec());
            let fresh = RowStore::new(items);
            let keys = selection.get();
            let picked: Signal<Vec<u32>> = signal(keys);
            let f = fresh.clone();
            let mut other = run(macos(), 480.0, 400.0, move || store_table(&f, picked));
            let other_table = the_table(&other);
            if let Some(v) = ui.table(table).visible() {
                other.scroll_table_to(other_table, v.first);
            }
            let (mine, theirs) = (shown(&ui, table), shown(&other, other_table));
            assert_eq!(mine.0, theirs.0, "count after {step} edits");
            assert_eq!(mine.1, theirs.1, "rows in view after {step} edits");
            assert_eq!(mine.2, theirs.2, "selection after {step} edits");
            assert_eq!(picked.get(), selection.get());
        }
    }
}

/// One random edit of `store`, growing it toward 400 rows.
fn random_store_edit(
    rng: &mut Rng,
    store: &RowStore<Vm>,
    fresh_vm: &mut impl FnMut(&mut Rng) -> Vm,
) {
    let len = store.len();
    match rng.below(6) {
        0 if len < 400 => {
            let at = rng.below(len + 1);
            let items: Vec<Vm> = (0..1 + rng.below(4)).map(|_| fresh_vm(rng)).collect();
            store.splice(at..at, items);
        }
        1 if len > 0 => {
            store.remove(rng.below(len));
        }
        2 => {
            let at = rng.below(len + 1);
            let removed = rng.below((len - at).min(5) + 1);
            let items: Vec<Vm> = (0..rng.below(5)).map(|_| fresh_vm(rng)).collect();
            store.splice(at..at + removed, items);
        }
        3 if len > 0 => {
            let i = rng.below(len);
            let cpu = rng.below(100) as u32;
            store.update(i, |vm| {
                vm.cpu = cpu;
                vm.name.push('*');
            });
        }
        4 if len > 1 => {
            let count = 1 + rng.below(len.min(4));
            let from = rng.below(len - count + 1);
            let to = rng.below(len - count + 1);
            store.move_row(from, count, to);
        }
        5 if len > 1 && rng.below(20) == 0 => {
            // A sort: every row kept, in a new order.
            let mut all = store.with(|rows| rows.to_vec());
            let key = rng.below(3);
            all.sort_by_key(|vm| match key {
                0 => vm.cpu,
                1 => u32::MAX - vm.id,
                _ => vm.id,
            });
            store.set_all(all);
        }
        _ => {}
    }
}

/// §3.8's fixture: four text columns of 12 ASCII characters, `u64` keys,
/// all rows enabled, a 600pt viewport. Counts the first column's calls.
fn fixture(
    n: u64,
    calls: Rc<std::cell::Cell<u64>>,
    table: impl Fn(Table<u64, u64>) -> Table<u64, u64> + 'static,
) -> (HeadlessUi, WidgetId) {
    let items: Rc<Vec<u64>> = Rc::new((0..n).collect());
    let ui = run(macos(), 640.0, 600.0, move || {
        let items = items.clone();
        let calls = calls.clone();
        let mut t = Table::new(move || (*items).clone(), |k: &u64| *k);
        for c in 0..4 {
            let calls = calls.clone();
            t = t.column(TableColumn::new(
                format!("c{c}"),
                format!("Column {c}"),
                move |k: &u64| {
                    if c == 0 {
                        calls.set(calls.get() + 1);
                    }
                    Cell::text(format!("{c}-{k:010}"))
                },
            ));
        }
        table(t).into()
    });
    let id = the_table(&ui);
    (ui, id)
}

#[test]
fn the_gating_counts_hold_at_a_thousand_a_hundred_thousand_and_a_million_rows() {
    for n in [1_000u64, 100_000, 1_000_000] {
        let calls = Rc::new(std::cell::Cell::new(0));
        let (mut ui, table) = fixture(n, calls.clone(), |t| t);
        let (rows, visible) = built(&ui, table);
        assert_eq!(ui.table(table).count as u64, n);
        assert!(
            rows as u32 <= 2 * visible + 8,
            "{n}: {rows} built, {visible} visible"
        );
        assert!(
            calls.get() <= rows as u64,
            "{n}: {} row calls for {rows} built",
            calls.get()
        );

        // One scroll step of 3 rows: at most one PutRows and one
        // ReleaseRows.
        let middle = (n / 2) as u32;
        ui.scroll_table_to(table, middle);
        let (puts, releases) = (ui.table(table).puts, ui.table(table).releases);
        ui.scroll_table_to(table, middle + 3);
        let t = ui.table(table);
        assert!(
            t.puts - puts <= 1,
            "{n}: {} PutRows for a step",
            t.puts - puts
        );
        assert!(
            t.releases - releases <= 1,
            "{n}: {} ReleaseRows",
            t.releases - releases
        );
        assert!(t.visible().unwrap().contains(middle + 3));
        let (rows, visible) = built(&ui, table);
        assert!(rows as u32 <= 2 * visible + 8);

        // A jump to the last row.
        ui.scroll_table_to(table, (n - 1) as u32);
        let t = ui.table(table);
        assert!(t.visible().unwrap().contains((n - 1) as u32));
        assert_eq!(
            t.row((n - 1) as u32).unwrap().cells[0].text,
            format!("0-{:010}", n - 1)
        );
        let (rows, visible) = built(&ui, table);
        assert!(rows as u32 <= 2 * visible + 8);
    }
}

#[test]
fn select_all_is_one_range_and_with_every_second_row_disabled_one_range_a_row() {
    for holes in [false, true] {
        let calls = Rc::new(std::cell::Cell::new(0));
        let picked: Signal<Vec<u64>> = signal(Vec::new());
        let (mut ui, table) = fixture(100_000, calls, move |t| {
            t.multi_selection(picked)
                .row_info(move |k: &u64| RowInfo::new("").enabled(!holes || k.is_multiple_of(2)))
        });
        ui.focus(table);
        ui.select_intent(table, SelectIntent::All);
        let ranges = ui.table(table).selection.len();
        assert_eq!(ranges, if holes { 50_000 } else { 1 });
        assert_eq!(picked.get().len(), if holes { 50_000 } else { 100_000 });
    }
}

#[test]
fn one_changed_row_in_a_store_of_a_hundred_thousand_is_one_put_of_one_row_or_nothing() {
    let store = RowStore::new(vms(100_000));
    let s = store.clone();
    let mut ui = run(macos(), 480.0, 600.0, move || {
        Table::from_store(&s, |vm: &Vm| vm.id)
            .column(TableColumn::new("name", "Name", |vm: &Vm| {
                Cell::text(vm.name.clone())
            }))
            .into()
    });
    let table = the_table(&ui);
    let (puts, rows) = (ui.table(table).puts, ui.table(table).put_rows);
    store.update(3, |vm| vm.name = "changed".into());
    ui.flush();
    let t = ui.table(table);
    assert_eq!((t.puts - puts, t.put_rows - rows), (1, 1));
    assert_eq!(t.row(3).unwrap().cells[0].text, "changed");
    // Not built: nothing.
    store.update(90_000, |vm| vm.name = "far".into());
    ui.flush();
    let t = ui.table(table);
    assert_eq!((t.puts - puts, t.put_rows - rows), (1, 1));
}

#[test]
fn shift_click_extends_from_the_anchor_not_from_the_last_click() {
    let picked: Signal<Vec<u32>> = signal(Vec::new());
    let (mut ui, table, _) = mount(20, move |t| t.multi_selection(picked));
    ui.focus(table);
    ui.click_row(table, 5);
    ui.click_row_with(table, 8, Modifiers::SHIFT);
    assert_eq!(picked.get(), vec![5, 6, 7, 8]);
    // From the anchor (5), not the lead (8).
    ui.click_row_with(table, 2, Modifiers::SHIFT);
    assert_eq!(picked.get(), vec![2, 3, 4, 5]);
    // The keys extend from the same anchor: Shift-Down moves the lead
    // from 2 to 3.
    ui.select_intent(
        table,
        SelectIntent::Move {
            step: RowStep::Down,
            extend: true,
        },
    );
    assert_eq!(picked.get(), vec![3, 4, 5]);
}

// ---------------------------------------------------------------------------
// Hosted cells: cell roots

use crate::view::{Button, TextInput};

/// A table whose second column hosts a button titled after the row.
fn hosted_table(items: Signal<Vec<Vm>>) -> Table<Vm, u32> {
    Table::new(move || items.get(), |vm: &Vm| vm.id)
        .column(TableColumn::new("name", "Name", |vm: &Vm| {
            Cell::text(vm.name.clone())
        }))
        .column(TableColumn::new("act", "Action", |vm: &Vm| {
            let title = format!("Stop {}", vm.id);
            Cell::view(move || Button::new(title.clone()))
        }))
}

fn buttons(ui: &HeadlessUi) -> Vec<WidgetId> {
    let mut ids: Vec<WidgetId> = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == WidgetKind::Button)
        .map(|(id, _)| *id)
        .collect();
    ids.sort();
    ids
}

/// What `process.exit()` does to a session on Bun: the thread ends with the
/// window still open, and nothing has unmounted the table. The reactive
/// runtime's destructor then drops the hosted cells. A panic there aborts
/// the process, so this test fails by ending the whole run.
#[test]
fn a_thread_may_end_with_hosted_cells_on_screen() {
    let button = std::thread::spawn(|| {
        let items = signal(vms(5));
        let ui = run(macos(), 480.0, 400.0, move || hosted_table(items).into());
        let button = ui.find_by_text("Stop 2");
        std::mem::forget(ui);
        button
    })
    .join()
    .expect("the thread ends quietly");
    assert!(button.is_some(), "a row on screen has its button");
}

#[test]
fn a_cell_root_lays_out_at_its_cells_box_and_follows_the_row_and_column() {
    let items = signal(vms(5));
    let layout = signal(TableLayout::default());
    let mut ui = run(macos(), 480.0, 400.0, move || {
        hosted_table(items).layout(layout).into()
    });
    let table = the_table(&ui);
    let button = ui.find_by_text("Stop 2").expect("row 2's button");
    let (frame, inside) = ui.host_placement(button).unwrap();
    assert!(inside);
    let t = ui.table(table);
    let model = t.model.clone().unwrap();
    // In row 2's cell of the second column, within its box.
    let x = model.columns[0].width;
    let (top, height) = (t.top_of(2) - t.offset(), t.height_of(2));
    assert!(
        frame.x >= x - 0.5 && frame.x + frame.width <= x + model.columns[1].width + 0.5,
        "{frame:?} in column at {x}"
    );
    assert!(
        frame.y >= top as f32 - 0.5 && frame.y + frame.height <= top as f32 + height + 0.5,
        "{frame:?} in row at {top}, {height} tall"
    );
    // The row is at least the button's height.
    assert!(height >= frame.height);
    // The column narrows: the cell root follows.
    ui.deliver(Event::ColumnResized {
        id: table,
        column: ColumnId(1),
        width: 60.0,
    });
    ui.flush();
    let (moved, _) = ui.host_placement(button).unwrap();
    assert!((moved.x - 60.0).abs() < 0.5, "{moved:?}");
    // The cell's box is the column's width: the second column widens.
    ui.deliver(Event::ColumnResized {
        id: table,
        column: ColumnId(2),
        width: 222.0,
    });
    ui.flush();
    let hosted = ui.table(table).row(2).unwrap().cells[1].hosted.unwrap();
    assert_eq!(hosted.width, 222.0);
    assert!(hosted.height >= frame.height);
}

/// Two views in a row, of an app's own: the row is as tall as the taller
/// one is now, never less than its text, and both are its height.
#[test]
fn a_row_is_as_tall_as_the_taller_of_its_views_is_now() {
    let heights = [signal(20.0f32), signal(20.0f32)];
    let mut ui = run(macos(), 480.0, 400.0, move || {
        let mut table = Table::new(|| vms(3), |vm: &Vm| vm.id).column(TableColumn::new(
            "name",
            "Name",
            |vm: &Vm| Cell::text(vm.name.clone()),
        ));
        for (i, height) in heights.into_iter().enumerate() {
            table = table.column(TableColumn::new(format!("view{i}"), "", move |vm: &Vm| {
                let first = vm.id == 0;
                Cell::view(move || {
                    crate::view::Dyn::new(move || {
                        let height = if first { height.get() } else { 20.0 };
                        crate::view::Column::new().height(height).into()
                    })
                })
            }));
        }
        table.into()
    });
    let table = the_table(&ui);
    let at_rest = ui.table(table).height_of(0);
    let sizes = |ui: &HeadlessUi| {
        let row = ui.table(table).row(0).unwrap();
        let hosted = |i: usize| row.cells[i].hosted.unwrap().height;
        [ui.table(table).height_of(0), hosted(1), hosted(2)]
    };
    for (a, b, row) in [
        (80.0, 20.0, 80.0),
        (80.0, 110.0, 110.0),
        (90.0, 60.0, 90.0),
        (20.0, 60.0, 60.0),
        (5.0, 5.0, at_rest),
    ] {
        heights[0].set(a);
        heights[1].set(b);
        ui.flush();
        assert_eq!(sizes(&ui), [row; 3], "{a}, {b}");
        assert_eq!(ui.table(table).top_of(1), f64::from(row), "{a}, {b}");
        assert_eq!(ui.core().flush(), [], "{a}, {b}: settled");
    }
}

/// Views that fill their cell, with a marker at the bottom, in `columns`
/// columns: the first wraps while `long`, so its row's height goes with the
/// width.
fn filled(columns: usize, long: Signal<bool>) -> impl Fn() -> View + 'static {
    move || {
        let mut table = Table::new(|| vms(3), |vm: &Vm| vm.id);
        for n in 0..columns {
            table = table.column(TableColumn::new(format!("c{n}"), "C", move |vm: &Vm| {
                let id = vm.id;
                let words = move || match n == 0 && long.get() {
                    true => "words in a label that wraps, and more of them".to_string(),
                    false => "few".to_string(),
                };
                Cell::view(move || {
                    crate::view::Column::new()
                        .grow()
                        .justify(crate::Justify::End)
                        .child(Text::dynamic(words).wrap())
                        .child(Text::new(format!("marker {id} {n}")))
                })
            }));
        }
        table.into()
    }
}

/// A row is measured whole before its views are laid out: they fill the
/// row as it is now, whether it grew or shrank, and it is put once.
#[test]
fn a_row_settles_before_its_views_fill_it() {
    for columns in [1, 2] {
        let mut ui = run(macos(), 480.0, 400.0, filled(columns, signal(true)));
        let table = the_table(&ui);
        let ends = |ui: &HeadlessUi, i: u32, n: usize| {
            let marker = ui.find_by_text(&format!("marker {i} {n}")).unwrap();
            let frame = ui.absolute_frame(marker);
            f64::from(frame.y + frame.height)
        };
        // Where the first row is in the window.
        let base = ends(&ui, 0, 0) - f64::from(ui.table(table).height_of(0));
        let mut heights = Vec::new();
        for width in [60.0, 220.0, 80.0, 260.0] {
            let batch = ui.core().handle_event(Event::ColumnResized {
                id: table,
                column: ColumnId(1),
                width,
            });
            let put: Vec<u32> = batch
                .iter()
                .filter_map(|m| match m {
                    Mutation::PutRows { rows, .. } => Some(rows.iter().map(|r| r.index)),
                    _ => None,
                })
                .flatten()
                .collect();
            assert_eq!(put, [0, 1, 2], "{columns} at {width}: each once, in order");
            ui.apply_mutations(batch);
            for i in 0..3 {
                let (top, height) = (ui.table(table).top_of(i), ui.table(table).height_of(i));
                let row = ui.table(table).row(i).unwrap().clone();
                for (n, cell) in row.cells.iter().enumerate() {
                    let at = format!("{columns} at {width}: row {i}, cell {n}");
                    assert_eq!(cell.hosted.unwrap().height, height, "{at}");
                    let bottom = ends(&ui, i, n) - base;
                    assert!(
                        (bottom - top - f64::from(height)).abs() < 1.0,
                        "{at}: ends at {bottom}, the row at {top} + {height}"
                    );
                }
            }
            heights.push(ui.table(table).height_of(0));
            assert_eq!(ui.core().flush(), [], "{columns} at {width}: settled");
        }
        let [narrow, wide, narrower, wider] = heights[..] else {
            unreachable!()
        };
        assert!(
            narrow > wide + 20.0 && narrower > wider + 20.0,
            "{heights:?}"
        );
    }
}

/// Composed of views, whose columns keep their width, a row goes with what
/// is in it: no view leaves its row, and the row gives the height back.
#[test]
fn a_row_holds_its_views_as_they_grow_and_shrink() {
    for (tables, columns) in [(true, 1), (true, 2), (false, 1), (false, 2)] {
        let long = signal(true);
        // Narrow, so the columns that share it wrap the long text.
        let window = Window::new("T", filled(columns, long)).size(100.0 * columns as f32, 400.0);
        let app = App::new().window(window);
        let mut ui = match tables {
            true => HeadlessUi::new(app),
            false => without_tables(app),
        };
        let mut seen = Vec::new();
        for grown in [true, false, true, false] {
            long.set(grown);
            ui.flush();
            let of = |i: u32| -> Vec<(f32, f32)> {
                let marker = |n| ui.find_by_text(&format!("marker {i} {n}")).unwrap();
                let frames = (0..columns).map(|n| ui.absolute_frame(marker(n)));
                frames.map(|f| (f.y, f.y + f.height)).collect()
            };
            let rows = [of(0), of(1), of(2)];
            for pair in rows.windows(2) {
                let ends = pair[0].iter().map(|f| f.1).fold(0.0, f32::max);
                assert!(pair[1].iter().all(|f| f.0 >= ends), "{tables}: {rows:?}");
            }
            assert_eq!(ui.core().flush(), [], "{tables}, {columns}: settled");
            seen.push(rows);
        }
        assert_eq!((&seen[0], &seen[1]), (&seen[2], &seen[3]));
        let step = |rows: &[Vec<(f32, f32)>; 3]| rows[1][0].1 - rows[0][0].1;
        assert!(step(&seen[0]) > step(&seen[1]) + 20.0, "{seen:?}");
    }
}

/// What a table sends does not depend on the order a map gives its cells.
#[test]
fn a_rows_views_are_sent_in_one_order() {
    let trace = || {
        let ui = run(macos(), 480.0, 400.0, filled(2, signal(true)));
        let id = the_table(&ui);
        let mut sent = Vec::new();
        for width in [60.0, 220.0] {
            sent.extend(ui.core().handle_event(Event::ColumnResized {
                id,
                column: ColumnId(1),
                width,
            }));
        }
        sent
    };
    let first = trace();
    for _ in 0..20 {
        assert_eq!(trace(), first);
    }
}

#[test]
fn a_cell_root_follows_a_column_resize_without_a_layout_signal() {
    let items = signal(vms(5));
    let mut ui = run(macos(), 480.0, 400.0, move || hosted_table(items).into());
    let table = the_table(&ui);
    ui.deliver(Event::ColumnResized {
        id: table,
        column: ColumnId(2),
        width: 222.0,
    });
    ui.flush();
    let hosted = ui.table(table).row(2).unwrap().cells[1].hosted.unwrap();
    assert_eq!(hosted.width, 222.0);
    let button = ui.find_by_text("Stop 2").expect("row 2's button");
    let (frame, _) = ui.host_placement(button).unwrap();
    assert!(frame.width <= 222.0 + 0.5, "{frame:?}");
    // The first column narrows: the cell root moves with it.
    ui.deliver(Event::ColumnResized {
        id: table,
        column: ColumnId(1),
        width: 60.0,
    });
    ui.flush();
    let (moved, _) = ui.host_placement(button).unwrap();
    assert!((moved.x - 60.0).abs() < 0.5, "{moved:?}");
}

/// A table whose second column hosts a button titled with the row's name,
/// which nothing else in the row shows.
fn named_buttons(table: Table<Vm, u32>) -> Table<Vm, u32> {
    table
        .column(TableColumn::new("id", "Id", |vm: &Vm| {
            Cell::text(vm.id.to_string())
        }))
        .column(TableColumn::new("act", "Action", |vm: &Vm| {
            let title = format!("Stop {}", vm.name);
            Cell::view(move || Button::new(title.clone()))
        }))
}

#[test]
fn a_cell_root_is_built_again_when_its_row_changes() {
    // The items closure runs again.
    let items = signal(vms(5));
    let mut ui = run(macos(), 480.0, 400.0, move || {
        named_buttons(Table::new(move || items.get(), |vm: &Vm| vm.id)).into()
    });
    let name = |i: u32| vms(5)[i as usize].name.clone();
    assert!(ui.find_by_text(&format!("Stop {}", name(2))).is_some());
    items.update(|v| v[2].name = "renamed".into());
    ui.flush();
    assert!(
        ui.find_by_text("Stop renamed").is_some(),
        "row 2's button follows"
    );
    assert!(ui.find_by_text(&format!("Stop {}", name(2))).is_none());
    assert!(
        ui.find_by_text(&format!("Stop {}", name(3))).is_some(),
        "the other rows keep theirs"
    );
    // A store's update.
    let store = RowStore::new(vms(5));
    let mut ui = run(macos(), 480.0, 400.0, {
        let store = store.clone();
        move || named_buttons(Table::from_store(&store, |vm: &Vm| vm.id)).into()
    });
    store.update(2, |vm| vm.name = "renamed".into());
    ui.flush();
    assert!(
        ui.find_by_text("Stop renamed").is_some(),
        "row 2's button follows"
    );
    assert!(ui.find_by_text(&format!("Stop {}", name(2))).is_none());
}

/// The rows of `store` with a text field and a button in each, in a list
/// that builds every row, one that builds those on the screen, and a table.
fn rows_with_controls(store: &RowStore<Vm>, way: &str) -> HeadlessUi {
    let (store, way) = (store.clone(), way.to_string());
    let controls = |vm: &Vm| {
        let title = format!("Stop {}", vm.name);
        move || -> View {
            crate::view::Row::new()
                .child(TextInput::new())
                .child(Button::new(title.clone()))
                .into()
        }
    };
    run(macos(), 480.0, 400.0, move || {
        let list = |rows| {
            let row = move |vm: &Vm| ListRow::new(vm.name.clone()).accessory(controls(vm)());
            List::from_store(&store, |vm: &Vm| vm.id, row).build_rows(rows)
        };
        match way.as_str() {
            "all" => list(BuildRows::All).into(),
            "visible" => list(BuildRows::Visible).into(),
            _ => Table::from_store(&store, |vm: &Vm| vm.id)
                .column(TableColumn::new("name", "Name", |vm: &Vm| {
                    Cell::text(vm.name.clone())
                }))
                .column(TableColumn::new("act", "Action", move |vm: &Vm| {
                    Cell::view(controls(vm))
                }))
                .into(),
        }
    })
}

/// A row whose text changes keeps the controls in it: what was typed there,
/// a button that is held, and the focus, which comes after what is typed.
#[test]
fn a_changed_row_keeps_the_controls_in_it() {
    for way in ["all", "visible", "table"] {
        let store = RowStore::new(vms(3));
        let mut ui = rows_with_controls(&store, way);
        let fields = |ui: &HeadlessUi| {
            let mut all: Vec<WidgetId> = ui
                .widgets
                .iter()
                .filter(|(_, w)| w.kind == WidgetKind::TextInput)
                .map(|(id, _)| *id)
                .collect();
            all.sort_unstable();
            all
        };
        let before = fields(&ui);
        assert_eq!(before.len(), 3, "{way}");
        let stop = ui.find_by_text("Stop vm 1").unwrap();
        ui.focus(before[1]);
        ui.type_text(before[1], "half a wo");
        ui.blur();
        ui.flush();
        for name in ["first", "second"] {
            store.update(1, |vm| vm.name = name.into());
            ui.flush();
            assert_eq!(fields(&ui), before, "{way}: the same fields");
            assert_eq!(ui.widget(before[1]).text, "half a wo", "{way}");
            let title = format!("Stop {name}");
            assert_eq!(ui.find_by_text(&title), Some(stop), "{way}: its button");
        }
        // With the focus in it the row's controls wait, and stay after it.
        ui.focus(before[1]);
        store.update(1, |vm| vm.name = "third".into());
        ui.flush();
        assert_eq!(ui.focused(), Some(before[1]), "{way}");
        ui.blur();
        ui.advance_timers(1);
        assert_eq!(fields(&ui), before, "{way}: after the focus left");
        assert_eq!(ui.find_by_text("Stop third"), Some(stop), "{way}");
        // The row goes, and its controls with it.
        store.remove(1);
        ui.flush();
        assert_eq!(fields(&ui), [before[0], before[2]], "{way}");
    }
}

/// A row that gets and loses views: those of its other columns stay, and what
/// a view followed ends when it is built again.
#[test]
fn a_changed_row_mounts_only_the_views_that_are_new() {
    let store = RowStore::new(vms(3));
    let ended = Rc::new(std::cell::Cell::new(0));
    let mut ui = run(macos(), 480.0, 400.0, {
        let (store, ended) = (store.clone(), ended.clone());
        move || {
            let ended = ended.clone();
            Table::from_store(&store, |vm: &Vm| vm.id)
                .column(TableColumn::new("open", "Open", move |vm: &Vm| {
                    let (title, ended) = (format!("Open {}", vm.id), ended.clone());
                    Cell::view(move || {
                        let ended = ended.clone();
                        crate::reactive::on_cleanup(move || ended.set(ended.get() + 1));
                        Button::new(title.clone())
                    })
                }))
                .column(TableColumn::new("stop", "Stop", |vm: &Vm| {
                    let title = format!("Stop {}", vm.id);
                    match vm.cpu > 50 {
                        true => Cell::view(move || Button::new(title.clone())),
                        false => Cell::text("idle"),
                    }
                }))
                .into()
        }
    });
    let table = the_table(&ui);
    let open = ui.find_by_text("Open 1").unwrap();
    for (cpu, views) in [(90, 4), (10, 3), (90, 4)] {
        let before = ended.get();
        store.update(1, |vm| vm.cpu = cpu);
        ui.flush();
        assert_eq!(ended.get(), before + 1, "the view before ended, once");
        assert_eq!(ui.find_by_text("Open 1"), Some(open), "{cpu}");
        assert_eq!(ui.find_by_text("Stop 1").is_some(), cpu > 50);
        assert_eq!(buttons(&ui).len(), views, "{cpu}");
        for column in [0, 1] {
            let row = ui.table(table).rows().find(|r| r.index == 1).unwrap();
            assert_eq!(row.cells[column].hosted.is_some(), column == 0 || cpu > 50);
        }
    }
}

/// A changed row is put with its new text, and once more with the height that
/// all its views need, not with that of each in turn.
#[test]
fn a_changed_row_is_sized_when_all_its_views_are_built() {
    let store = RowStore::new(vms(3));
    let ui = run(macos(), 480.0, 400.0, {
        let store = store.clone();
        move || {
            let mut table = Table::from_store(&store, |vm: &Vm| vm.id);
            for part in [2, 1] {
                let tall = move |vm: &Vm| {
                    let height = 40.0 + (vm.cpu * part) as f32;
                    Cell::view(move || Column::new().min_height(height))
                };
                table = table.column(TableColumn::new(format!("{part}"), "", tall));
            }
            table.into()
        }
    });
    let mut last = 0.0;
    for (cpu, height) in [(50, 140.0), (10, 60.0)] {
        store.update(1, |vm| vm.cpu = cpu);
        let mut put = Vec::new();
        for m in ui.core().flush() {
            if let Mutation::PutRows { rows, .. } = m {
                put.extend(rows.iter().map(|r| (r.index, r.height)));
            }
        }
        assert_eq!(put.len(), 2, "{put:?}");
        assert!(put.iter().all(|(index, _)| *index == 1), "{put:?}");
        let grown = put[1].1 - last;
        assert_eq!(grown > 0.0, height > 100.0, "{put:?}");
        last = put[1].1;
    }
}

#[test]
fn two_updates_to_one_hosted_row_in_a_batch_build_it_once() {
    let store = RowStore::new(vms(1_000));
    let mut ui = run(macos(), 480.0, 400.0, {
        let store = store.clone();
        move || named_buttons(Table::from_store(&store, |vm: &Vm| vm.id)).into()
    });
    let table = the_table(&ui);
    let one_each = |ui: &HeadlessUi| buttons(ui).len() == ui.table(table).rows().count();
    assert!(one_each(&ui));
    crate::reactive::batch(|| {
        store.update(2, |vm| vm.name = "first".into());
        store.update(2, |vm| vm.name = "second".into());
    });
    ui.flush();
    assert!(one_each(&ui), "one button for row 2");
    assert!(ui.find_by_text("Stop second").is_some());
    assert!(ui.find_by_text("Stop first").is_none());
    // Scrolled away, the row goes with everything it hosts.
    ui.scroll_table_to(table, 600);
    assert!(ui.find_by_text("Stop second").is_none());
    assert!(one_each(&ui), "nothing orphaned");
}

#[test]
fn a_cell_root_goes_with_its_row_and_its_table_and_leaves_nothing() {
    let items = signal(vms(1_000));
    let shown = signal(true);
    let mut ui = run(macos(), 480.0, 400.0, move || {
        crate::view::Dyn::new(move || match shown.get() {
            true => hosted_table(items).into(),
            false => crate::view::Text::new("gone").into(),
        })
        .into()
    });
    let table = the_table(&ui);
    let baseline = ui.widgets.len();
    let held = || {};
    let _ = held;
    // One button a built row.
    assert_eq!(buttons(&ui).len(), ui.table(table).rows().count());
    assert!(ui.find_by_text("Stop 0").is_some());
    ui.scroll_table_to(table, 600);
    assert!(
        ui.find_by_text("Stop 0").is_none(),
        "row 0's content went with it"
    );
    assert_eq!(buttons(&ui).len(), ui.table(table).rows().count());
    ui.scroll_table_to(table, 0);
    assert!(ui.find_by_text("Stop 0").is_some());
    assert_eq!(ui.widgets.len(), baseline, "nothing leaked");
    // The table goes, and every hosted widget with it.
    shown.set(false);
    ui.flush();
    assert!(buttons(&ui).is_empty());
    assert!(ui.core().tree_cell_roots() == 0);
}

#[test]
fn a_focused_hosted_control_keeps_its_row_and_tab_order_is_inside_the_table() {
    let items = signal(vms(1_000));
    let mut ui = run(macos(), 480.0, 400.0, move || {
        crate::view::Column::new()
            .child(Button::new("Before"))
            .child(
                Table::new(move || items.get(), |vm: &Vm| vm.id).column(TableColumn::new(
                    "note",
                    "Note",
                    |vm: &Vm| {
                        let id = vm.id;
                        Cell::view(move || TextInput::new().bind(signal(format!("note {id}"))))
                    },
                )),
            )
            .child(Button::new("After"))
            .into()
    });
    let table = the_table(&ui);
    let window = ui.window_of(table);
    // Tab order: Before, the table, its hosted inputs in row order, After.
    ui.focus(ui.find_by_text("Before").unwrap());
    ui.tab(window, true);
    assert_eq!(ui.focused(), Some(table));
    ui.tab(window, true);
    let first = ui.focused().unwrap();
    assert_eq!(ui.widget(first).text, "note 0");
    // Focused, its row stays built when scrolled far away, with its text.
    ui.scroll_table_to(table, 800);
    assert_eq!(ui.focused(), Some(first));
    assert_eq!(ui.widget(first).text, "note 0");
    assert!(ui.table(table).row(0).is_some(), "the focused row is kept");
    // Focus leaves: the row goes at the next scroll.
    ui.focus(ui.find_by_text("Before").unwrap());
    ui.scroll_table_to(table, 801);
    assert!(ui.table(table).row(0).is_none());
}

/// An update to a focused hosted control's row waits for focus to leave,
/// and is applied then with the row still in view.
#[test]
fn a_focused_hosted_controls_deferred_update_is_applied_when_focus_leaves() {
    let items = signal(vms(5));
    let mut ui = run(macos(), 480.0, 400.0, move || {
        named_buttons(Table::new(move || items.get(), |vm: &Vm| vm.id)).into()
    });
    let table = the_table(&ui);
    let button = ui.find_by_text("Stop vm 2").expect("row 2's button");
    ui.focus(button);
    items.update(|v| v[2].name = "changed".into());
    ui.flush();
    assert_eq!(ui.focused(), Some(button), "the focused control stays");
    assert!(ui.find_by_text("Stop changed").is_none(), "deferred");
    ui.focus(table);
    ui.flush();
    assert!(ui.find_by_text("Stop changed").is_some(), "applied");
    assert!(ui.find_by_text("Stop vm 2").is_none());
    assert_eq!(buttons(&ui).len(), 5);
}

/// A hosted control outlives no state its callbacks read: a focused
/// control kept across its row's rebuild still reads its row's draft, and
/// a cell's cleanup reads its draft as the row scrolls away.
#[test]
fn a_hosted_controls_callbacks_read_live_state_until_it_is_unmounted() {
    // A focused button in a visible List row, its item updated.
    let items = signal(vms(1_000));
    let clicked: Rc<RefCell<Vec<String>>> = Rc::default();
    let log = clicked.clone();
    let mut ui = run(macos(), 480.0, 400.0, move || {
        let log = log.clone();
        List::new(
            move || items.get(),
            |vm: &Vm| vm.id,
            move |vm: &Vm| {
                let draft = signal(format!("draft {}", vm.name));
                let log = log.clone();
                ListRow::new(vm.name.clone()).accessory(
                    Button::new(format!("Go {}", vm.id)).on_click(move || {
                        log.borrow_mut().push(draft.get());
                    }),
                )
            },
        )
        .label("Machines")
        .build_rows(BuildRows::Visible)
        .into()
    });
    let button = ui.find_by_text("Go 2").expect("row 2's button");
    ui.focus(button);
    items.update(|v| v[2].name = "changed".into());
    ui.flush();
    assert_eq!(ui.focused(), Some(button), "kept while focused");
    ui.click_id(button);
    assert_eq!(*clicked.borrow(), ["draft vm 2"]);

    // A hosted table cell whose cleanup saves its draft.
    let items = signal(vms(1_000));
    let saved: Rc<RefCell<Vec<String>>> = Rc::default();
    let log = saved.clone();
    let mut ui = run(macos(), 480.0, 400.0, move || {
        let log = log.clone();
        Table::new(move || items.get(), |vm: &Vm| vm.id)
            .column(TableColumn::new("note", "Note", move |vm: &Vm| {
                let draft = signal(format!("note {}", vm.id));
                let log = log.clone();
                Cell::view(move || {
                    let log = log.clone();
                    crate::reactive::on_cleanup(move || log.borrow_mut().push(draft.get()));
                    TextInput::new().bind(draft)
                })
            }))
            .into()
    });
    let table = the_table(&ui);
    ui.scroll_table_to(table, 900);
    assert!(
        saved.borrow().iter().any(|s| s == "note 0"),
        "row 0's cleanup read its draft: {:?}",
        &saved.borrow()[..saved.borrow().len().min(3)]
    );
}

/// Focus moving from a hosted control in a row with a deferred update
/// lands where it was sent: another control of that row, or one of
/// another row; the update is applied once focus has left the row.
#[test]
fn focus_moving_from_a_row_with_a_deferred_update_lands_on_its_target() {
    let items = signal(vms(5));
    let mut ui = run(macos(), 480.0, 400.0, move || {
        crate::view::Column::new()
            .child(Button::new("Outside"))
            .child(
                Table::new(move || items.get(), |vm: &Vm| vm.id)
                    .column(TableColumn::new("a", "A", |vm: &Vm| {
                        let title = format!("A {}", vm.name);
                        Cell::view(move || Button::new(title.clone()))
                    }))
                    .column(TableColumn::new("b", "B", |vm: &Vm| {
                        let title = format!("B {}", vm.name);
                        Cell::view(move || Button::new(title.clone()))
                    })),
            )
            .into()
    });
    let table = the_table(&ui);
    // A to B in the one updated row.
    let a = ui.find_by_text("A vm 2").expect("A");
    let b = ui.find_by_text("B vm 2").expect("B");
    ui.focus(a);
    items.update(|v| v[2].name = "changed".into());
    ui.flush();
    ui.focus(b);
    ui.flush();
    assert_eq!(ui.focused(), Some(b), "B has focus");
    // Focus leaves the row: the update is applied.
    ui.focus(table);
    ui.run_until_idle(std::time::Duration::from_millis(100))
        .expect("the settle timer goes idle");
    assert!(ui.find_by_text("A changed").is_some());
    assert!(ui.find_by_text("B changed").is_some());
    assert_eq!(buttons(&ui).len(), 11);

    // A to a control of another row.
    let a = ui.find_by_text("A vm 1").expect("A");
    ui.focus(a);
    items.update(|v| v[1].name = "again".into());
    ui.flush();
    let other = ui.find_by_text("B vm 3").expect("row 3's B");
    ui.focus(other);
    ui.run_until_idle(std::time::Duration::from_millis(100))
        .expect("the settle timer goes idle");
    assert_eq!(ui.focused(), Some(other), "row 3's B has focus");
    assert!(ui.find_by_text("A again").is_some(), "row 1 updated");
    assert_eq!(buttons(&ui).len(), 11);

    // Out of the table: the update follows once focus has moved.
    let a = ui.find_by_text("A vm 4").expect("A");
    ui.focus(a);
    items.update(|v| v[4].name = "out".into());
    ui.flush();
    let outside = ui.find_by_text("Outside").unwrap();
    ui.focus(outside);
    ui.run_until_idle(std::time::Duration::from_millis(100))
        .expect("the settle timer goes idle");
    assert_eq!(ui.focused(), Some(outside));
    assert!(ui.find_by_text("A out").is_some(), "row 4 updated");
    assert_eq!(buttons(&ui).len(), 11);
}

#[test]
fn a_popover_anchored_in_a_hosted_cell_opens_at_the_cell_by_the_rows_geometry() {
    let items = signal(vms(1_000));
    let shown: Rc<RefCell<Option<crate::OverlayHandle>>> = Rc::default();
    let slot = shown.clone();
    let mut ui = run(macos(), 480.0, 400.0, move || {
        let slot = slot.clone();
        crate::view::Column::new()
            .padding(20.0)
            .child(
                Table::new(move || items.get(), |vm: &Vm| vm.id)
                    .column(TableColumn::new("name", "Name", |vm: &Vm| {
                        Cell::text(vm.name.clone())
                    }))
                    .column(TableColumn::new("act", "Info", move |vm: &Vm| {
                        let id = vm.id;
                        let slot = slot.clone();
                        Cell::view(move || {
                            let slot = slot.clone();
                            let anchor = crate::runtime::FocusHandle::new();
                            let a = anchor.clone();
                            Button::new(format!("Info {id}"))
                                .focus_handle(&anchor)
                                .on_click(move || {
                                    *slot.borrow_mut() = Some(
                                        crate::Popover::new(move || {
                                            crate::view::Text::new(format!("Details {id}"))
                                                .test_id("details")
                                                .into()
                                        })
                                        .anchor(&a)
                                        .edge(crate::Edge::Bottom)
                                        .show(),
                                    );
                                })
                        })
                    })),
            )
            .into()
    });
    let table = the_table(&ui);
    // Scrolled, so the row's place comes from the offset and row tops.
    ui.scroll_table_to(table, 500);
    let row = 503;
    let button = ui.find_by_text(&format!("Info {row}")).expect("in view");
    let (cell, inside) = ui.host_placement(button).unwrap();
    assert!(inside);
    let t = ui.absolute_frame(table);
    // `host_placement` counts from the rows' top edge, under the header.
    let theme = ui.core().theme_at(crate::theme::ThemePlace::Widget(table));
    let theme = theme.expect("mounted");
    let body = theme.type_style(crate::theme::TextRole::Body);
    let header = crate::theme::table_header_height(theme.theme(), &body);
    let (ax, ay) = (t.x + cell.x, t.y + header + cell.y);
    // The button is there on screen too, and takes the press.
    let shown_at = ui.absolute_frame(button);
    assert!(
        (shown_at.x - ax).abs() < 0.01 && (shown_at.y - ay).abs() < 0.01,
        "{shown_at:?} at {ax},{ay}"
    );
    let (mx, my) = (ax + cell.width / 2.0, ay + cell.height / 2.0);
    assert_eq!(ui.hit_test(crate::WindowId(1), mx, my), Some(button));
    // The header covers the rows scrolled under it, and a press beside the
    // button is of its row.
    let w = crate::WindowId(1);
    ui.scroll_table_to(table, 500);
    assert_eq!(ui.hit_test(w, mx, t.y + header / 2.0), Some(table));
    let primary = crate::protocol::PointerButton::Primary;
    ui.pointer_down(w, t.x + 4.0, t.y + header / 2.0, primary);
    ui.pointer_up(w, t.x + 4.0, t.y + header / 2.0, primary);
    assert_eq!(ui.table(table).clicked_now(), None, "the header is no row");
    ui.pointer_down(w, t.x + 4.0, my, primary);
    ui.pointer_up(w, t.x + 4.0, my, primary);
    assert_eq!(ui.table(table).clicked_now(), Some(row));
    ui.click(&format!("Info {row}"));
    let details = ui.find_by_test_id("details").expect("popover shown");
    assert_eq!(ui.widget(details).text, format!("Details {row}"));
    let d = ui.absolute_frame(details);
    assert!(
        d.y >= ay + cell.height + crate::view::POPOVER_GAP - 0.5
            && d.y <= ay + cell.height + crate::view::POPOVER_GAP + 40.0,
        "{d:?} just below the button at {ax},{ay} {cell:?}"
    );
    assert!(
        d.x >= ax - 0.5 && d.x <= ax + cell.width,
        "{d:?} lined up with the button at {ax},{ay} {cell:?}"
    );
    // Scrolled far away, the anchor's row stays built while it is open.
    ui.scroll_table_to(table, 900);
    assert!(
        ui.table(table).row(row).is_some(),
        "the anchor's row is held"
    );
    assert!(ui.find_by_text(&format!("Info {row}")).is_some());
    // Closed, it goes with the next scroll.
    let handle = shown.borrow_mut().take().expect("shown");
    handle.close();
    ui.flush();
    ui.scroll_table_to(table, 901);
    assert!(ui.table(table).row(row).is_none(), "released once closed");
    assert!(ui.find_by_text(&format!("Info {row}")).is_none());
}

/// A press on a disabled row selects nothing, with or without
/// `BuildRows::Visible`. The native table is what is pressed there, and
/// takes the focus; a row of its own is a disabled widget, and nothing comes
/// of its press.
#[test]
fn a_press_on_a_disabled_row_selects_nothing() {
    for build in [None, Some(BuildRows::Visible)] {
        let items = signal(vms(5));
        let selection = signal(Some(1u32));
        let mut ui = run(macos(), 400.0, 400.0, move || {
            let mut list = List::new(
                move || items.get(),
                |vm: &Vm| vm.id,
                |vm: &Vm| ListRow::new(vm.name.clone()).disabled(vm.id == 2),
            )
            .selection(selection);
            if let Some(build) = build {
                list = list.build_rows(build);
            }
            crate::view::Column::new()
                .child(Button::new("Before"))
                .child(list)
                .into()
        });
        let before = ui.find_by_text("Before").unwrap();
        ui.focus(before);
        let focused = match build {
            Some(_) => {
                let table = the_table(&ui);
                ui.click_row(table, 2);
                table
            }
            None => {
                list::press(&mut ui, "vm 2", Modifiers::NONE);
                before
            }
        };
        assert_eq!(ui.focused(), Some(focused), "{build:?}");
        assert_eq!(selection.get(), Some(1), "{build:?}: nothing selected");
    }
}

/// A hosted widget is placed with its parent, the table's cell, so it
/// belongs to the table's window: its handlers run with that window
/// current, in the second of two windows too.
#[test]
fn a_hosted_widget_belongs_to_its_tables_window() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let s = seen.clone();
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("first", || Button::new("Elsewhere").into()))
            .window(Window::new("second", move || {
                let s = s.clone();
                Table::new(|| vms(3), |vm: &Vm| vm.id)
                    .column(TableColumn::new("act", "Act", move |vm: &Vm| {
                        let (s, id) = (s.clone(), vm.id);
                        Cell::view(move || {
                            let s = s.clone();
                            Button::new(format!("Go {id}")).on_click(move || {
                                s.borrow_mut()
                                    .push(crate::runtime::WindowHandle::current().map(|w| w.id()))
                            })
                        })
                    }))
                    .into()
            })),
    );
    let table = the_table(&ui);
    let window = ui.window_of(table);
    let button = ui.find_by_text("Go 1").unwrap();
    assert_eq!(ui.window_of(button), window);
    ui.click("Go 1");
    assert_eq!(*seen.borrow(), vec![Some(window)]);
}

/// Return with no enabled row selected is not the list's: the default
/// button takes it, on both lists. With an enabled row it activates and
/// the default button does not.
#[test]
fn return_with_no_enabled_row_selected_presses_the_default_button_on_both_lists() {
    use crate::protocol::ButtonRole;
    for build in [None, Some(BuildRows::Visible)] {
        for (what, selected, activates) in [
            ("nothing selected", None, false),
            ("a disabled row selected", Some(2u32), false),
            ("an enabled row selected", Some(1), true),
        ] {
            let selection = signal(selected);
            let activated = Rc::new(RefCell::new(Vec::<Vec<u32>>::new()));
            let a = activated.clone();
            let submits = signal(0u32);
            let mut ui = run(macos(), 400.0, 400.0, move || {
                let a = a.clone();
                let mut list = List::new(
                    || vms(5),
                    |vm: &Vm| vm.id,
                    |vm: &Vm| ListRow::new(vm.name.clone()).disabled(vm.id == 2),
                )
                .selection(selection)
                .on_activate(move |ids| a.borrow_mut().push(ids));
                if let Some(build) = build {
                    list = list.build_rows(build);
                }
                crate::view::Column::new()
                    .child(list)
                    .child(
                        Button::new("Submit")
                            .role(ButtonRole::Default)
                            .on_click(move || submits.update(|n| *n += 1)),
                    )
                    .into()
            });
            let list = match build {
                Some(_) => the_table(&ui),
                None => list::list_widget(&ui),
            };
            ui.focus(list);
            ui.key_down(list, Key::Enter, Modifiers::NONE);
            let rows = usize::from(activates);
            assert_eq!(activated.borrow().len(), rows, "{build:?}, {what}");
            assert_eq!(submits.get(), 1 - rows as u32, "{build:?}, {what}");
        }
    }
}

/// `lists-pair`, headless: the same list built every row and only the
/// visible rows puts its rows at the same frames, in each style, with one
/// and two lines, icons and accessories (`WAVE6.md` §3.9).
#[test]
fn lists_pair_rows_have_the_same_frames_built_either_way() {
    use crate::components::content::ListStyle;
    for (idiom, theme) in super::IDIOMS {
        for style in [ListStyle::Plain, ListStyle::Sidebar, ListStyle::Pane] {
            for two_lines in [false, true] {
                let frames = |build: Option<BuildRows>| {
                    let ui = run(theme(), 400.0, 600.0, move || {
                        let mut list = List::new(
                            || vms(8),
                            |vm: &Vm| vm.id,
                            move |vm: &Vm| {
                                let mut row = ListRow::new(vm.name.clone())
                                    .disabled(vm.id == 5)
                                    .test_id(format!("vm.{}", vm.id));
                                if two_lines {
                                    row = row.subtitle(format!("{} %", vm.cpu));
                                }
                                if vm.id % 2 == 1 {
                                    row = row.icon(crate::protocol::Icon::Settings);
                                }
                                row
                            },
                        )
                        .label("Pair")
                        .style(style);
                        if let Some(build) = build {
                            list = list.build_rows(build);
                        }
                        list.into()
                    });
                    match build {
                        Some(_) => {
                            let table = the_table(&ui);
                            let t = ui.table(table);
                            let f = ui.absolute_frame(table);
                            (0..8)
                                .map(|i| {
                                    let y = f.y + (t.top_of(i) - t.offset()) as f32;
                                    (f.x, y, f.width, t.height_of(i))
                                })
                                .collect::<Vec<_>>()
                        }
                        None => (0..8)
                            .map(|i| {
                                let row = ui.find_by_test_id(&format!("vm.{i}")).unwrap();
                                let f = ui.absolute_frame(row);
                                (f.x, f.y, f.width, f.height)
                            })
                            .collect(),
                    }
                };
                let (composed, table) = (frames(None), frames(Some(BuildRows::Visible)));
                for (i, (c, t)) in composed.iter().zip(&table).enumerate() {
                    assert!(
                        [c.0 - t.0, c.1 - t.1, c.2 - t.2, c.3 - t.3].iter().all(|d| d.abs() < 0.5),
                        "{idiom} {style:?} two lines {two_lines}: row {i} composed {c:?}, table {t:?}"
                    );
                }
            }
        }
    }
}

/// A table is sent a `TableLook` only where the platform does not draw
/// its own: under a kit or another platform's preset, and always on
/// Win32. The look is the composed list's paint, and a theme change sends
/// the new one (`WAVE6.md` §2.1).
#[test]
fn a_table_look_is_sent_for_a_theme_not_the_platforms_own_and_follows_it() {
    use crate::theme::{sends_table_look, ColorToken, Platform, Theme, ThemeScope};
    // The rule.
    for p in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        let own = Theme::for_platform(p);
        assert_eq!(sends_table_look(&own, p), p == Platform::Windows, "{p:?}");
        assert!(sends_table_look(&Theme::aluminium(), p), "{p:?}: a kit");
        let other = match p {
            Platform::MacOS => Platform::Linux,
            _ => Platform::MacOS,
        };
        assert!(sends_table_look(&Theme::for_platform(other), p));
    }
    // On each platform's host (the headless host reports macOS unless
    // its metrics say otherwise).
    struct On(Platform);
    impl crate::metrics::PlatformMetrics for On {
        fn control_metrics(
            &self,
            kind: crate::protocol::WidgetKind,
            size: crate::protocol::ControlSize,
        ) -> crate::metrics::ControlMetrics {
            crate::metrics::DefaultMetrics.control_metrics(kind, size)
        }
        fn body_font(&self) -> crate::protocol::TextStyle {
            crate::metrics::DefaultMetrics.body_font()
        }
        fn system_color(
            &self,
            color: crate::protocol::SystemColor,
            appearance: crate::protocol::Appearance,
        ) -> crate::protocol::Rgba {
            crate::metrics::DefaultMetrics.system_color(color, appearance)
        }
        fn platform(&self) -> Platform {
            self.0
        }
    }
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        let theme = signal(Theme::for_platform(platform));
        let items = signal(vms(20));
        let mut ui = HeadlessUi::with_metrics(
            App::new().window(Window::new("t", move || {
                ThemeScope::new(theme, vm_table(items)).into()
            })),
            On(platform),
        );
        let table = the_table(&ui);
        assert_eq!(
            ui.table(table).look.is_some(),
            platform == Platform::Windows,
            "the platform's own theme on {platform:?}"
        );
        theme.set(Theme::aluminium());
        ui.flush();
        let look = ui.table(table).look.expect("a kit's look is sent");
        let kit = Theme::aluminium();
        let appearance = crate::protocol::Appearance::Light;
        assert_eq!(
            look.selected.background,
            kit.resolve(ColorToken::SelectedBackground, appearance),
            "{platform:?}"
        );
        assert_eq!(
            look.header.title,
            kit.resolve(ColorToken::SecondaryLabel, appearance),
            "{platform:?}"
        );
        assert!(look.separator_width > 0.0);
        // Back to the platform's own: the look is taken away (but on Win32).
        theme.set(Theme::for_platform(platform));
        ui.flush();
        assert_eq!(
            ui.table(table).look.is_some(),
            platform == Platform::Windows,
            "{platform:?}"
        );
    }
}

/// The metrics of a backend on Windows; `own`: with its own look for tables.
struct OnWindows {
    own: bool,
}
impl crate::metrics::PlatformMetrics for OnWindows {
    fn control_metrics(
        &self,
        kind: WidgetKind,
        size: crate::protocol::ControlSize,
    ) -> crate::metrics::ControlMetrics {
        crate::metrics::DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> crate::protocol::TextStyle {
        crate::metrics::DefaultMetrics.body_font()
    }
    fn system_color(
        &self,
        color: crate::protocol::SystemColor,
        appearance: crate::protocol::Appearance,
    ) -> crate::protocol::Rgba {
        crate::metrics::DefaultMetrics.system_color(color, appearance)
    }
    fn platform(&self) -> crate::theme::Platform {
        crate::theme::Platform::Windows
    }
    fn own_table_look(&self) -> bool {
        self.own
    }
}

/// A backend on Windows that has WinUI's look is sent none for the Windows
/// theme, and one as soon as the app changes what a table is drawn with: its
/// colours, by token or by component, its control style, or the theme.
#[test]
fn a_backend_with_windows_own_look_is_sent_the_apps() {
    use crate::protocol as p;
    use crate::theme::{ControlStyle, Length, Platform, Theme, ThemeScope};
    type Change = fn(&mut Theme);
    const RED: p::Rgba = p::Rgba::new(200, 0, 0, 255);
    let changes: [(&str, bool, Change); 10] = [
        ("nothing", false, |_| ()),
        ("a space", false, |t| t.layout.control += 2.0),
        ("another control's colour", false, |t| {
            t.components.button.prominent.rest.background = Some(RED.into())
        }),
        ("a hovered row", true, |t| {
            t.components.list_row.hover.background = Some(RED.into())
        }),
        ("the marker", true, |t| {
            t.components.row_indicator.selected.background = Some(RED.into())
        }),
        ("a pressed header", true, |t| {
            t.components.table_header.pressed.background = Some(RED.into())
        }),
        ("a token", true, |t| {
            t.colors.label = RED.into();
        }),
        ("the corners", true, |t| {
            t.components.list_row.rest.radius = Some(Length::Points(9.0))
        }),
        ("themed", true, |t| t.control_style = ControlStyle::Themed),
        ("a kit", true, |t| *t = Theme::aluminium()),
    ];
    for (what, sent, change) in changes {
        for own in [true, false] {
            let theme = signal(Theme::for_platform(Platform::Windows));
            let items = signal(vms(20));
            let window = Window::new("t", move || {
                let list = List::new(
                    move || items.get(),
                    |vm: &Vm| vm.id,
                    |vm: &Vm| ListRow::new(vm.name.clone()),
                )
                .build_rows(BuildRows::Visible);
                let both = Column::new().child(vm_table(items)).child(list);
                ThemeScope::new(theme, both).into()
            });
            let mut ui = HeadlessUi::with_metrics(App::new().window(window), OnWindows { own });
            let widgets = ui.widgets.iter();
            let tables: Vec<WidgetId> = (widgets.filter(|(_, w)| w.kind == WidgetKind::Table))
                .map(|(id, _)| *id)
                .collect();
            assert_eq!(tables.len(), 2);
            let looks = |ui: &HeadlessUi| {
                tables
                    .iter()
                    .map(|t| ui.table(*t).look.is_some())
                    .collect::<Vec<_>>()
            };
            assert_eq!(looks(&ui), [!own; 2], "the Windows theme, own: {own}");
            theme.update(change);
            ui.flush();
            assert_eq!(looks(&ui), [sent || !own; 2], "{what}, own: {own}");
            theme.set(Theme::for_platform(Platform::Windows));
            ui.flush();
            assert_eq!(looks(&ui), [!own; 2], "back from {what}, own: {own}");
        }
    }
}

/// Another accent, or dark instead of light, is no reason to build a table
/// again: what is around it does not hear of what the table reads for its look.
#[test]
fn another_accent_or_appearance_keeps_the_rows() {
    use crate::protocol::{Appearance, Environment, Event, Rgba};
    for own in [true, false] {
        let builds = Rc::new(std::cell::Cell::new(0));
        let window = {
            let builds = builds.clone();
            Window::new("t", move || {
                let builds = builds.clone();
                crate::view::Dyn::new(move || {
                    builds.set(builds.get() + 1);
                    vm_table(signal(vms(20))).into()
                })
                .into()
            })
        };
        let mut ui = HeadlessUi::with_metrics(App::new().window(window), OnWindows { own });
        ui.deliver(Event::WindowAppearanceChanged {
            window: crate::WindowId(1),
            appearance: Appearance::Dark,
        });
        let accent = Some(Rgba::new(200, 0, 0, 255));
        ui.deliver(Event::EnvironmentChanged(Environment {
            accent,
            ..Environment::default()
        }));
        assert_eq!(builds.get(), 1, "own: {own}");
    }
}

/// A theme change measures the rows again as a fresh mount under the new
/// theme does: the row metrics are read with the core's measurer even when
/// the change runs outside a host.
#[test]
fn a_theme_change_leaves_the_row_heights_a_fresh_mount_has() {
    use crate::theme::{Platform, Theme, ThemeScope};
    let table_of = |items: Signal<Vec<Vm>>| {
        Table::new(move || items.get(), |vm: &Vm| vm.id)
            .label("Machines")
            .column(TableColumn::new("name", "Name", |vm: &Vm| {
                Cell::text(vm.name.clone())
                    .detail(format!("{} %", vm.cpu))
                    .lines(2)
            }))
    };
    let heights = |ui: &HeadlessUi| {
        let t = ui.table(the_table(ui));
        (0..5).map(|i| t.height_of(i)).collect::<Vec<_>>()
    };
    let [a, b] = [
        Theme::for_platform(Platform::MacOS),
        Theme::for_platform(Platform::Windows),
    ];
    let fresh = {
        let (b, items) = (b.clone(), signal(vms(20)));
        let ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
            ThemeScope::new(signal(b.clone()), table_of(items)).into()
        })));
        heights(&ui)
    };
    let theme = signal(a);
    let items = signal(vms(20));
    let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
        ThemeScope::new(theme, table_of(items)).into()
    })));
    let before = heights(&ui);
    theme.set(b);
    ui.flush();
    assert_eq!(heights(&ui), fresh, "before the change: {before:?}");
}

/// A rebuild that takes the table widget over gives its rows ids the old
/// core never gave, so an activation from before the rebuild reaches no
/// row (§2.1: an id lasts as long as its key).
#[test]
fn a_rebuild_that_takes_the_widget_over_never_reuses_a_row_id() {
    use crate::protocol::{ActivationTargets, Event, RowRef};
    let page = signal(0u32);
    let opened: Rc<RefCell<Vec<Vec<u32>>>> = Rc::default();
    let o = opened.clone();
    let mut ui = run(macos(), 480.0, 400.0, move || {
        let o = o.clone();
        crate::view::Dyn::new(move || {
            let base = page.get() * 100;
            let o = o.clone();
            Table::new(move || vec![base, base + 1], |k: &u32| *k)
                .label("Pages")
                .column(TableColumn::new("n", "N", |k: &u32| {
                    Cell::text(k.to_string())
                }))
                .on_activate(move |keys| o.borrow_mut().push(keys))
                .into()
        })
        .into()
    });
    let table = the_table(&ui);
    let (old_revision, old_id) = {
        let t = ui.table(table);
        (t.revision, t.row(0).expect("row 0 built").id)
    };
    page.set(1);
    ui.flush();
    assert_eq!(the_table(&ui), table, "the rebuild takes the widget over");
    let t = ui.table(table);
    let new_ids: Vec<_> = (0..2).filter_map(|i| t.row(i).map(|r| r.id)).collect();
    assert_eq!(new_ids.len(), 2);
    assert!(
        !new_ids.contains(&old_id),
        "{old_id:?} given again: {new_ids:?}"
    );
    // The activation the backend sent before the rebuild arrives late.
    ui.deliver(Event::RowsActivated {
        id: table,
        revision: old_revision,
        targets: ActivationTargets::Row(RowRef::new(0, Some(old_id))),
    });
    assert!(opened.borrow().is_empty(), "{:?}", opened.borrow());
    // And a fresh one reaches the new row.
    ui.double_click_row(table, 0);
    assert_eq!(*opened.borrow(), [vec![100]]);
}

/// A store splice that removes and inserts the same key keeps that row:
/// its id and its selection (§2.1), as a remove and an insert in separate
/// updates make it a new row.
#[test]
fn a_store_splice_that_keeps_a_key_keeps_its_row_id_and_selection() {
    let store = RowStore::new(vms(5));
    let selection: Signal<Vec<u32>> = signal(vec![2]);
    let s = store.clone();
    let mut ui = run(macos(), 480.0, 400.0, move || store_table(&s, selection));
    let table = the_table(&ui);
    let id_of = |ui: &HeadlessUi, i: u32| ui.table(table).row(i).map(|r| r.id);
    let before = id_of(&ui, 2);
    let copy = store.get(2).expect("row 2");
    store.splice(2..3, [copy.clone()]);
    ui.flush();
    assert_eq!(id_of(&ui, 2), before, "the same row");
    assert_eq!(selection.get(), [2]);
    assert!(ui.table(table).selection.iter().any(|r| r.contains(2)));
    // Kept among new rows, in order: splices around it.
    let new_vm = |id| Vm {
        id,
        name: format!("new {id}"),
        cpu: 0,
    };
    store.splice(1..4, [new_vm(70), copy.clone(), new_vm(71)]);
    ui.flush();
    assert_eq!(id_of(&ui, 2), before);
    assert_eq!(selection.get(), [2]);
    // Out of order with another kept key: one reset, still the same row.
    let three = store.get(3).expect("row 3");
    store.splice(2..4, [three, copy]);
    ui.flush();
    assert_eq!(id_of(&ui, 3), before);
    assert_eq!(selection.get(), [2]);
    assert!(ui.table(table).selection.iter().any(|r| r.contains(3)));
}

/// A same-key splice with a new value keeps the row and shows the new
/// value: its text, and a disabled one leaves the selection and can't be
/// activated.
#[test]
fn a_store_splice_that_keeps_a_key_with_a_new_value_shows_the_new_value() {
    let store = RowStore::new(vms(5));
    let selection: Signal<Vec<u32>> = signal(vec![2]);
    let activated = Rc::new(RefCell::new(Vec::new()));
    let mut ui = run(macos(), 480.0, 400.0, {
        let (store, log) = (store.clone(), activated.clone());
        move || {
            let log = log.clone();
            Table::from_store(&store, |vm: &Vm| vm.id)
                .multi_selection(selection)
                .disabled(|vm| vm.cpu % 11 == 0)
                .on_activate(move |keys| log.borrow_mut().push(keys))
                .column(TableColumn::new("name", "Name", |vm: &Vm| {
                    Cell::text(vm.name.clone())
                }))
                .into()
        }
    });
    let table = the_table(&ui);
    let before = ui.table(table).row(2).map(|r| r.id);
    // Warm what the core knows of row 2: it is enabled.
    assert!(ui.press_return_in_table(table));
    assert_eq!(*activated.borrow(), [vec![2]]);
    let replacement = Vm {
        id: 2,
        name: "NEW".into(),
        cpu: 22,
    };
    store.splice(2..3, [replacement]);
    ui.flush();
    let row = ui.table(table).row(2).cloned().expect("row 2");
    assert_eq!(Some(row.id), before, "the same row");
    assert_eq!(
        (row.cells[0].text.as_str(), row.enabled, selection.get()),
        ("NEW", false, vec![])
    );
    ui.double_click_row(table, 2);
    assert!(!ui.press_return_in_table(table));
    assert_eq!(*activated.borrow(), [vec![2]], "no activation since");
}

/// A table of a store sorts by its columns as one of a closure does: the
/// native table, and the composed one without `tables`.
#[test]
fn a_store_table_sorts_natively_and_composed() {
    use crate::components::content::SortOrder;
    let sorted = |store: &RowStore<Vm>, sort: Signal<Option<SortOrder>>| {
        Table::from_store(store, |vm: &Vm| vm.id)
            .label("Machines")
            .sort(sort)
            .column(
                TableColumn::new("name", "Name", |vm: &Vm| Cell::text(vm.name.clone()))
                    .sort_by(|a: &Vm, b: &Vm| a.id.cmp(&b.id)),
            )
    };
    // Native: a header click sorts, and edits keep the order.
    let store = RowStore::new(vms(3));
    let sort = signal(None);
    let s = store.clone();
    let mut ui = run(macos(), 480.0, 400.0, move || sorted(&s, sort).into());
    let table = the_table(&ui);
    ui.click_table_header(table, ColumnId(1));
    ui.click_table_header(table, ColumnId(1));
    assert_eq!(names(&ui, table, 3), ["vm 2", "vm 1", "vm 0"]);
    store.push(Vm {
        id: 9,
        name: "vm 9".into(),
        cpu: 0,
    });
    store.update(0, |vm| vm.name = "vm 0*".into());
    ui.flush();
    assert_eq!(names(&ui, table, 4), ["vm 9", "vm 2", "vm 1", "vm 0*"]);
    // Unsorted again: the store's own order.
    sort.set(None);
    ui.flush();
    assert_eq!(names(&ui, table, 4), ["vm 0*", "vm 1", "vm 2", "vm 9"]);
    // Composed: the rows in the sort's order.
    let store = RowStore::new(vms(3));
    let sort = signal(Some(SortOrder::descending("name")));
    let s = store.clone();
    let ui = without_tables(
        App::new()
            .window(Window::new("t", move || sorted(&s, sort).into()))
            .theme(macos()),
    );
    let y = |title: &str| ui.absolute_frame(list::row_widget(&ui, title)).y;
    assert!(y("vm 2") < y("vm 1") && y("vm 1") < y("vm 0"));
}

/// A built row follows the signals its building read: its text, and
/// whether it is enabled; and what a row closure creates (an effect) ends
/// with the row.
#[test]
fn a_built_row_follows_its_signals_and_its_effects_end_with_it() {
    use crate::components::content::RowInfo;
    let title = signal("first".to_string());
    let locked = signal(false);
    let mut ui = run(macos(), 480.0, 400.0, move || {
        Table::new(|| vms(1000), |vm: &Vm| vm.id)
            .label("Machines")
            .multi_selection(signal(Vec::new()))
            .row_info(move |vm: &Vm| RowInfo::new(vm.name.clone()).enabled(!locked.get()))
            .column(TableColumn::new("name", "Name", move |vm: &Vm| {
                Cell::text(if vm.id == 0 {
                    title.get()
                } else {
                    vm.name.clone()
                })
            }))
            .into()
    });
    let table = the_table(&ui);
    assert_eq!(names(&ui, table, 1), ["first"]);
    title.set("second".into());
    ui.flush();
    assert_eq!(names(&ui, table, 1), ["second"]);
    // Disabled by the info's signal: built rows and rows not built.
    locked.set(true);
    ui.flush();
    assert!(!ui.table(table).row(1).unwrap().enabled);
    ui.click_row(table, 1);
    assert!(
        ui.table(table).selection.is_empty(),
        "a disabled row is not selected"
    );
    ui.select_intent(table, crate::protocol::SelectIntent::All);
    assert!(ui.table(table).selection.is_empty(), "rows not built too");

    // An effect in a visible list's row closure ends when the row goes.
    let runs = Rc::new(std::cell::Cell::new(0));
    let tick = signal(0);
    let r = runs.clone();
    let mut ui = run(macos(), 480.0, 400.0, move || {
        let r = r.clone();
        List::new(
            || vms(1000),
            |vm: &Vm| vm.id,
            move |vm: &Vm| {
                if vm.id == 0 {
                    let r = r.clone();
                    crate::reactive::effect(move || {
                        tick.get();
                        r.set(r.get() + 1);
                    });
                }
                ListRow::new(vm.name.clone())
            },
        )
        .label("Machines")
        .build_rows(BuildRows::Visible)
        .into()
    });
    let table = the_table(&ui);
    let before = runs.get();
    tick.set(1);
    ui.flush();
    assert_eq!(runs.get(), before + 1, "alive while the row is built");
    ui.scroll_table_to(table, 900);
    assert!(ui.table(table).row(0).is_none(), "row 0 released");
    let after = runs.get();
    tick.set(2);
    ui.flush();
    assert_eq!(runs.get(), after, "the released row's effect is gone");

    // And with a hosted accessory: its content is built in the row's scope.
    let runs = Rc::new(std::cell::Cell::new(0));
    let tick = signal(0);
    let r = runs.clone();
    let mut ui = run(macos(), 480.0, 400.0, move || {
        let r = r.clone();
        List::new(
            || vms(1000),
            |vm: &Vm| vm.id,
            move |vm: &Vm| {
                if vm.id == 0 {
                    let r = r.clone();
                    crate::reactive::effect(move || {
                        tick.get();
                        r.set(r.get() + 1);
                    });
                }
                ListRow::new(vm.name.clone()).accessory(Button::new("Go"))
            },
        )
        .label("Machines")
        .build_rows(BuildRows::Visible)
        .into()
    });
    let table = the_table(&ui);
    ui.scroll_table_to(table, 900);
    assert!(ui.table(table).row(0).is_none(), "row 0 released");
    let after = runs.get();
    tick.set(1);
    ui.flush();
    assert_eq!(
        runs.get(),
        after,
        "the released row's effects are gone, the accessory's too"
    );
}

/// Without `tables`, a table's hosted controls are there (in the first
/// column too) and its activation override holds.
#[test]
fn the_composed_table_shows_hosted_controls_and_follows_activation() {
    use crate::components::content::Activation;
    let composed = |table: Rc<dyn Fn() -> Table<Vm, u32>>| {
        without_tables(
            App::new()
                .window(Window::new("t", move || table().into()))
                .theme(macos()),
        )
    };
    let stop = |vm: &Vm| {
        let name = format!("Stop {}", vm.name);
        Cell::view(move || crate::view::Button::new(name.clone()))
    };
    // One column, a control.
    let ui = composed(Rc::new(move || {
        Table::new(|| vms(3), |vm: &Vm| vm.id)
            .label("Machines")
            .column(TableColumn::new("stop", "Stop", stop))
    }));
    assert!(
        ui.find_by_text("Stop vm 1").is_some(),
        "the first column's control"
    );
    // A single click activates.
    let opened = Rc::new(RefCell::new(Vec::new()));
    let o = opened.clone();
    let mut ui = composed(Rc::new(move || {
        let o = o.clone();
        Table::new(|| vms(3), |vm: &Vm| vm.id)
            .label("Machines")
            .activation(Activation::SingleClick)
            .on_activate(move |keys| o.borrow_mut().push(keys))
            .column(TableColumn::new("name", "Name", |vm: &Vm| {
                Cell::text(vm.name.clone())
            }))
            .column(TableColumn::new("stop", "Stop", stop))
    }));
    assert!(ui.find_by_text("Stop vm 2").is_some());
    list::click(&mut ui, "vm 2", Modifiers::NONE, 1);
    assert_eq!(*opened.borrow(), [vec![2]]);
}

/// The headless accessibility tree lists a table's built rows by name,
/// with their position in the total, their cells, and how many rows are
/// not built; a sort is announced, in the app's words (`TableStrings`),
/// natively and composed.
#[test]
fn the_tree_lists_the_virtual_rows_and_a_sort_is_announced() {
    use crate::components::content::{SortOrder, TableStrings};
    let strings = || TableStrings {
        sorted_descending: "{column}: Z to A".into(),
        ..TableStrings::default()
    };
    let table = move |sort: Signal<Option<SortOrder>>| {
        Table::new(|| vms(100), |vm: &Vm| vm.id)
            .label("Machines")
            .sort(sort)
            .strings(strings())
            .column(
                TableColumn::new("name", "Name", |vm: &Vm| Cell::text(vm.name.clone()))
                    .sort_by(|a: &Vm, b: &Vm| a.id.cmp(&b.id)),
            )
            .column(TableColumn::new("cpu", "CPU", |vm: &Vm| {
                Cell::text(format!("{}%", vm.cpu))
            }))
    };
    let sort = signal(None);
    let mut ui = run(macos(), 480.0, 400.0, move || table(sort).into());
    let tree = ui.a11y_tree();
    let built = ui.table(the_table(&ui)).rows().count();
    assert!(built < 100);
    assert!(tree.contains("  table \"Machines\""), "{tree}");
    assert!(tree.contains("    row \"vm 0\" row=1/100\n"), "{tree}");
    assert!(tree.contains("      cell \"vm 0\"\n"), "{tree}");
    assert!(
        tree.contains(&format!("      cell \"{}%\"\n", vms(1)[0].cpu)),
        "{tree}"
    );
    assert!(
        tree.contains(&format!("    … {} more rows\n", 100 - built)),
        "{tree}"
    );
    let t = the_table(&ui);
    ui.click_table_header(t, ColumnId(1));
    ui.click_table_header(t, ColumnId(1));
    let said: Vec<&str> = ui
        .chrome
        .announcements
        .iter()
        .map(|(_, m)| m.as_str())
        .collect();
    assert_eq!(said, ["Sorted by Name, ascending", "Name: Z to A"]);
    // Composed.
    let sort = signal(None);
    let mut ui = without_tables(
        App::new()
            .window(Window::new("t", move || table(sort).into()))
            .theme(macos()),
    );
    ui.click("Name");
    ui.click("Name");
    let said: Vec<&str> = ui
        .chrome
        .announcements
        .iter()
        .map(|(_, m)| m.as_str())
        .collect();
    assert_eq!(said, ["Sorted by Name, ascending", "Name: Z to A"]);
}

/// A single-line row's least height is the theme's: it follows a switch
/// to another theme as a fresh mount there has it, for a table and a list.
#[test]
fn a_rows_least_height_follows_a_theme_switch() {
    use crate::theme::{Theme, ThemeScope};
    let table = || {
        Table::new(|| vms(5), |vm: &Vm| vm.id)
            .column(TableColumn::new("name", "Name", |vm: &Vm| {
                Cell::text(vm.name.clone())
            }))
            .into()
    };
    let list = || {
        List::new(
            || vms(5),
            |vm: &Vm| vm.id,
            |vm: &Vm| ListRow::new(vm.name.clone()),
        )
        .build_rows(BuildRows::Visible)
        .into()
    };
    for view in [table as fn() -> crate::View, list] {
        let fresh = run(Theme::aluminium(), 480.0, 400.0, view);
        let want = fresh.table(the_table(&fresh)).height_of(0);
        let theme = signal(macos());
        let mut ui = run(macos(), 480.0, 400.0, move || {
            ThemeScope::new(theme, view()).into()
        });
        let before = ui.table(the_table(&ui)).height_of(0);
        assert_ne!(before, want, "the two themes' rows differ");
        theme.set(Theme::aluminium());
        ui.flush();
        assert_eq!(ui.table(the_table(&ui)).height_of(0), want);
    }
}

/// `RowHeight::Uniform`: every row is as tall as the first row measures,
/// built or not, and follows the first row when it changes.
#[test]
fn uniform_rows_are_as_tall_as_the_first_row_measures() {
    let first_lines = signal(5u8);
    let items = signal(vms(200));
    let table = move |mode: RowHeight| {
        Table::new(move || items.get(), |vm: &Vm| vm.id)
            .row_height(mode)
            .column(TableColumn::new("name", "Name", move |vm: &Vm| {
                let lines = if vm.id == 0 { first_lines.get() } else { 1 };
                Cell::text(vm.name.clone()).lines(lines)
            }))
    };
    // What the first row measures by the automatic rule.
    let auto = run(macos(), 480.0, 400.0, move || {
        table(RowHeight::Automatic).into()
    });
    let want = auto.table(the_table(&auto)).height_of(0);
    let single = auto.table(the_table(&auto)).height_of(1);
    assert!(want > single, "{want} > {single}");
    let mut ui = run(macos(), 480.0, 400.0, move || {
        table(RowHeight::Uniform).into()
    });
    let t = the_table(&ui);
    assert_eq!(ui.table(t).height_of(0), want);
    assert_eq!(ui.table(t).height_of(1), want);
    assert_eq!(ui.table(t).model.as_ref().unwrap().row_height, want);
    // Far rows, built later, are the same.
    ui.scroll_table_to(t, 150);
    assert_eq!(ui.table(t).height_of(150), want);
    // The first row's signal changes, not the items: every row follows.
    first_lines.set(1);
    ui.flush();
    assert_eq!(ui.table(t).height_of(150), single);
    assert_eq!(ui.table(t).model.as_ref().unwrap().row_height, single);
    // And back, by an edit of the items this time.
    first_lines.set(5);
    items.update(|v| v[0].name = "vm 0*".into());
    ui.flush();
    assert_eq!(ui.table(t).height_of(150), want);
}

/// A `Fit` column is as wide as its header and the widest cell built so
/// far, and only grows.
#[test]
fn a_fit_column_grows_to_its_built_cells() {
    let items = signal(vms(3));
    let mut ui = run(macos(), 900.0, 400.0, move || {
        Table::new(move || items.get(), |vm: &Vm| vm.id)
            .column(
                TableColumn::new("x", "X", |vm: &Vm| Cell::text(vm.name.clone()))
                    .width(TableColumnWidth::Fit),
            )
            .column(TableColumn::new("cpu", "CPU", |vm: &Vm| {
                Cell::text(vm.cpu.to_string())
            }))
            .into()
    });
    let t = the_table(&ui);
    let width = |ui: &HeadlessUi| ui.table(t).model.as_ref().unwrap().columns[0].width;
    let short = width(&ui);
    assert!(short > 24.0, "the cells are wider than the title: {short}");
    items.update(|v| v[1].name = "W".repeat(80));
    ui.flush();
    let long = width(&ui);
    assert!(long > short * 4.0, "{long} after {short}");
    // It only grows.
    items.update(|v| v[1].name = "w".into());
    ui.flush();
    assert_eq!(width(&ui), long);

    // A cell's detail is measured too.
    let detail = signal(String::new());
    let mut ui = run(macos(), 900.0, 400.0, move || {
        Table::new(|| vms(3), |vm: &Vm| vm.id)
            .column(
                TableColumn::new("x", "X", move |_: &Vm| Cell::text("X").detail(detail.get()))
                    .width(TableColumnWidth::Fit),
            )
            .into()
    });
    let t = the_table(&ui);
    let width = |ui: &HeadlessUi| ui.table(t).model.as_ref().unwrap().columns[0].width;
    let short = width(&ui);
    detail.set("W".repeat(80));
    ui.flush();
    let long = width(&ui);
    assert!(long > short * 4.0, "{long} after {short}");
}

/// A table measures its cells with the inset its rows are drawn with: in a
/// sidebar the sidebar row's, which a theme may give its own.
#[test]
fn a_sidebar_tables_columns_use_the_sidebars_row_inset() {
    use crate::components::content::ListStyle;
    let width = |style: ListStyle| {
        let mut theme = macos();
        theme.components.sidebar_row.rest = theme.components.sidebar_row.rest.padding((20.0, 4.0));
        let ui = run(theme, 900.0, 400.0, move || {
            Table::new(|| vms(3), |vm: &Vm| vm.id)
                .style(style)
                .column(
                    TableColumn::new("x", "X", |vm: &Vm| Cell::text(vm.name.clone()))
                        .width(TableColumnWidth::Fit),
                )
                .into()
        });
        ui.table(the_table(&ui)).model.as_ref().unwrap().columns[0].width
    };
    // macOS's 8 on each side against the theme's 20.
    assert_eq!(width(ListStyle::Sidebar) - width(ListStyle::Plain), 24.0);
}

/// Edits keep the rows built to the ones in view: a visible row moved far
/// away builds no rows between; under `BuildRows::All` a row appended out
/// of view is built.
#[test]
fn edits_build_only_the_rows_they_must() {
    use std::cell::Cell as Count;
    // A far move: a store's and the items closure's.
    for closure in [false, true] {
        let built = Rc::new(Count::new(0usize));
        let store = RowStore::new(vms(10_000));
        let items = signal(vms(10_000));
        let b = built.clone();
        let s = store.clone();
        let mut ui = run(macos(), 480.0, 400.0, move || {
            let b = b.clone();
            let table = match closure {
                true => Table::new(move || items.get(), |vm: &Vm| vm.id),
                false => Table::from_store(&s, |vm: &Vm| vm.id),
            };
            table
                .column(TableColumn::new("name", "Name", move |vm: &Vm| {
                    b.set(b.get() + 1);
                    Cell::text(vm.name.clone())
                }))
                .into()
        });
        let t = the_table(&ui);
        let in_view = ui.table(t).rows().count();
        built.set(0);
        match closure {
            true => items.update(|v| {
                let vm = v.remove(2);
                v.push(vm);
            }),
            false => store.move_row(2, 1, 9_999),
        }
        ui.flush();
        assert!(
            built.get() <= in_view + 2,
            "closure {closure}: {} rows built for {in_view} in view",
            built.get()
        );
        assert!(ui.table(t).rows().count() <= in_view + 1);
    }
    // An append under BuildRows::All.
    let store = RowStore::new(vms(100));
    let s = store.clone();
    let mut ui = run(macos(), 480.0, 400.0, move || {
        Table::from_store(&s, |vm: &Vm| vm.id)
            .build_rows(BuildRows::All)
            .column(TableColumn::new("name", "Name", |vm: &Vm| {
                Cell::text(vm.name.clone())
            }))
            .into()
    });
    let t = the_table(&ui);
    assert_eq!(ui.table(t).rows().count(), 100);
    store.push(Vm {
        id: 100,
        name: "vm 100".into(),
        cpu: 0,
    });
    ui.flush();
    assert_eq!(ui.table(t).rows().count(), 101);
}

/// The props are the one source of truth: a list's `build_rows` set on
/// its props mounts the native rows, as the builder does; a table of
/// plain data takes every prop in one `TableProps`.
#[test]
fn the_props_alone_decide_what_mounts() {
    use crate::components::content::{
        CellProps, Selection, TableColumnProps, TableItem, TableProps,
    };
    let ui = run(macos(), 480.0, 400.0, move || {
        let mut l = List::new(
            || vms(5),
            |vm: &Vm| vm.id,
            |vm: &Vm| ListRow::new(vm.name.clone()),
        );
        l.props.build_rows = Some(BuildRows::Visible);
        l.into()
    });
    assert_eq!(ui.table(the_table(&ui)).count, 5, "native rows");
    // TableProps.
    let selection = signal(Some(2u32));
    let mut ui = run(macos(), 480.0, 400.0, move || {
        let items: Vec<TableItem<u32>> = (0..300)
            .map(|k| {
                let cell = CellProps {
                    text: format!("row {k}"),
                    ..CellProps::default()
                };
                TableItem::new(k, vec![cell])
            })
            .collect();
        let mut props = TableProps::new(vec![TableColumnProps::new("name", "Name")], items);
        props.label = Some("Rows".into());
        props.selection = Selection::Single(selection);
        props.build_rows = Some(BuildRows::All);
        Table::from_props(props).into()
    });
    let t = the_table(&ui);
    assert_eq!(ui.table(t).rows().count(), 300, "BuildRows::All");
    assert!(ui.a11y_tree().contains("table \"Rows\""));
    assert_eq!(ui.table(t).selection, vec![RowRange::new(2, 1).unwrap()]);
    ui.click_row(t, 4);
    assert_eq!(selection.get(), Some(4));
}

/// A store's update costs what it changed: the key of the row updated,
/// not of every row (the Size paragraph of `COMPONENTS.md`).
#[test]
fn a_store_update_reads_the_key_of_the_row_it_changed() {
    use std::cell::Cell as Count;
    for list in [false, true] {
        let reads = Rc::new(Count::new(0usize));
        let store = RowStore::new(vms(100_000));
        let (s, r) = (store.clone(), reads.clone());
        let mut ui = run(macos(), 480.0, 400.0, move || {
            let r = r.clone();
            let key = move |vm: &Vm| {
                r.set(r.get() + 1);
                vm.id
            };
            match list {
                false => Table::from_store(&s, key)
                    .column(TableColumn::new("name", "Name", |vm: &Vm| {
                        Cell::text(vm.name.clone())
                    }))
                    .into(),
                true => List::from_store(&s, key, |vm: &Vm| ListRow::new(vm.name.clone()))
                    .build_rows(BuildRows::Visible)
                    .into(),
            }
        });
        reads.set(0);
        store.update(50_000, |vm| vm.name = "changed".into());
        ui.flush();
        store.update(3, |vm| vm.name = "changed".into());
        ui.flush();
        assert!(reads.get() <= 4, "list {list}: {} keys read", reads.get());
        let t = the_table(&ui);
        assert_eq!(ui.table(t).row(3).unwrap().cells[0].text, "changed");
    }
}

/// Two rows with one key: a warning, once, naming the list.
#[test]
fn a_repeated_key_warns_once() {
    use crate::components::content::take_rows_warnings;
    let items = signal(vms(5));
    let _ = take_rows_warnings();
    let mut ui = run(macos(), 480.0, 400.0, move || {
        Table::new(move || items.get(), |vm: &Vm| vm.id.min(3))
            .label("Machines")
            .column(TableColumn::new("name", "Name", |vm: &Vm| {
                Cell::text(vm.name.clone())
            }))
            .into()
    });
    items.update(|v| v.push(v[0].clone()));
    ui.flush();
    let warnings = take_rows_warnings();
    let repeated: Vec<&String> = warnings.iter().filter(|w| w.contains("same key")).collect();
    assert_eq!(repeated.len(), 1, "{warnings:?}");
    assert!(repeated[0].contains("\"Machines\""), "{}", repeated[0]);
}

/// Two collections whose rows have the same keys, and the app goes from one
/// to the other while a control of a row has the focus: a table (and a list)
/// is built for the other, so no row keeps a control of the first.
#[test]
fn a_focused_hosted_control_does_not_stay_in_another_collection() {
    for list in [false, true] {
        let stores = ["red", "green"].map(|name| {
            let mut rows = vms(3);
            rows[1].name = name.into();
            RowStore::new(rows)
        });
        let at = signal(0usize);
        let mut ui = run(macos(), 480.0, 400.0, move || {
            let stores = stores.clone();
            crate::view::Dyn::new(move || {
                let store = &stores[at.get()];
                let input = |vm: &Vm| TextInput::new().bind(signal(vm.name.clone()));
                if list {
                    return List::from_store(
                        store,
                        |vm: &Vm| vm.id,
                        move |vm| ListRow::new(format!("row {}", vm.id)).accessory(input(vm)),
                    )
                    .build_rows(BuildRows::Visible)
                    .into();
                }
                Table::from_store(store, |vm: &Vm| vm.id)
                    .column(TableColumn::new("name", "Name", move |vm: &Vm| {
                        let vm = vm.clone();
                        Cell::view(move || input(&vm))
                    }))
                    .into()
            })
            .into()
        });
        for (from, to) in [("red", "green"), ("green", "red"), ("red", "green")] {
            let input = ui.find_by_text(from).expect("the input of the row");
            ui.focus(input);
            ui.type_text(input, &format!("{from} draft"));
            ui.focus(input);
            at.update(|n| *n = 1 - *n);
            ui.flush();
            assert!(ui.find_by_text(to).is_some(), "{to}, list: {list}");
            for old in [from.to_string(), format!("{from} draft")] {
                assert!(ui.find_by_text(&old).is_none(), "{old}, list: {list}");
            }
        }
    }
}

/// New rows and a new selection from one handler: the app's word is the
/// last one, in every kind of list, whatever became of the rows selected
/// before (W6-BF: the list wrote its old selection, or none, over it).
#[test]
fn a_selection_set_with_new_rows_wins() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Source {
        Store,
        Closure,
    }
    let rows = |ids: &[u32]| -> Vec<Vm> {
        let all = vms(40);
        ids.iter().map(|i| all[*i as usize].clone()).collect()
    };
    let views = ["list", "table", "sidebar"];
    for (view, build) in views
        .into_iter()
        .flat_map(|v| [(v, BuildRows::Visible), (v, BuildRows::All)])
    {
        for (source, multiple, rows_first) in [Source::Store, Source::Closure]
            .into_iter()
            .flat_map(|s| [(s, false), (s, true)])
            .flat_map(|(s, m)| [(s, m, false), (s, m, true)])
        {
            let what = format!(
                "{view} {build:?}, {source:?}, multiple {multiple}, rows first {rows_first}"
            );
            let first: Vec<u32> = (0..20).collect();
            let store = RowStore::new(rows(&first));
            let items = signal(rows(&first));
            let one = signal(Some(5u32));
            let many = signal(vec![5u32, 6]);
            let mut ui = {
                let store = store.clone();
                run(macos(), 480.0, 400.0, move || {
                    if view == "table" {
                        let table = match source {
                            Source::Store => Table::from_store(&store, |vm: &Vm| vm.id),
                            Source::Closure => Table::new(move || items.get(), |vm: &Vm| vm.id),
                        };
                        let table = table
                            .column(TableColumn::new("name", "Name", |vm: &Vm| {
                                Cell::text(vm.name.clone())
                            }))
                            .build_rows(build);
                        return match multiple {
                            true => table.multi_selection(many).into(),
                            false => table.selection(one).into(),
                        };
                    }
                    let row = |vm: &Vm| ListRow::new(vm.name.clone());
                    let list = match source {
                        Source::Store => List::from_store(&store, |vm: &Vm| vm.id, row),
                        Source::Closure => List::new(move || items.get(), |vm: &Vm| vm.id, row),
                    };
                    let list = list.build_rows(build).style(match view {
                        "sidebar" => crate::components::content::ListStyle::Sidebar,
                        _ => crate::components::content::ListStyle::Plain,
                    });
                    match multiple {
                        true => list.multi_selection(many).into(),
                        false => list.selection(one).into(),
                    }
                })
            };
            let write = |ids: &[u32], select: Option<&[u32]>| {
                crate::reactive::batch(|| {
                    let set_rows = || match source {
                        Source::Store => store.set_all(rows(ids)),
                        Source::Closure => items.set(rows(ids)),
                    };
                    if rows_first {
                        set_rows();
                    }
                    if let Some(keys) = select {
                        one.set(keys.first().copied());
                        many.set(keys.to_vec());
                    }
                    if !rows_first {
                        set_rows();
                    }
                });
            };
            let table = ui
                .widgets
                .iter()
                .find(|(_, w)| w.kind == WidgetKind::Table)
                .map(|(id, _)| *id);
            let mut check = |shown: &[u32], keys: &[u32], step: &str| {
                ui.flush();
                match multiple {
                    true => assert_eq!(many.get(), keys, "{what}: {step}"),
                    false => assert_eq!(one.get(), keys.first().copied(), "{what}: {step}"),
                }
                let Some(table) = table else { return };
                let selected: Vec<u32> = ui
                    .table(table)
                    .selection
                    .iter()
                    .flat_map(|r| r.first..r.first + r.count)
                    .map(|i| shown[i as usize])
                    .collect();
                let keys = &keys[..if multiple {
                    keys.len()
                } else {
                    keys.len().min(1)
                }];
                assert_eq!(selected, keys, "{what}: {step}, drawn");
            };
            // The rows selected before are gone; the new ones were not there.
            write(&[20, 21, 22, 23], Some(&[21, 23]));
            check(&[20, 21, 22, 23], &[21, 23], "all new");
            // The one selected before is still there.
            write(&[21, 22, 23], Some(&[22, 23]));
            check(&[21, 22, 23], &[22, 23], "the old one stays");
            // The new selection takes the old one's place in the rows.
            write(&[30, 31, 32], Some(&[31, 32]));
            check(&[30, 31, 32], &[31, 32], "same places");
            // None is a word too.
            write(&[31, 32, 33], Some(&[]));
            check(&[31, 32, 33], &[], "none");
            // Without a word from the app the selection follows its rows.
            write(&[31, 32, 33], Some(&[32, 33]));
            check(&[31, 32, 33], &[32, 33], "again");
            write(&[33, 32], None);
            let kept: &[u32] = if multiple && table.is_some() {
                &[33, 32]
            } else {
                &[32, 33]
            };
            check(&[33, 32], kept, "reordered");
            write(&[35, 36], None);
            check(&[35, 36], &[], "gone");
        }
    }
}

/// A selection the app set with the rows it replaced names a row that is
/// disabled or not among the new ones: nothing is selected, and the app's
/// signal says so. What the user then selects is written as ever.
#[test]
fn a_selection_set_with_rows_that_refuse_it_is_cleared() {
    for target in [2u32, 99] {
        let store = RowStore::new(vms(5));
        let selection = signal(Some(1u32));
        let shown = store.clone();
        let mut ui = run(macos(), 480.0, 400.0, move || {
            Table::from_store(&shown, |vm: &Vm| vm.id)
                .column(TableColumn::new("name", "Name", |vm: &Vm| {
                    Cell::text(vm.name.clone())
                }))
                .disabled(|vm: &Vm| vm.cpu == 0)
                .selection(selection)
                .into()
        });
        let table = the_table(&ui);
        let mut rows = vms(4);
        rows[2].cpu = 0;
        rows[0].cpu = 1;
        crate::reactive::batch(|| {
            store.set_all(rows);
            selection.set(Some(target));
        });
        ui.flush();
        assert_eq!(selection.get(), None, "{target}");
        assert!(ui.table(table).selection.is_empty(), "{target}");
        ui.click_row(table, 3);
        assert_eq!(selection.get(), Some(3), "{target}");
    }
}

/// A table of a flexible name, a fixed count and a flexible note.
fn three_columns(layout: Signal<TableLayout>) -> crate::view::View {
    let flexible = |ideal| TableColumnWidth::Flexible {
        min: Some(Length::Points(60.0)),
        ideal: Some(Length::Points(ideal)),
        max: None,
    };
    Table::new(|| vms(30), |vm: &Vm| vm.id)
        .column(
            TableColumn::new("name", "Name", |vm: &Vm| Cell::text(vm.name.clone()))
                .width(flexible(100.0)),
        )
        .column(
            TableColumn::new("cpu", "CPU", |vm: &Vm| Cell::text(vm.cpu.to_string()))
                .width(TableColumnWidth::Fixed(Length::Points(80.0))),
        )
        .column(
            TableColumn::new("note", "Note", |vm: &Vm| Cell::text(vm.name.clone()))
                .width(flexible(200.0)),
        )
        .reorderable_columns(true)
        .layout(layout)
        .into()
}

fn sent_widths(ui: &HeadlessUi) -> Vec<f32> {
    let model = ui.table(the_table(ui)).model.clone().unwrap();
    model.columns.iter().map(|c| c.width).collect()
}

/// The docs' promise: flexible columns share the width the others leave,
/// at the table's first size and at each later one, so the last column ends
/// at the table's edge (W6-BF: they kept their ideal widths).
#[test]
fn flexible_columns_share_the_width_left() {
    let layout = signal(TableLayout::default());
    let mut ui = run(macos(), 480.0, 400.0, move || three_columns(layout));
    let window = crate::protocol::WindowId(1);
    let wide = ui.widgets[&the_table(&ui)].frame.width;
    assert_eq!(wide, 480.0);
    assert_eq!(sent_widths(&ui), [150.0, 80.0, 250.0]);
    ui.resize(window, 600.0, 400.0);
    assert_eq!(sent_widths(&ui), [210.0, 80.0, 310.0]);
    ui.resize(window, 300.0, 400.0);
    let widths = sent_widths(&ui);
    assert_eq!(widths.iter().sum::<f32>(), 300.0, "{widths:?}");
    assert!(widths.iter().all(|w| *w >= 60.0), "{widths:?}");
    // No room for every least width: the table scrolls sideways.
    ui.resize(window, 150.0, 400.0);
    assert_eq!(sent_widths(&ui), [60.0, 80.0, 60.0]);
    ui.resize(window, 480.0, 400.0);
    assert_eq!(sent_widths(&ui), [150.0, 80.0, 250.0], "as at first");
}

/// The width a user gives a column stays, in the layout and in a new table
/// width; the flexible ones make room for it.
#[test]
fn a_column_the_user_resized_keeps_its_width() {
    let layout = signal(TableLayout::default());
    let mut ui = run(macos(), 480.0, 400.0, move || three_columns(layout));
    let (window, table) = (crate::protocol::WindowId(1), the_table(&ui));
    let resize = |ui: &mut HeadlessUi, column, width| {
        ui.deliver(Event::ColumnResized {
            id: table,
            column: ColumnId(column),
            width,
        });
    };
    resize(&mut ui, 1, 200.0);
    assert_eq!(layout.get().widths, [("name".to_string(), 200.0)]);
    assert_eq!(sent_widths(&ui), [200.0, 80.0, 200.0]);
    ui.resize(window, 600.0, 400.0);
    assert_eq!(sent_widths(&ui), [200.0, 80.0, 320.0]);
    // The last one narrower: the first stays, and so does the free room.
    resize(&mut ui, 3, 100.0);
    assert_eq!(sent_widths(&ui), [200.0, 80.0, 100.0]);
    // The app forgets both: shared as at first.
    layout.set(TableLayout::default());
    ui.flush();
    assert_eq!(sent_widths(&ui), [210.0, 80.0, 310.0]);
    // A layout the app kept from before.
    let mut kept = TableLayout::default();
    kept.widths.push(("note".into(), 150.0));
    kept.order = vec!["note".into(), "cpu".into(), "name".into()];
    layout.set(kept);
    ui.flush();
    assert_eq!(sent_widths(&ui), [150.0, 80.0, 370.0], "in its order");
}

/// The bounds of a flexible column hold for the width it starts with too:
/// its ideal, given or not, and one the app kept from before.
#[test]
fn a_column_starts_within_its_bounds() {
    let bounds = |min, ideal: Option<f32>, max| TableColumnWidth::Flexible {
        min: Some(Length::Points(min)),
        ideal: ideal.map(Length::Points),
        max: Some(Length::Points(max)),
    };
    let sent = |first: TableColumnWidth, layout: TableLayout| {
        let ui = run(macos(), 480.0, 400.0, move || {
            let column = |id: &str| TableColumn::new(id, "", |vm: &Vm| Cell::text(vm.name.clone()));
            Table::new(|| vms(20), |vm: &Vm| vm.id)
                .column(column("a").width(first))
                .column(column("b").width(bounds(100.0, None, 900.0)))
                .layout(signal(layout.clone()))
                .into()
        });
        sent_widths(&ui)
    };
    let kept = |width| {
        let mut layout = TableLayout::default();
        layout.widths.push(("a".into(), width));
        layout
    };
    let none = TableLayout::default;
    assert_eq!(
        sent(bounds(60.0, None, 80.0), none()),
        [80.0, 400.0],
        "omitted"
    );
    assert_eq!(sent(bounds(60.0, Some(300.0), 80.0), none()), [80.0, 400.0]);
    assert_eq!(sent(bounds(60.0, Some(10.0), 80.0), none()), [80.0, 400.0]);
    assert_eq!(sent(bounds(60.0, None, 80.0), kept(300.0)), [80.0, 400.0]);
    assert_eq!(sent(bounds(60.0, None, 80.0), kept(20.0)), [60.0, 420.0]);
    // No `min` given: the title's width does not undo what the user chose.
    let titled = TableColumnWidth::Flexible {
        min: None,
        ideal: None,
        max: Some(Length::Points(80.0)),
    };
    assert_eq!(sent(titled, kept(300.0)), [80.0, 400.0]);
    assert_eq!(sent(titled, kept(5.0)), [5.0, 475.0]);
    // A fixed column's width is where it starts: the user may change it.
    let fixed = TableColumnWidth::Fixed(Length::Points(70.0));
    assert_eq!(sent(fixed, kept(150.0)), [150.0, 330.0]);
}

/// The width a column's title needs is a default: the app's `max` and
/// `ideal`, and a width kept from before, win over it, also as the least the
/// backend lets the user drag to. Only a `min` raises a width, also over a
/// `max`.
#[test]
fn a_titles_width_is_no_bound() {
    let points = |v: Option<f32>| v.map(Length::Points);
    let shown = |min, ideal, max, kept: Option<f32>| {
        let mut layout = TableLayout::default();
        layout.widths.extend(kept.map(|w| ("a".to_string(), w)));
        run(macos(), 900.0, 400.0, move || {
            let column = |id: &str, title: &str| {
                TableColumn::new(id, title, |vm: &Vm| Cell::text(vm.name.clone()))
            };
            let width = TableColumnWidth::Flexible {
                min: points(min),
                ideal: points(ideal),
                max: points(max),
            };
            let rest = TableColumnWidth::Fixed(Length::Points(700.0));
            Table::new(|| vms(20), |vm: &Vm| vm.id)
                .column(column("a", &"A long title ".repeat(4)).width(width))
                .column(column("b", "B").width(rest))
                .layout(signal(layout.clone()))
                .into()
        })
    };
    let first = |ui: &HeadlessUi| {
        let c = &ui.table(the_table(ui)).model.as_ref().unwrap().columns[0];
        (c.width, c.min, c.max)
    };
    let of = |min, ideal, max, kept| first(&shown(min, ideal, max, kept));
    let most = (80.0, 80.0, Some(80.0));
    assert_eq!(of(None, None, Some(80.0), None), most);
    assert_eq!(of(None, None, Some(80.0), Some(300.0)), most);
    assert_eq!(of(None, None, None, Some(60.0)), (60.0, 60.0, None));
    assert_eq!(of(None, Some(120.0), None, None), (200.0, 120.0, None));
    let own = of(Some(90.0), None, Some(200.0), Some(60.0));
    assert_eq!(own, (90.0, 90.0, Some(200.0)), "the app's own `min`");
    let crossed = of(Some(100.0), None, Some(80.0), None);
    assert_eq!(crossed, (100.0, 100.0, Some(100.0)), "`min` over `max`");
    // Dragged wider, it can be dragged back as far as it was.
    let mut ui = shown(None, None, None, Some(60.0));
    let batch = ui.core().handle_event(Event::ColumnResized {
        id: the_table(&ui),
        column: crate::protocol::ColumnId(1),
        width: 150.0,
    });
    ui.apply_mutations(batch);
    ui.flush();
    assert_eq!(first(&ui), (150.0, 60.0, None));
}

/// `n` rows with a view in them whose text wraps in the width left.
fn wrapping(n: u32) -> HeadlessUi {
    run(macos(), 200.0, 400.0, move || {
        Table::new(move || vms(n), |vm: &Vm| vm.id)
            .column(TableColumn::new("note", "Note", |vm: &Vm| {
                let text = format!("vm {} has a note of several words that wraps", vm.id);
                Cell::view(move || Text::new(text.clone()).wrap())
            }))
            .into()
    })
}

/// Rows measured at another width of their column, and out of view since,
/// are estimates again: the scroll range does not keep heights that no row
/// has any more. The topmost row stays where it is (W6-BF).
#[test]
fn heights_measured_at_another_width_are_forgotten() {
    let window = crate::protocol::WindowId(1);
    let mut ui = wrapping(300);
    let table = the_table(&ui);
    let narrow = ui.table(table).height_of(0);
    ui.scroll_table_to_offset(table, 6_000.0);
    assert!(ui.table(table).row(0).is_none(), "out of view");
    assert_eq!(ui.table(table).height_of(0), narrow, "kept");
    let anchor = ui.table(table).anchor().expect("a topmost row");
    ui.resize(window, 900.0, 400.0);
    let t = ui.table(table);
    assert_eq!(t.anchor(), Some(anchor), "the topmost row does not move");
    let estimate = t.model.as_ref().unwrap().row_height;
    assert_eq!(t.height_of(0), estimate);
    let wide = t.height_of(anchor.0);
    assert!(wide < narrow, "{wide} of {narrow}");
    // The core places its rows by the same heights.
    let label = ui.find_by_text(&format!(
        "vm {} has a note of several words that wraps",
        anchor.0
    ));
    let (frame, _) = ui.host_placement(label.expect("its text")).unwrap();
    let top = ui.table(table).top_of(anchor.0) - ui.table(table).offset();
    assert!(
        frame.y >= top as f32 - 0.5 && frame.y + frame.height <= top as f32 + wide + 0.5,
        "{frame:?} in the row at {top}"
    );
}

/// What a step of a live resize costs is by the rows held, not by how many
/// were measured before: they are forgotten once.
#[test]
fn a_live_resize_forgets_measured_heights_once() {
    let window = crate::protocol::WindowId(1);
    let mut ui = wrapping(600);
    let table = the_table(&ui);
    for top in (0..600).step_by(15) {
        ui.scroll_table_to(table, top);
    }
    ui.scroll_table_to(table, 300);
    let mut forgotten = Vec::new();
    for step in 1..=20 {
        ui.resize(window, 200.0 + 10.0 * step as f32, 400.0);
        forgotten.push(ui.table(table).forgotten());
    }
    assert_eq!(forgotten, [1; 20], "at the first step");
    // Rows that wrap are measured and go, at one width: once more.
    ui.resize(window, 200.0, 400.0);
    assert_eq!(ui.table(table).forgotten(), 1);
    ui.scroll_table_to(table, 500);
    ui.resize(window, 210.0, 400.0);
    ui.resize(window, 220.0, 400.0);
    assert_eq!(ui.table(table).forgotten(), 2);
}

/// The backend sets its metrics again when a table's inset is another one
/// (GTK's scroll bar setting): a table on screen follows.
#[test]
fn an_open_table_follows_a_new_inset() {
    use crate::metrics::{ControlMetrics, DefaultMetrics, PlatformMetrics};
    use crate::protocol::{
        Appearance, ControlSize, Rgba, SystemColor, TableLook, TableStyle, TextStyle,
    };
    struct Kept(f32);
    impl PlatformMetrics for Kept {
        fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
            DefaultMetrics.control_metrics(kind, size)
        }
        fn body_font(&self) -> TextStyle {
            DefaultMetrics.body_font()
        }
        fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
            DefaultMetrics.system_color(color, appearance)
        }
        fn platform(&self) -> crate::theme::Platform {
            crate::theme::Platform::MacOS
        }
        fn table_inset(&self, _: TableStyle, _: Option<&TableLook>) -> f32 {
            self.0
        }
    }
    let layout = signal(TableLayout::default());
    let window = Window::new("t", move || three_columns(layout)).size(480.0, 400.0);
    let app = App::new().window(window).theme(macos());
    let rust = HeadlessUi::with_metrics(app, Kept(0.0));
    // An ops client's first batch comes before the core starts.
    let core = crate::UiCore::new(App::new());
    core.set_metrics(Kept(0.0));
    core.set_capabilities(crate::headless::headless_capabilities());
    core.apply_ops(&a_client_table()).expect("the ops");
    let mut client = HeadlessUi::from_core(core, crate::headless::headless_capabilities());
    let batch = client.core().init();
    client.apply_mutations(batch);
    client.flush();
    for (whose, mut ui) in [("rust", rust), ("client", client)] {
        assert_eq!(sent_widths(&ui).iter().sum::<f32>(), 480.0, "{whose}");
        for (kept, room) in [(16.0, 464.0), (0.0, 480.0)] {
            ui.core().set_metrics(Kept(kept));
            ui.flush();
            let width = sent_widths(&ui).iter().sum::<f32>();
            assert_eq!(width, room, "{whose}: {kept} kept");
        }
    }
}

/// A window of 480 points filled by a table of two columns.
fn a_client_table() -> Vec<crate::tree::Op> {
    use crate::tree::composite::{CompositeKind, Value};
    use crate::tree::{NodeId, NodeKind, Op, WindowOptions};
    let id = NodeId(1);
    let column = |key: &str| {
        let text = |t: &str| Value::Text(t.into());
        Value::Record(vec![("key".into(), text(key)), ("title".into(), text(key))])
    };
    vec![
        Op::CreateNode {
            id,
            kind: NodeKind::Composite(CompositeKind::named("Table")),
        },
        Op::SetCompositeProp {
            id,
            name: "columns".into(),
            value: Value::List(vec![column("a"), column("b")]),
        },
        Op::OpenWindow {
            window: crate::protocol::WindowId(1),
            options: WindowOptions::new("t").size(480.0, 400.0),
            root: id,
        },
    ]
}

/// The padding a platform's own table style puts round its rows is not the
/// columns' to share, nor is a scroll bar beside them.
#[test]
fn flexible_columns_leave_the_platforms_padding() {
    use crate::metrics::{ControlMetrics, DefaultMetrics, PlatformMetrics, ScrollMetrics};
    use crate::protocol::{
        Appearance, ControlSize, Rgba, SystemColor, TableLook, TableStyle, TextStyle,
    };
    struct Padded;
    impl PlatformMetrics for Padded {
        fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
            DefaultMetrics.control_metrics(kind, size)
        }
        fn body_font(&self) -> TextStyle {
            DefaultMetrics.body_font()
        }
        fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
            DefaultMetrics.system_color(color, appearance)
        }
        fn platform(&self) -> crate::theme::Platform {
            crate::theme::Platform::MacOS
        }
        fn scroll_metrics(&self) -> ScrollMetrics {
            ScrollMetrics::new(15.0, false)
        }
        fn table_inset(&self, _: TableStyle, look: Option<&TableLook>) -> f32 {
            let padding = if look.is_some() { 0.0 } else { 32.0 };
            padding + self.scroll_metrics().reserved()
        }
    }
    let room = |theme: Theme| {
        let layout = signal(TableLayout::default());
        let window = Window::new("t", move || three_columns(layout)).size(480.0, 400.0);
        let ui = HeadlessUi::with_metrics(App::new().window(window).theme(theme), Padded);
        sent_widths(&ui).iter().sum::<f32>()
    };
    assert_eq!(room(macos()), 480.0 - 32.0 - 15.0, "AppKit's own style");
    let kit = crate::theme::DesignKit::aluminium().build();
    assert_eq!(room(kit), 480.0 - 15.0, "drawn");
}
