//! The rows of the `List` and `Table` composites, as an ops client edits
//! them (`WAVE6.md` §8.3).

use super::*;

fn record(fields: &[(&str, Value)]) -> Value {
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

fn apply(ui: &mut HeadlessUi, ops: &[Op]) {
    ui.core().apply_ops(ops).unwrap();
    ui.flush();
}

/// Which of `titles` are on screen: labels in a composed list, texts in
/// the cells of a native one.
fn on_screen(ui: &HeadlessUi, titles: &[&str]) -> String {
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
