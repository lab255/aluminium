//! The rows of the `List` and `Table` composites, as an ops client edits
//! them (`WAVE6.md` §8.3).

use super::*;

pub(super) fn record(fields: &[(&str, Value)]) -> Value {
    Value::Record(
        fields
            .iter()
            .map(|(name, value)| (name.to_string(), value.clone()))
            .collect(),
    )
}

/// The record of a row showing `title`, which is its key too.
fn row(kind: &str, title: &str) -> Value {
    let shown = match kind {
        "Table" => ("cells", Value::List(vec![text(title)])),
        _ => ("title", text(title)),
    };
    record(&[("key", text(title)), shown])
}

fn items(kind: &str, titles: &[&str]) -> Op {
    let rows = titles.iter().map(|t| row(kind, t)).collect();
    prop(1, "items", Value::List(rows))
}

/// One edit through the `rows` stream.
fn edit(fields: &[(&str, Value)]) -> Op {
    prop(1, "rows", Value::List(vec![record(fields)]))
}

fn splice(kind: &str, at: i64, remove: i64, insert: &[&str]) -> Op {
    let insert = insert.iter().map(|t| row(kind, t)).collect();
    edit(&[
        ("at", Value::Int(at)),
        ("remove", Value::Int(remove)),
        ("insert", Value::List(insert)),
    ])
}

/// A client whose window is one `kind` showing `titles`.
fn rows_of(kind: &str, build_rows: &str, titles: &[&str]) -> HeadlessUi {
    let mut ops = vec![create(1, kind), prop(1, "buildRows", text(build_rows))];
    if kind == "Table" {
        let column = record(&[("key", text("name")), ("title", text("Name"))]);
        ops.push(prop(1, "columns", Value::List(vec![column])));
    }
    ops.extend([items(kind, titles), open(1)]);
    client(&ops)
}

pub(super) fn apply(ui: &mut HeadlessUi, ops: &[Op]) {
    ui.core().apply_ops(ops).unwrap();
    ui.flush();
}

/// Which of `titles` are on screen: labels in a composed list, texts in
/// the cells of a native one.
pub(super) fn on_screen(ui: &HeadlessUi, titles: &[&str]) -> String {
    let table = ui.widgets.iter().find(|(_, w)| w.kind == WidgetKind::Table);
    let in_table = |title: &str| {
        table.is_some_and(|(id, _)| {
            let mut rows = ui.table(*id).rows();
            rows.any(|row| row.cells.iter().any(|c| c.text == title))
        })
    };
    let found = titles.iter().filter(|t| ui.has_text(t) || in_table(t));
    found.copied().collect::<Vec<_>>().join(" ")
}

const ROWS: [&str; 4] = ["ada", "bea", "cyd", "dan"];

fn each(mut check: impl FnMut(&str, &str)) {
    for kind in ["List", "Table"] {
        for build_rows in ["All", "Visible"] {
            check(kind, build_rows);
        }
    }
}

#[test]
fn an_edited_row_stays_edited_when_another_prop_changes() {
    each(|kind, build_rows| {
        let at = format!("{kind}, {build_rows}");
        let mut ui = rows_of(kind, build_rows, &["ada", "bea"]);
        apply(&mut ui, &[splice(kind, 0, 1, &["cyd", "dan"])]);
        assert_eq!(on_screen(&ui, &ROWS), "bea cyd dan", "{at}: edited");
        apply(&mut ui, &[prop(1, "label", text("People"))]);
        assert_eq!(on_screen(&ui, &ROWS), "bea cyd dan", "{at}: re-rendered");
        // And the next edit counts from the rows as they are.
        apply(&mut ui, &[splice(kind, 1, 2, &[])]);
        assert_eq!(on_screen(&ui, &ROWS), "cyd", "{at}: edited again");
    });
}

#[test]
fn new_items_replace_every_row_the_same_ones_too() {
    each(|kind, build_rows| {
        let at = format!("{kind}, {build_rows}");
        let mut ui = rows_of(kind, build_rows, &["ada", "bea"]);
        apply(&mut ui, &[splice(kind, 0, 1, &["cyd"])]);
        // The value `items` had already: the rows have changed since.
        apply(&mut ui, &[items(kind, &["ada", "bea"])]);
        assert_eq!(on_screen(&ui, &ROWS), "ada bea", "{at}: written again");
        // An edit before the new items in the batch was of the old rows,
        // and one after is of the new.
        apply(
            &mut ui,
            &[
                splice(kind, 0, 1, &[]),
                items(kind, &["cyd", "dan"]),
                splice(kind, 0, 1, &["bea"]),
            ],
        );
        assert_eq!(on_screen(&ui, &ROWS), "bea dan", "{at}: one batch");
    });
}

#[test]
fn a_lists_line_count_reaches_its_edited_rows() {
    let mut ui = rows_of("List", "All", &["ada"]);
    apply(&mut ui, &[splice("List", 1, 0, &["bea"])]);
    apply(&mut ui, &[prop(1, "titleLines", Value::Int(3))]);
    for title in ["ada", "bea"] {
        let label = ui.widget(ui.find_by_text(title).unwrap());
        assert_eq!(label.line_limit, 3, "{title}");
    }
}

// ---------------------------------------------------------------------------
// Hosted views, sorting, menus

use crate::protocol::{
    AlertButton, AlertOptions, CellKey, ColumnId, Event, SortDirection, WidgetId,
};
use crate::tree::{
    CallbackId, CommandGroupSpec, CommandSpec, MenuEntrySpec, OpError as Error, RowMenuChoice,
    StandardCommandsSpec,
};

/// The ways rows are shown: a kind, its `buildRows`, and whether the
/// backend has tables.
pub(super) const WAYS: [(&str, &str, bool); 4] = [
    ("List", "All", true),
    ("List", "Visible", true),
    ("Table", "Visible", true),
    ("Table", "Visible", false),
];

/// A client of a backend with or without tables (and pickers of its own), whose
/// window is node 1.
pub(super) fn client_on(tables: bool, ops: &[Op]) -> HeadlessUi {
    let capabilities = crate::protocol::Capabilities {
        tables,
        date_picker: tables,
        calendar: tables,
        color_well: tables,
        ..headless_capabilities()
    };
    let mut ui = HeadlessUi::from_core(UiCore::new(App::new()), capabilities);
    ui.flush();
    apply(&mut ui, ops);
    ui
}

fn name_column() -> Op {
    let column = record(&[("key", text("name")), ("title", text("Name"))]);
    prop(1, "columns", Value::List(vec![column]))
}

/// [`name_column`], where a `kind` has columns.
fn name_column_of(kind: &str) -> Op {
    match kind {
        "Table" => name_column(),
        _ => prop(1, "label", text("People")),
    }
}

/// A row whose one view the callback `factory` builds.
pub(super) fn view_row(kind: &str, key: &str, factory: i64) -> Value {
    let view = Value::Int(factory);
    let shown = match kind {
        "Table" => {
            let cell = record(&[("column", Value::Int(0)), ("view", view)]);
            ("cellOptions", Value::List(vec![cell]))
        }
        _ => ("accessory", view),
    };
    let mut row = vec![("key", text(key)), shown];
    if kind == "List" {
        row.push(("title", text(key)));
    }
    record(&row)
}

/// What the client heard since the last call, but for windows.
pub(super) fn heard(ui: &mut HeadlessUi) -> Vec<AppEvent> {
    ui.flush();
    let events = ui.core().take_app_events().into_iter();
    events
        .filter(|e| !matches!(e, AppEvent::Window { .. }))
        .collect()
}

/// The cells asked for, the cells ended and the callbacks retired.
pub(super) fn cells(events: &[AppEvent]) -> (Vec<(CellKey, u64)>, Vec<CellKey>, Vec<u64>) {
    let (mut wanted, mut released, mut retired) = (vec![], vec![], vec![]);
    for event in events {
        match event {
            AppEvent::Node { kind, .. } => match kind {
                NodeEventKind::CellsWanted(cells) => {
                    wanted.extend(cells.iter().map(|c| (c.cell, c.factory.0)))
                }
                NodeEventKind::CellsReleased(cells) => released.extend(cells),
                _ => {}
            },
            AppEvent::CallbacksRetired { callbacks } => {
                retired.extend(callbacks.iter().map(|c| c.0))
            }
            _ => {}
        }
    }
    (wanted, released, retired)
}

/// Build `cell` as the client does: a text input `id` reading `shown`.
fn attach(ui: &mut HeadlessUi, cell: CellKey, id: u64, shown: &str) {
    let ops = [
        Op::CreateNode {
            id: NodeId(id),
            kind: NodeKind::TextInput,
        },
        Op::SetProp {
            id: NodeId(id),
            prop: Prop::Text(shown.into()),
        },
        Op::AttachCell {
            cell,
            content: NodeId(id),
        },
    ];
    apply(ui, &ops);
}

fn listed(rows: Vec<Value>) -> Op {
    prop(1, "items", Value::List(rows))
}

fn views_of((kind, build_rows, tables): (&str, &str, bool)) -> HeadlessUi {
    let mut ops = vec![create(1, kind), prop(1, "buildRows", text(build_rows))];
    if kind == "Table" {
        ops.push(name_column());
    }
    let rows = vec![view_row(kind, "a", 71), view_row(kind, "b", 72)];
    ops.extend([listed(rows), open(1)]);
    client_on(tables, &ops)
}

#[test]
fn a_rows_view_is_asked_for_shown_and_ended_with_its_row() {
    for way in WAYS {
        let mut ui = views_of(way);
        let (wanted, released, retired) = cells(&heard(&mut ui));
        let factories: Vec<u64> = wanted.iter().map(|(_, f)| *f).collect();
        assert_eq!(factories, [71, 72], "{way:?}: each row's, once");
        assert_eq!((released, retired), (vec![], vec![]), "{way:?}");
        for (i, (cell, _)) in wanted.iter().enumerate() {
            attach(&mut ui, *cell, 10 + i as u64, &format!("view {i}"));
        }
        assert!(ui.has_text("view 0") && ui.has_text("view 1"), "{way:?}");
        // The row goes: its cell, its content, its callback.
        apply(&mut ui, &[splice(way.0, 0, 1, &[])]);
        let (more, released, retired) = cells(&heard(&mut ui));
        assert_eq!(more, vec![], "{way:?}: the other is left alone");
        assert_eq!(released, [wanted[0].0], "{way:?}");
        assert_eq!(retired, [71], "{way:?}");
        assert!(!ui.has_text("view 0") && ui.has_text("view 1"), "{way:?}");
        let gone = ui.core().apply_ops(&[Op::RemoveNode { id: NodeId(10) }]);
        assert_eq!(gone, Err(Error::UnknownNode(NodeId(10))), "{way:?}");
        // The list goes: the rest.
        apply(
            &mut ui,
            &[Op::CloseWindow {
                window: WindowId(1),
            }],
        );
        let (_, released, retired) = cells(&heard(&mut ui));
        assert_eq!(
            (released, retired),
            (vec![wanted[1].0], vec![72]),
            "{way:?}"
        );
    }
}

#[test]
fn a_view_that_comes_after_its_row_left_is_disposed() {
    for way in WAYS {
        let mut ui = views_of(way);
        let (wanted, ..) = cells(&heard(&mut ui));
        apply(&mut ui, &[splice(way.0, 0, 1, &[])]);
        let (_, released, retired) = cells(&heard(&mut ui));
        assert_eq!(
            (released, retired),
            (vec![wanted[0].0], vec![71]),
            "{way:?}"
        );
        attach(&mut ui, wanted[0].0, 10, "late");
        assert!(!ui.has_text("late"), "{way:?}");
        let gone = ui.core().apply_ops(&[Op::RemoveNode { id: NodeId(10) }]);
        assert_eq!(gone, Err(Error::UnknownNode(NodeId(10))), "{way:?}");
    }
}

