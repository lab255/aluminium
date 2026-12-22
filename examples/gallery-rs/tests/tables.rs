//! The Lists page's "Build Only Visible Rows" command and the Tables page
//! (WAVE6 §3.9, §9.5): the two ways of building a list put their rows at
//! the same frames (the headless half of `lists-pair`), and the Tables
//! page selects, sorts, scrolls and activates, with a native table and
//! through the fallback where the backend has none, printing no warning.

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod gallery;
mod support;

use aluminium::components::content::take_rows_warnings;
use aluminium::headless::{headless_capabilities, HeadlessUi};
use aluminium::runtime::UiCore;
use aluminium::{PointerButton, Rect, WidgetId, WidgetKind};
use gallery::Destination;
use support::{go, mount, W};

/// The Lists page's rows by title, as each list built them.
const LISTS: [(&str, &[&str]); 3] = [
    ("Mailboxes", &["Inbox", "Drafts", "Sent", "Archive"]),
    (
        "Files",
        &["Report.pdf", "Notes.txt", "Photo.png", "Budget.xlsx"],
    ),
    ("Events", &["Design review", "Release notes", "Weekly sync"]),
];

/// A table labelled `label`.
fn table(ui: &HeadlessUi, label: &str) -> Option<WidgetId> {
    ui.widgets
        .iter()
        .find(|(_, w)| w.kind == WidgetKind::Table && w.a11y_label.as_deref() == Some(label))
        .map(|(id, _)| *id)
}

/// The frames of list `label`'s rows, top to bottom, in window points.
fn row_frames(ui: &HeadlessUi, label: &str, titles: &[&str]) -> Vec<Rect> {
    if let Some(id) = table(ui, label) {
        let t = ui.table(id);
        let f = ui.absolute_frame(id);
        return (0..titles.len() as u32)
            .map(|i| {
                let y = f.y + (t.top_of(i) - t.offset()) as f32;
                Rect::new(f.x, y, f.width, t.height_of(i))
            })
            .collect();
    }
    titles
        .iter()
        .map(|title| {
            let named = format!("{title}, ");
            let (id, _) = ui
                .widgets
                .iter()
                .find(|(id, w)| {
                    !ui.is_hidden(**id)
                        && w.a11y_label
                            .as_deref()
                            .is_some_and(|l| l == *title || l.starts_with(&named))
                })
                .unwrap_or_else(|| panic!("no row {title:?} in {label}"));
            ui.absolute_frame(*id)
        })
        .collect()
}

fn toggle_visible_rows(ui: &mut HeadlessUi) {
    ui.choose_menu_item(&["View", "Build Only Visible Rows"])
        .expect("the command");
}

#[test]
fn built_either_way_the_lists_rows_have_the_same_frames() {
    take_rows_warnings();
    let mut ui = mount();
    go(&mut ui, Destination::Lists);
    let composed: Vec<Vec<Rect>> = LISTS
        .iter()
        .map(|(label, titles)| {
            assert!(table(&ui, label).is_none(), "{label} is composed");
            row_frames(&ui, label, titles)
        })
        .collect();
    toggle_visible_rows(&mut ui);
    assert!(ui.find_by_test_id("nav.lists").is_some());
    for ((label, titles), composed) in LISTS.iter().zip(&composed) {
        assert!(
            table(&ui, label).is_some(),
            "{label} builds only what is in view"
        );
        let native = row_frames(&ui, label, titles);
        for (i, (c, n)) in composed.iter().zip(&native).enumerate() {
            let near = |a: f32, b: f32| (a - b).abs() < 0.5;
            assert!(
                near(c.x, n.x)
                    && near(c.y, n.y)
                    && near(c.width, n.width)
                    && near(c.height, n.height),
                "{label} row {i}: composed {c:?}, visible {n:?}"
            );
        }
    }
    assert_eq!(take_rows_warnings(), Vec::<String>::new(), "no warning");
    // And back.
    toggle_visible_rows(&mut ui);
    assert!(table(&ui, "Mailboxes").is_none());
}

