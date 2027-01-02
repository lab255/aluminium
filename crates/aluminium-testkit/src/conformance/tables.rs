//! The table scenarios of `WAVE6.md` §3.9 (W6-C): a native `Table` of
//! numbered rows, driven by logical-row steps (rows named by key, never by
//! widget), so the same steps hold on the composed fallback where a backend
//! has no native table yet. The backends' expected failures name W6-F
//! (Win32, `WS-5F`), W6-G (AppKit, `WS-4G`) and W6-I (GTK, `WS-6G`).

use crate::logical_rows::RowState;
use crate::scenario::{Locator, Scenario};
use aluminium_core::components::content::{
    AfterReorder, Cell, SortOrder, Table, TableColumn, TableLayout,
};
use aluminium_core::prelude::*;
use aluminium_core::{Column, Text, TextInput};
use aluminium_core::{Key, Modifiers};

/// The table's accessible name, which the steps find it by.
const TABLE: &str = "Machines";

fn table() -> Locator {
    Locator::Label(TABLE.into())
}

/// A row's key: its test identifier.
fn key(i: u32) -> String {
    format!("m{i}")
}

/// `count` rows titled "Machine <i>", with a CPU column, keyed `m<i>`.
fn machines(items: impl Fn() -> Vec<u32> + 'static) -> Table<u32, u32> {
    Table::new(items, |i: &u32| *i)
        .label(TABLE)
        .column(
            TableColumn::new("name", "Name", |i: &u32| Cell::text(format!("Machine {i}")))
                .sort_by(|a: &u32, b: &u32| a.cmp(b)),
        )
        .column(TableColumn::new("cpu", "CPU", |i: &u32| {
            Cell::number(format!("{}%", i % 100))
        }))
        .row_test_id(|i: &u32| key(*i))
}

/// As tall as ten rows of GNOME, whose rows are the tallest.
fn window(title: &str, content: impl Fn() -> View + 'static) -> App {
    App::new().window(Window::new(title, content).size(420.0, 540.0))
}

fn keys(range: std::ops::Range<u32>) -> Vec<String> {
    range.map(key).collect()
}

/// The scenarios, in order.
pub(super) fn scenarios() -> Vec<Scenario> {
    vec![
        table_scroll(),
        table_select(),
        table_keys(),
        table_sort(),
        table_columns(),
        table_hosted_focus(),
        table_disabled(),
        table_splice_while_scrolled(),
        table_anchor(),
        table_return(),
        table_dialog_buttons(),
        table_assistive_press(),
    ]
}

/// 200 rows: a scroll to row 100 shows it at the top. (Few enough for a
/// composed fallback, which builds every row, to be read in time.)
fn table_scroll() -> Scenario {
    let shown = keys(100..108);
    let shown: Vec<&str> = shown.iter().map(String::as_str).collect();
    Scenario::new("table-scroll", || {
        window("Table scroll", || machines(|| (0..200).collect()).into())
    })
    .expect_top_rows_in_view(
        table(),
        &keys(0..8).iter().map(String::as_str).collect::<Vec<_>>(),
    )
    .scroll_table(table(), 100)
    .expect_top_rows_in_view(table(), &shown)
}

/// A click selects a row, Shift extends to a range and the platform's
/// toggle modifier adds one apart.
fn table_select() -> Scenario {
    Scenario::new("table-select", || {
        window("Table select", || {
            let selection = signal(Vec::<u32>::new());
            machines(|| (0..50).collect())
                .multi_selection(selection)
                .into()
        })
    })
    .click_row(table(), "m3", Modifiers::NONE)
    .expect_row_state(table(), "m3", RowState::SELECTED)
    .click_row(table(), "m6", Modifiers::SHIFT)
    .expect_table_selection(table(), &[(3, 4)], Some(6))
    .click_row(table(), "m9", Modifiers::PRIMARY)
    .expect_table_selection(table(), &[(3, 4), (9, 1)], Some(9))
    .expect_row_state(table(), "m8", RowState::UNSELECTED)
}

/// The arrows, Home and End move the selection; Shift-arrow extends it.
fn table_keys() -> Scenario {
    Scenario::new("table-keys", || {
        window("Table keys", || {
            let selection = signal(Vec::<u32>::new());
            machines(|| (0..200).collect())
                .multi_selection(selection)
                .into()
        })
    })
    .click_row(table(), "m2", Modifiers::NONE)
    .key(Key::ArrowDown)
    .key(Key::ArrowDown)
    .expect_table_selection(table(), &[(4, 1)], Some(4))
    .key(Key::End)
    .expect_table_selection(table(), &[(199, 1)], Some(199))
    .key(Key::Home)
    .expect_table_selection(table(), &[(0, 1)], Some(0))
    .key_with(Key::ArrowDown, Modifiers::SHIFT)
    .expect_table_selection(table(), &[(0, 2)], Some(1))
}

