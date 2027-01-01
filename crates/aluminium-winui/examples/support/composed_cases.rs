//! What this backend has no widget of its own for, and the core makes of others, for
//! `content_probe`: `composed`, a cell grid and a table.

use aluminium::components::content::{Cell, Table, TableColumn};

use windows::Win32::UI::Accessibility::{TreeScope_Descendants, UIA_NamePropertyId};

use super::*;

fn view() -> View {
    let console = CellGridHandle::new();
    console.sender().update(|frame| {
        frame.put(0, 0, "$ cargo test", CellStyle::new());
        frame.put(1, 0, "ok", CellStyle::new());
    });
    let rows = || vec!["first".to_string(), "second".into()];
    let column =
        |id: &str, title: &str| TableColumn::new(id, title, |row: &String| Cell::text(row.clone()));
    Column::new()
        .padding(20.0)
        .spacing(10.0)
        .child(CellGrid::new(&console).label("Console").height(120.0))
        .child(Table::new(rows, |row: &String| row.clone()).column(column("name", "Name")))
        .into()
}

pub fn composed() {
    let window = Window::new("Content", view).size(420.0, 420.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        for text in ["$ cargo test", "ok", "Name", "first", "second"] {
            let shows = || unsafe {
                let name = windows::Win32::System::Variant::VARIANT::from(text);
                let named = d
                    .automation
                    .CreatePropertyCondition(UIA_NamePropertyId, &name);
                let found = named.and_then(|c| d.root.FindFirst(TreeScope_Descendants, &c));
                found.is_ok()
            };
            check(&format!("it shows {text}"), wait(shows), ());
        }
        d.look("composed");
    });
    check("the app ends well", done.is_ok(), done);
}
