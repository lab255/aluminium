//! The wave 6 scenario steps and logical-row operations (`WAVE6.md` §2.6,
//! §3.9) on the headless reference: a table a small stand-in rows core
//! owns, a cell grid, and the composed `List`, which the same logical-row
//! steps drive.

use aluminium_core::components::{List, ListRow};
use aluminium_core::protocol::*;
use aluminium_core::runtime::{OwnerReply, WidgetOwner};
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
    /// The index of a row that is disabled.
    disabled: Option<u32>,
    /// The rows activated, by index.
    activated: Vec<u32>,
    /// The same, by id.
    activated_ids: Vec<Option<RowId>>,
    held: BTreeSet<u32>,
    /// What a handler does to the rows when the event comes, once.
    handler: Option<(Moment, Vec<Mutation>)>,
}

/// The events a click dispatches before it activates.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Moment {
    Focused,
    Selected,
}

impl StandIn {
    fn row(&self, index: u32) -> TableRow {
        let mut row = TableRow::new(
            RowId(index as u64 + 1),
            index,
            24.0,
            vec![TableCell::text(self.titles[index as usize].clone())],
        );
        row.identifier = format!("key {index}");
        row.enabled = self.disabled != Some(index);
        row
    }
}

struct Owner(Rc<RefCell<StandIn>>);

impl WidgetOwner for Owner {
    fn event(&self, event: Event) -> OwnerReply {
        self.reply(event).into()
    }
}

impl Owner {
    fn reply(&self, event: Event) -> Vec<Mutation> {
        let mut m = self.0.borrow_mut();
        let moment = match event {
            Event::FocusChanged { focused: true, .. } => Some(Moment::Focused),
            Event::RowSelectionChanged { .. } => Some(Moment::Selected),
            _ => None,
        };
        if let Some((_, edits)) = m.handler.take_if(|(at, _)| Some(*at) == moment) {
            return edits;
        }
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
            Event::RowsActivated {
                targets: ActivationTargets::Row(row),
                ..
            } => {
                m.activated.push(row.index);
                m.activated_ids.push(row.id);
                Vec::new()
            }
            _ => Vec::new(),
        }
    }
}

/// A headless target with a 1,000-row table titled `row N` with the keys
/// `key N`, 240pt tall, mounted as its rows core would.
fn table_target() -> (HeadlessTarget, WidgetId) {
    table_target_of((0..1000).map(|i| format!("row {i}")).collect(), None)
}

fn table_target_of(titles: Vec<String>, disabled: Option<u32>) -> (HeadlessTarget, WidgetId) {
    let (target, table, _) = mounted(titles, disabled, RowActivation::DoubleClick);
    (target, table)
}