/// A sort orders the rows, and the selection stays with its row.
fn table_sort() -> Scenario {
    Scenario::new("table-sort", || {
        window("Table sort", || {
            let sort = signal(None::<SortOrder>);
            let selection = signal(Some(3u32));
            Column::new()
                .child(Button::new("Sort down").on_click(move || {
                    sort.set(Some(SortOrder::descending("name")));
                }))
                .child(
                    machines(|| (0..20).collect())
                        .sort(sort)
                        .selection(selection),
                )
                .into()
        })
    })
    .expect_row_state(table(), "m3", RowState::SELECTED)
    .click("Sort down")
    // The lead (m3, fourth on screen) would keep its place: m3 is row 16
    // now, past where the view can scroll to, so the view stops at the
    // end of the rows.
    .expect_end_rows_in_view(
        table(),
        &(0..20)
            .rev()
            .map(key)
            .collect::<Vec<_>>()
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    )
    .expect_table_selection(table(), &[(16, 1)], Some(16))
}

/// Moving a column moves every row's cells: the rows' titles are then
/// the first column's.
fn table_columns() -> Scenario {
    Scenario::new("table-columns", || {
        window("Table columns", || {
            let layout = signal(TableLayout::default());
            Column::new()
                .child(Button::new("CPU first").on_click(move || {
                    layout.update(|l| l.order = vec!["cpu".into(), "name".into()]);
                }))
                .child(machines(|| (0..5).collect()).layout(layout))
                .into()
        })
    })
    .expect_shown("CPU first")
    .click("CPU first")
    .expect_top_rows_in_view(table(), &["m0", "m1", "m2", "m3", "m4"])
}

/// A focused editor in a hosted cell is scrolled far away and back: its
/// text and its focus survive.
fn table_hosted_focus() -> Scenario {
    Scenario::new("table-hosted-focus", || {
        window("Table hosted focus", || {
            Table::new(|| (0..200u32).collect(), |i: &u32| *i)
                .label(TABLE)
                .column(TableColumn::new("name", "Name", |i: &u32| {
                    Cell::text(format!("Machine {i}"))
                }))
                .column(TableColumn::new("note", "Note", |i: &u32| {
                    let i = *i;
                    Cell::view(move || TextInput::new().placeholder(format!("Note {i}")))
                }))
                .row_test_id(|i: &u32| key(*i))
                .into()
        })
    })
    .focus(Locator::Placeholder("Note 2".into()))
    .type_text(Locator::Placeholder("Note 2".into()), "kept")
    .scroll_table(table(), 150)
    .scroll_table(table(), 0)
    .expect(
        Locator::Placeholder("Note 2".into()),
        crate::scenario::Expect::Text("kept".into()),
    )
    .expect(
        Locator::Placeholder("Note 2".into()),
        crate::scenario::Expect::Focused(true),
    )
}

/// A disabled row is passed by: the arrow steps over it and a click on it
/// selects nothing.
fn table_disabled() -> Scenario {
    Scenario::new("table-disabled", || {
        window("Table disabled", || {
            let selection = signal(None::<u32>);
            machines(|| (0..10).collect())
                .selection(selection)
                .disabled(|i: &u32| *i == 2)
                .into()
        })
    })
    .expect_row_state(table(), "m2", RowState::DISABLED)
    .click_row(table(), "m1", Modifiers::NONE)
    .key(Key::ArrowDown)
    .expect_row_state(table(), "m3", RowState::SELECTED)
    .click_row(table(), "m2", Modifiers::NONE)
    .expect_row_state(table(), "m3", RowState::SELECTED)
    .expect_row_state(table(), "m2", RowState::DISABLED)
}

/// Rows inserted above the view while it is scrolled: the rows in view
/// stay where they are.
fn table_splice_while_scrolled() -> Scenario {
    Scenario::new("table-splice-while-scrolled", || {
        window("Table splice", || {
            let items = signal((0..200u32).collect::<Vec<_>>());
            Column::new()
                .child(Button::new("Insert above").on_click(move || {
                    items.update(|v| {
                        v.splice(0..0, 10_000..10_010);
                    });
                }))
                .child(machines(move || items.get()))
                .into()
        })
    })
    .scroll_table(table(), 100)
    .expect_top_rows_in_view(
        table(),
        &keys(100..108)
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    )
    .click("Insert above")
    .expect_top_rows_in_view(
        table(),
        &keys(100..108)
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    )
}

/// After a reorder the lead row stays where it was on screen
/// (`AfterReorder::KeepLead`, the default).
fn table_anchor() -> Scenario {
    Scenario::new("table-anchor", || {
        window("Table anchor", || {
            let items = signal((0..200u32).collect::<Vec<_>>());
            let selection = signal(None::<u32>);
            Column::new()
                .child(Button::new("Reverse").on_click(move || {
                    items.update(|v| v.reverse());
                }))
                .child(
                    machines(move || items.get())
                        .selection(selection)
                        .after_reorder(AfterReorder::KeepLead),
                )
                .into()
        })
    })
    .scroll_table(table(), 100)
    .click_row(table(), "m105", Modifiers::NONE)
    .click("Reverse")
    .expect_row_state(table(), "m105", RowState::SELECTED)
    // m105, sixth on screen, is row 94 reversed and stays sixth: row 89
    // (m110) is at the top.
    .expect_top_rows_in_view(
        table(),
        &(103..111)
            .rev()
            .map(key)
            .collect::<Vec<_>>()
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    )
}

