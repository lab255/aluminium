//! The Notes showcase, headless, under each platform's design system
//! (`docs/design/WAVE4B.md` §3.3 acceptance):
//!
//! * the scenario: create a note, type a title, search for it, delete it,
//!   confirm, undo, asserting the list and the selection after each step;
//! * Delete is never the default, Escape cancels, and with "Don't ask
//!   again" set Delete skips the alert and still offers Undo;
//! * at compact width the app is one column, and Back returns to the list
//!   with the selection kept;
//! * `command_reachability`: every command is reachable from a toolbar, a
//!   menu or a context menu;
//! * every interactive node of every scene has an accessible name, and
//!   each scene's accessibility tree matches its snapshot in `tests/a11y/`.

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod notes;

use aluminium::components::shell::{command_reachability, declared_commands};
use aluminium::headless::{headless_capabilities, HeadlessUi};
use aluminium::protocol::{Event, NativeMenuEntry, ToolbarItemKind};
use aluminium::runtime::UiCore;
use aluminium::{App, Key, Modifiers, WidgetId, WidgetKind, WindowId};
use aluminium_testkit::polish::{Preset, PresetMetrics};
use notes::Notes;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

const WINDOW: WindowId = WindowId(1);

/// Mount `app` under `preset`: its theme (palette, layout table, idiom)
/// and its metrics, so the platform's behavioural conventions follow it.
fn mount(app: App, preset: Preset) -> HeadlessUi {
    let core = UiCore::new(app.theme(preset.theme()));
    core.set_metrics(PresetMetrics::new(preset));
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    ui
}

/// The app with its state, for assertions on the state.
fn notes_app() -> (Notes, App) {
    let state = Notes::new();
    let app = notes::app_in(state.clone(), None);
    (state, app)
}

/// The titles of the rows the note list shows, in order.
fn list_titles(state: &Notes) -> Vec<String> {
    aluminium::untrack(|| state.visible())
        .iter()
        .map(|n| n.display_title())
        .collect()
}

fn selected_title(state: &Notes) -> Option<String> {
    aluminium::untrack(|| state.selected_note()).map(|n| n.display_title())
}

fn by_id(ui: &HeadlessUi, test_id: &str) -> WidgetId {
    ui.find_by_test_id(test_id)
        .unwrap_or_else(|| panic!("no widget {test_id:?} in:\n{}", ui.texts().join("\n")))
}

/// The visible widget showing `text`, if any.
fn visible(ui: &HeadlessUi, text: &str) -> bool {
    ui.widgets
        .iter()
        .any(|(id, w)| w.text == text && !ui.is_hidden(*id))
}

/// The list row (a sidebar destination or a note) titled `title`.
fn row(ui: &HeadlessUi, title: &str) -> WidgetId {
    let mut hits: Vec<(u64, WidgetId)> = ui
        .widgets
        .iter()
        .filter(|(id, w)| {
            ui.core().polish_tag(**id) == Some("list.row")
                && w.a11y_label.as_deref() == Some(title)
                && !ui.is_hidden(**id)
        })
        .map(|(id, w)| (w.order, *id))
        .collect();
    hits.sort();
    hits.first()
        .unwrap_or_else(|| panic!("no row {title:?} in:\n{}", ui.texts().join("\n")))
        .1
}

/// Click the middle of the row titled `title`, through the pointer.
fn click_row(ui: &mut HeadlessUi, title: &str) {
    let id = row(ui, title);
    let f = ui.absolute_frame(id);
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    ui.pointer_down(WINDOW, x, y, aluminium::PointerButton::Primary);
    ui.pointer_up(WINDOW, x, y, aluminium::PointerButton::Primary);
}

/// Click the visible button titled `title` (the last one created, which is
/// the frontmost: a dialog's over the window's).
fn click_button(ui: &mut HeadlessUi, title: &str) {
    let mut hits: Vec<(u64, WidgetId)> = ui
        .widgets
        .iter()
        .filter(|(id, w)| w.kind == WidgetKind::Button && w.text == title && !ui.is_hidden(**id))
        .map(|(id, w)| (w.order, *id))
        .collect();
    hits.sort();
    let (_, id) = *hits
        .last()
        .unwrap_or_else(|| panic!("no visible button {title:?}"));
    ui.click_id(id);
}