fn mounted(
    titles: Vec<String>,
    disabled: Option<u32>,
    activation: RowActivation,
) -> (HeadlessTarget, WidgetId, Rc<RefCell<StandIn>>) {
    let count = titles.len() as u32;
    let mut target = HeadlessTarget::new(
        App::new().window(Window::new("t", || Column::new().into()).size(400.0, 400.0)),
    );
    let table = target
        .ui
        .core()
        .reserve_widget_id(NativeParent::Window(WINDOW));
    let core = Rc::new(RefCell::new(StandIn {
        table,
        titles,
        disabled,
        activated: Vec::new(),
        activated_ids: Vec::new(),
        held: BTreeSet::new(),
        handler: None,
    }));
    target
        .ui
        .core()
        .set_widget_owner(table, Some(Rc::new(Owner(core.clone()))));
    let mut model = TableModel::new(vec![TableColumnSpec::new(ColumnId(1), "Name", 200.0)], 24.0);
    model.selection = TableSelection::Multiple;
    model.activation = activation;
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
                count,
                held: Vec::new(),
            },
            anchor: AnchorRule::Start,
        },
        Mutation::SetFrame {
            id: table,
            frame: Rect::new(0.0, 0.0, 300.0, 240.0),
        },
    ]);
    (target, table, core)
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
            key: "key 502".into(),
            modifiers: Modifiers::NONE,
        },
        Step::ClickRow {
            list: at.clone(),
            key: "key 505".into(),
            modifiers: Modifiers::SHIFT,
        },
        Step::ExpectTableSelection {
            target: at.clone(),
            ranges: vec![(502, 4)],
            lead: Some(505),
        },
        Step::ClickRow {
            list: at.clone(),
            key: "key 503".into(),
            modifiers: Modifiers::PRIMARY,
        },
        Step::ExpectTableSelection {
            target: at.clone(),
            ranges: vec![(502, 1), (504, 2)],
            lead: Some(503),
        },
        Step::ExpectRowState {
            list: at.clone(),
            key: "key 504".into(),
            state: RowState::SELECTED,
        },
        Step::ExpectRowState {
            list: at.clone(),
            key: "key 503".into(),
            state: RowState::UNSELECTED,
        },
        Step::ExpectRowsInView {
            list: at.clone(),
            keys: (500..510).map(|i| format!("key {i}")).collect(),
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
        key: "key 900".into(),
        modifiers: Modifiers::NONE,
    }];
    let e = run(&s, &mut target).unwrap_err().to_string();
    assert!(e.contains("holds no row \"key 900\""), "{e}");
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
                            |k| ListRow::new(*k).test_id(*k).disabled(*k == "Delta"),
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
                        |k| ListRow::new(format!("Item {k}")).test_id(format!("Item {k}")),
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

/// Two rows with the same title, one with a comma in its title and one
/// disabled: the key names each, on both lists.
#[test]
fn a_row_is_named_by_its_key_whatever_its_title() {
    let titles = ["Same", "Same", "Paris, Texas", "Off"];
    let steps = |list: Locator| {
        let state = |key: &str, state| Step::ExpectRowState {
            list: list.clone(),
            key: key.into(),
            state,
        };
        vec![
            Step::ExpectRowsInView {
                list: list.clone(),
                keys: (0..4).map(|i| format!("key {i}")).collect(),
            },
            Step::ClickRow {
                list: list.clone(),
                key: "key 1".into(),
                modifiers: Modifiers::NONE,
            },
            state("key 0", RowState::UNSELECTED),
            state("key 1", RowState::SELECTED),
            Step::ClickRow {
                list: list.clone(),
                key: "key 2".into(),
                modifiers: Modifiers::NONE,
            },
            state("key 1", RowState::UNSELECTED),
            state("key 2", RowState::SELECTED),
            state("key 3", RowState::DISABLED),
        ]
    };

    let (mut target, table) = table_target_of(titles.map(String::from).to_vec(), Some(3));
    let mut s = Scenario::new("table-keys", App::new);
    s.steps = steps(Locator::Id(table));
    ok(s, &mut target);

    let app = App::new().window(
        Window::new("List", move || {
            Column::new()
                .child(
                    List::new(
                        || vec![0usize, 1, 2, 3],
                        |k| *k,
                        move |k| {
                            ListRow::new(titles[*k])
                                .test_id(format!("key {k}"))
                                .disabled(*k == 3)
                        },
                    )
                    .label("Titles")
                    .multi_selection(signal(Vec::<usize>::new())),
                )
                .into()
        })
        .size(300.0, 400.0),
    );
    let mut target = HeadlessTarget::new(app);
    let mut s = Scenario::new("list-keys", App::new);
    s.steps = steps(Locator::Label("Titles".into()));
    ok(s, &mut target);
}

/// Headless frame times are for sequencing: none is a measurement, so no
/// §1.3 number can come from them.
#[test]
fn headless_frame_times_are_never_measurements() {
    use aluminium_testkit::scenario::ScenarioTarget;
    let (mut target, table) = table_target();
    target.scroll_table(table, 300).unwrap();
    target.scroll_table(table, 600).unwrap();
    let frames = target.frame_times().unwrap();
    assert!(frames.len() >= 3, "{frames:?}");
    assert!(frames.windows(2).all(|p| p[0].presented < p[1].presented));
    assert!(frames.iter().all(|f| f.measured().is_none()), "{frames:?}");
}