/// The gallery, headless, with or without native tables.
fn mount_with_tables(tables: bool) -> HeadlessUi {
    let mut capabilities = headless_capabilities();
    capabilities.tables = tables;
    let mut ui = HeadlessUi::from_core(UiCore::new(gallery::app()), capabilities);
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    ui
}

fn show_tables(ui: &mut HeadlessUi) {
    go(ui, Destination::Lists);
    ui.choose_menu_item(&["View", "Show Tables"])
        .expect("the command");
    assert!(ui.find_by_test_id("nav.tables").is_some());
}

/// Press on the visible widget showing exactly `text`, `clicks` times.
fn press_text(ui: &mut HeadlessUi, text: &str, clicks: u32) {
    let (id, _) = ui
        .widgets
        .iter()
        .find(|(id, w)| w.text == text && !ui.is_hidden(**id))
        .unwrap_or_else(|| panic!("no visible {text:?}"));
    let f = ui.absolute_frame(*id);
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    for n in 1..=clicks {
        ui.pointer_down_with(W, x, y, PointerButton::Primary, Default::default(), n);
        ui.pointer_up(W, x, y, PointerButton::Primary);
    }
}

#[test]
fn the_tables_page_sorts_selects_scrolls_and_opens_with_a_native_table() {
    take_rows_warnings();
    let mut ui = mount_with_tables(true);
    show_tables(&mut ui);
    let id = table(&ui, "Processes").expect("a native table");
    let t = ui.table(id);
    let model = t.model.clone().expect("a model");
    assert!(model.header);
    assert_eq!(model.columns.len(), 4);
    assert!(model.sort.is_some(), "the sort mark");
    // Sorted by % CPU, descending: the busiest first.
    assert_eq!(t.row(0).unwrap().cells[2].text, "99.9");
    assert_eq!(t.count, 10_000);
    assert!(t.rows().count() < 100, "only the rows in view are built");
    assert!(!t.selection.is_empty(), "the preselected rows");
    // Row 5,000, by the button.
    ui.click("Go to Row 5,000");
    let top = ui.table(id).visible().unwrap().first;
    assert_eq!(top, 4_999);
    // A double-click opens the row.
    ui.double_click_row(id, 5_000);
    let name = ui.table(id).row(5_000).unwrap().cells[0].text.clone();
    assert!(ui.has_text(&format!("Opened {name}")), "{name}");
    // A click on the Name header sorts by name.
    ui.click_table_header(id, ui.table(id).model.clone().unwrap().columns[0].id);
    assert_eq!(ui.table(id).row(0).map(|r| r.cells[0].text.clone()), None);
    ui.scroll_table_to(id, 0);
    assert_eq!(
        ui.table(id).row(0).unwrap().cells[0].text,
        "Calendar Helper 1"
    );
    // The empty table shows its empty state.
    assert!(ui.has_text("No Downloads"));
    assert_eq!(take_rows_warnings(), Vec::<String>::new(), "no warning");
}

#[test]
fn without_native_tables_the_tables_page_is_composed_and_still_selects_and_opens() {
    take_rows_warnings();
    let mut ui = mount_with_tables(false);
    show_tables(&mut ui);
    assert!(table(&ui, "Processes").is_none(), "the fallback");
    // The busiest row first; a click selects it, a double-click opens it.
    let first = "Notes Helper 4";
    assert!(ui.has_text(first), "sorted by % CPU, descending");
    press_text(&mut ui, first, 2);
    assert!(ui.has_text(&format!("Opened {first}")));
    assert!(ui.has_text("No Downloads"));
    // The one warning is §3.3's: 10,000 rows built where the backend has
    // no native table (every native backend until W6-F, G and I).
    let warnings = take_rows_warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("no native table"), "{warnings:?}");
}