/// Press `key` with `modifiers` in the window, routed as the contract
/// says (focused widget, key equivalents, button roles).
fn press(ui: &mut HeadlessUi, key: Key, modifiers: Modifiers) {
    ui.press_key(WINDOW, key, modifiers);
}

/// Type `text` into the toolbar's search field.
fn toolbar_search(ui: &mut HeadlessUi, text: &str) {
    let item = ui.windows[&WINDOW]
        .toolbar
        .as_ref()
        .expect("a toolbar")
        .items
        .iter()
        .find(|i| matches!(i.kind, ToolbarItemKind::Search { .. }))
        .expect("a search item")
        .id;
    ui.deliver(Event::ToolbarSearchChanged {
        window: WINDOW,
        item,
        text: text.into(),
    });
}

/// Choose the toolbar item titled `title`.
fn toolbar_click(ui: &mut HeadlessUi, title: &str) {
    let item = ui.windows[&WINDOW]
        .toolbar
        .as_ref()
        .expect("a toolbar")
        .items
        .iter()
        .find(|i| i.title == title)
        .unwrap_or_else(|| panic!("no toolbar item {title:?}"));
    assert!(item.enabled, "toolbar item {title:?} is disabled");
    let id = item.id;
    ui.deliver(Event::ToolbarAction {
        window: WINDOW,
        item: id,
    });
}

/// The delete confirmation is showing (the suppression checkbox makes it
/// an in-window dialog on every platform).
fn alert_shown(ui: &HeadlessUi) -> bool {
    visible(ui, "Don’t ask again")
}

#[test]
fn create_search_delete_confirm_and_undo_under_every_idiom() {
    for preset in Preset::ALL {
        let (state, app) = notes_app();
        let mut ui = mount(app, preset);
        let at = |step: &str| format!("{preset}: {step}");
        assert_eq!(
            list_titles(&state),
            [
                "Design review",
                "Release notes",
                "Offsite ideas",
                "Hiring loop",
                "Quarterly goals"
            ],
            "{}",
            at("initial list")
        );
        assert_eq!(selected_title(&state).as_deref(), Some("Design review"));

        // Create: the New Note shortcut (⌘N / Ctrl+N).
        press(&mut ui, Key::Character('n'), Modifiers::PRIMARY);
        assert_eq!(
            list_titles(&state).first().map(String::as_str),
            Some("New Note"),
            "{}",
            at("after New Note")
        );
        assert_eq!(list_titles(&state).len(), 6, "{}", at("after New Note"));
        assert_eq!(
            selected_title(&state).as_deref(),
            Some("New Note"),
            "{}",
            at("New Note selects the note")
        );

        // Type a title in the editor.
        let title = by_id(&ui, "editor.title");
        ui.type_text(title, "Zebra crossing");
        assert_eq!(
            list_titles(&state).first().map(String::as_str),
            Some("Zebra crossing"),
            "{}",
            at("after typing the title")
        );
        assert!(visible(&ui, "Zebra crossing"), "{}", at("row shows it"));
        assert_eq!(
            selected_title(&state).as_deref(),
            Some("Zebra crossing"),
            "{}",
            at("selection kept while typing")
        );

        // Search for it.
        toolbar_search(&mut ui, "zebra");
        assert_eq!(
            list_titles(&state),
            ["Zebra crossing"],
            "{}",
            at("search results")
        );
        assert_eq!(
            selected_title(&state).as_deref(),
            Some("Zebra crossing"),
            "{}",
            at("selection kept by the search")
        );

        // Delete it: the toolbar's Delete asks first.
        toolbar_click(&mut ui, "Delete");
        assert!(alert_shown(&ui), "{}", at("Delete asks"));
        assert!(visible(&ui, "Delete “Zebra crossing”?"), "{}", at("titled"));
        assert_eq!(list_titles(&state).len(), 1, "{}", at("not deleted yet"));

        // Confirm.
        click_button(&mut ui, "Delete");
        assert!(!alert_shown(&ui), "{}", at("alert closed"));
        assert!(list_titles(&state).is_empty(), "{}", at("after delete"));
        assert_eq!(selected_title(&state), None, "{}", at("nothing left"));
        assert!(
            visible(&ui, "No Results for “zebra”"),
            "{}",
            at("empty search state")
        );
        assert!(visible(&ui, "Note moved to Trash"), "{}", at("toast"));
        let trashed = aluminium::untrack(|| state.notes.get())
            .into_iter()
            .find(|n| n.title == "Zebra crossing")
            .expect("in the Trash");
        assert_eq!(trashed.folder, notes::TRASH, "{}", at("in the Trash"));

        // Undo.
        click_button(&mut ui, "Undo");
        assert_eq!(
            list_titles(&state),
            ["Zebra crossing"],
            "{}",
            at("after Undo")
        );
        assert_eq!(
            selected_title(&state).as_deref(),
            Some("Zebra crossing"),
            "{}",
            at("Undo selects it again")
        );
        assert!(!visible(&ui, "Note moved to Trash"), "{}", at("toast gone"));

        // Clearing the search shows the folder again, with the note.
        toolbar_search(&mut ui, "");
        assert_eq!(list_titles(&state).len(), 6, "{}", at("search cleared"));
        assert_eq!(
            list_titles(&state).first().map(String::as_str),
            Some("Zebra crossing")
        );
    }
}

