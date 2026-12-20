//! The wave 6 scenario steps and logical-row operations (`WAVE6.md` §2.6,
//! §3.9) on the headless reference: a table a small stand-in rows core
//! owns, a cell grid, and the composed `List`, which the same logical-row
//! steps drive.

use aluminium_core::components::{List, ListRow};
use aluminium_core::protocol::*;
use aluminium_core::runtime::WidgetOwner;
use aluminium_core::{signal, App, Column, Window};
use aluminium_testkit::logical_rows::RowState;
use aluminium_testkit::scenario::{run, Locator, Scenario, Step};
use aluminium_testkit::HeadlessTarget;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

const WINDOW: WindowId = WindowId(1);

/// The least a rows core does: put the visible rows and an overscan of 2,
/// release the rest, and take the native selection as it comes.
struct StandIn {
    table: WidgetId,
    titles: Vec<String>,
    held: BTreeSet<u32>,
}

impl StandIn {
    fn row(&self, index: u32) -> TableRow {
        TableRow::new(
            RowId(index as u64 + 1),
            index,
            24.0,
            vec![TableCell::text(self.titles[index as usize].clone())],
        )
    }
}

struct Owner(Rc<RefCell<StandIn>>);

impl WidgetOwner for Owner {
    fn event(&self, event: Event) -> Vec<Mutation> {
        let mut m = self.0.borrow_mut();
        match event {
            Event::RowsVisible { rows, .. } => {
                let count = m.titles.len() as u32;
                let first = rows.first.saturating_sub(2);
                let end = (rows.first + rows.count + 2).min(count);
                let put: Vec<TableRow> = (first..end)
                    .filter(|i| !m.held.contains(i))
                    .map(|i| m.row(i))
                    .collect();
                let gone: Vec<u32> = m
                    .held
                    .iter()
                    .copied()
                    .filter(|i| *i < first || *i >= end)
                    .collect();
                m.held = (first..end).collect();
                let mut out = Vec::new();
                if !put.is_empty() {
                    out.push(Mutation::PutRows {
                        id: m.table,
                        rows: put,
                    });
                }
                if !gone.is_empty() {
                    out.push(Mutation::ReleaseRows {
                        id: m.table,
                        rows: gone.into_iter().map(|i| RowId(i as u64 + 1)).collect(),
                    });
                }
                out
            }
            Event::RowWanted { index, .. } if !m.held.contains(&index) => {
                m.held.insert(index);
                vec![Mutation::PutRows {
                    id: m.table,
                    rows: vec![m.row(index)],
                }]
            }
            _ => Vec::new(),
        }
    }
}

/// A headless target with a 1,000-row table titled `row N`, 240pt tall,
/// mounted as its rows core would.
fn table_target() -> (HeadlessTarget, WidgetId) {
    let mut target = HeadlessTarget::new(
        App::new().window(Window::new("t", || Column::new().into()).size(400.0, 400.0)),
    );
    let table = target.ui.core().reserve_widget_id();
    let core = Rc::new(RefCell::new(StandIn {
        table,
        titles: (0..1000).map(|i| format!("row {i}")).collect(),
        held: BTreeSet::new(),
    }));
    target
        .ui
        .core()
        .set_widget_owner(table, Some(Rc::new(Owner(core))));
    let mut model = TableModel::new(vec![TableColumnSpec::new(ColumnId(1), "Name", 200.0)], 24.0);
    model.selection = TableSelection::Multiple;
    target.ui.apply_mutations(vec![
        Mutation::Create {
            id: table,
            kind: WidgetKind::Table,
            parent: NativeParent::Window(WINDOW),
            props: vec![Prop::TableModel(Box::new(model))],
            before: None,
        },
        Mutation::EditRows {
            id: table,
            revision: 1,
            edit: RowEdit::Reset {
                count: 1000,
                held: Vec::new(),
            },
            anchor: AnchorRule::Start,
        },
        Mutation::SetFrame {
            id: table,
            frame: Rect::new(0.0, 0.0, 300.0, 240.0),
        },
    ]);
    (target, table)
}

fn titles(range: std::ops::Range<u32>) -> Vec<Option<String>> {
    range.map(|i| Some(format!("row {i}"))).collect()
}

fn ok(scenario: Scenario, target: &mut HeadlessTarget) {
    if let Err(e) = run(&scenario, target) {
        panic!("{e}");
    }
}

#[test]
fn table_steps_read_rows_frames_and_the_selection_and_scroll() {
    let (mut target, table) = table_target();
    let at = Locator::Id(table);
    let held: Vec<(u32, String)> = (0..12).map(|i| (i, format!("row {i}"))).collect();
    let mut s = Scenario::new("table-steps", App::new);
    s.steps = vec![
        Step::ExpectNoPlaceholder { target: at.clone() },
        Step::ExpectTableRows {
            target: at.clone(),
            rows: held,
        },
        Step::ScrollTable {
            target: at.clone(),
            top: 500,
        },
        Step::ExpectLastFrame {
            target: at.clone(),
            rows: titles(500..510),
        },
        Step::ClickRow {
            list: at.clone(),
            key: "row 502".into(),
            modifiers: Modifiers::NONE,
        },
        Step::ClickRow {
            list: at.clone(),
            key: "row 505".into(),
            modifiers: Modifiers::SHIFT,
        },
        Step::ExpectTableSelection {
            target: at.clone(),
            ranges: vec![(502, 4)],
            lead: Some(505),
        },
        Step::ClickRow {
            list: at.clone(),
            key: "row 503".into(),
            modifiers: Modifiers::PRIMARY,
        },
        Step::ExpectTableSelection {
            target: at.clone(),
            ranges: vec![(502, 1), (504, 2)],
            lead: Some(503),
        },
        Step::ExpectRowState {
            list: at.clone(),
            key: "row 504".into(),
            state: RowState::SELECTED,
        },
        Step::ExpectRowState {
            list: at.clone(),
            key: "row 503".into(),
            state: RowState::UNSELECTED,
        },
        Step::ExpectRowsInView {
            list: at.clone(),
            keys: (500..510).map(|i| format!("row {i}")).collect(),
        },
    ];
    ok(s, &mut target);
    let frames = aluminium_testkit::scenario::ScenarioTarget::frame_times(&mut target).unwrap();
    assert!(!frames.is_empty());
}