/// Astra round 2: `ClickRow` clicks as the user does, so it activates the
/// row where one click does.
#[test]
fn a_logical_row_click_activates_where_a_single_click_does() {
    for (activation, activated) in [
        (RowActivation::SingleClick, vec![3]),
        (RowActivation::DoubleClick, Vec::new()),
    ] {
        let titles = (0..10).map(|i| format!("row {i}")).collect();
        let (mut target, table, core) = mounted(titles, None, activation);
        let click = |key: &str, modifiers| Step::ClickRow {
            list: Locator::Id(table),
            key: key.into(),
            modifiers,
        };
        let mut s = Scenario::new("single-click", App::new);
        s.steps = vec![
            click("key 3", Modifiers::NONE),
            click("key 5", Modifiers::SHIFT),
            Step::ExpectTableSelection {
                target: Locator::Id(table),
                ranges: vec![(3, 3)],
                lead: Some(5),
            },
        ];
        ok(s, &mut target);
        assert_eq!(core.borrow().activated, activated, "{activation:?}");
    }
}

/// Astra round 4: a handler of the click's focus or of its selection edits
/// the rows. The click is of the row it named: it follows that row, and
/// ends with it.
#[test]
fn a_logical_row_click_is_of_the_row_it_named_whatever_the_handlers_do() {
    const NEW: RowId = RowId(100);
    let splice = |inserted| RowEdit::Splice {
        at: 9,
        removed: 1,
        inserted,
    };
    let moved = RowEdit::Move {
        from: 9,
        count: 1,
        to: 2,
    };
    for moment in [Moment::Focused, Moment::Selected] {
        for (edit, now) in [
            (splice(0), None),
            (splice(1), None),
            (moved.clone(), Some(2)),
        ] {
            let what = format!("{moment:?}, {edit:?}");
            let titles = (0..10).map(|i| format!("row {i}")).collect();
            let (mut target, table, core) = mounted(titles, None, RowActivation::SingleClick);
            let mut edits = vec![Mutation::EditRows {
                id: table,
                revision: 2,
                edit: edit.clone(),
                anchor: AnchorRule::KeepTop,
            }];
            if edit == splice(1) {
                let cells = vec![TableCell::text("Replacement")];
                edits.push(Mutation::PutRows {
                    id: table,
                    rows: vec![TableRow::new(NEW, 9, 24.0, cells)],
                });
            }
            core.borrow_mut().handler = Some((moment, edits));
            let mut s = Scenario::new("click-of-a-row-edited", App::new);
            s.steps = vec![
                Step::ClickRow {
                    list: Locator::Id(table),
                    key: "key 9".into(),
                    modifiers: Modifiers::NONE,
                },
                Step::ExpectTableSelection {
                    target: Locator::Id(table),
                    ranges: now.map(|i| (i, 1)).into_iter().collect(),
                    lead: now,
                },
            ];
            ok(s, &mut target);
            assert!(core.borrow().handler.is_none(), "{what}: it ran");
            assert_eq!(target.ui.table(table).revision, 2, "{what}");
            let activated: Vec<_> = now.map(|_| Some(RowId(10))).into_iter().collect();
            assert_eq!(core.borrow().activated_ids, activated, "{what}");
        }
    }
}

#[test]
fn a_logical_click_of_a_row_that_is_not_there_fails() {
    let (mut target, table) = table_target();
    let mut s = Scenario::new("no-such-row", App::new);
    s.steps = vec![Step::ClickRow {
        list: Locator::Id(table),
        key: "key 1000".into(),
        modifiers: Modifiers::NONE,
    }];
    let e = run(&s, &mut target).unwrap_err().to_string();
    assert!(e.contains("holds no row \"key 1000\""), "{e}");
}