#[test]
fn delete_is_never_the_default_and_escape_cancels() {
    for preset in Preset::ALL {
        let (state, app) = notes_app();
        let mut ui = mount(app, preset);
        toolbar_click(&mut ui, "Delete");
        assert!(alert_shown(&ui), "{preset}: Delete asks");

        // Return chooses the default action, and there is none.
        press(&mut ui, Key::Enter, Modifiers::NONE);
        assert_eq!(
            list_titles(&state).len(),
            5,
            "{preset}: Return must not delete"
        );

        // Escape chooses Cancel.
        if !alert_shown(&ui) {
            toolbar_click(&mut ui, "Delete");
        }
        press(&mut ui, Key::Escape, Modifiers::NONE);
        assert!(!alert_shown(&ui), "{preset}: Escape closes the alert");
        assert_eq!(list_titles(&state).len(), 5, "{preset}: Escape cancels");
        assert_eq!(
            selected_title(&state).as_deref(),
            Some("Design review"),
            "{preset}: selection kept"
        );

        // The Delete button is drawn destructive and is not the default.
        toolbar_click(&mut ui, "Delete");
        let delete = ui
            .widgets
            .iter()
            .filter(|(id, w)| {
                w.kind == WidgetKind::Button && w.text == "Delete" && !ui.is_hidden(**id)
            })
            .max_by_key(|(_, w)| w.order)
            .map(|(id, _)| *id)
            .expect("the dialog's Delete");
        assert_eq!(
            ui.widgets[&delete].button_role,
            aluminium::ButtonRole::Destructive,
            "{preset}: Delete is destructive, so never the default"
        );
    }
}

#[test]
fn dont_ask_again_skips_the_alert_and_still_offers_undo() {
    for preset in Preset::ALL {
        let (state, app) = notes_app();
        let mut ui = mount(app, preset);
        toolbar_click(&mut ui, "Delete");
        ui.toggle("Don’t ask again");
        click_button(&mut ui, "Delete");
        assert_eq!(list_titles(&state).len(), 4, "{preset}: first delete");
        // Let the first toast go.
        ui.advance_timers(aluminium::components::shell::DEFAULT_TOAST_TIMEOUT_MS);
        assert!(
            !aluminium::untrack(|| state.confirm_delete.get()),
            "{preset}: the setting follows the checkbox"
        );
        assert_eq!(
            selected_title(&state).as_deref(),
            Some("Release notes"),
            "{preset}: the next note is selected"
        );

        // The second delete does not ask.
        press(&mut ui, Key::Delete, Modifiers::NONE);
        assert!(!alert_shown(&ui), "{preset}: no alert once suppressed");
        assert_eq!(list_titles(&state).len(), 3, "{preset}: second delete");
        assert!(visible(&ui, "Note moved to Trash"), "{preset}: toast");

        // And it can still be undone.
        let undo_all = ui
            .widgets
            .iter()
            .filter(|(id, w)| w.text == "Undo" && !ui.is_hidden(**id))
            .count();
        assert!(undo_all >= 1, "{preset}: Undo offered");
        click_button(&mut ui, "Undo");
        assert_eq!(
            selected_title(&state).as_deref(),
            Some("Release notes"),
            "{preset}: Undo restores and selects"
        );
    }
}