/// Return activates the selected rows.
fn table_return() -> Scenario {
    Scenario::new("table-return", || {
        window("Table return", || {
            let selection = signal(None::<u32>);
            let activated = signal("none".to_string());
            Column::new()
                .child(Text::dynamic(move || {
                    format!("activated {}", activated.get())
                }))
                .child(
                    machines(|| (0..10).collect())
                        .selection(selection)
                        .on_activate(move |keys: Vec<u32>| {
                            activated.set(
                                keys.iter()
                                    .map(|k| k.to_string())
                                    .collect::<Vec<_>>()
                                    .join(","),
                            );
                        }),
                )
                .into()
        })
    })
    .click_row(table(), "m4", Modifiers::NONE)
    .key(Key::Enter)
    .expect_shown("activated 4")
}

/// The buttons in a table's rows answer their shortcut, Return and Escape in
/// a dialog: those of the first row in view. A row scrolled out does not,
/// though the table keeps it ready and nothing else has its key.
fn table_dialog_buttons() -> Scenario {
    use aluminium_core::view::{show_modal_overlay, OverlayPlacement};
    Scenario::new("table-dialog-buttons", || {
        window("Table dialog buttons", || {
            let pressed = signal(String::new());
            let button = move |name: &'static str, role: ButtonRole| {
                move |i: &u32| {
                    let name = format!("{name} {i}");
                    let first = *i == 0;
                    Cell::view(move || {
                        let label = name.clone();
                        let button = Button::new(name.clone()).role(role);
                        let button = match role {
                            ButtonRole::Default => button.shortcut(Shortcut::primary('j')),
                            _ if first => button.shortcut(Shortcut::primary('k')),
                            _ => button,
                        };
                        button.on_click(move || pressed.update(|all| *all += &format!("{label}, ")))
                    })
                }
            };
            show_modal_overlay(OverlayPlacement::Center, move || {
                let table = Table::new(|| (0..20u32).collect(), |i: &u32| *i)
                    .label(TABLE)
                    .column(TableColumn::new(
                        "a",
                        "A",
                        button("ok", ButtonRole::Default),
                    ))
                    .column(TableColumn::new("b", "B", button("no", ButtonRole::Cancel)));
                Column::new().width(300.0).height(160.0).child(table).into()
            });
            Text::dynamic(move || format!("pressed {}", pressed.get()))
                .test_id("said")
                .into()
        })
    })
    .key_with(Key::Character('j'), Modifiers::PRIMARY)
    .key(Key::Enter)
    .key(Key::Escape)
    .key_with(Key::Character('k'), Modifiers::PRIMARY)
    .expect_text(Locator::test_id("said"), "pressed ok 0, ok 0, no 0, no 0, ")
    .scroll_table(table(), 2)
    .key_with(Key::Character('j'), Modifiers::PRIMARY)
    .key(Key::Enter)
    .key(Key::Escape)
    .key_with(Key::Character('k'), Modifiers::PRIMARY)
    .expect_text(
        Locator::test_id("said"),
        "pressed ok 0, ok 0, no 0, no 0, ok 2, ok 2, no 2, ",
    )
}

/// Assistive technology presses a row, which is selected alone and activated,
/// with the focus on the table: what the field that loses it says comes first.
/// The button in the next row's cell is a control of its own: its press is not
/// the row's.
fn table_assistive_press() -> Scenario {
    Scenario::new("table-assistive-press", || {
        window("Assistive table rows", || {
            let (many, log) = (signal(vec![0u32, 2]), signal(String::new()));
            let say = move |what: String| log.update(|all| *all += &what);
            let button = TableColumn::new("go", "Go", move |i: &u32| {
                let name = format!("Go {i}");
                Cell::view(move || {
                    let its = name.clone();
                    Button::new(name.clone()).on_click(move || say(format!("{its}, ")))
                })
            });
            let rows = machines(|| (0..3).collect())
                .column(button)
                .multi_selection(many)
                .on_activate(move |rows| say(format!("open {rows:?}, ")));
            let field = TextInput::new().test_id("field");
            let field = field.on_focus(move |has| {
                if !has {
                    say("left, ".to_string());
                }
            });
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::dynamic(move || format!("log {}", log.get())))
                .child(Text::dynamic(move || format!("selected {:?}", many.get())))
                .child(field)
                .child(rows)
                .into()
        })
    })
    .focus(Locator::test_id("field"))
    .press_row(table(), "m1")
    .expect_shown("log left, open [1], ")
    .expect_shown("selected [1]")
    .click("Go 2")
    .expect_shown("log left, open [1], Go 2, ")
    .expect_shown("selected [1]")
}