/// A page of the client's goes with a list further down in it, inside a node
/// that is no composite. That detaches the list first: what is in the cells
/// of its native table ends before the table does.
#[test]
fn a_list_whose_page_goes_ends_its_views_first() {
    for build_rows in ["All", "Visible"] {
        // A detail is a view of the core's own in a native row.
        let mut item = view_row("List", "a", 71);
        if let Value::Record(fields) = &mut item {
            fields.push(("detail".into(), text("12")));
        }
        let ops = [
            create(1, "List"),
            prop(1, "buildRows", text(build_rows)),
            listed(vec![item]),
            create(2, "VStack"),
            slot(2, "children", 1),
            column(3),
            insert(3, 2),
            create(4, "Page"),
            slot(4, "children", 3),
            create(5, "VStack"),
            slot(5, "children", 4),
            open(5),
        ];
        let mut ui = client_on(true, &ops);
        let (wanted, ..) = cells(&heard(&mut ui));
        attach(&mut ui, wanted[0].0, 10, "the view");
        assert!(ui.has_text("the view"), "{build_rows}");
        // The headless backend refuses to destroy a widget around another.
        apply(&mut ui, &[Op::RemoveNode { id: NodeId(4) }]);
        let (more, released, _) = cells(&heard(&mut ui));
        assert_eq!(
            (more, released),
            (vec![], vec![wanted[0].0]),
            "{build_rows}"
        );
        assert!(!ui.has_text("the view"), "{build_rows}");
    }
}

#[test]
fn a_replaced_row_has_its_view_built_anew() {
    for way in WAYS {
        let mut ui = views_of(way);
        let (wanted, ..) = cells(&heard(&mut ui));
        attach(&mut ui, wanted[0].0, 10, "old");
        let set = Value::List(vec![view_row(way.0, "a", 73)]);
        apply(&mut ui, &[edit(&[("at", Value::Int(0)), ("set", set)])]);
        let (again, released, retired) = cells(&heard(&mut ui));
        assert_eq!(
            again.iter().map(|c| c.1).collect::<Vec<_>>(),
            [73],
            "{way:?}"
        );
        assert_eq!(
            (released, retired),
            (vec![wanted[0].0], vec![71]),
            "{way:?}"
        );
        assert!(!ui.has_text("old"), "{way:?}");
        attach(&mut ui, again[0].0, 11, "new");
        assert!(ui.has_text("new"), "{way:?}");
    }
}

#[test]
fn an_editor_in_a_row_keeps_its_widget_and_the_focus_through_a_sort() {
    for way in WAYS {
        let mut ui = views_of(way);
        let (wanted, ..) = cells(&heard(&mut ui));
        attach(&mut ui, wanted[0].0, 10, "editor");
        let editor = ui.find_by_text("editor").unwrap();
        ui.focus(editor);
        heard(&mut ui);
        let order = Value::List(vec![Value::Int(1), Value::Int(0)]);
        apply(&mut ui, &[edit(&[("order", order)])]);
        assert_eq!(ui.find_by_text("editor"), Some(editor), "{way:?}");
        assert_eq!(ui.focused(), Some(editor), "{way:?}");
        assert_eq!(cells(&heard(&mut ui)), (vec![], vec![], vec![]), "{way:?}");
    }
}

/// A view that comes later than its row, taller than the row was: the row
/// grows to it, and the next one makes room.
#[test]
fn a_row_is_as_tall_as_the_view_that_came_for_it() {
    for way in WAYS {
        let mut ui = views_of(way);
        let (wanted, ..) = cells(&heard(&mut ui));
        attach(&mut ui, wanted[1].0, 11, "next");
        let y = |ui: &HeadlessUi, text: &str| ui.absolute_frame(ui.find_by_text(text).unwrap()).y;
        let was = y(&ui, "next");
        let style = Style {
            height: Dim::Px(90.0),
            ..Style::default()
        };
        apply(
            &mut ui,
            &[
                Op::CreateNode {
                    id: NodeId(10),
                    kind: NodeKind::TextInput,
                },
                Op::SetProp {
                    id: NodeId(10),
                    prop: Prop::Text("editor".into()),
                },
                Op::SetStyle {
                    id: NodeId(10),
                    style,
                },
                Op::AttachCell {
                    cell: wanted[0].0,
                    content: NodeId(10),
                },
            ],
        );
        let editor = ui.find_by_text("editor").unwrap();
        assert_eq!(ui.widget(editor).frame.height, 90.0, "{way:?}");
        assert!(y(&ui, "next") > was + 45.0, "{way:?}: {was}");
        assert!(y(&ui, "next") >= y(&ui, "editor") + 90.0, "{way:?}");
    }
}

/// Metrics whose text is `size` points: the user's text size.
struct TextSize(f32);

