//! The way outwards from a widget in a table's cell: a cell's content is a
//! layout root of its own, and still in all that its table is in.

use crate::components::content::{Cell, Table, TableColumn};
use crate::headless::HeadlessUi;
use crate::protocol::{WidgetId, WidgetKind};
use crate::reactive::signal;
use crate::runtime::context::{hold_anchor, CurrentCoreGuard};
use crate::runtime::focus::collect_focusable;
use crate::theme::Theme;
use crate::view::{Button, Column, Dyn, Scroll, Surface, Text, TextInput};
use crate::{App, FocusHandle, View, Window, WindowId};
use std::rc::Rc;

fn run(theme: Theme, width: f32, height: f32, view: impl Fn() -> View + 'static) -> HeadlessUi {
    let window = Window::new("t", view).size(width, height);
    HeadlessUi::new(App::new().window(window).theme(theme))
}

fn tables(ui: &HeadlessUi) -> Vec<WidgetId> {
    let all = ui.widgets.iter();
    let tables = all.filter(|(_, w)| w.kind == WidgetKind::Table);
    tables.map(|(id, _)| *id).collect()
}

/// Fields in a table in a cell of a table: `outer` rows of one, each of two
/// rows with a field.
fn tables_in_a_table(outer: u32) -> View {
    let inner = |row: u32| {
        let field = move |at: &u32| {
            let name = format!("field {row}.{at}");
            Cell::view(move || TextInput::new().test_id(name.clone()))
        };
        let table = Table::new(|| vec![0u32, 1], |at: &u32| *at);
        let table = table.column(TableColumn::new("field", "Field", field));
        Column::new().width(200.0).height(120.0).child(table)
    };
    Table::new(move || (0..outer).collect::<Vec<_>>(), |row: &u32| *row)
        .column(TableColumn::new("rows", "Rows", move |row: &u32| {
            let row = *row;
            Cell::view(move || inner(row))
        }))
        .into()
}

/// A widget is in every table round it, not only in the nearest: the outer
/// table's row stays while the focus, or an open popover's anchor, is in the
/// table in its cell.
#[test]
fn a_table_in_a_cell_holds_the_row_it_is_in() {
    for popover in [false, true] {
        let mut ui = run(Theme::macos(), 400.0, 300.0, || tables_in_a_table(200));
        let field = ui.find_by_test_id("field 0.1").expect("built");
        let core = ui.core().clone();
        let outer = tables(&ui)
            .into_iter()
            .find(|t| ui.table(*t).rows().count() > 2);
        let outer = outer.expect("the one of more rows than two");
        let open = Rc::new(std::cell::Cell::new(popover));
        if popover {
            let _core = CurrentCoreGuard::enter(&core.inner);
            let open = open.clone();
            hold_anchor(field, Rc::new(move || open.get()));
        } else {
            ui.focus(field);
        }
        ui.flush();
        ui.scroll_table_to(outer, 150);
        assert!(ui.widgets.contains_key(&field), "popover {popover}: held");
        assert!(ui.find_by_test_id("field 5.1").is_none(), "others go");
        if !popover {
            assert_eq!(ui.focused(), Some(field));
        }
    }
}