#[test]
fn the_delete_key_in_a_text_field_edits_the_text() {
    // The focused control has first claim on a key (BACKEND_CONTRACT.md,
    // "Keyboard dispatch"): Delete in the editor must not delete the note.
    for preset in Preset::ALL {
        let (state, app) = notes_app();
        let mut ui = mount(app, preset);
        let body = by_id(&ui, "editor.body");
        ui.focus(body);
        press(&mut ui, Key::Delete, Modifiers::NONE);
        assert!(!alert_shown(&ui), "{preset}: no alert from the editor");
        assert_eq!(list_titles(&state).len(), 5, "{preset}: nothing deleted");
    }
}

#[test]
fn compact_width_is_one_column_and_back_keeps_the_selection() {
    for preset in Preset::ALL {
        let (state, app) = notes_app();
        let mut ui = mount(app, preset);
        let (w, h) = notes::MIN_SIZE;
        ui.resize(WINDOW, w, h);

        // One column: the list, no editor, the sidebar collapsed behind a
        // button.
        assert!(visible(&ui, "Release notes"), "{preset}: the list shows");
        assert!(
            ui.find_by_test_id("editor.title").is_none()
                || ui.is_hidden(by_id(&ui, "editor.title")),
            "{preset}: no editor beside the list"
        );
        assert!(!visible(&ui, "Library"), "{preset}: the sidebar collapsed");

        // Choosing a note shows the editor, with Back.
        click_row(&mut ui, "Release notes");
        assert_eq!(selected_title(&state).as_deref(), Some("Release notes"));
        let back = by_id(&ui, "nav.back");
        assert!(!ui.is_hidden(back), "{preset}: Back shows");
        assert!(
            !ui.is_hidden(by_id(&ui, "editor.title")),
            "{preset}: the editor shows"
        );
        assert!(!visible(&ui, "Offsite ideas"), "{preset}: the list hides");

        // Back returns to the list with the selection kept.
        ui.click_id(back);
        assert!(visible(&ui, "Offsite ideas"), "{preset}: the list again");
        assert_eq!(
            selected_title(&state).as_deref(),
            Some("Release notes"),
            "{preset}: selection kept"
        );

        // Widening restores the three panes.
        ui.resize(WINDOW, notes::DEFAULT_SIZE.0, notes::DEFAULT_SIZE.1);
        assert!(visible(&ui, "Library"), "{preset}: the sidebar is back");
        assert!(!ui.is_hidden(by_id(&ui, "editor.title")));
    }
}

#[test]
fn choosing_a_folder_shows_its_notes_and_counts() {
    let (state, app) = notes_app();
    let mut ui = mount(app, Preset::MacOS);
    click_row(&mut ui, "Recipes");
    assert_eq!(list_titles(&state), ["Sourdough", "Weeknight dal"]);
    assert_eq!(selected_title(&state), None, "the selection is not here");
    assert!(visible(&ui, "No Note Selected"));
    click_row(&mut ui, "All Notes");
    assert_eq!(list_titles(&state).len(), 11);
    click_row(&mut ui, "Trash");
    assert!(list_titles(&state).is_empty());
    assert!(visible(&ui, "No Notes"));
    // The empty state's action creates a note, in the default folder.
    click_button(&mut ui, "New Note");
    let note = aluminium::untrack(|| state.selected_note()).expect("a new note");
    assert_eq!(note.folder, 1, "the default folder is Work");
    assert_eq!(
        aluminium::untrack(|| state.place.get()),
        Some(notes::Place::Folder(1))
    );
}

#[test]
fn sort_setting_reorders_the_list() {
    let (state, app) = notes_app();
    let _ui = mount(app, Preset::MacOS);
    state.sort_by.set(2);
    assert_eq!(
        list_titles(&state),
        [
            "Design review",
            "Hiring loop",
            "Offsite ideas",
            "Quarterly goals",
            "Release notes"
        ]
    );
    state.sort_by.set(0);
    assert_eq!(list_titles(&state)[0], "Design review");
}

#[test]
fn find_reveals_and_focuses_the_search_bar() {
    let (state, app) = notes_app();
    let mut ui = mount(app, Preset::MacOS);
    assert!(ui.find_by_test_id("list.search").is_none());
    press(&mut ui, Key::Character('f'), Modifiers::PRIMARY);
    let field = by_id(&ui, "list.search");
    assert_eq!(ui.focused(), Some(field), "Find focuses the search field");
    ui.type_text(field, "sour");
    assert_eq!(list_titles(&state), ["Sourdough"]);
    click_button(&mut ui, "Done");
    assert!(ui.find_by_test_id("list.search").is_none());
    assert_eq!(list_titles(&state).len(), 5);
}