impl crate::metrics::PlatformMetrics for TextSize {
    /// The test backend's, on every host: a text size alone, not another
    /// platform's theme, which builds the rows anew.
    fn platform(&self) -> crate::theme::Platform {
        crate::metrics::DefaultMetrics.platform()
    }
    fn control_metrics(
        &self,
        kind: WidgetKind,
        size: crate::protocol::ControlSize,
    ) -> crate::metrics::ControlMetrics {
        crate::metrics::DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> crate::protocol::TextStyle {
        crate::protocol::TextStyle {
            size: self.0,
            ..crate::protocol::TextStyle::default()
        }
    }
    fn system_color(
        &self,
        color: crate::protocol::SystemColor,
        appearance: crate::protocol::Appearance,
    ) -> crate::protocol::Rgba {
        crate::metrics::DefaultMetrics.system_color(color, appearance)
    }
}

/// Text whose size goes with the window's scale, as hinted text's does.
struct Hinted(Rc<std::cell::Cell<f32>>);

impl crate::protocol::TextMeasurer for Hinted {
    fn measure(
        &self,
        text: &str,
        style: &crate::protocol::TextStyle,
        max_width: Option<f32>,
    ) -> crate::protocol::Size {
        let mut size = crate::protocol::HeuristicMeasurer.measure(text, style, max_width);
        size.height *= self.0.get();
        size
    }
}

#[test]
fn a_row_follows_its_view_at_another_scale() {
    for way in WAYS {
        let mut ui = views_of(way);
        let scale = Rc::new(std::cell::Cell::new(1.0));
        ui.core().set_measurer(Hinted(scale.clone()));
        let (wanted, ..) = cells(&heard(&mut ui));
        for (i, (cell, _)) in wanted.iter().enumerate() {
            let id = 10 + i as u64;
            apply(
                &mut ui,
                &[
                    new_node(id, NodeKind::Label),
                    set(id, Prop::Text(format!("view {i}"))),
                    Op::AttachCell {
                        cell: *cell,
                        content: NodeId(id),
                    },
                ],
            );
        }
        let frame = |ui: &HeadlessUi, i: u32| {
            ui.absolute_frame(ui.find_by_text(&format!("view {i}")).unwrap())
        };
        let was = frame(&ui, 0).height;
        scale.set(5.0);
        ui.set_scale(WindowId(1), 2.0);
        ui.flush();
        let first = frame(&ui, 0);
        assert!(first.height > was * 4.0, "{way:?}: {first:?}");
        assert!(frame(&ui, 1).y >= first.y + first.height, "{way:?}");
    }
}

fn set(id: u64, prop: Prop) -> Op {
    Op::SetProp {
        id: NodeId(id),
        prop,
    }
}

pub(super) fn new_node(id: u64, kind: NodeKind) -> Op {
    Op::CreateNode {
        id: NodeId(id),
        kind,
    }
}

fn put_in(parent: u64, child: u64) -> Op {
    Op::InsertChild {
        parent: NodeId(parent),
        child: NodeId(child),
        before: None,
    }
}

fn high(id: u64, height: f32) -> Op {
    Op::SetStyle {
        id: NodeId(id),
        style: Style {
            height: Dim::Px(height),
            ..Style::default()
        },
    }
}

/// Whatever makes an attached view taller, its row makes room for it, and
/// gives it back when the view is as it was.
#[test]
fn a_row_follows_the_height_of_its_view() {
    type Change = Box<dyn Fn(&mut HeadlessUi)>;
    let ops = |list: Vec<Op>| -> Change { Box::new(move |ui| apply(ui, &list)) };
    let long = "a long text that takes many lines ".repeat(20);
    let label_text = |t: &str| set(12, Prop::Text(t.into()));
    let control = |height: f32| Op::SetTheme {
        target: ThemeTarget::Node(NodeId(14)),
        theme: ThemeSpec::Kit(Box::new(DesignKit::fluent().control_height(height))),
    };
    let causes: Vec<(&str, Change, Change)> = vec![
        (
            "a style",
            ops(vec![high(13, 110.0)]),
            ops(vec![high(13, 10.0)]),
        ),
        (
            "a text",
            ops(vec![label_text(&long)]),
            ops(vec![label_text("short")]),
        ),
        (
            "a child deep inside",
            ops(vec![
                new_node(20, NodeKind::Column),
                high(20, 120.0),
                put_in(11, 20),
            ]),
            ops(vec![Op::RemoveNode { id: NodeId(20) }]),
        ),
        (
            "a theme",
            ops(vec![control(120.0)]),
            ops(vec![control(20.0)]),
        ),
        (
            "the text size",
            Box::new(|ui| {
                ui.core().set_metrics(TextSize(90.0));
                ui.flush();
            }),
            Box::new(|ui| {
                ui.core().set_metrics(TextSize(13.0));
                ui.flush();
            }),
        ),
    ];
    for way in WAYS {
        for (cause, grow, shrink) in &causes {
            let at = format!("{way:?}, {cause}");
            let mut ui = views_of(way);
            ui.core().set_metrics(TextSize(13.0));
            ui.flush();
            let (wanted, ..) = cells(&heard(&mut ui));
            let wrapping = Style {
                width: Dim::Px(100.0),
                ..Style::default()
            };
            apply(
                &mut ui,
                &[
                    new_node(10, NodeKind::Column),
                    new_node(11, NodeKind::Column),
                    new_node(12, NodeKind::Label),
                    label_text("short"),
                    set(12, Prop::Wrap(true)),
                    Op::SetStyle {
                        id: NodeId(12),
                        style: wrapping,
                    },
                    new_node(13, NodeKind::Column),
                    high(13, 10.0),
                    create(14, "Button"),
                    prop(14, "label", text("go")),
                    control(20.0),
                    put_in(11, 12),
                    put_in(11, 13),
                    put_in(11, 14),
                    put_in(10, 11),
                    Op::AttachCell {
                        cell: wanted[0].0,
                        content: NodeId(10),
                    },
                ],
            );
            attach(&mut ui, wanted[1].0, 30, "next");
            // Where the first view ends (its button is its last part, or
            // what was added after it), and where the next row's is.
            let ends = |ui: &HeadlessUi| {
                let go = ui.absolute_frame(ui.find_by_text("go").unwrap());
                let known = Op::SetProp {
                    id: NodeId(20),
                    prop: Prop::Hidden(false),
                };
                let added = ui.core().apply_ops(&[known]).is_ok();
                go.y + go.height + if added { 120.0 } else { 0.0 }
            };
            let next = |ui: &HeadlessUi| {
                let next = ui.find_by_text("next").unwrap();
                ui.absolute_frame(next).y
            };
            let was = next(&ui);
            assert!(was >= ends(&ui), "{at}: {was} at first");
            grow(&mut ui);
            assert!(
                next(&ui) > was + 30.0,
                "{at}: {was}, then {}; ends {}",
                next(&ui),
                ends(&ui)
            );
            assert!(next(&ui) >= ends(&ui), "{at}: it overlaps the next row");
            // Settled: nothing more to say.
            assert_eq!(ui.core().flush(), [], "{at}");
            shrink(&mut ui);
            assert_eq!(next(&ui), was, "{at}: given back");
        }
    }
}

/// The text of a cell that a view draws is still the cell's: typing finds
/// its row, and assistive technology is told it.
#[test]
fn a_cell_with_a_view_keeps_its_text() {
    for tables in [true, false] {
        let mut row_z = view_row("Table", "zebra", 71);
        if let Value::Record(fields) = &mut row_z {
            fields.push(("cells".into(), Value::List(vec![text("zebra")])));
        }
        let ops = [
            create(1, "Table"),
            name_column(),
            prop(1, "selection", text("Single")),
            listed(vec![row("Table", "alpha"), row_z]),
            Op::Listen {
                id: NodeId(1),
                events: EventMask::ALL,
            },
            open(1),
        ];
        let mut ui = client_on(tables, &ops);
        let (wanted, ..) = cells(&heard(&mut ui));
        attach(&mut ui, wanted[0].0, 10, "editor");
        if tables {
            let id = table(&ui);
            let row = ui.table(id).row(1).unwrap().clone();
            assert_eq!(row.cells[0].text, "zebra");
            assert_eq!(row.label, "zebra");
            assert!(row.cells[0].hosted.is_some());
            ui.focus(id);
            ui.deliver(Event::TableTypeSelect {
                id,
                text: "z".into(),
            });
        } else {
            // The view draws the cell: its text is not drawn beside it.
            assert!(!ui.has_text("zebra"));
            let named = ui
                .widgets
                .values()
                .filter(|w| w.a11y_label.as_deref() == Some("zebra"));
            assert_eq!(named.count(), 1);
            let is_list = |w: &(&WidgetId, &crate::headless::FakeWidget)| {
                w.1.a11y_role == Some(crate::protocol::AccessibilityRole::List)
            };
            let list = *ui.widgets.iter().find(is_list).unwrap().0;
            ui.focus(list);
            ui.press_key(WindowId(1), Key::Character('z'), Modifiers::NONE);
        }
        ui.flush();
        let selected = heard(&mut ui).into_iter().find_map(|e| match e {
            AppEvent::Node {
                kind: NodeEventKind::Selected(keys),
                ..
            } => Some(keys),
            _ => None,
        });
        assert_eq!(selected, Some(vec!["zebra".to_string()]), "tables {tables}");
    }
}

/// A factory is the core's to retire from the write that names it, whether
/// the list was ever shown or not: once, when its row is overwritten,
/// spliced out or destroyed with the list.
#[test]
fn a_factory_of_a_list_never_shown_is_retired() {
    let retired = |ui: &mut HeadlessUi| cells(&heard(ui)).2;
    for kind in ["List", "Table"] {
        let rows = |factories: &[i64]| {
            let key = |f: &i64| view_row(kind, &format!("row {f}"), *f);
            Value::List(factories.iter().map(key).collect())
        };
        let mut ui = client(&[create(1, kind), name_column_of(kind)]);
        apply(&mut ui, &[prop(1, "items", rows(&[71, 72]))]);
        assert_eq!(retired(&mut ui), [], "{kind}");
        apply(&mut ui, &[prop(1, "items", rows(&[73, 74, 75]))]);
        assert_eq!(retired(&mut ui), [71, 72], "{kind}: overwritten");
        let at = |n: i64| ("at", Value::Int(n));
        apply(&mut ui, &[edit(&[at(0), ("remove", Value::Int(1))])]);
        assert_eq!(retired(&mut ui), [73], "{kind}: spliced out");
        apply(&mut ui, &[edit(&[at(0), ("set", rows(&[76]))])]);
        assert_eq!(retired(&mut ui), [74], "{kind}: replaced");
        // One that is refused names it for nothing: it stays the client's.
        let refused = edit(&[at(9), ("insert", rows(&[77]))]);
        assert!(ui.core().apply_ops(&[refused]).is_err(), "{kind}");
        assert_eq!(retired(&mut ui), [], "{kind}: refused");
        // Written and overwritten in one batch.
        let twice = [
            edit(&[at(2), ("insert", rows(&[78]))]),
            prop(1, "items", rows(&[79, 80])),
        ];
        apply(&mut ui, &twice);
        let mut gone = retired(&mut ui);
        gone.sort();
        assert_eq!(gone, [75, 76, 78], "{kind}");
        // Shown now, it asks for what is left.
        apply(&mut ui, &[open(1)]);
        let (wanted, _, gone) = cells(&heard(&mut ui));
        let factories: Vec<u64> = wanted.iter().map(|(_, f)| *f).collect();
        assert_eq!((factories, gone), (vec![79, 80], vec![]), "{kind}");
        // One destroyed without ever being shown.
        apply(
            &mut ui,
            &[
                create(2, kind),
                prop(2, "items", rows(&[90, 91])),
                Op::RemoveNode { id: NodeId(2) },
            ],
        );
        assert_eq!(retired(&mut ui), [90, 91], "{kind}: destroyed");
    }
}

/// The same for a list that was shown and is not now, and for a batch that
/// writes the rows of a shown one twice.
#[test]
fn a_factory_is_retired_while_its_list_is_off_screen() {
    for way in WAYS {
        let mut ops = vec![
            create(5, "Inset"),
            create(1, way.0),
            prop(1, "buildRows", text(way.1)),
        ];
        if way.0 == "Table" {
            ops.push(name_column());
        }
        let rows = |f: i64| listed(vec![view_row(way.0, "a", f)]);
        ops.extend([rows(71), slot(5, "content", 1), open(5)]);
        let mut ui = client_on(way.2, &ops);
        heard(&mut ui);
        apply(&mut ui, &[rows(72), rows(73)]);
        let mut gone = cells(&heard(&mut ui)).2;
        gone.sort();
        assert_eq!(gone, [71, 72], "{way:?}: shown");
        apply(
            &mut ui,
            &[
                new_node(6, NodeKind::Label),
                // An inset shows its first child.
                Op::InsertSlotChild {
                    parent: NodeId(5),
                    slot: "content".into(),
                    child: NodeId(6),
                    before: Some(NodeId(1)),
                },
            ],
        );
        heard(&mut ui);
        apply(&mut ui, &[rows(74)]);
        assert_eq!(cells(&heard(&mut ui)).2, [73], "{way:?}: off screen");
    }
}

/// Without the focus a row's view may be a new widget after a sort, as in
/// Rust; it shows what the client attached.
#[test]
fn a_rows_view_is_shown_after_a_sort() {
    for way in WAYS {
        let mut ui = views_of(way);
        let (wanted, ..) = cells(&heard(&mut ui));
        attach(&mut ui, wanted[0].0, 10, "editor");
        attach(&mut ui, wanted[1].0, 11, "other");
        for _ in 0..2 {
            let order = Value::List(vec![Value::Int(1), Value::Int(0)]);
            apply(&mut ui, &[edit(&[("order", order)])]);
            for text in ["editor", "other"] {
                assert!(ui.find_by_text(text).is_some(), "{way:?}: {text}");
            }
        }
        assert_eq!(cells(&heard(&mut ui)), (vec![], vec![], vec![]), "{way:?}");
    }
}

/// The one native table.
fn table(ui: &HeadlessUi) -> WidgetId {
    ui.only(WidgetKind::Table)
}

fn rows_events(ops: &mut Vec<Op>) {
    ops.push(Op::Listen {
        id: NodeId(1),
        events: EventMask::ROWS,
    });
}

#[test]
fn a_client_that_sorts_is_asked_and_the_table_leaves_the_rows_alone() {
    for (mode, after) in [("App", ["bea", "ada"]), ("Builtin", ["ada", "bea"])] {
        let mut ops = vec![
            create(1, "Table"),
            name_column(),
            prop(1, "sortMode", text(mode)),
            items("Table", &["bea", "ada"]),
        ];
        rows_events(&mut ops);
        ops.push(open(1));
        let mut ui = client(&ops);
        let id = table(&ui);
        let column = ui.table(id).model.as_ref().unwrap().columns[0].id;
        for direction in [SortDirection::Ascending, SortDirection::Descending] {
            ui.click_table_header(id, column);
            let asked = AppEvent::Node {
                id: NodeId(1),
                seq: 0,
                subject: 0,
                kind: NodeEventKind::SortRequested {
                    column: "name".into(),
                    direction,
                },
            };
            assert_eq!(heard(&mut ui), [asked], "{mode}");
            let shown = |i| ui.table(id).row(i).unwrap().cells[0].text.clone();
            let mut want = after;
            if mode == "Builtin" && direction == SortDirection::Descending {
                want.reverse();
            }
            assert_eq!([shown(0), shown(1)], want, "{mode}, {direction:?}");
            assert!(
                ui.table(id).model.as_ref().unwrap().sort.is_some(),
                "{mode}: marked"
            );
        }
    }
}

#[test]
fn the_users_columns_are_reported_and_can_be_given_back() {
    let columns = ["name", "size"].map(|key| record(&[("key", text(key)), ("title", text(key))]));
    let mut ops = vec![
        create(1, "Table"),
        prop(1, "columns", Value::List(columns.to_vec())),
        prop(1, "reorderableColumns", Value::Bool(true)),
        items("Table", &["ada"]),
    ];
    rows_events(&mut ops);
    ops.push(open(1));
    let mut ui = client(&ops);
    let id = table(&ui);
    let shown = |ui: &HeadlessUi| -> Vec<(String, f32)> {
        let columns = &ui.table(id).model.as_ref().unwrap().columns;
        columns.iter().map(|c| (c.title.clone(), c.width)).collect()
    };
    // The other column takes the width the user's leaves.
    let width: f32 = shown(&ui).iter().map(|c| c.1).sum();
    let size = width - 200.0;
    let reported = |ui: &mut HeadlessUi| match &heard(ui)[..] {
        [AppEvent::Node {
            kind: NodeEventKind::ColumnsChanged(columns),
            ..
        }] => columns
            .iter()
            .map(|c| (c.id.clone(), c.width))
            .collect::<Vec<_>>(),
        other => panic!("one report: {other:?}"),
    };
    let own = |name: &str, width: f32| (name.to_string(), width);
    let column = ColumnId(1);
    let batch = ui.core().handle_event(Event::ColumnResized {
        id,
        column,
        width: 200.0,
    });
    ui.apply_mutations(batch);
    assert_eq!(reported(&mut ui), [own("name", 200.0), own("size", 0.0)]);
    assert_eq!(shown(&ui), [own("name", 200.0), own("size", size)]);
    let batch = ui
        .core()
        .handle_event(Event::ColumnMoved { id, column, to: 1 });
    ui.apply_mutations(batch);
    assert_eq!(reported(&mut ui), [own("size", 0.0), own("name", 200.0)]);
    // The client's own is no report.
    let layout = [("name", 90.0), ("size", 60.0)]
        .map(|(key, w)| record(&[("key", text(key)), ("width", Value::Number(w))]));
    apply(&mut ui, &[prop(1, "layout", Value::List(layout.to_vec()))]);
    assert_eq!(shown(&ui), [own("name", 90.0), own("size", 60.0)]);
    assert_eq!(heard(&mut ui), []);
}

#[test]
fn a_scroll_to_a_row_that_comes_with_it_finds_it() {
    for way in [("List", "Visible"), ("Table", "Visible")] {
        let titles: Vec<String> = (0..500).map(|i| format!("row {i}")).collect();
        let mut ui = rows_of(way.0, way.1, &["first"]);
        let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
        let to = record(&[("key", text("row 300")), ("align", text("Center"))]);
        apply(
            &mut ui,
            &[splice(way.0, 1, 0, &titles), prop(1, "scrollTo", to)],
        );
        ui.flush();
        assert_eq!(on_screen(&ui, &["first", "row 300"]), "row 300", "{way:?}");
    }
}

// ---- row menus -----------------------------------------------------------

pub(super) fn command(id: &str, callback: u64) -> CommandSpec {
    CommandSpec::new(id, id, CallbackId(callback))
}

pub(super) fn commands(specs: Vec<CommandSpec>) -> Op {
    Op::SetCommands {
        commands: specs,
        groups: vec![],
        standard: StandardCommandsSpec::default(),
    }
}

pub(super) fn menu_of(id: u64, commands: &[&str]) -> Op {
    let entries = commands
        .iter()
        .map(|c| MenuEntrySpec::Command(c.to_string()));
    Op::SetContextMenu {
        id: NodeId(id),
        entries: entries.collect(),
    }
}

/// The surface of the composed row showing `title`, or the native table.
pub(super) fn context_click(ui: &mut HeadlessUi, title: Option<&str>) -> bool {
    let native = ui.widgets.iter().find(|(_, w)| w.kind == WidgetKind::Table);
    if let Some(id) = native.map(|(id, _)| *id) {
        return match title {
            Some(title) => {
                let row = (0..ui.table(id).count).find(|i| {
                    ui.table(id)
                        .row(*i)
                        .is_some_and(|r| r.cells[0].text == title)
                });
                ui.context_click_row(id, row)
            }
            // The Menu key.
            None => ui.request_context_menu(id, 4.0, 4.0),
        };
    }
    let mut id = match title {
        Some(title) => ui.find_by_text(title).unwrap(),
        None => {
            let mut label = ui.find_by_text("ada").unwrap();
            for _ in 0..2 {
                label = menu_surface(ui, label);
            }
            return ui.request_context_menu(label, 4.0, 4.0);
        }
    };
    id = menu_surface(ui, id);
    ui.request_context_menu(id, 4.0, 4.0)
}

/// The nearest widget round `id` with a context menu.
fn menu_surface(ui: &HeadlessUi, mut id: WidgetId) -> WidgetId {
    loop {
        id = match ui.widget(id).parent {
            NativeParent::SurfaceContent(p) | NativeParent::ScrollContent(p) => p,
            other => panic!("no menu round it: {other:?}"),
        };
        if ui.widget(id).context_menu {
            return id;
        }
    }
}

/// The keys each row menu was opened for.
fn menus_for(events: &[AppEvent]) -> Vec<Vec<String>> {
    let keys = events.iter().filter_map(|e| match e {
        AppEvent::Node {
            kind: NodeEventKind::RowMenuShown(keys),
            ..
        } => Some(keys.clone()),
        _ => None,
    });
    keys.collect()
}

/// A Rust app and an ops client, the same rows, two of them selected, and
/// the same clicks: on a selected row, outside the selection, and the Menu
/// key. Both menus act on the same rows.
#[test]
fn a_row_menu_acts_on_the_rows_it_acts_on_in_rust() {
    use crate::components::content::{BuildRows, Cell, Table, TableColumn};
    let clicks = [Some("bea"), Some("dan"), None];
    for (kind, build_rows, tables) in WAYS {
        let at = format!("{kind}, {build_rows}, tables {tables}");
        let asked: Rc<RefCell<Vec<Vec<String>>>> = Rc::default();
        let log = asked.clone();
        let build = match build_rows {
            "All" => BuildRows::All,
            _ => BuildRows::Visible,
        };
        let is_table = kind == "Table";
        let app = App::new().window(
            Window::new("Rows", move || -> View {
                let picked = signal(vec!["ada".to_string(), "bea".to_string()]);
                let log = log.clone();
                let menu = move |keys: Vec<String>| {
                    log.borrow_mut().push(keys);
                    Menu::new("").item(MenuItem::new("stop", || {}))
                };
                let rows = || ROWS.map(String::from).to_vec();
                let key = |t: &String| t.clone();
                if is_table {
                    return Table::new(rows, key)
                        .column(TableColumn::new("name", "Name", |t: &String| {
                            Cell::text(t.clone())
                        }))
                        .multi_selection(picked)
                        .context_menu(menu)
                        .into();
                }
                List::new(rows, key, |t: &String| ListRow::new(t.clone()))
                    .multi_selection(picked)
                    .build_rows(build)
                    .context_menu(menu)
                    .into()
            })
            .size(480.0, 360.0),
        );
        let capabilities = crate::protocol::Capabilities {
            tables,
            ..headless_capabilities()
        };
        let mut rust = HeadlessUi::with_capabilities(app, capabilities);
        rust.flush();
        let mut ops = vec![
            commands(vec![command("stop", 5)]),
            create(1, kind),
            prop(1, "buildRows", text(build_rows)),
            prop(1, "selection", text("Multiple")),
            prop(1, "selected", Value::List(vec![text("ada"), text("bea")])),
            items(kind, &ROWS),
            menu_of(1, &["stop"]),
        ];
        if is_table {
            ops.push(name_column());
        }
        ops.push(open(1));
        let mut ui = client_on(tables, &ops);
        heard(&mut ui);
        for (i, click) in clicks.into_iter().enumerate() {
            assert!(context_click(&mut rust, click), "{at}: {click:?}");
            assert!(context_click(&mut ui, click), "{at}: {click:?}");
            ui.choose_context_menu_item(&["stop"]).unwrap();
            let events = heard(&mut ui);
            let keys = menus_for(&events);
            assert_eq!(keys, [asked.borrow()[i].clone()], "{at}: {click:?}");
            // First the rows, then the command.
            let shown = events.iter().position(|e| {
                matches!(
                    e,
                    AppEvent::Node {
                        kind: NodeEventKind::RowMenuShown(_),
                        ..
                    }
                )
            });
            let invoked = events
                .iter()
                .position(|e| matches!(e, AppEvent::Command { .. }));
            assert!(shown < invoked && invoked.is_some(), "{at}: {events:?}");
        }
    }
}

/// Whether a Rust app's row menu stays open when a row is inserted under
/// it.
fn rust_menu_outlives_an_insert((kind, build_rows, tables): (&str, &str, bool)) -> bool {
    use crate::components::content::{BuildRows, Cell, Table, TableColumn};
    let store = crate::rows::RowStore::new(vec!["ada".to_string(), "bea".to_string()]);
    let (rows, is_table) = (store.clone(), kind == "Table");
    let build = match build_rows {
        "All" => BuildRows::All,
        _ => BuildRows::Visible,
    };
    let app = App::new().window(
        Window::new("Rows", move || -> View {
            let menu = |_: Vec<String>| Menu::new("").item(MenuItem::new("stop", || {}));
            let key = |t: &String| t.clone();
            if is_table {
                return Table::from_store(&rows, key)
                    .column(TableColumn::new("name", "Name", |t: &String| {
                        Cell::text(t.clone())
                    }))
                    .context_menu(menu)
                    .into();
            }
            List::from_store(&rows, key, |t: &String| ListRow::new(t.clone()))
                .build_rows(build)
                .context_menu(menu)
                .into()
        })
        .size(480.0, 360.0),
    );
    let capabilities = crate::protocol::Capabilities {
        tables,
        ..headless_capabilities()
    };
    let mut ui = HeadlessUi::with_capabilities(app, capabilities);
    ui.flush();
    assert!(context_click(&mut ui, Some("ada")));
    store.splice(1..1, ["cyd".to_string()]);
    ui.flush();
    assert_eq!(on_screen(&ui, &["cyd"]), "cyd");
    ui.context_menu_item(&["stop"]).is_some()
}

#[test]
fn an_open_row_menu_keeps_what_it_was_opened_for() {
    for way in WAYS {
        let (kind, build_rows, tables) = way;
        let mut ops = vec![
            commands(vec![command("stop", 5)]),
            create(1, kind),
            prop(1, "buildRows", text(build_rows)),
            items(kind, &["ada", "bea"]),
            menu_of(1, &["stop"]),
        ];
        if kind == "Table" {
            ops.push(name_column());
        }
        ops.push(open(1));
        let mut ui = client_on(tables, &ops);
        heard(&mut ui);
        assert!(context_click(&mut ui, Some("ada")));
        assert_eq!(menus_for(&heard(&mut ui)), [["ada"]]);
        // The command changes under it, and then the rows.
        apply(&mut ui, &[commands(vec![command("stop", 6)])]);
        assert_eq!(heard(&mut ui), [], "{way:?}: 5 is on screen");
        let cyd = Value::List(vec![row(kind, "cyd")]);
        let insert = [("at", Value::Int(1)), ("insert", cyd)];
        apply(&mut ui, &[edit(&insert)]);
        // It reads the same and stays, in Rust too. Composed rows are built
        // again when one is inserted, and give it the newest handlers, for
        // the row it was opened on.
        assert!(ui.context_menu_item(&["stop"]).is_some(), "{way:?}");
        assert!(rust_menu_outlives_an_insert(way), "{way:?}");
        let again = !(tables && build_rows == "Visible");
        let events = heard(&mut ui);
        let shown = if again { 6 } else { 5 };
        if again {
            assert_eq!(menus_for(&events), [["ada"]], "{way:?}");
            assert_eq!(cells(&events).2, [5], "{way:?}: 6 is on screen");
        } else {
            assert_eq!(events, [], "{way:?}: 5 is on screen");
        }
        ui.choose_context_menu_item(&["stop"]).unwrap();
        let events = heard(&mut ui);
        let ran = events.iter().find_map(|e| match e {
            AppEvent::Command { callback, .. } => Some(callback.0),
            _ => None,
        });
        assert_eq!(ran, Some(shown), "{way:?}: the one shown");
        let gone: &[u64] = if again { &[] } else { &[5] };
        assert_eq!(cells(&events).2, gone, "{way:?}: and then it goes");
    }
}

/// Each command chosen in a menu of rows says whose menu that was, as it was
/// when it opened: also after the user was asked, and the client went on to
/// other rows meanwhile. A command chosen elsewhere says nothing of the kind.
#[test]
fn a_command_of_a_row_menu_names_what_the_menu_was_opened_for() {
    let sidebar = ("Sidebar", "All", false);
    for way in WAYS.into_iter().chain([sidebar]) {
        let (kind, build_rows, tables) = way;
        for asks in [false, true] {
            let at = format!("{way:?}, asks {asks}");
            let mut stop = command("stop", 5);
            if asks {
                let mut confirm = AlertOptions::new("Stop?");
                confirm.buttons = vec![AlertButton::new("Stop").role(ButtonRole::Default)];
                stop.confirm = Some(confirm);
            }
            let mut ops = vec![
                Op::SetCommands {
                    commands: vec![stop],
                    groups: vec![(
                        CommandGroupSpec::File,
                        vec![MenuEntrySpec::Command("stop".into())],
                    )],
                    standard: StandardCommandsSpec::default(),
                },
                create(1, kind),
                items(kind, &["ada", "bea"]),
                menu_of(1, &["stop"]),
            ];
            if kind != "Sidebar" {
                ops.push(prop(1, "buildRows", text(build_rows)));
            }
            if kind == "Table" {
                ops.push(name_column());
            }
            let mut ops = whole(kind, 3, false, ops);
            // After the kind is made and the way it builds its rows is set.
            let record = ops.iter().position(|op| matches!(op, Op::SetRecord { .. }));
            let record = ops.remove(record.expect("a record"));
            ops.extend([record, open(1)]);
            let mut ui = client_on(tables, &ops);
            // The menu bar comes with it.
            let batch = ui.core().init();
            ui.apply_mutations(batch);
            heard(&mut ui);
            let answer = |ui: &mut HeadlessUi| {
                if asks {
                    let alert = *ui.alerts.keys().next().expect("it asks");
                    ui.complete_alert(alert, Some(0));
                }
            };
            let menus = |events: &[AppEvent]| -> Vec<Option<RowMenuChoice>> {
                let menus = events.iter().filter_map(|e| match e {
                    AppEvent::Command { row_menu, .. } => Some(row_menu.clone()),
                    _ => None,
                });
                menus.collect()
            };
            assert!(context_click(&mut ui, Some("ada")), "{at}");
            ui.choose_context_menu_item(&["stop"]).unwrap();
            if asks {
                let mut other = vec![items(kind, &["ada", "bea"]), menu_of(1, &["stop"])];
                if kind == "Table" {
                    other.push(name_column());
                }
                ui.core().apply_ops(&whole(kind, 4, false, other)).unwrap();
                ui.flush();
            }
            answer(&mut ui);
            let events = heard(&mut ui);
            let chosen = RowMenuChoice::new(NodeId(1), 3, vec!["ada".into()]);
            assert_eq!(menus(&events), [Some(chosen)], "{at}");
            let shown = events.iter().find_map(|e| match e {
                AppEvent::Node {
                    subject,
                    kind: NodeEventKind::RowMenuShown(_),
                    ..
                } => Some(*subject),
                _ => None,
            });
            assert_eq!(shown, Some(3), "{at}");

            ui.choose_menu_item(&["File", "stop"]).unwrap();
            answer(&mut ui);
            assert_eq!(menus(&heard(&mut ui)), [None], "{at}: from the menu bar");
        }
    }
}

/// The client hands the node on to other rows with the same keys, and says so:
/// the open menu closes, though the new one would read the same. Without the
/// word it goes on, as the node stands for what it stood for.
#[test]
fn an_open_row_menu_closes_when_its_node_stands_for_other_rows() {
    for way in WAYS {
        let (kind, build_rows, tables) = way;
        for (title, tell) in [(Some("ada"), true), (Some("ada"), false), (None, true)] {
            let at = format!("{way:?}, on {title:?}, told {tell}");
            let mut ops = vec![
                commands(vec![command("stop", 5)]),
                create(1, kind),
                prop(1, "buildRows", text(build_rows)),
                items(kind, &["ada", "bea"]),
                menu_of(1, &["stop"]),
            ];
            if kind == "Table" {
                ops.push(name_column());
            }
            ops.push(open(1));
            let mut ui = client_on(tables, &ops);
            assert!(context_click(&mut ui, title), "{at}");
            let item = ui.context_menu_item(&["stop"]).expect("a menu").id;
            heard(&mut ui);
            let mut ops = vec![items(kind, &["ada", "bea"])];
            if tell {
                ops.push(menu_of(1, &["stop"]));
                if kind == "Table" {
                    ops.push(name_column());
                }
                ops = whole(kind, 1, false, ops);
            }
            apply(&mut ui, &ops);
            assert_eq!(ui.context_menu.is_none(), tell, "{at}");
            if tell {
                let window = ui.windows.keys().next().copied();
                ui.deliver(Event::MenuAction { item, window });
                let events = heard(&mut ui);
                let ran = events.iter().any(|e| matches!(e, AppEvent::Command { .. }));
                assert!(!ran, "{at}: {events:?}");
            }
        }
    }
}

/// Wherever the record stands among the ops of the batch, those that build the
/// rows again too.
#[test]
fn a_row_menu_closes_wherever_the_record_stands_in_the_batch() {
    for way in WAYS {
        let (kind, build_rows, tables) = way;
        for told in [None, Some(0), Some(1), Some(2)] {
            let mut ops = vec![
                commands(vec![command("stop", 5)]),
                create(1, kind),
                prop(1, "buildRows", text(build_rows)),
                items(kind, &["ada", "bea"]),
                menu_of(1, &["stop"]),
            ];
            if kind == "Table" {
                ops.push(name_column());
            }
            ops.extend([
                create(2, "ControlSizeScope"),
                prop(2, "controlSize", text("Regular")),
                slot(2, "content", 1),
                open(2),
            ]);
            let mut ui = client_on(tables, &ops);
            assert!(context_click(&mut ui, Some("ada")));
            let mut ops = vec![
                prop(2, "controlSize", text("Small")),
                prop(1, "label", text("People")),
            ];
            let mut rows = vec![items(kind, &["ada", "bea"])];
            if told.is_some() {
                rows.push(menu_of(1, &["stop"]));
                if kind == "Table" {
                    rows.push(name_column());
                }
                rows = whole(kind, 1, false, rows);
            }
            ops.insert(told.unwrap_or(1), rows.remove(0));
            apply(&mut ui, &ops);
            let closed = ui.context_menu.is_none();
            assert_eq!(closed, told.is_some(), "{way:?}, told {told:?}");
        }
    }
}

/// The client took a row away, or disabled it, and the choice was made before
/// that was on screen: the command does not run.
#[test]
fn a_choice_late_for_its_row_is_no_command() {
    for way in WAYS {
        let (kind, build_rows, tables) = way;
        let mut disabled = row(kind, "ada");
        if let Value::Record(fields) = &mut disabled {
            fields.push(("disabled".into(), Value::Bool(true)));
        }
        let set = edit(&[("at", Value::Int(0)), ("set", Value::List(vec![disabled]))]);
        for (what, change) in [("gone", splice(kind, 0, 1, &[])), ("disabled", set)] {
            let mut ops = vec![
                commands(vec![command("stop", 5)]),
                create(1, kind),
                prop(1, "buildRows", text(build_rows)),
                items(kind, &["ada", "bea"]),
                menu_of(1, &["stop"]),
            ];
            if kind == "Table" {
                ops.push(name_column());
            }
            ops.push(open(1));
            let mut ui = client_on(tables, &ops);
            assert!(context_click(&mut ui, Some("ada")));
            let item = ui.context_menu_item(&["stop"]).expect("a menu").id;
            heard(&mut ui);
            let window = ui.windows.keys().next().copied();
            ui.core().apply_ops(&[change]).unwrap();
            ui.deliver(Event::MenuAction { item, window });
            let events = heard(&mut ui);
            let ran = events.iter().any(|e| matches!(e, AppEvent::Command { .. }));
            assert!(!ran, "{way:?}, {what}: {events:?}");
        }
    }
}

#[test]
fn only_a_kind_that_shows_a_menu_takes_one() {
    let ui = client(&[
        commands(vec![command("stop", 5)]),
        // The platform's own editing menu.
        create(1, "TextInput"),
        prop(1, "text", text("Go")),
        open(1),
    ]);
    let refused = ui.core().apply_ops(&[menu_of(1, &["stop"])]);
    assert!(
        matches!(refused, Err(Error::UnknownProp { .. })),
        "{refused:?}"
    );
    // None yet, then one, then none again.
    let mut ui = rows_of("List", "All", &["ada"]);
    let row = |ui: &HeadlessUi| {
        let widget = ui.find_by_text("ada").unwrap();
        let NativeParent::SurfaceContent(mut row) = ui.widget(widget).parent else {
            panic!("in a row")
        };
        while let NativeParent::SurfaceContent(p) = ui.widget(row).parent {
            if ui.widget(row).context_menu {
                break;
            }
            row = p;
        }
        ui.widget(row).context_menu
    };
    assert!(!row(&ui));
    apply(
        &mut ui,
        &[commands(vec![command("stop", 5)]), menu_of(1, &["stop"])],
    );
    assert!(row(&ui));
    apply(&mut ui, &[menu_of(1, &[])]);
    assert!(!row(&ui));
}

// ---- the sidebar ---------------------------------------------------------

#[test]
fn a_sidebar_has_an_action_at_its_foot_and_a_menu_for_each_item() {
    let item = |key: &str| record(&[("key", text(key)), ("title", text(key))]);
    let sidebar = [
        commands(vec![command("rename", 5)]),
        create(1, "Sidebar"),
        prop(1, "items", Value::List(vec![item("ada"), item("bea")])),
        prop(1, "footer", Value::List(vec![item("trash")])),
        prop(1, "selected", text("ada")),
        menu_of(1, &["rename"]),
        open(1),
    ];
    let mut ui = client(&sidebar);
    let widgets = |ui: &HeadlessUi| ["ada", "bea", "trash"].map(|t| ui.find_by_text(t).unwrap());
    let before = widgets(&ui);
    let button = [
        create(2, "Button"),
        prop(2, "label", text("New Folder")),
        slot(1, "footerAction", 2),
    ];
    apply(&mut ui, &button);
    assert!(ui.has_text("New Folder"));
    assert_eq!(widgets(&ui), before, "the items stay as they are");
    for key in ["bea", "trash"] {
        let row = menu_surface(&ui, ui.find_by_text(key).unwrap());
        assert!(ui.request_context_menu(row, 4.0, 4.0));
        ui.choose_context_menu_item(&["rename"]).unwrap();
        assert_eq!(menus_for(&heard(&mut ui)), [[key]]);
    }
    apply(&mut ui, &[Op::RemoveNode { id: NodeId(2) }]);
    assert!(!ui.has_text("New Folder"));
    assert_eq!(widgets(&ui), before);
}

/// A client that says `buildRows`, even `All`, has chosen: only one that
/// leaves it out is warned.
#[test]
fn a_long_list_warns_unless_the_client_says_how_to_build_it() {
    use crate::components::content::take_rows_warnings;
    let titles: Vec<String> = (0..501).map(|n| n.to_string()).collect();
    let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
    take_rows_warnings();
    let _said = rows_of("List", "All", &titles);
    assert_eq!(take_rows_warnings(), Vec::<String>::new());
    let _silent = client(&[create(1, "List"), items("List", &titles), open(1)]);
    assert_eq!(take_rows_warnings().len(), 1);
}

/// A write with an edit that names rows that are not there is refused
/// whole, the edits before it too.
#[test]
fn an_edit_out_of_range_refuses_its_write() {
    each(|kind, build_rows| {
        let int = |name: &'static str, n: i64| (name, Value::Int(n));
        let one = |title: &str| Value::List(vec![row(kind, title)]);
        let order = |o: &[i64]| {
            (
                "order",
                Value::List(o.iter().map(|i| Value::Int(*i)).collect()),
            )
        };
        let bad = [
            vec![int("at", 5), ("insert", one("new"))],
            vec![int("at", 3), int("remove", 2)],
            vec![int("at", 4), ("set", one("new"))],
            vec![int("from", 3), int("count", 2), int("to", 0)],
            vec![int("from", 0), int("count", 2), int("to", 3)],
            vec![order(&[0, 1])],
            vec![order(&[0, 1, 2, 2])],
            vec![order(&[0, 1, 2, 4])],
        ];
        for fields in bad {
            let mut ui = rows_of(kind, build_rows, &ROWS);
            let first = record(&[int("at", 0), int("remove", 1)]);
            // `first` leaves three rows: what is out of range among four is
            // among three as well.
            for write in [vec![record(&fields)], vec![first, record(&fields)]] {
                let refused = ui.core().apply_ops(&[prop(1, "rows", Value::List(write))]);
                assert_eq!(
                    refused,
                    Err(Error::BadPropValue {
                        id: NodeId(1),
                        name: "rows".into()
                    }),
                    "{kind}, {fields:?}"
                );
                ui.flush();
                assert_eq!(on_screen(&ui, &ROWS), "ada bea cyd dan", "{kind}");
                assert!(!ui.has_text("new"), "{kind}");
            }
        }
        // Each edit is for the rows as the one before it left them.
        let mut ui = rows_of(kind, build_rows, &ROWS);
        let grown = [
            record(&[int("at", 4), ("insert", one("eve"))]),
            record(&[int("at", 4), int("remove", 1)]),
            record(&[int("at", 0), int("remove", 1)]),
        ];
        apply(&mut ui, &[prop(1, "rows", Value::List(grown.to_vec()))]);
        assert_eq!(on_screen(&ui, &ROWS), "bea cyd dan", "{kind}");
    });
}

/// A field that is given counts as given: a value that is no index refuses
/// the write, in every kind of edit, before an earlier edit of it is made.
/// Nothing changes and nothing is retired.
#[test]
fn a_field_that_is_no_index_refuses_its_write() {
    let retired = |ui: &mut HeadlessUi| cells(&heard(ui)).2;
    let not_an_index = [
        Value::Int(-1),
        Value::Int(i64::MIN),
        Value::Int(1 << 32),
        Value::Int(i64::MAX),
        Value::Number(0.0),
        Value::Number(0.5),
        Value::Number(f64::NAN),
        Value::Text("0".into()),
        Value::Bool(false),
    ];
    for way in WAYS {
        let kind = way.0;
        let row_of = |title: &str, factory| Value::List(vec![view_row(kind, title, factory)]);
        let int = Value::Int;
        // An edit of each kind that is right, and its fields that are
        // indexes.
        let splice = vec![
            ("at", int(0)),
            ("remove", int(1)),
            ("insert", row_of("new", 81)),
        ];
        let set = vec![("at", int(0)), ("set", row_of("new", 82))];
        let shift = vec![("from", int(0)), ("count", int(1)), ("to", int(1))];
        let order = vec![("order", Value::List(vec![int(1), int(0)]))];
        type Fields = Vec<(&'static str, Value)>;
        let edits: [(Fields, &[&str]); 4] = [
            (splice, &["at", "remove"]),
            (set, &["at"]),
            (shift, &["from", "count", "to"]),
            (order, &["order"]),
        ];
        for (right, indexes) in &edits {
            let mut ui = views_of(way);
            let (wanted, ..) = cells(&heard(&mut ui));
            assert_eq!(wanted.len(), 2, "{way:?}");
            let first = record(&[("at", int(0)), ("remove", int(1))]);
            for index in *indexes {
                for bad in &not_an_index {
                    let mut fields = right.clone();
                    let field = fields.iter_mut().find(|(n, _)| n == index).unwrap();
                    field.1 = match *index {
                        "order" => Value::List(vec![int(1), bad.clone()]),
                        _ => bad.clone(),
                    };
                    let at = format!("{way:?}: {fields:?}");
                    for write in [vec![record(&fields)], vec![first.clone(), record(&fields)]] {
                        let write = prop(1, "rows", Value::List(write));
                        let refused = ui.core().apply_ops(&[write]);
                        assert!(
                            matches!(&refused, Err(Error::BadPropValue { name, .. }) if name == "rows"),
                            "{at}: {refused:?}"
                        );
                        assert_eq!(ui.core().flush(), [], "{at}");
                        let heard = cells(&heard(&mut ui));
                        assert_eq!(heard, (vec![], vec![], vec![]), "{at}");
                    }
                }
            }
            // As it was, it is carried out.
            apply(&mut ui, &[edit(right)]);
            let gone: &[u64] = if indexes.contains(&"at") { &[71] } else { &[] };
            assert_eq!(retired(&mut ui), gone, "{way:?}: {right:?}");
        }
        // One left out, or null, has its default: the end, none, the start.
        let mut ui = views_of(way);
        apply(&mut ui, &[edit(&[("insert", row_of("c", 73))])]);
        assert_eq!(retired(&mut ui), [], "{way:?}");
        let nulls = [("at", Value::Null), ("remove", Value::Null)];
        let more = [("insert", row_of("d", 74)), ("order", Value::Null)];
        apply(&mut ui, &[edit(&[nulls.to_vec(), more.to_vec()].concat())]);
        assert_eq!(retired(&mut ui), [], "{way:?}");
        apply(&mut ui, &[edit(&[("set", row_of("a", 75))])]);
        assert_eq!(retired(&mut ui), [71], "{way:?}");
        // A move says all of where it goes.
        for part in [
            &["from", "count"][..],
            &["count", "to"],
            &["from", "to"],
            &["to"],
        ] {
            let fields: Vec<_> = part.iter().map(|n| (*n, int(0))).collect();
            let refused = ui.core().apply_ops(&[edit(&fields)]);
            assert!(refused.is_err(), "{way:?}: {part:?}");
        }
    }
}

/// A listener on a surface beside a table leaves the table alone: an editor
/// in one of its cells keeps its widget, its text and the focus.
#[test]
fn an_editor_stays_when_a_surface_beside_its_table_gets_a_listener() {
    let mut ui = client_on(
        true,
        &[
            create(1, "Table"),
            name_column(),
            listed(vec![view_row("Table", "a", 71)]),
            create(2, "Surface"),
            create(100, "VStack"),
            slot(100, "children", 2),
            slot(100, "children", 1),
            open(100),
        ],
    );
    let (wanted, ..) = cells(&heard(&mut ui));
    attach(&mut ui, wanted[0].0, 40, "a");
    let editor = ui.only(WidgetKind::TextInput);
    ui.focus(editor);
    ui.type_text(editor, "draft");
    let _ = heard(&mut ui);
    for events in [EventMask::INVOKED, EventMask::NONE, EventMask::INVOKED] {
        let listen = Op::Listen {
            id: NodeId(2),
            events,
        };
        let sent = apply_and_take(&mut ui, &[listen]);
        assert!(sent.is_empty(), "{sent:?}");
        assert_eq!(cells(&heard(&mut ui)), (vec![], vec![], vec![]));
        assert_eq!(ui.focused(), Some(editor));
        assert_eq!(ui.widget(editor).text, "draft");
    }
}

/// A view in a cell is in all that its table is in: a client's theme on the
/// table reaches it.
#[test]
fn a_view_in_a_cell_has_the_theme_round_its_table() {
    use crate::theme::ThemePlace;
    use crate::tree::composite::{ThemePreset, ThemeSpec, ThemeTarget};
    for way in WAYS {
        let mut ui = views_of(way);
        let preset = ThemePreset::Adwaita;
        let theme = Op::SetTheme {
            target: ThemeTarget::Node(NodeId(1)),
            theme: ThemeSpec::Preset(preset),
        };
        apply(&mut ui, &[theme]);
        // A list drawn in other colours may ask for its views again.
        let (wanted, released, _) = cells(&heard(&mut ui));
        let mut wanted = wanted.iter().map(|(cell, _)| *cell);
        let cell = wanted.find(|cell| !released.contains(cell));
        attach(&mut ui, cell.expect("a cell"), 10, "view");
        let input = ui.widgets.iter().find(|(_, w)| w.text == "view");
        let input = ThemePlace::Widget(*input.expect("the view").0);
        let theme = ui.core().theme_at(input).expect("a theme");
        assert_eq!(theme.theme().name, "Adwaita", "{way:?}");
    }
}

/// Rows that ask together, or end together, are told of in one event: if the
/// node is of something else in between, the event would name one of the two.
#[test]
fn cells_of_two_subjects_are_told_of_apart() {
    let mut ui = client_on(true, &[create(1, "List"), open(1)]);
    heard(&mut ui);
    let core = ui.core().clone();
    let cell = |n: u32| {
        let (widget, row) = (WidgetId(9), crate::protocol::RowId(0));
        CellKey::new(widget, row, ColumnId(0), n)
    };
    let subject = |number| {
        core.apply_ops(&whole("List", number, false, vec![]))
            .unwrap();
    };
    let want = |n: u32| {
        // One callback for all: each it retires would come in between.
        let request = crate::tree::CellRequest::new(cell(n), CallbackId(70));
        core.want_cells(NodeId(1), vec![request]);
    };
    subject(1);
    want(1);
    want(2);
    subject(2);
    want(3);
    subject(3);
    core.release_cells(vec![cell(1)]);
    core.release_cells(vec![cell(2)]);
    subject(4);
    core.release_cells(vec![cell(3)]);
    let told: Vec<(&str, u64, usize)> = heard(&mut ui)
        .iter()
        .filter_map(|event| match event {
            AppEvent::Node { subject, kind, .. } => match kind {
                NodeEventKind::CellsWanted(cells) => Some(("wanted", *subject, cells.len())),
                NodeEventKind::CellsReleased(cells) => Some(("ended", *subject, cells.len())),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let apart = [
        ("wanted", 1, 2),
        ("wanted", 2, 1),
        ("ended", 3, 2),
        ("ended", 4, 1),
    ];
    assert_eq!(told, apart);
}

/// A slider in a row is dragged as the node goes on to rows of something else:
/// the row is held no longer, whether its release comes late or never, and the
/// drag of the slider there is now holds it.
#[test]
fn a_drag_does_not_hold_a_row_of_something_else() {
    for way in WAYS
        .into_iter()
        .filter(|way| *way == ("Table", "Visible", true))
    {
        for released in [false, true] {
            let mut ui = views_of(way);
            let shown = |ui: &mut HeadlessUi| -> Vec<u64> {
                let (wanted, ..) = cells(&heard(ui));
                wanted.iter().map(|c| c.1).collect()
            };
            assert_eq!(shown(&mut ui), [71, 72], "{way:?}");
            let table = table(&ui);
            let row = ui.table(table).row(0).unwrap().id;
            let put = |ui: &mut HeadlessUi, view, subject: Option<u64>| {
                let rows = Value::List(vec![view_row(way.0, "a", view)]);
                let mut ops = vec![prop(1, "items", rows)];
                if let Some(subject) = subject {
                    ops.push(name_column());
                    ops = whole(way.0, subject, false, ops);
                }
                apply(ui, &ops);
            };
            ui.hold_row(table, row, true);
            put(&mut ui, 73, Some(1));
            assert_eq!(shown(&mut ui), [73], "{way:?}");
            if released {
                ui.hold_row(table, row, false);
            }
            put(&mut ui, 74, None);
            assert_eq!(shown(&mut ui), [74], "{way:?}: held still");
            ui.hold_row(table, row, true);
            put(&mut ui, 75, None);
            assert_eq!(shown(&mut ui), [], "{way:?}: not held");
            ui.hold_row(table, row, false);
            ui.flush();
        }
    }
}

/// The editor of a row has the focus, and the node goes on to rows of
/// something else with the same key: the editor is of the row before, so it
/// goes, with what was typed in it. Within one record it stays.
#[test]
fn an_editor_does_not_stay_in_a_row_of_something_else() {
    for way in WAYS {
        let label = [prop(1, "label", text("Green"))];
        for (others, last) in [(&[][..], true), (&[][..], false), (&label[..], true)] {
            let mut ui = views_of(way);
            let (wanted, ..) = cells(&heard(&mut ui));
            attach(&mut ui, wanted[0].0, 10, "of red");
            let editor = ui.find_by_text("of red").unwrap();
            ui.focus(editor);
            heard(&mut ui);
            let record = |view: i64, subject: u64| {
                let rows = Value::List(vec![view_row(way.0, "a", view)]);
                let mut ops = vec![prop(1, "items", rows)];
                if way.0 == "Table" {
                    ops.push(name_column());
                }
                whole(way.0, subject, false, ops).remove(0)
            };
            // The core takes it anywhere in the batch.
            let mut ops = others.to_vec();
            ops.insert(if last { ops.len() } else { 0 }, record(73, 1));
            apply(&mut ui, &ops);
            assert!(!ui.has_text("of red"), "{way:?}");
            let (wanted, ..) = cells(&heard(&mut ui));
            let cell = wanted.iter().rfind(|c| c.1 == 73).expect("its view");
            attach(&mut ui, cell.0, 11, "of green");
            assert!(ui.has_text("of green"), "{way:?}");
            // An edit of the record that is there keeps the editor again.
            let editor = ui.find_by_text("of green").unwrap();
            ui.focus(editor);
            heard(&mut ui);
            if way.0 == "Table" && way.2 {
                let edited = Value::List(vec![view_row(way.0, "a", 74)]);
                apply(&mut ui, &[prop(1, "items", edited)]);
                assert_eq!(ui.focused(), Some(editor), "{way:?}");
                // And the next record finds it, with rows that are the same.
                apply(&mut ui, &[record(74, 2)]);
                assert!(!ui.has_text("of green"), "{way:?}");
                let (wanted, ..) = cells(&heard(&mut ui));
                let wanted: Vec<u64> = wanted.iter().map(|c| c.1).collect();
                assert_eq!(wanted, [74], "{way:?}");
            }
        }
    }
}

/// A client that cannot tell whether the rows are of something else says
/// `maybe`: the menu open on them closes and the events have the new
/// number, while the editor in a row stays, with the focus and the text that
/// an input method is composing there.
#[test]
fn an_editor_stays_in_a_row_that_may_be_of_something_else() {
    for way in WAYS {
        let mut ui = views_of(way);
        let mut events = heard(&mut ui);
        // Some build their rows again with the menu.
        apply(
            &mut ui,
            &[commands(vec![command("stop", 5)]), menu_of(1, &["stop"])],
        );
        events.extend(heard(&mut ui));
        let (mut wanted, released, _) = cells(&events);
        wanted.retain(|(cell, _)| !released.contains(cell));
        attach(&mut ui, wanted[0].0, 10, "of red");
        attach(&mut ui, wanted[1].0, 11, "plain");
        let editor = ui.find_by_text("of red").unwrap();
        ui.focus(editor);
        ui.compose_text(editor, " or not");
        // The rows are the same: no edit of them.
        let same = |subject: u64| {
            let mut ops = vec![prop(1, "rows", Value::List(vec![])), menu_of(1, &["stop"])];
            if way.0 == "Table" {
                ops.push(name_column());
            }
            whole(way.0, subject, true, ops)
        };
        let shown = ui.widget(editor).text.clone();
        heard(&mut ui);
        apply(&mut ui, &same(1));
        assert_eq!(ui.focused(), Some(editor), "{way:?}");
        assert_eq!(ui.widget(editor).text, shown, "{way:?}");
        assert!(ui.widget(editor).composing, "{way:?}");
        assert_eq!(cells(&heard(&mut ui)), (vec![], vec![], vec![]), "{way:?}");

        ui.commit_text(editor, " or not");
        let native = ui.widgets.iter().find(|(_, w)| w.kind == WidgetKind::Table);
        let native = native.map(|(id, _)| *id);
        // A table of the core's own has no text here to find the row by.
        if native.is_none() && way.0 == "Table" {
            continue;
        }
        let click = |ui: &mut HeadlessUi| match native {
            Some(table) => ui.context_click_row(table, Some(1)),
            None => context_click(ui, Some("b")),
        };
        assert!(click(&mut ui), "{way:?}");
        assert!(ui.context_menu_item(&["stop"]).is_some(), "{way:?}");
        apply(&mut ui, &same(2));
        assert!(ui.context_menu_item(&["stop"]).is_none(), "{way:?}");
        let shown = |events: Vec<AppEvent>| {
            events.into_iter().find_map(|e| match e {
                AppEvent::Node {
                    subject,
                    kind: NodeEventKind::RowMenuShown(_),
                    ..
                } => Some(subject),
                _ => None,
            })
        };
        heard(&mut ui);
        assert!(click(&mut ui), "{way:?}");
        assert_eq!(shown(heard(&mut ui)), Some(2), "{way:?}");
    }
}

/// `items` (or an edit of the rows) and `selected` in one batch: the
/// client's selection stands, and is not reported back to it as the
/// user's.
#[test]
fn a_selection_written_with_new_rows_wins() {
    each(|kind, build_rows| {
        for (mode, first, then) in [
            ("Single", &["ada"][..], &["dan"][..]),
            ("Multiple", &["ada", "bea"][..], &["cyd", "dan"][..]),
        ] {
            for (by_edit, rows_first) in
                [(false, false), (false, true), (true, false), (true, true)]
            {
                let at = format!("{kind}, {build_rows}, {mode}, edit {by_edit}, {rows_first}");
                let keys = |keys: &[&str]| {
                    prop(
                        1,
                        "selected",
                        Value::List(keys.iter().map(|k| text(k)).collect()),
                    )
                };
                let mut ui = rows_of(kind, build_rows, &["ada", "bea"]);
                let listen = Op::Listen {
                    id: NodeId(1),
                    events: EventMask::SELECTION,
                };
                apply(&mut ui, &[listen]);
                apply(&mut ui, &[prop(1, "selection", text(mode)), keys(first)]);
                ui.core().take_app_events();
                assert_eq!(selected_titles(&ui), first, "{at}: before");
                let rows = match by_edit {
                    true => splice(kind, 0, 2, &["bea", "cyd", "dan"]),
                    false => items(kind, &["bea", "cyd", "dan"]),
                };
                let mut ops = vec![rows, keys(then)];
                if !rows_first {
                    ops.reverse();
                }
                apply(&mut ui, &ops);
                assert_eq!(ui.core().take_app_events(), [], "{at}: nothing to report");
                assert_eq!(selected_titles(&ui), then, "{at}");
            }
        }
    });
}

/// The selected row is deleted and its neighbour selected in one batch, as
/// a "Delete" command does: the neighbour stays selected, and the client is
/// told of no selection it did not make.
#[test]
fn a_deleted_rows_neighbour_is_selected_with_the_new_rows() {
    each(|kind, build_rows| {
        for (by_edit, rows_first) in [(false, false), (false, true), (true, false), (true, true)] {
            let at = format!("{kind}, {build_rows}, edit {by_edit}, {rows_first}");
            let select = |key: &str| prop(1, "selected", Value::List(vec![text(key)]));
            let mut ui = rows_of(kind, build_rows, &["ada", "bea", "cyd"]);
            let listen = Op::Listen {
                id: NodeId(1),
                events: EventMask::SELECTION,
            };
            apply(&mut ui, &[listen]);
            apply(
                &mut ui,
                &[prop(1, "selection", text("Single")), select("bea")],
            );
            ui.core().take_app_events();
            let rows = match by_edit {
                true => splice(kind, 1, 1, &[]),
                false => items(kind, &["ada", "cyd"]),
            };
            let mut ops = vec![rows, select("cyd")];
            if !rows_first {
                ops.reverse();
            }
            apply(&mut ui, &ops);
            assert_eq!(ui.core().take_app_events(), [], "{at}: nothing to report");
            assert_eq!(selected_titles(&ui), ["cyd"], "{at}");
        }
    });
}

/// The same in a sidebar, whose destinations are its `items`.
#[test]
fn a_destination_written_with_a_sidebars_new_items_wins() {
    let destinations = |keys: &[&str]| {
        let records = keys
            .iter()
            .map(|k| record(&[("key", text(k)), ("title", text(k))]));
        prop(1, "items", Value::List(records.collect()))
    };
    let select = |key: &str| prop(1, "selected", text(key));
    for items_first in [false, true] {
        for next in ["cyd", "dan"] {
            let mut ui = client(&[
                create(1, "Sidebar"),
                destinations(&["ada", "bea", "cyd"]),
                select("bea"),
                Op::Listen {
                    id: NodeId(1),
                    events: EventMask::SELECTION,
                },
                open(1),
            ]);
            ui.core().take_app_events();
            let mut ops = vec![destinations(&["ada", "cyd", "dan"]), select(next)];
            if !items_first {
                ops.reverse();
            }
            apply(&mut ui, &ops);
            assert_eq!(ui.core().take_app_events(), [], "{next}, {items_first}");
            assert_eq!(selected_titles(&ui), [next], "{items_first}");
        }
    }
}

/// What the client hears of the selection while `ops` run.
fn selections_heard(ui: &mut HeadlessUi, ops: &[Op]) -> Vec<Vec<String>> {
    apply(ui, ops);
    let events = ui.core().take_app_events().into_iter();
    let heard = events.filter_map(|event| match event {
        AppEvent::Node {
            kind: NodeEventKind::Selected(keys),
            ..
        } => Some(keys),
        _ => None,
    });
    heard.collect()
}

/// The three kinds that select rows, each way it is built, as a list with
/// `rows` and its `selection` and `selected` props.
type Selecting<'a> = &'a dyn Fn(&[&str]) -> Vec<Op>;
fn each_that_selects(mut check: impl FnMut(&str, bool, &mut HeadlessUi, Selecting, Selecting)) {
    let listen = Op::Listen {
        id: NodeId(1),
        events: EventMask::SELECTION,
    };
    each(|kind, build_rows| {
        for multiple in [false, true] {
            let mut ui = rows_of(kind, build_rows, &["a", "b"]);
            let mode = if multiple { "Multiple" } else { "Single" };
            apply(&mut ui, &[listen.clone(), prop(1, "selection", text(mode))]);
            ui.core().take_app_events();
            let rows = |keys: &[&str]| vec![items(kind, keys)];
            let select = |keys: &[&str]| {
                let keys = keys.iter().map(|k| text(k)).collect();
                vec![prop(1, "selected", Value::List(keys))]
            };
            let at = format!("{kind}, {build_rows}, {mode}");
            check(&at, multiple, &mut ui, &rows, &select);
        }
    });
    let records = |keys: &[&str]| {
        let of = |k: &&str| record(&[("key", text(k)), ("title", text(k))]);
        Value::List(keys.iter().map(of).collect())
    };
    let select = |keys: &[&str]| {
        let key = keys.first().map_or(Value::Null, |k| text(k));
        vec![prop(1, "selected", key)]
    };
    for pinned in ["items", "footer"] {
        let rows = |keys: &[&str]| vec![prop(1, pinned, records(keys))];
        let mut ops = vec![create(1, "Sidebar"), prop(1, "items", records(&["home"]))];
        ops.extend(rows(&["a", "b"]));
        ops.extend([listen.clone(), open(1)]);
        let mut ui = client(&ops);
        ui.core().take_app_events();
        check(
            &format!("Sidebar, {pinned}"),
            false,
            &mut ui,
            &rows,
            &select,
        );
    }
}

const NONE: [Vec<String>; 0] = [];

/// The client is told, once, of a selection that is not the one it asked
/// for; the key that was refused is not selected when its row comes.
#[test]
fn a_refused_selection_is_reported_once_and_does_not_come_back() {
    each_that_selects(|at, _, ui, rows, select| {
        assert_eq!(selections_heard(ui, &select(&["a"])), NONE, "{at}: a row");
        for rows_first in [false, true] {
            let at = format!("{at}, {rows_first}");
            // The selected row goes, and the one asked for is not there.
            let mut parts = [rows(&["b", "c"]), select(&["gone"])];
            if !rows_first {
                parts.reverse();
            }
            let heard = selections_heard(ui, &parts.concat());
            assert_eq!(heard, [[""; 0]], "{at}: refused");
            assert_eq!(selected_titles(ui), NONE.concat(), "{at}");
            let heard = selections_heard(ui, &rows(&["a", "b", "gone"]));
            assert_eq!(heard, NONE, "{at}: its row came");
            assert_eq!(
                selected_titles(ui),
                NONE.concat(),
                "{at}: nothing by itself"
            );
            // Asked again, now that it can be.
            let heard = selections_heard(ui, &select(&["gone"]));
            assert_eq!(heard, NONE, "{at}: accepted");
            assert_eq!(selected_titles(ui), ["gone"], "{at}");
            let heard = selections_heard(ui, &[rows(&["a", "b"]), select(&["a"])].concat());
            assert_eq!(heard, NONE, "{at}: another");
        }
        // Refused over and over, it is told each time: the client has
        // written its own wish over the last answer.
        for _ in 0..2 {
            assert_eq!(selections_heard(ui, &select(&["gone"])), [[""; 0]], "{at}");
        }
        // The selected row goes, and nothing else is asked for.
        assert_eq!(selections_heard(ui, &select(&["b"])), NONE, "{at}");
        let heard = selections_heard(ui, &rows(&["a", "c"]));
        if at.starts_with("Sidebar") {
            // Its items are filtered, say: the window is where it was.
            assert_eq!(heard, NONE, "{at}: its row went");
            assert_eq!(selections_heard(ui, &rows(&["a", "b"])), NONE, "{at}");
            assert_eq!(selected_titles(ui), ["b"], "{at}: its row is back");
        } else {
            assert_eq!(heard, [[""; 0]], "{at}: its row went");
        }
    });
}

/// A sidebar keeps its destination while a filter hides it: the client may
/// write that key again, and another one that is not there is refused.
#[test]
fn a_hidden_destination_written_again_is_no_fresh_request() {
    each_that_selects(|at, _, ui, rows, select| {
        if !at.starts_with("Sidebar") {
            return;
        }
        assert_eq!(selections_heard(ui, &select(&["a"])), NONE, "{at}");
        assert_eq!(selections_heard(ui, &rows(&["c"])), NONE, "{at}: hidden");
        assert_eq!(selections_heard(ui, &select(&["a"])), NONE, "{at}: again");
        let both = [select(&["a"]), rows(&["d"])].concat();
        assert_eq!(selections_heard(ui, &both), NONE, "{at}: with others");
        assert_eq!(selections_heard(ui, &rows(&["a", "d"])), NONE, "{at}");
        assert_eq!(selected_titles(ui), ["a"], "{at}: it is back");
        // Two of one batch: the first was never taken.
        let gone = [rows(&["d"]), select(&["gone"]), select(&["gone"])].concat();
        assert_eq!(selections_heard(ui, &gone), [[""; 0]], "{at}: another");
        // The user goes to a destination that the client is taking away, and
        // the client writes its own again, which a filter hides.
        for (own, accepted) in [("a", true), ("gone", false)] {
            let at = format!("{at}, then {own}");
            let start = [rows(&["a", "b"]), select(&["a"])].concat();
            assert_eq!(selections_heard(ui, &start), NONE, "{at}");
            press_row(ui, "b");
            assert_eq!(selections_heard(ui, &[]), [["b"]], "{at}: the user");
            assert_eq!(selections_heard(ui, &rows(&["d"])), NONE, "{at}: both go");
            let heard = selections_heard(ui, &select(&[own]));
            let refused = [[""; 0]];
            assert_eq!(heard, refused[usize::from(accepted)..], "{at}");
            assert_eq!(selections_heard(ui, &rows(&["a", "b"])), NONE, "{at}");
            let selected: &[&str] = if accepted { &["a"] } else { &[] };
            assert_eq!(selected_titles(ui), selected, "{at}");
        }
    });
}

/// Click the composed row that is named `title`.
fn press_row(ui: &mut HeadlessUi, title: &str) {
    let mut widgets = ui.widgets.iter();
    let (id, _) = widgets
        .find(|(_, w)| w.a11y_label.as_deref() == Some(title))
        .expect("a row");
    let (id, f) = (*id, ui.absolute_frame(*id));
    let window = ui.window_of(id);
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    let button = crate::protocol::PointerButton::Primary;
    ui.pointer_down(window, x, y, button);
    ui.pointer_up(window, x, y, button);
}

/// The same where only some of the keys are refused, and none is by the
/// order they are in: a selection is a set.
#[test]
fn a_selection_is_compared_with_the_one_asked_for_as_a_set() {
    each_that_selects(|at, multiple, ui, rows, select| {
        if !multiple {
            return;
        }
        for rows_first in [false, true] {
            let at = format!("{at}, {rows_first}");
            let heard = selections_heard(ui, &[rows(&["a", "b"]), select(&["b", "a"])].concat());
            assert_eq!(heard, NONE, "{at}: another order");
            assert_eq!(selected_titles(ui), ["a", "b"], "{at}");
            let mut parts = [rows(&["b", "c"]), select(&["b", "gone"])];
            if !rows_first {
                parts.reverse();
            }
            let heard = selections_heard(ui, &parts.concat());
            assert_eq!(heard, [["b"]], "{at}: partly refused");
            // The accepted ones are the same rows, and one is missing.
            let heard = selections_heard(ui, &select(&["b", "gone"]));
            assert_eq!(heard, [["b"]], "{at}: and again");
            let heard = selections_heard(ui, &rows(&["b", "c", "gone"]));
            assert_eq!(heard, NONE, "{at}: its row came");
            assert_eq!(selected_titles(ui), ["b"], "{at}: nothing by itself");
            let mut parts = [rows(&["x", "b", "c"]), select(&["c", "b"])];
            if !rows_first {
                parts.reverse();
            }
            let heard = selections_heard(ui, &parts.concat());
            assert_eq!(heard, NONE, "{at}: another order, with new rows");
            assert_eq!(selected_titles(ui), ["b", "c"], "{at}");
            // The rows change places under the selection.
            let heard = selections_heard(ui, &rows(&["c", "b", "a"]));
            assert_eq!(heard, NONE, "{at}: sorted");
        }
    });
}

/// The rows and the selection as they are when the list is first shown.
#[test]
fn a_list_first_shown_reports_a_key_it_has_no_row_for() {
    each(|kind, build_rows| {
        for shown_later in [false, true] {
            let at = format!("{kind}, {build_rows}, {shown_later}");
            let list = [
                create(1, "Page"),
                create(2, kind),
                match name_column_of(kind) {
                    Op::SetCompositeProp { name, value, .. } => prop(2, &name, value),
                    other => other,
                },
                prop(2, "buildRows", text(build_rows)),
                prop(2, "selection", text("Multiple")),
                prop(2, "selected", Value::List(vec![text("b"), text("gone")])),
                prop(
                    2,
                    "items",
                    Value::List(vec![row(kind, "a"), row(kind, "b")]),
                ),
                Op::Listen {
                    id: NodeId(2),
                    events: EventMask::SELECTION,
                },
            ];
            let put = Op::InsertChild {
                parent: NodeId(1),
                child: NodeId(2),
                before: None,
            };
            let mut ui = client(&[create(9, "Page"), open(9)]);
            let mut ops = list.to_vec();
            ops.push(match open(1) {
                Op::OpenWindow { options, root, .. } => Op::OpenWindow {
                    window: WindowId(2),
                    options,
                    root,
                },
                other => other,
            });
            let heard = match shown_later {
                false => selections_heard(&mut ui, &[&ops[..], &[put]].concat()),
                true => {
                    assert_eq!(selections_heard(&mut ui, &ops), NONE, "{at}: not built");
                    selections_heard(&mut ui, &[put])
                }
            };
            assert_eq!(heard, [["b"]], "{at}");
            assert_eq!(selected_titles(&ui), ["b"], "{at}");
        }
    });
}

/// The titles of the rows drawn selected.
pub(super) fn selected_titles(ui: &HeadlessUi) -> Vec<String> {
    let table = ui.widgets.iter().find(|(_, w)| w.kind == WidgetKind::Table);
    if let Some((id, _)) = table {
        let table = ui.table(*id);
        let rows = table
            .selection
            .iter()
            .flat_map(|r| r.first..r.first + r.count);
        return rows
            .map(|i| table.row(i).expect("a row on screen").cells[0].text.clone())
            .collect();
    }
    let mut rows: Vec<_> = ui
        .widgets
        .values()
        .filter(|w| w.chrome.a11y_selected)
        .filter_map(|w| w.a11y_label.clone())
        .collect();
    rows.sort();
    rows
}

/// A batch that fails is applied up to the op that fails, a selection
/// waiting for its rows too; one the core refuses fails in its place.
#[test]
fn a_selection_waiting_for_its_rows_keeps_the_batch_contract() {
    let select = |value| prop(1, "selected", value);
    let bad = || prop(1, "nonsense", Value::Null);
    let mut ui = rows_of("List", "Visible", &["ada", "bea"]);
    apply(&mut ui, &[prop(1, "selection", text("Single"))]);
    let refused = [
        select(Value::List(vec![text("bea")])),
        bad(),
        items("List", &["cyd"]),
    ];
    assert!(ui.core().apply_ops(&refused).is_err());
    ui.flush();
    assert_eq!(
        on_screen(&ui, &ROWS),
        "ada bea",
        "the rows were not reached"
    );
    assert_eq!(selected_titles(&ui), ["bea"], "the selection was");
    let refused = [select(Value::Bool(true)), items("List", &["cyd"])];
    assert!(ui.core().apply_ops(&refused).is_err());
    ui.flush();
    assert_eq!(on_screen(&ui, &ROWS), "ada bea", "nothing after it");
}

/// A row's new record names the callback that the old one did: its view stays,
/// with the widget and what was typed there, and the client is asked nothing.
#[test]
fn a_replaced_row_of_the_same_callback_keeps_its_view() {
    for way in WAYS {
        let mut ui = views_of(way);
        let (wanted, ..) = cells(&heard(&mut ui));
        attach(&mut ui, wanted[0].0, 10, "editor");
        let editor = ui.find_by_text("editor").unwrap();
        for title in ["once", "twice"] {
            let mut row = view_row(way.0, "a", 71);
            if let Value::Record(fields) = &mut row {
                fields.retain(|(name, _)| name != "title");
                fields.push(match way.0 {
                    "List" => ("title".into(), text(title)),
                    _ => ("cells".into(), Value::List(vec![text(title)])),
                });
            }
            let set = Value::List(vec![row]);
            apply(&mut ui, &[edit(&[("at", Value::Int(0)), ("set", set)])]);
            assert_eq!(ui.find_by_text("editor"), Some(editor), "{way:?}");
            assert_eq!(cells(&heard(&mut ui)), (vec![], vec![], vec![]), "{way:?}");
        }
        // It ends with the row still.
        apply(&mut ui, &[splice(way.0, 0, 1, &[])]);
        let (more, released, retired) = cells(&heard(&mut ui));
        assert_eq!((more, released), (vec![], vec![wanted[0].0]), "{way:?}");
        assert_eq!(retired, [71], "{way:?}");
    }
}

/// The same callback keeps the view only from one record of a row to its
/// next: not past another callback or none, in the same batch either (an id
/// is never used again, but a wrong client gets no old view), not for another
/// row, and not where the rows are of something else.
#[test]
fn a_callback_that_was_gone_or_is_of_another_row_keeps_no_view() {
    for way in WAYS {
        let set = |key: &str, view: Option<i64>| {
            let mut row = view_row(way.0, key, view.unwrap_or(0));
            if let (None, Value::Record(fields)) = (view, &mut row) {
                fields.retain(|(name, _)| name != "accessory" && name != "cellOptions");
            }
            record(&[("at", Value::Int(0)), ("set", Value::List(vec![row]))])
        };
        let rows = |edits: Vec<Value>| prop(1, "rows", Value::List(edits));
        let of_another = |maybe: bool| {
            let mut ops = vec![rows(vec![set("a", Some(71))])];
            if way.0 == "Table" {
                ops.push(name_column());
            }
            whole(way.0, 1, maybe, ops)
        };
        let cases = [
            (
                "past another",
                vec![rows(vec![set("a", Some(73)), set("a", Some(71))])],
                false,
            ),
            (
                "past none",
                vec![rows(vec![set("a", None), set("a", Some(71))])],
                false,
            ),
            ("another row", vec![rows(vec![set("c", Some(71))])], false),
            ("of another", of_another(false), false),
            ("of another, maybe", of_another(true), true),
            (
                "the next record",
                vec![rows(vec![set("a", Some(71))])],
                true,
            ),
        ];
        for (what, ops, stays) in cases {
            let mut ui = views_of(way);
            let (wanted, ..) = cells(&heard(&mut ui));
            attach(&mut ui, wanted[0].0, 10, "old");
            heard(&mut ui);
            apply(&mut ui, &ops);
            let (again, released, _) = cells(&heard(&mut ui));
            assert_eq!(ui.has_text("old"), stays, "{way:?}, {what}");
            let first = again.iter().any(|c| c.1 == 71);
            assert_eq!(first, !stays, "{way:?}, {what}: asked for");
            assert_eq!(released.contains(&wanted[0].0), !stays, "{way:?}, {what}");
        }
    }
}

/// A client's rows offer assistive technology a press while it listens for
/// `Activated`, and what they are asked for comes back as from a click.
#[test]
fn a_clients_rows_offer_a_press_while_it_listens() {
    use crate::protocol::{AccessibilityAction as Action, AccessibilityActions as Actions};
    for kind in ["List", "Table"] {
        let mut ops = vec![
            create(1, kind),
            name_column_of(kind),
            prop(1, "selection", text("Single")),
            prop(1, "buildRows", text("All")),
        ];
        ops.extend([items(kind, &ROWS), open(1)]);
        let mut ui = client_on(false, &ops);
        let row = |ui: &HeadlessUi, title: &str| {
            let is = |w: &crate::headless::FakeWidget| {
                w.a11y_role == Some(AccessibilityRole::ListItem)
                    && w.a11y_label.as_deref() == Some(title)
            };
            let mut all = ui.widgets.iter().filter(|(_, w)| is(w));
            *all.next().expect("a row").0
        };
        let listen = |events| Op::Listen {
            id: NodeId(1),
            events,
        };
        let id = row(&ui, "bea");
        let offered = |ui: &HeadlessUi| ui.widget(id).wave6.actions;
        assert_eq!(offered(&ui), Actions::SELECT, "{kind}");
        ui.perform_accessibility(id, Action::Press).unwrap_err();
        // It listens later, and stops: the row is the same widget.
        for _ in 0..2 {
            let events = EventMask::ACTIVATED | EventMask::SELECTION;
            apply(&mut ui, &[listen(events)]);
            assert_eq!(offered(&ui), Actions::SELECT | Actions::PRESS, "{kind}");
            heard(&mut ui);
            ui.perform_accessibility(id, Action::Press).unwrap();
            let heard = format!("{:?}", heard(&mut ui));
            assert!(heard.contains("Activated"), "{kind}: {heard}");
            assert!(heard.contains("bea"), "{kind}: {heard}");
            apply(&mut ui, &[listen(EventMask::NONE)]);
            assert_eq!(offered(&ui), Actions::SELECT, "{kind}");
        }
    }
}