/// A field destroyed with the focus on it, alone in its table's cell or with
/// the inner table it is in, holds no row: the row shows new data, at once
/// or when the user comes back to it.
#[test]
fn a_destroyed_field_holds_no_row() {
    for (nested, away) in [(false, false), (false, true), (true, false), (true, true)] {
        let what = format!("nested {nested}, away {away}");
        let (version, there) = (signal(0u32), signal(true));
        let mut ui = run(Theme::macos(), 400.0, 300.0, move || {
            let rows = move || (0..200u32).map(|row| (row, version.get())).collect();
            let cell = move |(row, version): &(u32, u32)| {
                let (row, version) = (*row, *version);
                Cell::view(move || {
                    let field = move || -> View {
                        let field = move || TextInput::new().test_id(format!("field {row}"));
                        match (there.get(), nested) {
                            (false, _) => Text::new("no field").into(),
                            (true, false) => field().into(),
                            (true, true) => {
                                let table = Table::new(|| vec![0u32], |at: &u32| *at);
                                let table =
                                    table.column(TableColumn::new("f", "F", move |_: &u32| {
                                        Cell::view(field)
                                    }));
                                Column::new().width(200.0).height(80.0).child(table).into()
                            }
                        }
                    };
                    let text = Text::new(format!("row {row} version {version}"));
                    let field = Column::new()
                        .width(200.0)
                        .height(80.0)
                        .child(Dyn::new(field));
                    Column::new().child(text).child(field)
                })
            };
            Table::new(rows, |row: &(u32, u32)| row.0)
                .column(TableColumn::new("rows", "Rows", cell))
                .into()
        });
        let outer = tables(&ui)
            .into_iter()
            .max_by_key(|t| ui.table(*t).rows().count());
        let outer = outer.expect("a table");
        let field = ui.find_by_test_id("field 0").expect("built");
        ui.focus(field);
        ui.flush();
        there.set(false);
        ui.flush();
        assert!(!ui.widgets.contains_key(&field), "{what}: gone");
        if away {
            ui.scroll_table_to(outer, 150);
            assert!(!ui.has_text("row 0 version 0"), "{what}: let go");
        }
        version.set(1);
        ui.flush();
        if away {
            ui.scroll_table_to(outer, 0);
        }
        assert!(ui.has_text("row 0 version 1"), "{what}");
        assert!(!ui.has_text("row 0 version 0"), "{what}: no old data");
    }
}

/// One widget of a row destroyed leaves the row to the focus on another.
#[test]
fn a_destroyed_widget_leaves_the_row_to_the_focused_one() {
    let there = signal(true);
    let mut ui = run(Theme::macos(), 400.0, 300.0, move || {
        let cell = move |row: &u32| {
            let row = *row;
            Cell::view(move || {
                let first = move || -> View {
                    match there.get() {
                        true => TextInput::new().test_id(format!("first {row}")).into(),
                        false => Text::new("gone").into(),
                    }
                };
                let second = TextInput::new().test_id(format!("second {row}"));
                Column::new().child(Dyn::new(first)).child(second)
            })
        };
        Table::new(|| (0..200u32).collect::<Vec<_>>(), |row: &u32| *row)
            .column(TableColumn::new("rows", "Rows", cell))
            .into()
    });
    let first = ui.find_by_test_id("first 0").expect("built");
    let second = ui.find_by_test_id("second 0").expect("built");
    ui.focus(first);
    ui.focus(second);
    there.set(false);
    ui.flush();
    assert!(!ui.widgets.contains_key(&first));
    let table = tables(&ui)[0];
    ui.scroll_table_to(table, 150);
    assert_eq!(ui.focused(), Some(second), "still held");
}

/// An anchor in a cell is out of view when its table is scrolled past it, or
/// is itself scrolled away: no popover points at it.
#[test]
fn a_popover_does_not_open_at_a_cell_scrolled_out_of_view() {
    for way in ["in view", "table", "page"] {
        let anchor = FocusHandle::new();
        let at = anchor.clone();
        let mut ui = run(Theme::macos(), 400.0, 300.0, move || {
            let at = at.clone();
            let table = Table::new(|| (0..200u32).collect::<Vec<_>>(), |row: &u32| *row);
            let table = table.column(TableColumn::new("b", "B", move |row: &u32| {
                let (row, at) = (*row, at.clone());
                Cell::view(move || {
                    let button = Button::new(format!("row {row}"));
                    match row {
                        0 => button.focus_handle(&at),
                        _ => button,
                    }
                })
            }));
            let page = Column::new()
                .child(Column::new().height(200.0).child(table))
                .child(Surface::new().min_height(900.0));
            Scroll::new(page).test_id("page").into()
        });
        let button = anchor.widget().expect("built");
        match way {
            // The focus keeps the row built.
            "table" => {
                ui.focus(button);
                ui.flush();
                let table = tables(&ui)[0];
                ui.scroll_table_to(table, 100);
            }
            "page" => {
                let page = ui.find_by_test_id("page").unwrap();
                ui.scroll_to(page, 0.0, 400.0);
            }
            _ => {}
        }
        assert_eq!(anchor.widget(), Some(button), "{way}: still built");
        let out = ui.core().inner.borrow().tree.scrolled_out(button);
        assert_eq!(out, way != "in view", "{way}");
    }
}