#[test]
fn move_to_folder_moves_the_note() {
    let (state, app) = notes_app();
    let mut ui = mount(app, Preset::MacOS);
    ui.choose_menu_item(&["Note", "Move to Folder…"])
        .expect("the Note menu has Move to Folder");
    // Personal is the first folder the note is not in.
    click_button(&mut ui, "Move");
    let moved = aluminium::untrack(|| state.notes.get())
        .into_iter()
        .find(|n| n.title == "Design review")
        .unwrap();
    assert_eq!(moved.folder, 2);
    assert_eq!(selected_title(&state).as_deref(), Some("Release notes"));
    assert!(visible(&ui, "Moved to Personal"));
}

#[test]
fn the_note_list_context_menu_is_made_of_the_commands() {
    let (_state, app) = notes_app();
    let mut ui = mount(app, Preset::MacOS);
    let row = row(&ui, "Release notes");
    assert!(
        ui.request_context_menu(row, 1.0, 1.0),
        "a context menu opens"
    );
    for title in ["Share", "Move to Folder…", "Delete"] {
        assert!(
            ui.context_menu_item(&[title]).is_some(),
            "context menu has {title}"
        );
    }
    ui.dismiss_context_menu();
}

#[test]
fn new_folder_adds_and_shows_a_folder() {
    let (state, app) = notes_app();
    let mut ui = mount(app, Preset::MacOS);
    press(
        &mut ui,
        Key::Character('n'),
        Modifiers::PRIMARY | Modifiers::SHIFT,
    );
    let name = by_id(&ui, "folder.name");
    ui.type_text(name, "Ideas");
    click_button(&mut ui, "Create");
    assert!(visible(&ui, "Ideas"), "the sidebar lists it");
    assert_eq!(
        state.place_title(aluminium::untrack(|| state.place.get())),
        "Ideas"
    );
    assert!(visible(&ui, "No Notes"));
}

#[test]
fn every_command_is_reachable_under_every_idiom() {
    for preset in Preset::ALL {
        let declared: Rc<RefCell<Vec<(String, String)>>> = Rc::default();
        let (_state, mut app) = notes_app();
        let build = app.windows[0].builder.clone();
        let out = declared.clone();
        app.windows[0].builder = Rc::new(move || {
            *out.borrow_mut() = declared_commands();
            build()
        });
        let mut ui = mount(app, preset);
        let declared = declared.borrow().clone();
        assert!(declared.len() >= 8, "{preset}: {declared:?}");
        let unreachable = command_reachability(&mut ui, WINDOW, &declared);
        assert!(
            unreachable.is_empty(),
            "{preset}: unreachable commands {unreachable:?}"
        );
    }
}