#[test]
fn a_table_step_fails_on_a_wrong_expectation_and_names_what_it_found() {
    let (mut target, table) = table_target();
    let mut s = Scenario::new("table-wrong", App::new);
    s.steps = vec![Step::ExpectLastFrame {
        target: Locator::Id(table),
        rows: titles(1..11),
    }];
    let e = run(&s, &mut target).unwrap_err().to_string();
    assert!(e.contains("found [Some(\"row 0\")"), "{e}");
    // A row the table does not hold cannot be clicked by key.
    let mut s = Scenario::new("table-far", App::new);
    s.steps = vec![Step::ClickRow {
        list: Locator::Id(table),
        key: "row 900".into(),
        modifiers: Modifiers::NONE,
    }];
    let e = run(&s, &mut target).unwrap_err().to_string();
    assert!(e.contains("holds no row \"row 900\""), "{e}");
}

#[test]
fn a_placeholder_frame_fails_expect_no_placeholder() {
    let (mut target, table) = table_target();
    target.ui.take_presented(table);
    // The table grows by 1,000 rows the core never puts: a jump far down
    // shows placeholders.
    target.ui.apply_mutations(vec![Mutation::EditRows {
        id: table,
        revision: 2,
        edit: RowEdit::Splice {
            at: 1000,
            removed: 0,
            inserted: 1000,
        },
        anchor: AnchorRule::KeepTop,
    }]);
    target.ui.scroll_table_to(table, 1500);
    let mut s = Scenario::new("placeholder", App::new);
    s.steps = vec![Step::ExpectNoPlaceholder {
        target: Locator::Id(table),
    }];
    let e = run(&s, &mut target).unwrap_err().to_string();
    assert!(e.contains("showed a placeholder"), "{e}");
}

#[test]
fn the_same_logical_row_steps_drive_the_composed_list() {
    let app = || {
        App::new().window(
            Window::new("List", || {
                let selected = signal(Vec::<&'static str>::new());
                Column::new()
                    .child(
                        List::new(
                            || vec!["Alpha", "Beta", "Gamma", "Delta"],
                            |k| *k,
                            |k| ListRow::new(*k).disabled(*k == "Delta"),
                        )
                        .label("Greek")
                        .multi_selection(selected),
                    )
                    .into()
            })
            .size(300.0, 400.0),
        )
    };
    let mut target = HeadlessTarget::new(app());
    let list = Locator::Label("Greek".into());
    let mut s = Scenario::new("list-logical", app);
    s.steps = vec![
        Step::ExpectRowsInView {
            list: list.clone(),
            keys: ["Alpha", "Beta", "Gamma", "Delta"]
                .map(String::from)
                .to_vec(),
        },
        Step::ClickRow {
            list: list.clone(),
            key: "Alpha".into(),
            modifiers: Modifiers::NONE,
        },
        Step::ExpectRowState {
            list: list.clone(),
            key: "Alpha".into(),
            state: RowState::SELECTED,
        },
        Step::ClickRow {
            list: list.clone(),
            key: "Gamma".into(),
            modifiers: Modifiers::SHIFT,
        },
        Step::ExpectRowState {
            list: list.clone(),
            key: "Beta".into(),
            state: RowState::SELECTED,
        },
        Step::ClickRow {
            list: list.clone(),
            key: "Beta".into(),
            modifiers: Modifiers::PRIMARY,
        },
        Step::ExpectRowState {
            list: list.clone(),
            key: "Beta".into(),
            state: RowState::UNSELECTED,
        },
        Step::ExpectRowState {
            list: list.clone(),
            key: "Gamma".into(),
            state: RowState::SELECTED,
        },
        Step::ExpectRowState {
            list: list.clone(),
            key: "Delta".into(),
            state: RowState::DISABLED,
        },
    ];
    ok(s, &mut target);
}

#[test]
fn rows_in_view_of_a_long_composed_list_are_the_rows_that_meet_its_frame() {
    let app = App::new().window(
        Window::new("Long", || {
            Column::new()
                .child(
                    List::new(
                        || (0..40).collect::<Vec<u32>>(),
                        |k| *k,
                        |k| ListRow::new(format!("Item {k}")),
                    )
                    .label("Items"),
                )
                .into()
        })
        .size(300.0, 200.0),
    );
    let target = HeadlessTarget::new(app);
    let tree = aluminium_testkit::scenario::ScenarioTarget::tree(&target);
    let list = Locator::Label("Items".into()).resolve(&tree).unwrap();
    let keys = aluminium_testkit::logical_rows::rows_in_view(&target, list).unwrap();
    assert!(keys.len() > 3 && keys.len() < 40, "{keys:?}");
    let want: Vec<String> = (0..keys.len()).map(|i| format!("Item {i}")).collect();
    assert_eq!(keys, want);
}