/// The controls in document order, as Tab goes, have those in a table's
/// cells after the table, by row and then by column.
#[test]
fn the_order_of_controls_goes_through_a_tables_cells() {
    let rows = signal(vec![1u32, 2]);
    let mut ui = run(Theme::macos(), 400.0, 300.0, move || {
        let field = |column: &'static str| {
            move |row: &u32| {
                let name = format!("{column}{row}");
                Cell::view(move || TextInput::new().test_id(name.clone()))
            }
        };
        let table = Table::new(move || rows.get(), |row: &u32| *row)
            .column(TableColumn::new("a", "A", field("a")))
            .column(TableColumn::new("b", "B", field("b")));
        Column::new()
            .child(TextInput::new().test_id("before"))
            .child(table)
            .child(TextInput::new().test_id("after"))
            .into()
    });
    // A row put in later is built last, and shown first.
    rows.set(vec![0, 1, 2]);
    ui.flush();
    let order = {
        let inner = ui.core().inner.borrow();
        let (tree, mut out) = (&inner.tree, Vec::new());
        let root = tree.window(WindowId(1)).unwrap().root;
        collect_focusable(tree, root, &mut out);
        out
    };
    let table = tables(&ui)[0];
    let id = |name: &str| ui.find_by_test_id(name).unwrap();
    let mut expected = vec![id("before"), table];
    expected.extend(["a0", "b0", "a1", "b1", "a2", "b2", "after"].map(id));
    assert_eq!(order, expected);
}

/// A cell is mounted there and then, whatever is built early around it: what
/// is asked in it has its turns in it. (The core mounts one for an event or a
/// batch, which no builder is around; the rule is that of every root.)
#[test]
fn a_cell_has_its_own_turns() {
    use crate::protocol::{CellKey, ColumnId, Mutation, RowId};
    use crate::runtime::{held, mount::mount_cell};
    use crate::theme::ThemeScope;
    use crate::view::{WebView, WebViewHandle};
    let ui = run(Theme::macos(), 400.0, 300.0, || {
        let cell = |_: &u32| Cell::text("cell");
        let table = Table::new(|| vec![0u32], |at: &u32| *at);
        table.column(TableColumn::new("a", "A", cell)).into()
    });
    let core = ui.core().inner.clone();
    let key = CellKey::new(tables(&ui)[0], RowId(900), ColumnId(0), 1);
    let web = WebViewHandle::new();
    let asks = |web: &WebViewHandle, text: &'static str| -> View {
        let web = web.clone();
        let build = move || {
            assert!(web.post_message(text));
            Text::new(text)
        };
        ThemeScope::modify_with(|_| {}, build).into()
    };
    let content = Rc::new(move || {
        let then = web.clone();
        Column::new()
            .child(WebView::new("about:blank").handle(&web))
            .child(asks(&web, "initialize"))
            .child(Dyn::new(move || asks(&then, "render")))
            .into()
    });
    let (root, held) = held::during(|| mount_cell(&core, key, None, content));
    assert!(root.is_some());
    // As for a builder that panicked.
    drop(held);
    let batch = ui.core().flush();
    let sent = batch.iter().filter_map(|m| match m {
        Mutation::PostWebMessage { message, .. } => Some(message.as_str()),
        _ => None,
    });
    assert_eq!(sent.collect::<Vec<_>>(), ["initialize", "render"]);
}