#[test]
fn the_menu_bar_derives_from_the_commands() {
    let (_state, app) = notes_app();
    let ui = mount(app, Preset::MacOS);
    let menus = ui.menu_bar.as_ref().expect("a menu bar");
    let titles: Vec<&str> = menus.iter().map(|m| m.title.as_str()).collect();
    for menu in ["Notes", "File", "Edit", "View", "Note", "Window", "Help"] {
        assert!(titles.contains(&menu), "no {menu} menu in {titles:?}");
    }
    let note = menus.iter().find(|m| m.title == "Note").unwrap();
    let items: Vec<&str> = note
        .entries
        .iter()
        .filter_map(|e| match e {
            NativeMenuEntry::Item(i) => Some(i.title.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(items, ["Delete", "Move to Folder…", "Share"]);
}

// ---------------------------------------------------------------------------
// Scenes: accessibility

/// Each scene of `scenes/notes.scenes` (plus `main`), reached through
/// input on a fresh app.
fn scene(name: &str, preset: Preset) -> HeadlessUi {
    let (state, app) = notes_app();
    let mut ui = mount(app, preset);
    match name {
        "main" => {}
        "no-selection" => click_row(&mut ui, "Recipes"),
        "empty-folder" => click_row(&mut ui, "Trash"),
        "search" => toolbar_search(&mut ui, "release"),
        "search-empty" => toolbar_search(&mut ui, "zzz"),
        "context-menu" => {
            let row = row(&ui, "Release notes");
            ui.request_context_menu(row, 1.0, 1.0);
        }
        "delete-alert" => toolbar_click(&mut ui, "Delete"),
        "delete-toast" => {
            state.confirm_delete.set(false);
            toolbar_click(&mut ui, "Delete");
        }
        "settings" => {
            let shortcut = aluminium::Shortcut::primary(',');
            press(&mut ui, shortcut.key, shortcut.modifiers);
        }
        "compact" => ui.resize(WINDOW, notes::MIN_SIZE.0, notes::MIN_SIZE.1),
        "sidebar-collapsed" => ui
            .choose_menu_item(&["View", "Toggle Sidebar"])
            .expect("View > Toggle Sidebar"),
        other => panic!("no scene {other}"),
    }
    ui
}

fn all_scenes() -> Vec<&'static str> {
    let mut all = vec!["main"];
    all.extend(notes::SCENES);
    all
}

#[test]
fn every_scene_reaches_its_state() {
    let expect: &[(&str, &str)] = &[
        (
            "main",
            "Agenda for Thursday\n- Wave 4 captures\n- Fluent flip\n- Open questions",
        ),
        ("no-selection", "No Note Selected"),
        ("empty-folder", "No Notes"),
        ("search", "Search Results"),
        ("search-empty", "No Results for “zzz”"),
        ("delete-alert", "Delete “Design review”?"),
        ("delete-toast", "Note moved to Trash"),
        ("settings", "Confirm before deleting"),
        ("compact", "Release notes"),
        ("sidebar-collapsed", "Design review"),
    ];
    for preset in Preset::ALL {
        for (name, text) in expect {
            let ui = scene(name, preset);
            assert!(
                visible(&ui, text),
                "{preset} {name}: {text:?} not shown in:\n{}",
                ui.texts().join("\n")
            );
        }
        let ui = scene("context-menu", preset);
        assert!(ui.context_menu_item(&["Delete"]).is_some(), "{preset}");
    }
}

#[test]
fn every_interactive_node_of_every_scene_has_a_label() {
    for preset in Preset::ALL {
        for name in all_scenes() {
            let ui = scene(name, preset);
            let unlabeled: Vec<String> = ui
                .unlabeled_interactive()
                .into_iter()
                .map(|id| format!("{:?} {:?}", ui.widgets[&id].kind, ui.widgets[&id].text))
                .collect();
            assert!(
                unlabeled.is_empty(),
                "{preset} {name}: unlabeled {unlabeled:?}"
            );
        }
    }
}

/// Each scene's accessibility tree, under each preset, against
/// `tests/a11y/<preset>/<scene>.txt`. `ALUMINIUM_BLESS=1` rewrites them.
#[test]
fn every_scene_matches_its_accessibility_snapshot() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/a11y");
    let bless = std::env::var_os("ALUMINIUM_BLESS").is_some();
    let mut failures = Vec::new();
    for preset in Preset::ALL {
        for name in all_scenes() {
            let tree = scene(name, preset).a11y_tree();
            let path = dir.join(preset.name()).join(format!("{name}.txt"));
            if bless {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, &tree).unwrap();
                continue;
            }
            match std::fs::read_to_string(&path) {
                Ok(expected) if same_snapshot(&expected, &tree) => {}
                Ok(expected) => failures.push(format!(
                    "{}: differs\n--- expected\n{expected}\n--- actual\n{tree}",
                    path.display()
                )),
                Err(_) => failures.push(format!(
                    "{} is missing: run with ALUMINIUM_BLESS=1",
                    path.display()
                )),
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Whether a stored snapshot matches the tree. A Windows checkout may turn
/// the snapshot's line endings into CRLF, so they are normalised first.
fn same_snapshot(stored: &str, tree: &str) -> bool {
    stored.replace("\r\n", "\n") == tree
}

#[test]
fn a_snapshot_checked_out_with_crlf_still_matches() {
    let tree = "window \"Notes\"\n  button \"New Note\"\n";
    assert!(same_snapshot(&tree.replace('\n', "\r\n"), tree));
    assert!(same_snapshot(tree, tree));
    assert!(!same_snapshot("window \"Notes\"\r\n", tree));
}
