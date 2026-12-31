//! `List` and `ListRow`.

use super::{run, tagged, IDIOMS};
use crate::components::content::{
    tags, Activation, EmptyState, List, ListRow, SubtitleAccessibility, TYPEAHEAD_TIMEOUT_MS,
};
use crate::headless::HeadlessUi;
use crate::protocol::{Event, Key, Modifiers, Mutation, PointerButton, WidgetId, WidgetKind};
use crate::reactive::{signal, Signal};
use crate::runtime::UiCore;
use crate::theme::Theme;
use crate::view::{Button, Menu, MenuItem, View};
use crate::{App, Window};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, PartialEq, Debug)]
struct Vm {
    id: u32,
    name: String,
    state: &'static str,
}

fn vms(n: u32) -> Vec<Vm> {
    (1..=n)
        .map(|id| Vm {
            id,
            name: format!("vm {id}"),
            state: if id % 2 == 0 { "Stopped" } else { "Running" },
        })
        .collect()
}

fn row(vm: &Vm) -> ListRow {
    ListRow::new(vm.name.clone()).subtitle(vm.state)
}

/// What the list's handlers saw.
#[derive(Default)]
struct Log {
    activated: Vec<Vec<u32>>,
    menus: Vec<Vec<u32>>,
    chosen: Vec<Vec<u32>>,
}

type Shared = Rc<RefCell<Log>>;

fn multi_list(items: Signal<Vec<Vm>>, selection: Signal<Vec<u32>>, log: Shared) -> View {
    let (activate, menu) = (log.clone(), log);
    List::new(move || items.get(), |vm| vm.id, row)
        .label("Virtual machines")
        .multi_selection(selection)
        .on_activate(move |ids| activate.borrow_mut().activated.push(ids))
        .context_menu(move |ids| {
            menu.borrow_mut().menus.push(ids.clone());
            let log = menu.clone();
            Menu::new("").item(MenuItem::new(format!("Stop {}", ids.len()), move || {
                log.borrow_mut().chosen.push(ids.clone())
            }))
        })
        .into()
}

fn single_list(items: Signal<Vec<Vm>>, selection: Signal<Option<u32>>, log: Shared) -> View {
    List::new(move || items.get(), |vm| vm.id, row)
        .label("Virtual machines")
        .selection(selection)
        .on_activate(move |ids| log.borrow_mut().activated.push(ids))
        .into()
}

/// The row titled `title`: its accessible name is the title, followed by
/// the subtitle where the platform reads it there.
pub(super) fn row_widget(ui: &HeadlessUi, title: &str) -> WidgetId {
    let subtitled = format!("{title}, ");
    tagged(ui, tags::LIST_ROW)
        .into_iter()
        .find(|id| {
            ui.widgets[id]
                .a11y_label
                .as_deref()
                .is_some_and(|l| l == title || l.starts_with(&subtitled))
        })
        .unwrap_or_else(|| panic!("no row {title:?}"))
}

pub(super) fn list_widget(ui: &HeadlessUi) -> WidgetId {
    tagged(ui, tags::LIST)[0]
}

/// Press and release the primary button in the middle of a row.
pub(super) fn click(ui: &mut HeadlessUi, title: &str, modifiers: Modifiers, clicks: u32) {
    let id = row_widget(ui, title);
    let f = ui.absolute_frame(id);
    let window = ui.window_of(id);
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    let hit = ui.pointer_down_with(window, x, y, PointerButton::Primary, modifiers, clicks);
    assert_eq!(hit, Some(id), "the row takes the press");
    ui.pointer_up(window, x, y, PointerButton::Primary);
}

pub(super) fn key(ui: &mut HeadlessUi, key: Key, modifiers: Modifiers) {
    let list = list_widget(ui);
    ui.key_down(list, key, modifiers);
}

fn ui_for(theme: Theme, view: impl Fn() -> View + 'static) -> HeadlessUi {
    run(theme, 400.0, 600.0, view)
}

#[test]
fn arrow_keys_move_a_single_selection_and_return_activates_it() {
    for (name, theme) in IDIOMS {
        let items = signal(vms(5));
        let selection = signal(None::<u32>);
        let log = Shared::default();
        let l = log.clone();
        let mut ui = ui_for(theme(), move || single_list(items, selection, l.clone()));
        let list = list_widget(&ui);
        ui.focus(list);
        key(&mut ui, Key::ArrowDown, Modifiers::NONE);
        assert_eq!(
            selection.get(),
            Some(1),
            "{name}: Down from nothing selects the first row"
        );
        key(&mut ui, Key::ArrowDown, Modifiers::NONE);
        key(&mut ui, Key::ArrowDown, Modifiers::NONE);
        assert_eq!(selection.get(), Some(3), "{name}");
        key(&mut ui, Key::ArrowUp, Modifiers::NONE);
        assert_eq!(selection.get(), Some(2), "{name}");
        key(&mut ui, Key::End, Modifiers::NONE);
        assert_eq!(selection.get(), Some(5), "{name}");
        key(&mut ui, Key::ArrowDown, Modifiers::NONE);
        assert_eq!(selection.get(), Some(5), "{name}: stops at the last row");
        key(&mut ui, Key::Home, Modifiers::NONE);
        key(&mut ui, Key::ArrowUp, Modifiers::NONE);
        assert_eq!(selection.get(), Some(1), "{name}: stops at the first row");
        key(&mut ui, Key::Enter, Modifiers::NONE);
        assert_eq!(log.borrow().activated, vec![vec![1]], "{name}");
        // A click selects and focuses the list; a double click activates.
        click(&mut ui, "vm 4", Modifiers::NONE, 1);
        assert_eq!(selection.get(), Some(4), "{name}");
        assert_eq!(
            ui.focused(),
            Some(list),
            "{name}: the click focuses the list"
        );
        click(&mut ui, "vm 2", Modifiers::NONE, 1);
        click(&mut ui, "vm 2", Modifiers::NONE, 2);
        assert_eq!(log.borrow().activated, vec![vec![1], vec![2]], "{name}");
        // In single selection, Command-click and Shift-click just select.
        click(&mut ui, "vm 5", Modifiers::PRIMARY, 1);
        assert_eq!(selection.get(), Some(5), "{name}");
    }
}

#[test]
fn multiple_selection_follows_the_platform_modifiers() {
    let items = signal(vms(8));
    let selection = signal(Vec::<u32>::new());
    let log = Shared::default();
    let l = log.clone();
    let mut ui = ui_for(Theme::system(), move || {
        multi_list(items, selection, l.clone())
    });
    click(&mut ui, "vm 2", Modifiers::NONE, 1);
    assert_eq!(selection.get(), vec![2]);
    click(&mut ui, "vm 5", Modifiers::PRIMARY, 1);
    assert_eq!(selection.get(), vec![2, 5], "Command-click adds");
    click(&mut ui, "vm 3", Modifiers::PRIMARY, 1);
    assert_eq!(selection.get(), vec![2, 3, 5], "kept in list order");
    click(&mut ui, "vm 2", Modifiers::PRIMARY, 1);
    assert_eq!(selection.get(), vec![3, 5], "Command-click removes");
    // The anchor is the last row clicked, even one just deselected (as in
    // AppKit's and Win32's lists).
    click(&mut ui, "vm 7", Modifiers::SHIFT, 1);
    assert_eq!(
        selection.get(),
        vec![2, 3, 4, 5, 6, 7],
        "Shift-click: anchor to row"
    );
    click(&mut ui, "vm 4", Modifiers::SHIFT, 1);
    assert_eq!(selection.get(), vec![2, 3, 4], "the anchor stays");
    key(&mut ui, Key::ArrowDown, Modifiers::SHIFT);
    assert_eq!(selection.get(), vec![2, 3, 4, 5], "Shift-Down extends");
    key(&mut ui, Key::ArrowUp, Modifiers::SHIFT);
    key(&mut ui, Key::ArrowUp, Modifiers::SHIFT);
    key(&mut ui, Key::ArrowUp, Modifiers::SHIFT);
    assert_eq!(selection.get(), vec![2], "and shrinks back to the anchor");
    key(&mut ui, Key::ArrowUp, Modifiers::SHIFT);
    assert_eq!(selection.get(), vec![1, 2], "past it");
    key(&mut ui, Key::ArrowDown, Modifiers::NONE);
    assert_eq!(selection.get(), vec![2], "a plain arrow collapses");
    key(&mut ui, Key::Character('a'), Modifiers::PRIMARY);
    assert_eq!(selection.get(), (1..=8).collect::<Vec<_>>(), "select all");
    key(&mut ui, Key::Enter, Modifiers::NONE);
    assert_eq!(log.borrow().activated, vec![(1..=8).collect::<Vec<_>>()]);
    // A double click makes the row part of the selection, then activates
    // the selection.
    click(&mut ui, "vm 6", Modifiers::NONE, 1);
    click(&mut ui, "vm 6", Modifiers::NONE, 2);
    assert_eq!(log.borrow().activated.last(), Some(&vec![6]));
    // The selection can be set by the app, and the rows follow.
    selection.set(vec![1, 8]);
    ui.flush();
    key(&mut ui, Key::Enter, Modifiers::NONE);
    assert_eq!(log.borrow().activated.last(), Some(&vec![1, 8]));
}

#[cfg(target_vendor = "apple")]
#[test]
fn a_control_click_on_macos_is_left_to_the_context_menu() {
    let items = signal(vms(4));
    let selection = signal(vec![1, 2]);
    let mut ui = ui_for(Theme::system(), move || {
        multi_list(items, selection, Shared::default())
    });
    click(&mut ui, "vm 2", Modifiers::CONTROL, 1);
    assert_eq!(selection.get(), vec![1, 2], "the selection is kept");
}

#[test]
fn the_context_menu_acts_on_the_selection_or_the_clicked_row() {
    let items = signal(vms(6));
    let selection = signal(vec![2, 3]);
    let log = Shared::default();
    let l = log.clone();
    let mut ui = ui_for(Theme::system(), move || {
        multi_list(items, selection, l.clone())
    });
    // On a selected row: the whole selection.
    let r3 = row_widget(&ui, "vm 3");
    assert!(ui.request_context_menu(r3, 4.0, 4.0));
    assert!(ui.context_menu_item(&["Stop 2"]).is_some());
    ui.choose_context_menu_item(&["Stop 2"]).unwrap();
    assert_eq!(log.borrow().chosen, vec![vec![2, 3]]);
    assert_eq!(selection.get(), vec![2, 3], "unchanged");
    // On a row outside it: that row, which becomes the selection.
    let r5 = row_widget(&ui, "vm 5");
    assert!(ui.request_context_menu(r5, 4.0, 4.0));
    ui.choose_context_menu_item(&["Stop 1"]).unwrap();
    assert_eq!(log.borrow().chosen.last(), Some(&vec![5]));
    assert_eq!(selection.get(), vec![5]);
    // On the list itself (the Menu key): the selection.
    selection.set(vec![1, 4, 6]);
    ui.flush();
    let list = list_widget(&ui);
    assert!(ui.request_context_menu(list, 4.0, 4.0));
    ui.choose_context_menu_item(&["Stop 3"]).unwrap();
    assert_eq!(log.borrow().chosen.last(), Some(&vec![1, 4, 6]));
    assert_eq!(
        log.borrow().menus,
        vec![vec![2, 3], vec![5], vec![1, 4, 6]],
        "the hook ran once per request"
    );
}

#[test]
fn the_list_and_its_rows_have_list_roles() {
    let items = signal(vms(2));
    let selection = signal(Vec::<u32>::new());
    let ui = ui_for(Theme::system(), move || {
        multi_list(items, selection, Shared::default())
    });
    let tree = ui.a11y_tree();
    let lines: Vec<&str> = tree.lines().map(str::trim).collect();
    assert!(
        lines.contains(&r#"list "Virtual machines" focusable"#),
        "{tree}"
    );
    // The reference's keyboard is macOS': the subtitle is read with the
    // title, in the name.
    assert!(lines.contains(&r#"list-item "vm 1, Running""#), "{tree}");
    assert!(lines.contains(&r#"list-item "vm 2, Stopped""#), "{tree}");
    // The row's own texts are folded into it.
    assert!(
        !lines.iter().any(|l| l.starts_with(r#"text "vm 1""#)),
        "{tree}"
    );
}

#[test]
fn rows_show_the_selection_and_whether_the_list_has_focus() {
    let items = signal(vms(3));
    let selection = signal(Some(2));
    let mut ui = ui_for(Theme::system(), move || {
        single_list(items, selection, Shared::default())
    });
    // A row's fill and its selection indicator's, where the theme draws
    // one (Fluent shows focus on the indicator, not the fill).
    let bg = |ui: &HeadlessUi, title: &str| {
        let row = row_widget(ui, title);
        (ui.widgets[&row].background, indicator_colour(ui, row))
    };
    let rest = bg(&ui, "vm 1");
    let unfocused = bg(&ui, "vm 2");
    assert_ne!(rest, unfocused, "selected without focus");
    ui.focus(list_widget(&ui));
    let focused = bg(&ui, "vm 2");
    assert_ne!(
        focused, unfocused,
        "the selection is emphasised while focused"
    );
    assert_eq!(bg(&ui, "vm 1"), rest);
    ui.blur();
    assert_eq!(bg(&ui, "vm 2"), unfocused);
}

#[test]
fn rows_that_leave_the_list_leave_the_selection() {
    let items = signal(vms(5));
    let selection = signal(vec![2, 4, 99]);
    let mut ui = ui_for(Theme::system(), move || {
        multi_list(items, selection, Shared::default())
    });
    // 99 was never in the list (a selection restored early): kept.
    items.update(|v| v.retain(|vm| vm.id != 4));
    ui.flush();
    assert_eq!(selection.get(), vec![2, 99]);
    items.update(|v| {
        v.push(Vm {
            id: 99,
            name: "vm 99".into(),
            state: "Running",
        })
    });
    ui.flush();
    assert_eq!(selection.get(), vec![2, 99]);
    items.update(|v| v.retain(|vm| vm.id != 99));
    ui.flush();
    assert_eq!(selection.get(), vec![2]);
    // A single selection whose row goes is cleared.
    let items = signal(vms(3));
    let single = signal(Some(3));
    let mut ui = ui_for(Theme::system(), move || {
        single_list(items, single, Shared::default())
    });
    items.update(|v| v.truncate(2));
    ui.flush();
    assert_eq!(single.get(), None);
}

#[test]
fn an_empty_list_shows_its_empty_state() {
    for (name, theme) in IDIOMS {
        let items = signal(Vec::<Vm>::new());
        let mut ui = ui_for(theme(), move || {
            List::new(move || items.get(), |vm| vm.id, row)
                .empty(|| EmptyState::new("No Virtual Machines"))
                .into()
        });
        assert!(ui.has_text("No Virtual Machines"), "{name}");
        assert!(
            ui.is_hidden(ui.only(crate::protocol::WidgetKind::Scroll)),
            "{name}"
        );
        items.set(vms(2));
        ui.flush();
        assert!(
            ui.is_hidden(ui.find_by_text("No Virtual Machines").unwrap()),
            "{name}"
        );
        assert!(
            !ui.is_hidden(ui.only(crate::protocol::WidgetKind::Scroll)),
            "{name}"
        );
        assert_eq!(tagged(&ui, tags::LIST_ROW).len(), 2, "{name}");
    }
}

#[test]
fn rows_are_at_least_the_idioms_row_height() {
    for (name, theme) in IDIOMS {
        let theme = theme();
        let height = theme
            .layout
            .row_height(crate::protocol::ControlSize::Regular);
        let items = signal(vms(3));
        let ui = ui_for(theme, move || {
            List::new(
                move || items.get(),
                |vm| vm.id,
                |vm| ListRow::new(vm.name.clone()),
            )
            .into()
        });
        for id in tagged(&ui, tags::LIST_ROW) {
            assert!(ui.widgets[&id].frame.height >= height, "{name}");
        }
    }
}

/// Sidebar rows read the sidebar row height (`sidebar_row_height`, the
/// stand-in for WS-9D's metric), not the list row height.
#[test]
fn sidebar_rows_are_at_least_the_sidebar_row_height() {
    for (name, theme) in IDIOMS {
        let theme = theme();
        let height = crate::components::content::sidebar_row_height(&theme);
        let items = signal(vms(3));
        let ui = ui_for(theme, move || {
            List::new(
                move || items.get(),
                |vm| vm.id,
                |vm| ListRow::new(vm.name.clone()),
            )
            .style(crate::components::content::ListStyle::Sidebar)
            .into()
        });
        let rows = tagged(&ui, tags::LIST_ROW);
        assert_eq!(rows.len(), 3, "{name}");
        for id in rows {
            assert!(ui.widgets[&id].frame.height >= height, "{name}");
        }
    }
}

// ---------------------------------------------------------------------------
// Operation counts

const ROWS: u32 = 500;

/// Mutations to mount a window holding a `ROWS`-row list.
fn mount_mutations(items: Signal<Vec<Vm>>, selection: Signal<Vec<u32>>) -> Vec<Mutation> {
    let core = UiCore::new(
        App::new().window(
            Window::new("t", move || multi_list(items, selection, Shared::default()))
                .size(400.0, 600.0),
        ),
    );
    core.init()
}

/// The fixed budget, per row and overall, for mounting a list. Each row is
/// three widgets (its surface, title and subtitle), created with their
/// props and then given a frame: six mutations a row. The constant covers
/// the window, the list surface, its scroll view and content size.
const PER_ROW: usize = 6;
const FIXED: usize = 12;

#[test]
fn a_500_row_list_mounts_within_a_fixed_operation_budget() {
    let items = signal(vms(ROWS));
    let selection = signal(Vec::<u32>::new());
    let batch = mount_mutations(items, selection);
    let creates = batch
        .iter()
        .filter(|m| matches!(m, Mutation::Create { .. }))
        .count();
    let rows = ROWS as usize;
    assert_eq!(
        creates,
        3 * rows + 2,
        "three widgets a row, plus list and scroll"
    );
    assert!(
        batch.len() <= PER_ROW * rows + FIXED,
        "{} mutations for {rows} rows, budget {}",
        batch.len(),
        PER_ROW * rows + FIXED
    );
}

#[test]
fn work_on_a_500_row_list_is_proportional_to_what_changed() {
    let items = signal(vms(ROWS));
    let selection = signal(Vec::<u32>::new());
    let log = Shared::default();
    let l = log.clone();
    let mut ui = ui_for(Theme::system(), move || {
        multi_list(items, selection, l.clone())
    });
    assert_eq!(tagged(&ui, tags::LIST_ROW).len(), ROWS as usize);
    let list = list_widget(&ui);
    ui.focus(list);
    // Moving the selection repaints the row it leaves and the row it
    // enters (background, title and subtitle colour, and the accessible
    // selected state, each) and scrolls the row it enters into view.
    let down = |ui: &mut HeadlessUi, modifiers| {
        ui.deliver(Event::KeyDown {
            id: list,
            key: Key::ArrowDown,
            modifiers,
        })
    };
    down(&mut ui, Modifiers::NONE);
    assert_eq!(selection.get(), vec![1]);
    let moved = down(&mut ui, Modifiers::NONE);
    assert_eq!(selection.get(), vec![2]);
    assert!(
        moved <= 2 * 4 + 1,
        "moving the selection: {moved} mutations"
    );
    let extended = down(&mut ui, Modifiers::SHIFT);
    assert_eq!(selection.get(), vec![2, 3]);
    assert!(
        extended <= 4 + 1,
        "extending it by a row: {extended} mutations"
    );
    // Select all, and every row repaints once (four props).
    let all = ui.deliver(Event::KeyDown {
        id: list,
        key: Key::Character('a'),
        modifiers: Modifiers::PRIMARY,
    });
    assert!(all <= 4 * ROWS as usize, "select all: {all}");
}

#[test]
fn item_changes_on_a_500_row_list_cost_only_the_rows_that_changed() {
    let items = signal(vms(ROWS));
    let selection = signal(Vec::<u32>::new());
    let core = UiCore::new(
        App::new().window(
            Window::new("t", move || multi_list(items, selection, Shared::default()))
                .size(400.0, 600.0),
        ),
    );
    let mounted = core.init();
    let created = |batch: &[Mutation]| {
        batch
            .iter()
            .filter(|m| matches!(m, Mutation::Create { .. }))
            .count()
    };
    let destroyed = |batch: &[Mutation]| {
        batch
            .iter()
            .filter(|m| matches!(m, Mutation::Destroy { .. }))
            .count()
    };
    assert_eq!(created(&mounted), 3 * ROWS as usize + 2);
    // Appending a row mounts that row: its three widgets, their frames,
    // and the scroll view's new content size.
    items.update(|v| {
        v.push(Vm {
            id: ROWS + 1,
            name: "vm new".into(),
            state: "Running",
        })
    });
    let appended = core.flush();
    assert_eq!(created(&appended), 3, "{appended:#?}");
    assert_eq!(destroyed(&appended), 0);
    assert!(
        appended.len() <= PER_ROW + 2,
        "appending: {} mutations",
        appended.len()
    );
    // Changing one row's subtitle patches that one widget.
    items.update(|v| v[250].state = "Paused");
    let patched = core.flush();
    assert_eq!(
        patched.len(),
        2,
        "the subtitle and the row's description: {patched:#?}"
    );
    // Removing the last row destroys its three widgets and nothing else
    // moves.
    items.update(|v| {
        v.pop();
    });
    let removed = core.flush();
    assert_eq!(destroyed(&removed), 3);
    assert!(removed.len() <= 3 + 2, "removing: {removed:#?}");
    // Moving a row to the top reorders its widgets; nothing is created or
    // destroyed.
    items.update(|v| {
        let last = v.pop().unwrap();
        v.insert(0, last);
    });
    let moved = core.flush();
    assert_eq!(created(&moved), 0);
    assert_eq!(destroyed(&moved), 0);
    assert!(
        moved.iter().any(|m| matches!(m, Mutation::Reorder { .. })),
        "{moved:#?}"
    );
}

// ---------------------------------------------------------------------------
// Review regressions (PR #28): each failed before its fix.

/// The keyboard starts from the bound selection, not a row the list
/// remembered from an earlier click.
#[test]
fn arrow_keys_start_from_a_selection_the_app_changed() {
    for (name, theme) in IDIOMS {
        let items = signal(vms(8));
        let single = signal(None);
        let mut ui = ui_for(theme(), move || {
            single_list(items, single, Shared::default())
        });
        click(&mut ui, "vm 2", Modifiers::NONE, 1);
        single.set(Some(6));
        ui.flush();
        key(&mut ui, Key::ArrowDown, Modifiers::NONE);
        assert_eq!(single.get(), Some(7), "{name}: single");

        let multi = signal(Vec::new());
        let mut ui = ui_for(theme(), move || multi_list(items, multi, Shared::default()));
        click(&mut ui, "vm 2", Modifiers::NONE, 1);
        multi.set(vec![5, 6]);
        ui.flush();
        key(&mut ui, Key::ArrowDown, Modifiers::SHIFT);
        assert_eq!(
            multi.get(),
            vec![6, 7],
            "{name}: extends from the new selection"
        );
    }
}

/// A double click is two clicks of one row. When the first one's handler
/// brings another row under the pointer, the second selects that row and
/// does not activate it, also if the change rebuilt the list. The next
/// double click there activates it.
#[test]
fn the_second_click_of_another_row_is_no_double_click() {
    for rebuilt in [false, true] {
        let items = signal(vms(5));
        let selection = signal(None::<u32>);
        let log = Shared::default();
        let l = log.clone();
        let mut ui = ui_for(Theme::system(), move || {
            crate::reactive::effect(move || {
                if selection.get() == Some(3) {
                    items.update(|items| items.retain(|vm| vm.id != 3));
                }
            });
            let l = l.clone();
            if !rebuilt {
                return single_list(items, selection, l);
            }
            crate::view::Dyn::new(move || {
                let now = signal(items.get());
                single_list(now, selection, l.clone())
            })
            .into()
        });
        click(&mut ui, "vm 2", Modifiers::NONE, 1);
        click(&mut ui, "vm 2", Modifiers::NONE, 2);
        assert_eq!(log.borrow().activated, [[2]], "rebuilt: {rebuilt}");
        let third = ui.absolute_frame(row_widget(&ui, "vm 3"));
        click(&mut ui, "vm 3", Modifiers::NONE, 1);
        assert_eq!(ui.absolute_frame(row_widget(&ui, "vm 4")), third);
        click(&mut ui, "vm 4", Modifiers::NONE, 2);
        assert_eq!(selection.get(), Some(4), "rebuilt: {rebuilt}");
        assert_eq!(log.borrow().activated, [[2]], "rebuilt: {rebuilt}");
        click(&mut ui, "vm 4", Modifiers::NONE, 1);
        click(&mut ui, "vm 4", Modifiers::NONE, 2);
        assert_eq!(log.borrow().activated, [[2], [4]], "rebuilt: {rebuilt}");
    }
}

/// The first press is on the blank space below the rows, and a row comes
/// under the pointer before the second: it was pressed once.
#[test]
fn a_press_on_blank_space_is_no_first_click_of_a_double_click() {
    let items = signal(vms(4));
    let selection = signal(None::<u32>);
    let log = Shared::default();
    let l = log.clone();
    let mut ui = ui_for(Theme::system(), move || {
        single_list(items, selection, l.clone())
    });
    let row = row_widget(&ui, "vm 4");
    let (f, window) = (ui.absolute_frame(row), ui.window_of(row));
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    // Clicked before, row 4 is forgotten when it leaves the list.
    for before in [false, true] {
        if before {
            click(&mut ui, "vm 4", Modifiers::NONE, 1);
        }
        items.set(vms(3));
        ui.flush();
        ui.pointer_down_with(window, x, y, PointerButton::Primary, Modifiers::NONE, 1);
        ui.pointer_up(window, x, y, PointerButton::Primary);
        items.set(vms(4));
        ui.flush();
        click(&mut ui, "vm 4", Modifiers::NONE, 2);
        assert_eq!(selection.get(), Some(4));
        assert!(
            log.borrow().activated.is_empty(),
            "clicked before: {before}"
        );
    }
    click(&mut ui, "vm 4", Modifiers::NONE, 1);
    click(&mut ui, "vm 4", Modifiers::NONE, 2);
    assert_eq!(log.borrow().activated, [[4]]);
}

/// A modified double click edits the selection and activates nothing.
#[test]
fn a_modified_double_click_does_not_activate() {
    for modifiers in [Modifiers::PRIMARY, Modifiers::SHIFT] {
        let items = signal(vms(8));
        let selection = signal(vec![1, 2]);
        let log = Shared::default();
        let l = log.clone();
        let mut ui = ui_for(Theme::system(), move || {
            multi_list(items, selection, l.clone())
        });
        click(&mut ui, "vm 4", modifiers, 2);
        assert!(
            log.borrow().activated.is_empty(),
            "{modifiers:?}: {:?}",
            log.borrow().activated
        );
    }
}

/// A list of 20 rows with a button in each, and what it activated.
fn pressed_list(
    activation: Activation,
    items: Signal<Vec<Vm>>,
    selection: Signal<Option<u32>>,
) -> (HeadlessUi, Shared) {
    let log = Shared::default();
    let l = log.clone();
    let ui = ui_for(Theme::system(), move || {
        let l = l.clone();
        List::new(
            move || items.get(),
            |vm| vm.id,
            |vm: &Vm| row(vm).accessory(Button::new(format!("stop {}", vm.id))),
        )
        .selection(selection)
        .activation(activation)
        .on_activate(move |ids| l.borrow_mut().activated.push(ids))
        .into()
    });
    (ui, log)
}

/// What `process.exit()` does to a session on Bun: the thread ends with the
/// window still open, and nothing has unmounted the list. The runtime's
/// destructor then drops the rows' views. A panic there aborts the process,
/// so this test fails by ending the whole run.
#[test]
fn a_thread_may_end_with_views_in_rows_on_screen() {
    let button = std::thread::spawn(|| {
        let items = signal(vms(20));
        let (ui, _) = pressed_list(Activation::SingleClick, items, signal(None));
        let button = ui.find_by_text("stop 1");
        std::mem::forget(ui);
        button
    })
    .join()
    .expect("the thread ends quietly");
    assert!(button.is_some(), "a row on screen has its button");
}

/// The middle of a row, clear of its button.
fn middle(ui: &HeadlessUi, title: &str) -> (f32, f32) {
    let f = ui.absolute_frame(row_widget(ui, title));
    (f.x + f.width / 2.0, f.y + f.height / 2.0)
}

/// The press that activates, by a list's activation: held down.
fn hold(ui: &mut HeadlessUi, (x, y): (f32, f32), activation: Activation) {
    let window = ui.window_of(list_widget(ui));
    let count = if activation == Activation::SingleClick {
        1
    } else {
        ui.pointer_down(window, x, y, PointerButton::Primary);
        ui.pointer_up(window, x, y, PointerButton::Primary);
        2
    };
    ui.pointer_down_with(window, x, y, PointerButton::Primary, Modifiers::NONE, count);
}

fn let_go(ui: &mut HeadlessUi, (x, y): (f32, f32)) {
    let window = ui.window_of(list_widget(ui));
    ui.pointer_up(window, x, y, PointerButton::Primary);
}

const ACTIVATIONS: [Activation; 2] = [Activation::SingleClick, Activation::DoubleClick];

/// The press selects, and the release on the row pressed activates it, as
/// in a native table: also back on it, and not on another row, on a control
/// in the row or outside.
#[test]
fn a_row_is_activated_at_the_release_on_it() {
    for activation in ACTIVATIONS {
        let selection = signal(None::<u32>);
        let (mut ui, log) = pressed_list(activation, signal(vms(4)), selection);
        let window = ui.window_of(list_widget(&ui));
        let (at, other) = (middle(&ui, "vm 2"), middle(&ui, "vm 3"));
        let row = ui.absolute_frame(row_widget(&ui, "vm 2"));
        let stop = ui.absolute_frame(ui.find_by_text("stop 2").unwrap());
        let ends = [
            ("on it", at, true),
            ("elsewhere on it", (row.x + 1.0, row.y + 1.0), true),
            ("on another row", other, false),
            ("on its button", (stop.x + 2.0, stop.y + 2.0), false),
            (
                "on blank space",
                (at.0, middle(&ui, "vm 4").1 + 60.0),
                false,
            ),
            ("out of the window", (-50.0, at.1), false),
        ];
        for (name, end, activates) in ends {
            for way in [vec![end], vec![other, (at.0, -90.0), end]] {
                selection.set(None);
                log.borrow_mut().activated.clear();
                hold(&mut ui, at, activation);
                assert_eq!(selection.get(), Some(2), "selected at the press");
                assert!(log.borrow().activated.is_empty(), "{name}: at the press");
                way.iter()
                    .for_each(|to| ui.pointer_move(window, to.0, to.1));
                let_go(&mut ui, end);
                let expected = if activates { vec![vec![2]] } else { vec![] };
                assert_eq!(log.borrow().activated, expected, "{activation:?}, {name}");
                assert_eq!(selection.get(), Some(2));
            }
        }
        // The pointer was taken away, and the release after that is of
        // another press: the context menu's, on macOS.
        log.borrow_mut().activated.clear();
        hold(&mut ui, at, activation);
        ui.pointer_cancel();
        let_go(&mut ui, at);
        let control = Modifiers::CONTROL;
        ui.pointer_down_with(window, at.0, at.1, PointerButton::Primary, control, 1);
        let_go(&mut ui, at);
        assert!(log.borrow().activated.is_empty());
        // A modified click only selects.
        for modifiers in [Modifiers::PRIMARY, Modifiers::SHIFT, Modifiers::ALT] {
            for count in [1, 2] {
                ui.pointer_down_with(window, at.0, at.1, PointerButton::Primary, modifiers, count);
                let_go(&mut ui, at);
            }
        }
        assert!(log.borrow().activated.is_empty());
        // A third click activates nothing again.
        hold(&mut ui, at, activation);
        let_go(&mut ui, at);
        ui.pointer_down_with(
            window,
            at.0,
            at.1,
            PointerButton::Primary,
            Modifiers::NONE,
            3,
        );
        let_go(&mut ui, at);
        assert_eq!(log.borrow().activated, [[2]]);
    }
}

/// What the rows do between the press and the release: the click is of the
/// row pressed, where it is by then.
#[test]
fn a_click_is_of_the_row_pressed_wherever_it_is_by_the_release() {
    for activation in ACTIVATIONS {
        let items = signal(vms(4));
        let (mut ui, log) = pressed_list(activation, items, signal(None));
        let (first, second) = (middle(&ui, "vm 1"), middle(&ui, "vm 2"));
        let reversed = || items.update(|items| items.reverse());
        let nothing: [[u32; 1]; 0] = [];
        // It moved, and another row is under the pointer.
        hold(&mut ui, second, activation);
        reversed();
        ui.flush();
        assert_eq!(middle(&ui, "vm 3"), second);
        let_go(&mut ui, second);
        assert_eq!(log.borrow().activated, nothing);
        // It moved, and the pointer with it.
        reversed();
        ui.flush();
        hold(&mut ui, second, activation);
        reversed();
        ui.flush();
        let there = middle(&ui, "vm 2");
        let_go(&mut ui, there);
        assert_eq!(log.borrow().activated, [[2]]);
        log.borrow_mut().activated.clear();
        // It went, and the next one came there; also if it comes back.
        reversed();
        ui.flush();
        for back in [false, true] {
            hold(&mut ui, first, activation);
            items.update(|items| items.retain(|vm| vm.id != 1));
            ui.flush();
            assert_eq!(middle(&ui, "vm 2"), first);
            if back {
                items.set(vms(4));
                ui.flush();
            }
            let_go(&mut ui, first);
            assert_eq!(log.borrow().activated, nothing, "back: {back}");
            items.set(vms(4));
            ui.flush();
        }
        // It was disabled.
        let disabled = signal(false);
        let l = log.clone();
        let mut ui = ui_for(Theme::system(), move || {
            let l = l.clone();
            let items = move || vec![(1, disabled.get())];
            List::new(items, |vm| vm.0, |vm| ListRow::new("vm 1").disabled(vm.1))
                .activation(activation)
                .on_activate(move |ids| l.borrow_mut().activated.push(ids))
                .into()
        });
        let at = middle(&ui, "vm 1");
        hold(&mut ui, at, activation);
        disabled.set(true);
        ui.flush();
        let_go(&mut ui, at);
        assert_eq!(log.borrow().activated, nothing);
    }
}

/// A row in part below the list's edge ends there: a release past the edge
/// is outside, though the row's frame goes on.
#[test]
fn a_release_on_the_hidden_part_of_a_row_is_no_click() {
    let (mut ui, log) = pressed_list(Activation::SingleClick, signal(vms(40)), signal(None));
    let list = ui.absolute_frame(list_widget(&ui));
    let edge = list.y + list.height;
    let scroll = (ui.widgets.iter())
        .find(|(_, w)| w.kind == WidgetKind::Scroll)
        .map(|(id, _)| *id)
        .unwrap();
    // Row 20's middle is at the edge.
    let (x, y) = middle(&ui, "vm 20");
    ui.scroll_to(scroll, 0.0, y - edge);
    assert_eq!(middle(&ui, "vm 20"), (x, edge));
    hold(&mut ui, (x, edge - 6.0), Activation::SingleClick);
    let_go(&mut ui, (x, edge + 6.0));
    assert!(log.borrow().activated.is_empty());
    hold(&mut ui, (x, edge - 6.0), Activation::SingleClick);
    let_go(&mut ui, (x, edge - 4.0));
    assert_eq!(log.borrow().activated, [[20]]);
}

/// The press selects, and an app that reads the selection round the list
/// builds the list again before the release: still a click.
#[test]
fn a_list_rebuilt_by_its_selection_still_activates_at_the_release() {
    for activation in ACTIVATIONS {
        let (items, selection) = (signal(vms(4)), signal(None::<u32>));
        let log = Shared::default();
        let l = log.clone();
        let builds = Rc::new(std::cell::Cell::new(0));
        let b = builds.clone();
        let mut ui = ui_for(Theme::system(), move || {
            let (l, b) = (l.clone(), b.clone());
            crate::view::Dyn::new(move || {
                selection.get();
                b.set(b.get() + 1);
                let l = l.clone();
                List::new(move || items.get(), |vm| vm.id, row)
                    .selection(selection)
                    .activation(activation)
                    .on_activate(move |ids| l.borrow_mut().activated.push(ids))
                    .into()
            })
            .into()
        });
        let at = middle(&ui, "vm 2");
        hold(&mut ui, at, activation);
        assert!(builds.get() > 1);
        let_go(&mut ui, at);
        assert_eq!(log.borrow().activated, [[2]], "{activation:?}");
    }
}

/// The empty state takes the list's frame, so it centres in the list.
#[test]
fn an_empty_lists_empty_state_centres_in_the_list() {
    for (name, theme) in IDIOMS {
        let ui = ui_for(theme(), || {
            List::new(Vec::<Vm>::new, |vm| vm.id, row)
                .empty(|| EmptyState::new("Empty"))
                .into()
        });
        let list = ui.absolute_frame(list_widget(&ui));
        let f = super::frame_of(&ui, "Empty");
        let mid = |a: f32, len: f32| a + len / 2.0;
        assert!(
            (mid(f.y, f.height) - mid(list.y, list.height)).abs() <= 1.0,
            "{name}: {f:?} in {list:?}"
        );
        assert!(
            (mid(f.x, f.width) - mid(list.x, list.width)).abs() <= 1.0,
            "{name}: {f:?} in {list:?}"
        );
    }
}

/// A focused list rebuilt in place (under an outer `Dyn`) keeps its
/// widget and focus, and so keeps painting its selection as focused.
#[test]
fn a_focused_list_rebuilt_in_place_keeps_its_focused_selection() {
    let rerender = signal(false);
    let items = signal(vms(8));
    let selected = signal(Some(2));
    let mut ui = ui_for(Theme::system(), move || {
        crate::view::Dyn::new(move || {
            let _ = rerender.get();
            single_list(items, selected, Shared::default())
        })
        .into()
    });
    let list = list_widget(&ui);
    ui.focus(list);
    let row = row_widget(&ui, "vm 2");
    let active = ui.widgets[&row].background;
    rerender.set(true);
    ui.flush();
    assert_eq!(ui.focused(), Some(list));
    assert_eq!(ui.widgets[&row].background, active);
}

/// Return in a focused list activates its rows and is not also the
/// default button's.
#[test]
fn return_in_a_list_does_not_also_press_the_default_button() {
    use crate::protocol::ButtonRole;
    use crate::view::{Button, Column};
    let items = signal(vms(2));
    let selection = signal(Some(1));
    let log = Shared::default();
    let l = log.clone();
    let submits = signal(0_u32);
    let mut ui = ui_for(Theme::system(), move || {
        Column::new()
            .child(single_list(items, selection, l.clone()))
            .child(
                Button::new("Submit")
                    .role(ButtonRole::Default)
                    .on_click(move || submits.update(|n| *n += 1)),
            )
            .into()
    });
    let list = list_widget(&ui);
    ui.focus(list);
    key(&mut ui, Key::Enter, Modifiers::NONE);
    assert_eq!(log.borrow().activated, vec![vec![1]]);
    assert_eq!(submits.get(), 0);
}

/// Selected keys whose rows are not in the list stay selected but are
/// never acted on: not by the context menu, not by activation.
#[test]
fn keys_not_in_the_list_are_never_acted_on() {
    let items = signal(vms(3));
    let selection = signal(vec![2, 99]);
    let log = Shared::default();
    let l = log.clone();
    let mut ui = ui_for(Theme::system(), move || {
        multi_list(items, selection, l.clone())
    });
    let id = row_widget(&ui, "vm 2");
    ui.request_context_menu(id, 4.0, 4.0);
    assert_eq!(log.borrow().menus, vec![vec![2]]);
    let list = list_widget(&ui);
    ui.request_context_menu(list, 4.0, 4.0);
    assert_eq!(log.borrow().menus[1], vec![2], "the list's own menu");
    ui.focus(list);
    key(&mut ui, Key::Enter, Modifiers::NONE);
    assert_eq!(log.borrow().activated, vec![vec![2]]);
    assert_eq!(
        selection.get(),
        vec![2, 99],
        "the pending key stays selected"
    );
}

/// A list that does not select activates the row last clicked on Return.
#[test]
fn a_list_without_selection_activates_the_clicked_row_on_return() {
    let calls = signal(Vec::new());
    let mut ui = ui_for(Theme::system(), move || {
        List::new(|| vms(2), |v| v.id, row)
            .on_activate(move |ids| calls.set(ids))
            .into()
    });
    click(&mut ui, "vm 2", Modifiers::NONE, 1);
    key(&mut ui, Key::Enter, Modifiers::NONE);
    assert_eq!(calls.get(), vec![2]);
}

/// The plain-data form: keyed rows in a signal, with accessories by key.
#[test]
fn a_list_of_plain_data_rows() {
    use crate::components::content::{ListItem, ListRowProps};
    let items = signal(vec![
        ListItem::new(1_u32, ListRowProps::new("build-01").subtitle("Running")),
        ListItem::new(2, ListRowProps::new("build-02")),
    ]);
    let selection = signal(Vec::new());
    let mut ui = ui_for(Theme::system(), move || {
        List::from_items(items)
            .multi_selection(selection)
            .accessory(|k| (*k == 1).then(|| crate::view::Text::new("badge").into()))
            .into()
    });
    assert_eq!(tagged(&ui, tags::LIST_ROW).len(), 2);
    assert!(ui.has_text("badge"));
    click(&mut ui, "build-02", Modifiers::NONE, 1);
    assert_eq!(selection.get(), vec![2]);
    items.update(|v| v.push(ListItem::new(3, ListRowProps::new("build-03"))));
    ui.flush();
    assert_eq!(tagged(&ui, tags::LIST_ROW).len(), 3);
}

// ---------------------------------------------------------------------------
// Review round 2 regression (PR #28): failed before its fix.

/// The row last clicked survives an unrelated rebuild of an ancestor that
/// keeps the list's widget, so Return still activates it.
#[test]
fn the_last_clicked_row_survives_an_ancestor_rebuild() {
    let calls = signal(Vec::new());
    let redraw = signal(0_u32);
    let mut ui = ui_for(Theme::system(), move || {
        crate::view::Dyn::new(move || {
            let _ = redraw.get();
            List::new(|| vms(3), |v| v.id, row)
                .on_activate(move |ids| calls.set(ids))
                .into()
        })
        .into()
    });
    click(&mut ui, "vm 2", Modifiers::NONE, 1);
    let (list, row2) = (list_widget(&ui), row_widget(&ui, "vm 2"));
    for n in 1..=2 {
        redraw.set(n);
        ui.flush();
        assert_eq!(ui.focused(), Some(list), "rebuild {n}: same focused list");
        assert_eq!(row_widget(&ui, "vm 2"), row2, "rebuild {n}: same row");
    }
    key(&mut ui, Key::Enter, Modifiers::NONE);
    assert_eq!(calls.get(), vec![2]);
}

/// Return in a focused list that has nothing to activate is not the
/// list's: the window's default button gets it (one owner per press).
#[test]
fn return_with_nothing_to_activate_presses_the_default_button() {
    use crate::protocol::ButtonRole;
    use crate::view::{Button, Column};
    type MakeList = fn(Signal<Vec<Vm>>, Shared) -> View;
    let cases: [(&str, MakeList); 3] = [
        ("an empty selection", |items, log| {
            single_list(items, signal(None), log)
        }),
        ("no activate handler", |items, _| {
            List::new(move || items.get(), |vm| vm.id, row)
                .selection(signal(Some(1)))
                .into()
        }),
        (
            "a list that does not select, nothing clicked",
            |items, log| {
                List::new(move || items.get(), |vm| vm.id, row)
                    .on_activate(move |ids| log.borrow_mut().activated.push(ids))
                    .into()
            },
        ),
    ];
    for (what, list) in cases {
        let items = signal(vms(2));
        let log = Shared::default();
        let l = log.clone();
        let submits = signal(0_u32);
        let mut ui = ui_for(Theme::system(), move || {
            Column::new()
                .child(list(items, l.clone()))
                .child(
                    Button::new("Submit")
                        .role(ButtonRole::Default)
                        .on_click(move || submits.update(|n| *n += 1)),
                )
                .into()
        });
        let id = list_widget(&ui);
        ui.focus(id);
        key(&mut ui, Key::Enter, Modifiers::NONE);
        assert!(log.borrow().activated.is_empty(), "{what}");
        assert_eq!(submits.get(), 1, "{what}: the default button has it");
    }
}

/// A focused list's selected row takes the selected-content colours, and
/// the list takes the theme's own component style. Each token has a colour
/// of its own, so painting a different token fails.
#[test]
fn a_selected_row_takes_the_selected_content_colours() {
    use crate::theme::ColorToken as T;
    for (name, theme) in IDIOMS {
        let (mut theme, rgba) = super::distinct(
            theme(),
            &[
                T::SelectedBackground,
                T::SelectedLabel,
                T::Accent,
                T::OnAccent,
                T::Label,
                T::SecondaryLabel,
            ],
        );
        // A list style no stock theme has, so a list that skips
        // `theme.components` is caught.
        let own = crate::protocol::Rgba::rgb(1, 2, 3);
        theme.components.list.rest.background = Some(crate::theme::Color::Rgba(own));
        let items = signal(vms(3));
        let selection = signal(Some(2));
        let mut ui = ui_for(theme, move || {
            single_list(items, selection, Shared::default())
        });
        let list = list_widget(&ui);
        ui.focus(list);
        ui.flush();
        let row = &ui.widgets[&row_widget(&ui, "vm 2")];
        assert_eq!(row.background, Some(rgba(T::SelectedBackground)), "{name}");
        let colours = text_colours(&ui, "vm 2");
        assert_eq!(
            colours,
            vec![Some(rgba(T::SelectedLabel)), Some(rgba(T::SelectedLabel))],
            "{name}: a selected row's title and subtitle"
        );
        let colours = text_colours(&ui, "vm 1");
        assert_eq!(
            colours,
            vec![Some(rgba(T::Label)), Some(rgba(T::SecondaryLabel))],
            "{name}: a row at rest"
        );
        assert_eq!(
            ui.widgets[&list].background,
            Some(own),
            "{name}: the theme's list style"
        );
    }
}

/// A row draws every part of the shared `list_row` style in each state:
/// border colour and width, and each state's radius.
#[test]
fn rows_honour_the_whole_list_row_style() {
    use crate::theme::{Color, Length};
    let rgb = crate::protocol::Rgba::rgb;
    let mut theme = super::macos();
    let row = &mut theme.components.list_row;
    row.rest.border = Some(Color::Rgba(rgb(9, 9, 9)));
    row.rest.border_width = Some(Length::Points(3.0));
    row.rest.radius = Some(Length::Points(7.0));
    row.selected.radius = Some(Length::Points(18.0));
    row.selected.border = Some(Color::Rgba(rgb(8, 8, 8)));
    row.focused.radius = Some(Length::Points(11.0));
    row.pressed.border_width = Some(Length::Points(1.0));
    // A selecting list: the focused selected row, then the same row with
    // the list unfocused (the style's `pressed`).
    let selection = signal(Some(2));
    let mut ui = ui_for(theme.clone(), move || {
        single_list(signal(vms(3)), selection, Shared::default())
    });
    let list = list_widget(&ui);
    ui.focus(list);
    ui.flush();
    let look = |ui: &HeadlessUi, title| {
        let w = &ui.widgets[&row_widget(ui, title)];
        (w.border_color, w.border_width, w.corner_radius)
    };
    assert_eq!(
        look(&ui, "vm 2"),
        (Some(rgb(8, 8, 8)), 3.0, 18.0),
        "selected, focused"
    );
    assert_eq!(look(&ui, "vm 1"), (Some(rgb(9, 9, 9)), 3.0, 7.0), "at rest");
    ui.blur();
    ui.flush();
    assert_eq!(
        look(&ui, "vm 2"),
        (Some(rgb(9, 9, 9)), 1.0, 7.0),
        "selected, unfocused"
    );
    // A list that does not select: the row last clicked, in a focused
    // list, is the style's `focused`.
    let mut ui = ui_for(theme, move || List::new(|| vms(3), |v| v.id, row_fn).into());
    click(&mut ui, "vm 3", Modifiers::NONE, 1);
    assert_eq!(
        look(&ui, "vm 3"),
        (Some(rgb(9, 9, 9)), 3.0, 11.0),
        "focused"
    );
    assert_eq!(look(&ui, "vm 1").2, 7.0, "at rest");
}

/// The colours of a row's title and subtitle (`vm {id}` and its state).
fn text_colours(ui: &HeadlessUi, title: &str) -> Vec<Option<crate::protocol::Rgba>> {
    let id: u32 = title[3..].parse().expect("vm id");
    let state = vms(id).last().expect("the vm").state;
    [title, state]
        .into_iter()
        .map(|text| {
            let row = ui.absolute_frame(row_widget(ui, title));
            ui.widgets
                .iter()
                .filter(|(_, w)| w.text == text && w.kind == crate::protocol::WidgetKind::Label)
                .find(|(id, _)| {
                    let f = ui.absolute_frame(**id);
                    f.y >= row.y && f.y < row.y + row.height
                })
                .and_then(|(_, w)| w.text_color)
        })
        .collect()
}

fn row_fn(vm: &Vm) -> ListRow {
    row(vm)
}

/// A rebuilt list takes what its previous build left rather than keeping
/// a reference to it: a key that leaves the list is released.
#[test]
fn a_rebuilt_list_releases_the_keys_it_no_longer_shows() {
    let first = Rc::new(1_u32);
    let weak = Rc::downgrade(&first);
    let items = signal(vec![first, Rc::new(2_u32)]);
    let redraw = signal(0_u32);
    let mut ui = ui_for(Theme::system(), move || {
        crate::view::Dyn::new(move || {
            let _ = redraw.get();
            List::new(
                move || items.get(),
                |k: &Rc<u32>| k.clone(),
                |k| ListRow::new(format!("vm {k}")),
            )
            .on_activate(|_| {})
            .into()
        })
        .into()
    });
    click(&mut ui, "vm 1", Modifiers::NONE, 1);
    redraw.set(1);
    ui.flush();
    items.update(|v| {
        v.remove(0);
    });
    ui.flush();
    assert!(weak.upgrade().is_none(), "the removed key is released");
}

/// A list rebuilt with no rows forgets what was clicked before: when the
/// rows come back, Return needs a fresh click.
#[test]
fn a_list_rebuilt_empty_needs_a_fresh_click() {
    let calls = signal(Vec::<Vec<u32>>::new());
    let redraw = signal(0_u32);
    let restored = signal(false);
    let mut ui = ui_for(Theme::system(), move || {
        crate::view::Dyn::new(move || {
            // The rebuild's list starts empty; the list before it never
            // saw its rows go.
            let empty = redraw.get() == 1;
            List::new(
                move || {
                    if empty && !restored.get() {
                        Vec::new()
                    } else {
                        vms(3)
                    }
                },
                |v| v.id,
                row,
            )
            .on_activate(move |ids| calls.update(|c| c.push(ids)))
            .into()
        })
        .into()
    });
    click(&mut ui, "vm 2", Modifiers::NONE, 1);
    redraw.set(1);
    ui.flush();
    restored.set(true);
    ui.flush();
    key(&mut ui, Key::Enter, Modifiers::NONE);
    assert_eq!(
        calls.get(),
        Vec::<Vec<u32>>::new(),
        "nothing clicked since the rebuild"
    );
    click(&mut ui, "vm 2", Modifiers::NONE, 1);
    key(&mut ui, Key::Enter, Modifiers::NONE);
    assert_eq!(calls.get(), vec![vec![2]]);
}

/// Rows tell assistive technology which of them are selected, and follow
/// the selection.
#[test]
fn rows_report_their_selected_state() {
    let selection = signal(vec![2_u32]);
    let mut ui = ui_for(Theme::system(), move || {
        multi_list(signal(vms(3)), selection, Shared::default())
    });
    let selected = |ui: &HeadlessUi| -> Vec<bool> {
        ["vm 1", "vm 2", "vm 3"]
            .iter()
            .map(|t| ui.widgets[&row_widget(ui, t)].chrome.a11y_selected)
            .collect()
    };
    assert_eq!(selected(&ui), vec![false, true, false]);
    selection.set(vec![1, 3]);
    ui.flush();
    assert_eq!(selected(&ui), vec![true, false, true]);
}

/// A keyboard move scrolls the row it moves to into view; a click does
/// not ask for a scroll.
#[test]
fn a_keyboard_move_scrolls_its_row_into_view() {
    let selection = signal(None);
    let mut ui = ui_for(Theme::system(), move || {
        single_list(signal(vms(40)), selection, Shared::default())
    });
    click(&mut ui, "vm 1", Modifiers::NONE, 1);
    assert!(
        ui.chrome.scrolled_into_view.is_empty(),
        "a click scrolls nothing"
    );
    key(&mut ui, Key::End, Modifiers::NONE);
    assert_eq!(ui.chrome.scrolled_into_view, vec![row_widget(&ui, "vm 40")]);
    key(&mut ui, Key::ArrowUp, Modifiers::NONE);
    assert_eq!(
        ui.chrome.scrolled_into_view.last(),
        Some(&row_widget(&ui, "vm 39"))
    );
}

/// Component tags are polish tags: core-only, never an accessibility
/// identifier, so an app's own test identifier is the only one.
#[test]
fn component_tags_leave_the_test_identifier_to_the_app() {
    let ui = ui_for(Theme::system(), || {
        List::new(|| vms(1), |v| v.id, |v| ListRow::new(v.name.clone())).into()
    });
    let row = row_widget(&ui, "vm 1");
    assert_eq!(ui.core().polish_tag(row), Some(tags::LIST_ROW));
    assert_eq!(ui.widgets[&row].a11y_identifier, None);
    assert!(!ui.a11y_tree().contains("list.row"), "never exposed");
}

/// A theme change that only repaints rows (here a 3pt row border, then
/// none) reaches the rows through reactive props: no row is rebuilt, so
/// an accessory's editor keeps its widget and its unsaved text.
#[test]
fn a_repainting_theme_change_keeps_rows_and_their_accessories() {
    use crate::theme::{Color, Length};
    use crate::view::TextInput;
    let bordered = signal(true);
    let mut ui = ui_for(Theme::system(), move || {
        crate::ThemeScope::modify(
            move |t| {
                if bordered.get() {
                    let row = &mut t.components.list_row;
                    row.rest.border = Some(Color::Rgba(crate::protocol::Rgba::rgb(9, 9, 9)));
                    row.rest.border_width = Some(Length::Points(3.0));
                }
            },
            List::new(
                || vms(2),
                |v| v.id,
                |v| ListRow::new(v.name.clone()).accessory(TextInput::new()),
            ),
        )
        .into()
    });
    let row_id = row_widget(&ui, "vm 1");
    assert_eq!(ui.widgets[&row_id].border_width, 3.0);
    let editor = *ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == crate::protocol::WidgetKind::TextInput)
        .min_by_key(|(_, w)| w.order)
        .expect("an editor")
        .0;
    ui.type_text(editor, "Unsaved");
    bordered.set(false);
    ui.flush();
    assert_eq!(row_widget(&ui, "vm 1"), row_id, "the same row");
    assert_eq!(ui.widgets[&row_id].border_width, 0.0, "repainted");
    assert!(ui.widgets.contains_key(&editor), "the same editor");
    assert_eq!(ui.widgets[&editor].text, "Unsaved", "with its draft");
}

/// A list rebuilt with no rows releases what its previous build left at
/// once, not when rows next appear.
#[test]
fn a_list_rebuilt_empty_releases_the_old_cursor_at_once() {
    let first = Rc::new(1_u32);
    let weak = Rc::downgrade(&first);
    let items = signal(vec![first, Rc::new(2_u32)]);
    let redraw = signal(0_u32);
    let mut ui = ui_for(Theme::system(), move || {
        crate::view::Dyn::new(move || {
            // The rebuild's list is built empty; the list before it never
            // sees its rows go (it reads them untracked).
            let empty = redraw.get() == 1;
            List::new(
                move || {
                    if empty {
                        Vec::new()
                    } else {
                        crate::reactive::untrack(|| items.get())
                    }
                },
                |k: &Rc<u32>| k.clone(),
                |k| ListRow::new(format!("vm {k}")),
            )
            .on_activate(|_| {})
            .into()
        })
        .into()
    });
    click(&mut ui, "vm 1", Modifiers::NONE, 1);
    items.set(Vec::new());
    redraw.set(1);
    ui.flush();
    assert!(weak.upgrade().is_none(), "the old cursor's key is released");
}

// ---------------------------------------------------------------------------
// Page Up/Down, type-to-select, icons and sizing

fn selected_single(n: u32, selection: Signal<Option<u32>>) -> impl Fn() -> View + 'static {
    move || {
        let items = signal(vms(n));
        single_list(items, selection, Shared::default())
    }
}

#[test]
fn page_up_and_page_down_move_by_the_rows_the_list_shows() {
    for (name, theme) in IDIOMS {
        let selection = signal(None);
        let mut ui = ui_for(theme(), selected_single(100, selection));
        click(&mut ui, "vm 1", Modifiers::NONE, 1);
        let list = ui.absolute_frame(list_widget(&ui));
        let pitch = ui.absolute_frame(row_widget(&ui, "vm 2")).y
            - ui.absolute_frame(row_widget(&ui, "vm 1")).y;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let page = (list.height / pitch).floor() as u32;
        assert!(page > 1, "{name}: {page}");
        key(&mut ui, Key::PageDown, Modifiers::NONE);
        assert_eq!(selection.get(), Some(1 + page), "{name}");
        key(&mut ui, Key::PageDown, Modifiers::NONE);
        assert_eq!(selection.get(), Some(1 + 2 * page), "{name}");
        key(&mut ui, Key::PageUp, Modifiers::NONE);
        assert_eq!(selection.get(), Some(1 + page), "{name}");
        key(&mut ui, Key::PageUp, Modifiers::NONE);
        key(&mut ui, Key::PageUp, Modifiers::NONE);
        assert_eq!(selection.get(), Some(1), "{name}: stops at the first row");
        key(&mut ui, Key::End, Modifiers::NONE);
        key(&mut ui, Key::PageDown, Modifiers::NONE);
        assert_eq!(selection.get(), Some(100), "{name}: stops at the last row");
    }
}

#[test]
fn typing_selects_the_row_whose_title_starts_with_it() {
    let names = ["Apple", "Banana", "Blueberry", "Cherry", "blackcurrant"];
    let selection = signal(None::<usize>);
    let mut ui = ui_for(crate::theme::Theme::macos(), move || {
        List::new(
            move || (0..names.len()).collect::<Vec<_>>(),
            |i| *i,
            move |i| ListRow::new(names[*i]),
        )
        .selection(selection)
        .into()
    });
    let list = list_widget(&ui);
    ui.focus(list);
    let typed = |ui: &mut HeadlessUi, text: &str| {
        for c in text.chars() {
            key(ui, Key::Character(c), Modifiers::NONE);
        }
    };
    typed(&mut ui, "b");
    assert_eq!(selection.get(), Some(1), "the first match");
    typed(&mut ui, "l");
    assert_eq!(selection.get(), Some(2), "a longer prefix");
    typed(&mut ui, "u");
    assert_eq!(selection.get(), Some(2), "still matching: it stays");
    ui.advance_timers(TYPEAHEAD_TIMEOUT_MS);
    typed(&mut ui, "C");
    assert_eq!(
        selection.get(),
        Some(3),
        "a pause starts a new search; case is ignored"
    );
    ui.advance_timers(TYPEAHEAD_TIMEOUT_MS);
    typed(&mut ui, "b");
    assert_eq!(selection.get(), Some(4), "from the current row, wrapping");
    typed(&mut ui, "b");
    assert_eq!(
        selection.get(),
        Some(1),
        "a repeated letter steps to the next match"
    );
    typed(&mut ui, "b");
    assert_eq!(selection.get(), Some(2));
    ui.advance_timers(TYPEAHEAD_TIMEOUT_MS);
    typed(&mut ui, "z");
    assert_eq!(selection.get(), Some(2), "no match: the selection stays");
    ui.advance_timers(TYPEAHEAD_TIMEOUT_MS);
    key(&mut ui, Key::Character('a'), Modifiers::PRIMARY);
    assert_eq!(selection.get(), Some(2), "a shortcut is not typing");
}

#[test]
fn a_row_icon_is_sized_to_the_row_icon_size_and_an_unknown_name_falls_back() {
    use crate::components::content::{RowIcon, FALLBACK_ICON};
    use crate::protocol::Icon;
    for (name, theme) in IDIOMS {
        let theme = theme();
        let size = theme.layout.row_icon_size;
        let ui = ui_for(theme, || {
            List::new(
                || vec![1u32],
                |i| *i,
                |_| ListRow::new("Documents").icon(Icon::Settings),
            )
            .into()
        });
        let row = ui.absolute_frame(row_widget(&ui, "Documents"));
        let icons = ui
            .widgets
            .keys()
            .map(|id| ui.absolute_frame(*id))
            .filter(|f| f.width == size && f.height == size)
            .filter(|f| f.x >= row.x && f.y >= row.y && f.y + f.height <= row.y + row.height)
            .count();
        assert_eq!(icons, 1, "{name}: one {size}pt icon in the row");
    }
    assert_eq!(RowIcon::from("settings"), RowIcon::Icon(Icon::Settings));
    assert_eq!(RowIcon::from("no-such-icon"), RowIcon::Icon(FALLBACK_ICON));
}

#[test]
fn a_short_list_fits_its_rows_or_shows_at_most_some() {
    use crate::components::content::ListSizing;
    use crate::view::Column;
    for (name, theme) in IDIOMS {
        let theme = theme();
        let height = theme
            .layout
            .row_height(crate::protocol::ControlSize::Regular);
        let inset = theme.space(crate::theme::Space::Xxs);
        for (sizing, rows, shown) in [
            (ListSizing::FitContent, 3u32, 3.0f32),
            (ListSizing::MaxVisibleRows(4), 10, 4.0),
            (ListSizing::MaxVisibleRows(4), 2, 2.0),
        ] {
            let items = signal(vms(rows));
            let ui = ui_for(theme.clone(), move || {
                Column::new()
                    .child(
                        List::new(
                            move || items.get(),
                            |vm| vm.id,
                            |vm| ListRow::new(vm.name.clone()),
                        )
                        .sizing(sizing),
                    )
                    .into()
            });
            let list = ui.absolute_frame(list_widget(&ui));
            let row = ui
                .absolute_frame(row_widget(&ui, "vm 1"))
                .height
                .max(height);
            assert_eq!(
                list.height,
                shown * row + 2.0 * inset,
                "{name} {sizing:?} with {rows} rows"
            );
        }
    }
}

#[test]
fn a_lists_gap_separates_its_rows() {
    for (name, theme) in IDIOMS {
        let theme = theme();
        let gap = theme.space(crate::theme::Space::Xs);
        let ui = ui_for(theme, || {
            List::new(|| vms(3), |vm| vm.id, |vm| ListRow::new(vm.name.clone()))
                .gap(crate::theme::Space::Xs)
                .into()
        });
        let (a, b) = (
            ui.absolute_frame(row_widget(&ui, "vm 1")),
            ui.absolute_frame(row_widget(&ui, "vm 2")),
        );
        assert_eq!(b.y - (a.y + a.height), gap, "{name}");
    }
}

/// Rows 2, 4 and 5 of five are disabled.
fn disabled_row(vm: &Vm) -> ListRow {
    let disabled = matches!(vm.id, 2 | 4 | 5);
    row(vm).disabled(disabled).test_id(format!("vm.{}", vm.id))
}

/// Press and release the primary button on the row `title`, wherever the
/// press lands.
pub(super) fn press(ui: &mut HeadlessUi, title: &str, modifiers: Modifiers) {
    let id = row_widget(ui, title);
    let f = ui.absolute_frame(id);
    let window = ui.window_of(id);
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    ui.pointer_down_with(window, x, y, PointerButton::Primary, modifiers, 1);
    ui.pointer_up(window, x, y, PointerButton::Primary);
}

#[test]
fn a_disabled_row_is_dimmed_and_never_selected_by_click_or_keyboard() {
    for (name, theme) in IDIOMS {
        let items = signal(vms(5));
        let selection = signal(None::<u32>);
        let log = Shared::default();
        let l = log.clone();
        let mut ui = ui_for(theme(), move || {
            List::new(move || items.get(), |vm| vm.id, disabled_row)
                .selection(selection)
                .on_activate({
                    let l = l.clone();
                    move |ids| l.borrow_mut().activated.push(ids)
                })
                .into()
        });
        let list = list_widget(&ui);
        ui.focus(list);
        key(&mut ui, Key::ArrowDown, Modifiers::NONE);
        assert_eq!(selection.get(), Some(1), "{name}");
        key(&mut ui, Key::ArrowDown, Modifiers::NONE);
        assert_eq!(
            selection.get(),
            Some(3),
            "{name}: Down skips a disabled row"
        );
        key(&mut ui, Key::ArrowDown, Modifiers::NONE);
        assert_eq!(
            selection.get(),
            Some(3),
            "{name}: no enabled row below, so Down stays"
        );
        key(&mut ui, Key::End, Modifiers::NONE);
        assert_eq!(
            selection.get(),
            Some(3),
            "{name}: End is the last enabled row"
        );
        key(&mut ui, Key::ArrowUp, Modifiers::NONE);
        assert_eq!(selection.get(), Some(1), "{name}: Up skips a disabled row");
        press(&mut ui, "vm 4", Modifiers::NONE);
        assert_eq!(
            selection.get(),
            Some(1),
            "{name}: a click on a disabled row"
        );
        // Even when the app selects a disabled row, it is not activated.
        selection.set(Some(2));
        ui.flush();
        key(&mut ui, Key::Enter, Modifiers::NONE);
        assert!(log.borrow().activated.is_empty(), "{name}");

        let row2 = row_widget(&ui, "vm 2");
        assert!(!ui.widgets[&row2].enabled, "{name}: reported disabled");
        assert!(ui.widgets[&row_widget(&ui, "vm 1")].enabled, "{name}");
        assert_eq!(
            ui.find_by_test_id("vm.2"),
            Some(row2),
            "{name}: its test id"
        );
        let title = |ui: &HeadlessUi, text: &str| {
            ui.widgets
                .values()
                .find(|w| w.text == text)
                .and_then(|w| w.text_color)
        };
        assert_ne!(
            title(&ui, "vm 2"),
            title(&ui, "vm 3"),
            "{name}: a disabled row is dimmed"
        );
    }
}

#[test]
fn select_all_and_shift_ranges_leave_out_disabled_rows() {
    let items = signal(vms(5));
    let selection = signal(Vec::<u32>::new());
    let mut ui = ui_for(Theme::system(), move || {
        List::new(move || items.get(), |vm| vm.id, disabled_row)
            .multi_selection(selection)
            .into()
    });
    ui.focus(list_widget(&ui));
    key(&mut ui, Key::Character('a'), Modifiers::PRIMARY);
    assert_eq!(selection.get(), vec![1, 3]);
    click(&mut ui, "vm 1", Modifiers::NONE, 1);
    press(&mut ui, "vm 3", Modifiers::SHIFT);
    assert_eq!(selection.get(), vec![1, 3], "the range skips row 2");
}

#[test]
fn a_pane_list_keeps_the_lists_background_without_its_box() {
    use crate::components::content::ListStyle;
    for (name, theme) in IDIOMS {
        let surface = |style: ListStyle| {
            let items = signal(vms(3));
            let ui = ui_for(theme(), move || {
                List::new(move || items.get(), |vm| vm.id, row)
                    .style(style)
                    .into()
            });
            let w = &ui.widgets[&list_widget(&ui)];
            (w.background, w.border_width, w.corner_radius)
        };
        let (plain_bg, plain_border, plain_radius) = surface(ListStyle::Plain);
        assert!(
            plain_border > 0.0 || plain_radius > 0.0,
            "{name}: a plain list is a box"
        );
        let (bg, border, radius) = surface(ListStyle::Pane);
        assert_eq!(bg, plain_bg, "{name}: the list's background");
        assert_eq!((border, radius), (0.0, 0.0), "{name}: no box");
    }
}

/// Review of #57 batch 2: a context click on a disabled row shows no menu
/// and does not ask the app's builder (which would offer its items with no
/// rows to act on); an enabled row still gets its menu.
#[test]
fn a_disabled_row_has_no_context_menu() {
    let items = signal(vms(4));
    let selection = signal(Vec::<u32>::new());
    let log = Shared::default();
    let menus = log.clone();
    let mut ui = ui_for(Theme::system(), move || {
        let menus = menus.clone();
        List::new(move || items.get(), |vm| vm.id, disabled_row)
            .multi_selection(selection)
            .context_menu(move |ids| {
                menus.borrow_mut().menus.push(ids);
                Menu::new("").item(MenuItem::new("New", || {}))
            })
            .into()
    });
    ui.request_context_menu(row_widget(&ui, "vm 2"), 4.0, 4.0);
    assert!(log.borrow().menus.is_empty(), "the builder was not asked");
    assert!(ui.context_menu.is_none(), "no menu shown");
    ui.request_context_menu(row_widget(&ui, "vm 1"), 4.0, 4.0);
    assert_eq!(log.borrow().menus, vec![vec![1]]);
}

// ---------------------------------------------------------------------------
// Long text (wave 5, phase 5b-1)

/// 400 characters of words.
fn long_words() -> String {
    "Waiting for the build host to answer. "
        .chars()
        .cycle()
        .take(400)
        .collect()
}

/// The window widths long rows are checked at.
const WIDTHS: [f32; 3] = [320.0, 720.0, 1200.0];

/// One `row` in a list `width` points wide.
fn one_row(theme: Theme, width: f32, row: impl Fn() -> ListRow + 'static) -> HeadlessUi {
    let row = Rc::new(row);
    run(theme, width, 400.0, move || {
        let row = row.clone();
        List::new(|| vec![1u32], |i| *i, move |_| row()).into()
    })
}

/// The only button's frame, and whether all of it is inside the window.
fn button_frame(ui: &HeadlessUi) -> crate::protocol::Rect {
    let mut buttons = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == WidgetKind::Button);
    let (&id, _) = buttons.next().expect("a button");
    assert!(buttons.next().is_none(), "one button");
    ui.absolute_frame(id)
}

/// The label showing `text`.
fn label<'a>(ui: &'a HeadlessUi, text: &str) -> (&'a crate::headless::FakeWidget, f32) {
    let (id, widget) = ui
        .widgets
        .iter()
        .find(|(_, w)| w.kind == WidgetKind::Label && w.text == text)
        .expect("a label with the text");
    (widget, ui.absolute_frame(*id).x)
}

/// Appliance's bug: a long title or subtitle pushed the row's accessory
/// out of the window. The accessory keeps the width it has in a short
/// row, inside the window, and the texts end before it.
#[test]
fn long_text_never_moves_or_narrows_a_rows_accessory() {
    // A path or a hash has nowhere to break.
    for (what, text) in [("words", long_words()), ("one word", "x".repeat(400))] {
        for (name, theme) in IDIOMS {
            for width in WIDTHS {
                for icon in [false, true] {
                    for lines in [1, 3, 0] {
                        let build = move |title: String, subtitle: String| {
                            let row = ListRow::new(title)
                                .subtitle(subtitle)
                                .title_lines(lines)
                                .subtitle_lines(lines)
                                .accessory(Button::new("Connect"));
                            if icon {
                                row.icon(crate::protocol::Icon::Settings)
                            } else {
                                row
                            }
                        };
                        let short = one_row(theme(), width, move || {
                            build("Build host".into(), "Ready".into())
                        });
                        let expected = button_frame(&short);
                        let case = format!("{name} {width}pt icon={icon} lines={lines} {what}");
                        assert!(expected.x + expected.width <= width, "{case}");
                        for (title, subtitle) in [
                            (text.clone(), "Ready".to_string()),
                            ("Build host".to_string(), text.clone()),
                            (text.clone(), text.clone()),
                        ] {
                            let (t, s) = (title.clone(), subtitle.clone());
                            let ui = one_row(theme(), width, move || build(t.clone(), s.clone()));
                            let button = button_frame(&ui);
                            assert_eq!(
                                (button.x, button.width),
                                (expected.x, expected.width),
                                "{case}: the accessory is whole and where a short row has it"
                            );
                            for shown in [&title, &subtitle] {
                                let (widget, x) = label(&ui, shown);
                                assert!(
                                    x + widget.frame.width <= button.x,
                                    "{case}: the text ends before the accessory"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The texts give up all their width, then the gap before the accessory its
/// own: an accessory that fits the row is whole. One wider than the row's
/// content is narrowed to it, unless the app gave it a minimum width.
#[test]
fn an_accessory_is_whole_until_it_is_wider_than_its_row() {
    for (name, theme) in IDIOMS {
        for icon in [false, true] {
            // The row's content box, and what an icon takes of it.
            let row = |accessory: Option<(f32, f32)>| {
                one_row(theme(), 320.0, move || {
                    let mut row = ListRow::new("x".repeat(400));
                    if icon {
                        row = row.icon(crate::protocol::Icon::Settings);
                    }
                    match accessory {
                        Some((width, min)) => {
                            let button = Button::new("Go").width(width);
                            row.accessory(match min > 0.0 {
                                true => button.min_width(min),
                                false => button,
                            })
                        }
                        None => row,
                    }
                })
            };
            let (title, x) = {
                let ui = row(None);
                let (title, x) = label(&ui, &"x".repeat(400));
                (title.frame.width, x)
            };
            let (start, room, end) = (x, title, x + title);
            let case = |what: &str| format!("{name} icon={icon}: {what}");
            // Wider than the room less the gap, and exactly the room.
            for width in [room - 2.0, room] {
                let button = button_frame(&row(Some((width, 0.0))));
                assert!((button.width - width).abs() <= 1.0, "{}", case("whole"));
                assert!(
                    (button.x + button.width - end).abs() <= 1.0,
                    "{}",
                    case("at the end")
                );
            }
            let wide = button_frame(&row(Some((room + 80.0, 0.0))));
            assert!(
                (wide.x - start).abs() <= 1.0,
                "{} {wide:?}",
                case("from the start")
            );
            assert!(
                (wide.width - room).abs() <= 1.0,
                "{} {wide:?}",
                case("limited")
            );
            // So is one whose own content is wider: a label does not wrap,
            // so its automatic minimum is all of its text.
            let badge = "9".repeat(400);
            let ui = {
                let badge = badge.clone();
                one_row(theme(), 320.0, move || {
                    let mut row = ListRow::new("x".repeat(400));
                    if icon {
                        row = row.icon(crate::protocol::Icon::Settings);
                    }
                    row.accessory(crate::view::Text::new(badge.clone()))
                })
            };
            let (long, x) = label(&ui, &badge);
            assert!(
                x + long.frame.width <= end + 3.0 && long.frame.width > 0.0,
                "{} {:?}",
                case("a long label"),
                long.frame
            );
            // Forced: it keeps the minimum, and the row clips it.
            let forced = button_frame(&row(Some((room + 80.0, room + 80.0))));
            assert!(
                (forced.x - start).abs() <= 1.0,
                "{} {forced:?}",
                case("forced")
            );
            assert!(
                (forced.width - room - 80.0).abs() <= 1.0,
                "{}",
                case("forced")
            );
        }
    }
}

/// Without an accessory the texts still stay inside the row.
#[test]
fn long_text_stays_inside_a_row_without_an_accessory() {
    for (name, theme) in IDIOMS {
        for width in WIDTHS {
            for icon in [false, true] {
                let text = long_words();
                let t = text.clone();
                let ui = one_row(theme(), width, move || {
                    let row = ListRow::new(t.clone());
                    if icon {
                        row.icon(crate::protocol::Icon::Settings)
                    } else {
                        row
                    }
                });
                let (widget, x) = label(&ui, &text);
                assert!(
                    x + widget.frame.width <= width,
                    "{name} {width}pt icon={icon}"
                );
            }
        }
    }
}

/// Title and subtitle are one line each, cut with an ellipsis, unless the
/// row asks for more; 0 is every line.
#[test]
fn a_rows_texts_take_the_lines_they_are_given() {
    use crate::protocol::Truncation;
    for (name, theme) in IDIOMS {
        for accessory in [false, true] {
            let heights = |title_lines: Option<u32>, subtitle_lines: Option<u32>| {
                let (title, subtitle) = (long_words(), format!("{}.", long_words()));
                let (t, s) = (title.clone(), subtitle.clone());
                let ui = one_row(theme(), 320.0, move || {
                    let mut row = ListRow::new(t.clone()).subtitle(s.clone());
                    if let Some(n) = title_lines {
                        row = row.title_lines(n);
                    }
                    if let Some(n) = subtitle_lines {
                        row = row.subtitle_lines(n);
                    }
                    if accessory {
                        row = row.accessory(Button::new("Connect"));
                    }
                    row
                });
                for (text, lines) in [(&title, title_lines), (&subtitle, subtitle_lines)] {
                    let (widget, _) = label(&ui, text);
                    let lines = lines.unwrap_or(1);
                    assert_eq!(widget.line_limit, lines, "{name}");
                    let cut = if lines == 0 {
                        Truncation::None
                    } else {
                        Truncation::End
                    };
                    assert_eq!(widget.truncation, cut, "{name}: {lines} lines");
                }
                (
                    label(&ui, &title).0.frame.height,
                    label(&ui, &subtitle).0.frame.height,
                )
            };
            let (title, subtitle) = heights(None, None);
            assert_eq!(heights(Some(1), Some(1)), (title, subtitle), "{name}");
            assert_eq!(heights(Some(2), None), (2.0 * title, subtitle), "{name}");
            assert_eq!(heights(None, Some(3)), (title, 3.0 * subtitle), "{name}");
            let all = heights(Some(0), Some(0));
            assert!(
                all.0 > 3.0 * title && all.1 > 3.0 * subtitle,
                "{name}: 0 shows every line: {all:?}"
            );
        }
    }
}

/// A line break in the text does not make a one-line title taller.
#[test]
fn a_line_break_does_not_add_a_line_to_a_row() {
    let height = |text: &'static str| {
        let ui = one_row(Theme::system(), 320.0, move || ListRow::new(text));
        label(&ui, text).0.frame.height
    };
    assert_eq!(height("First\nSecond\nThird"), height("First"));
}

/// With room for both, an accessory that grows takes only what the texts'
/// natural width leaves: nothing is cut while there is space.
#[test]
fn a_growing_accessory_does_not_cut_a_title_that_fits() {
    let title = "A title that fits in the row";
    let natural = {
        let ui = run(Theme::system(), 720.0, 400.0, move || {
            crate::view::Row::new()
                .child(crate::view::Text::new(title).text_style(crate::theme::TextRole::Body))
                .into()
        });
        let width = label(&ui, title).0.frame.width;
        width
    };
    let ui = one_row(Theme::system(), 360.0, move || {
        ListRow::new(title).accessory(Button::new("Connect").grow())
    });
    let width = label(&ui, title).0.frame.width;
    assert!(width >= natural, "{width} of {natural}");
}

/// The headless default metrics, reporting `platform`.
struct MetricsOf(crate::theme::Platform);

impl crate::metrics::PlatformMetrics for MetricsOf {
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
    fn platform(&self) -> crate::theme::Platform {
        self.0
    }
}

/// The a11y line of the row titled `vm 1` with `platform` as the
/// accessibility platform (and another keyboard), its subtitle placed by
/// `place`.
fn row_line(platform: crate::theme::Platform, place: Option<SubtitleAccessibility>) -> String {
    let app = App::new().window(Window::new("Rows", move || {
        List::new(
            || vec![1u32],
            |id| *id,
            move |_| {
                let row = ListRow::new("vm 1").subtitle("Running");
                match place {
                    Some(place) => row.subtitle_accessibility(place),
                    None => row,
                }
            },
        )
        .into()
    }));
    let core = UiCore::new(app);
    core.set_metrics(MetricsOf(platform));
    // The keyboard emulates another platform: the accessibility platform
    // is the metrics' (#96's review: GNOME snapshots under macOS keys).
    core.set_keyboard_platform(if platform == crate::theme::Platform::Linux {
        crate::theme::Platform::MacOS
    } else {
        crate::theme::Platform::Linux
    });
    let mut ui = HeadlessUi::from_core(core, crate::headless::headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    let tree = ui.a11y_tree();
    tree.lines()
        .map(str::trim)
        .find(|l| l.starts_with("list-item"))
        .unwrap_or_else(|| panic!("no row in {tree}"))
        .to_string()
}

/// A row's subtitle is read with it: in the name on macOS and Windows (not
/// as help, which VoiceOver reads late and Narrator on request), the
/// description on Linux (as AdwActionRow's subtitle), unless the app
/// places it otherwise.
#[test]
fn a_rows_subtitle_is_read_with_it_the_platforms_way() {
    use crate::theme::Platform;
    assert_eq!(
        row_line(Platform::MacOS, None),
        r#"list-item "vm 1, Running""#
    );
    assert_eq!(
        row_line(Platform::Windows, None),
        r#"list-item "vm 1, Running""#
    );
    assert_eq!(
        row_line(Platform::Linux, None),
        r#"list-item "vm 1" help="Running""#
    );
    let place = |p| row_line(Platform::MacOS, Some(p));
    assert_eq!(
        place(SubtitleAccessibility::Description),
        r#"list-item "vm 1" help="Running""#
    );
    assert_eq!(place(SubtitleAccessibility::Hidden), r#"list-item "vm 1""#);
    assert_eq!(
        row_line(Platform::Linux, Some(SubtitleAccessibility::Name)),
        r#"list-item "vm 1, Running""#
    );
}

/// The background of the selection indicator inside `row`, if it has one.
fn indicator_colour(ui: &HeadlessUi, row: WidgetId) -> Option<crate::protocol::Rgba> {
    let f = ui.absolute_frame(row);
    tagged(ui, tags::ROW_INDICATOR)
        .into_iter()
        .find(|id| {
            let p = ui.absolute_frame(*id);
            p.y >= f.y && p.y < f.y + f.height
        })
        .and_then(|id| ui.widgets[&id].background)
}

/// R5-W5: Windows marks the selected row with WinUI's 3 x 16 accent pill at
/// its leading edge, clear of the row's focus ring (3 points deep, POL-2)
/// and centred on the row; grey while the list has no focus.
/// A row keeps one fill, focused or not, and the pill moves nothing.
#[test]
fn fluent_rows_mark_the_selection_with_a_leading_pill() {
    use crate::theme::ColorToken as T;
    let (theme, rgba) = super::distinct(
        Theme::fluent(),
        &[T::Accent, T::StrongBorder, T::SelectedBackground],
    );
    let items = signal(vms(3));
    let selection = signal(Some(2));
    let mut ui = ui_for(theme, move || {
        single_list(items, selection, Shared::default())
    });
    let (row, other) = (row_widget(&ui, "vm 2"), row_widget(&ui, "vm 1"));
    let pills = tagged(&ui, tags::ROW_INDICATOR);
    assert_eq!(pills.len(), 3, "one indicator per row");
    let pill = ui.absolute_frame(pills[1]);
    let f = ui.absolute_frame(row);
    assert_eq!((pill.width, pill.height), (3.0, 16.0));
    assert_eq!(pill.x, f.x + 3.0, "inside the row's focus ring");
    assert!(
        ((pill.y + pill.height / 2.0) - (f.y + f.height / 2.0)).abs() <= 0.5,
        "centred: {pill:?} in {f:?}"
    );
    assert_eq!(indicator_colour(&ui, row), Some(rgba(T::StrongBorder)));
    assert_eq!(
        indicator_colour(&ui, other),
        Some(crate::protocol::Rgba::new(0, 0, 0, 0))
    );
    let unfocused = ui.widgets[&row].background;
    assert_eq!(unfocused, Some(rgba(T::SelectedBackground)));
    ui.focus(list_widget(&ui));
    ui.flush();
    assert_eq!(indicator_colour(&ui, row), Some(rgba(T::Accent)));
    assert_eq!(ui.widgets[&row].background, unfocused, "one fill");
    // The row's texts sit where they would without the pill.
    let mut plain = Theme::fluent();
    plain.components.row_indicator = crate::theme::ComponentStyle::default();
    let items = signal(vms(3));
    let selection = signal(Some(2));
    let bare = ui_for(plain, move || {
        single_list(items, selection, Shared::default())
    });
    assert!(tagged(&bare, tags::ROW_INDICATOR).is_empty());
    assert_eq!(
        super::frame_of(&ui, "vm 2"),
        super::frame_of(&bare, "vm 2"),
        "the pill is out of the row's layout"
    );
}

/// The other idioms' themes draw no indicator.
#[test]
fn only_fluent_draws_a_selection_indicator() {
    for theme in [Theme::macos(), Theme::adwaita()] {
        let items = signal(vms(3));
        let selection = signal(Some(2));
        let ui = ui_for(theme, move || {
            single_list(items, selection, Shared::default())
        });
        assert!(tagged(&ui, tags::ROW_INDICATOR).is_empty());
    }
}

/// R5-W16: a row with a subtitle on Windows has WinUI's 12pt margin above
/// and below its two lines, at least 56pt, not the one-line inset.
#[test]
fn windows_two_line_rows_have_room_around_their_lines() {
    let items = signal(vms(2));
    let selection = signal(None);
    let ui = ui_for(Theme::fluent(), move || {
        single_list(items, selection, Shared::default())
    });
    let row = ui.absolute_frame(row_widget(&ui, "vm 1"));
    assert!(row.height >= 56.0, "{row:?}");
    let title = super::frame_of(&ui, "vm 1");
    assert!((title.y - row.y - 12.0).abs() < 0.5, "{title:?} in {row:?}");
    for theme in [Theme::macos(), Theme::adwaita()] {
        let items = signal(vms(2));
        let selection = signal(None);
        let ui = ui_for(theme, move || {
            single_list(items, selection, Shared::default())
        });
        let row = ui.absolute_frame(row_widget(&ui, "vm 1"));
        let title = super::frame_of(&ui, "vm 1");
        assert!(
            title.y - row.y < 12.0,
            "unchanged elsewhere: {title:?} in {row:?}"
        );
    }
}

/// Under more contrast the Fluent selection fill is the system's
/// selection colour, focused or not, so a selected row's title and
/// subtitle take the system's text on it, not the plain label colours,
/// which do not read on it (R5-W10, `gallery.lists-high-contrast`).
/// Without more contrast the unfocused selection keeps the label colours.
#[test]
fn a_fluent_selection_takes_the_selected_text_under_more_contrast() {
    use crate::protocol::{Appearance, Environment, SystemColor};
    let items = signal(vms(3));
    let selection = signal(Some(1u32));
    let mut ui = ui_for(Theme::fluent(), move || {
        single_list(items, selection, Shared::default())
    });
    ui.set_appearance(Appearance::Dark);
    let colours = |ui: &HeadlessUi| {
        // The topmost label with this text: vm 1's row (vm 3 is also
        // Running).
        let text = |t: &str| {
            ui.widgets
                .iter()
                .filter(|(_, w)| w.kind == WidgetKind::Label && w.text == t && !w.hidden)
                .min_by(|a, b| {
                    let (fa, fb) = (ui.absolute_frame(*a.0), ui.absolute_frame(*b.0));
                    fa.y.partial_cmp(&fb.y).unwrap()
                })
                .and_then(|(_, w)| w.text_color)
                .unwrap()
        };
        (text("vm 1"), text("Running"))
    };
    assert_eq!(
        colours(&ui),
        (
            SystemColor::Label.placeholder_rgba(),
            SystemColor::SecondaryLabel.placeholder_rgba()
        ),
        "an unfocused selection keeps the label colours"
    );
    ui.set_environment(Environment {
        increase_contrast: true,
        ..Default::default()
    });
    ui.flush();
    let on_selection = SystemColor::SelectedContentText.placeholder_rgba();
    assert_eq!(colours(&ui), (on_selection, on_selection));
}

/// The selection pill (a non-text indicator, 3:1 against its row) is the
/// accent when the list is focused and a strong stroke when not; under
/// more contrast the selection fill is the system's selection colour,
/// which the accent may equal and the stroke may not read on, so the pill
/// takes the system's text on the selection instead, focused or not
/// (R5-W10, WCAG 1.4.11).
#[test]
fn a_fluent_selection_pill_reads_on_the_selection_under_more_contrast() {
    use crate::protocol::{Appearance, Environment, SystemColor};
    let items = signal(vms(3));
    let selection = signal(Some(1u32));
    let mut ui = ui_for(Theme::fluent(), move || {
        single_list(items, selection, Shared::default())
    });
    ui.set_appearance(Appearance::Dark);
    // The pill: the 3-point-wide surface in vm 1's row.
    let pill = |ui: &HeadlessUi| {
        let row = ui.absolute_frame(row_widget(ui, "vm 1"));
        ui.widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::Surface && !w.hidden)
            .map(|(&id, w)| (ui.absolute_frame(id), w))
            .find(|(f, _)| f.width == 3.0 && f.y >= row.y && f.y + f.height <= row.y + row.height)
            .and_then(|(_, w)| w.background)
            .expect("vm 1's pill")
    };
    let theme = Theme::fluent();
    let token = |t| match theme.resolve(t, Appearance::Dark) {
        crate::protocol::ColorValue::Rgba(c) => c,
        crate::protocol::ColorValue::System(c) => c.placeholder_rgba(),
    };
    use crate::theme::ColorToken as T;
    assert_eq!(pill(&ui), token(T::StrongBorder), "unfocused: the stroke");
    ui.set_environment(Environment {
        increase_contrast: true,
        ..Default::default()
    });
    ui.flush();
    let on_selection = SystemColor::SelectedContentText.placeholder_rgba();
    assert_eq!(pill(&ui), on_selection, "unfocused, more contrast");
    click(&mut ui, "vm 1", Modifiers::NONE, 1);
    assert_eq!(pill(&ui), on_selection, "focused, more contrast");
    ui.set_environment(Environment::default());
    ui.flush();
    assert_eq!(pill(&ui), token(T::Accent), "focused: the accent");
}

/// A row's detail text takes the subtitle's colour in each state: the
/// secondary colour at rest and the selection's text on a focused
/// selection, and under more contrast on an unfocused one too, so a
/// count reads on the selection fill (review r1 #4: a secondary-coloured
/// accessory was 2.3:1 on the high-contrast selection).
#[test]
fn a_rows_detail_follows_the_selection() {
    use crate::protocol::{Environment, SystemColor};
    let selection = signal(Some("inbox"));
    let mut ui = ui_for(Theme::fluent(), move || {
        List::new(
            || vec![("inbox", "Inbox", "12"), ("sent", "Sent", "3")],
            |m| m.0,
            |m| ListRow::new(m.1).detail(m.2),
        )
        .label("Mailboxes")
        .selection(selection)
        .into()
    });
    let colour = |ui: &HeadlessUi, t: &str| {
        let (_, w) = ui
            .widgets
            .iter()
            .find(|(_, w)| w.kind == WidgetKind::Label && w.text == t && !w.hidden)
            .expect("the detail");
        w.text_color.unwrap()
    };
    let secondary = SystemColor::SecondaryLabel.placeholder_rgba();
    let on_selection = SystemColor::SelectedContentText.placeholder_rgba();
    assert_eq!(colour(&ui, "3"), secondary, "at rest");
    assert_eq!(colour(&ui, "12"), secondary, "an unfocused selection");
    click(&mut ui, "Inbox", Modifiers::NONE, 1);
    assert_eq!(selection.get(), Some("inbox"));
    assert_eq!(
        colour(&ui, "12"),
        colour(&ui, "Inbox"),
        "focused: the selection's text"
    );
    assert_eq!(colour(&ui, "3"), secondary);
    ui.set_environment(Environment {
        increase_contrast: true,
        ..Default::default()
    });
    ui.flush();
    assert_eq!(colour(&ui, "12"), on_selection, "more contrast");
}

/// Fluent's radio dot is text on the accent, as its switch knob is, not a
/// fixed white, which measured 2.40:1 on the dark appearance's light
/// accent shade (review r1 #4); the other presets keep theirs.
#[test]
fn a_fluent_radio_dot_is_text_on_the_accent() {
    use crate::theme::{ColorToken, ControlState};
    let dot = |t: Theme| {
        t.components
            .radio
            .resolve(ControlState::Selected)
            .foreground
    };
    assert_eq!(dot(Theme::fluent()), Some(ColorToken::OnAccent.into()));
    assert_ne!(dot(Theme::aluminium()), Some(ColorToken::OnAccent.into()));
}

/// Probe of a GTK-like backend (`icons` but no `symbol_images`): a row's
/// symbol falls back to the bundled icon, which the backend draws as its
/// own image, tinted in the theme's secondary colour as before the
/// Fluent pill change, not the raw system colour (review r1 #6). Under
/// Fluent the drawing follows the row's title colour (R5-W10).
#[test]
fn a_gtk_rows_fallback_icon_keeps_the_themes_secondary_colour() {
    use crate::theme::ColorToken;
    let mut caps = crate::headless::headless_capabilities();
    caps.icons = true;
    caps.symbol_images = false;
    let theme = Theme::adwaita().with_color(
        ColorToken::SecondaryLabel,
        crate::protocol::Rgba::rgb(10, 120, 30),
    );
    let ui = HeadlessUi::with_capabilities(
        App::new()
            .window(
                Window::new("t", || {
                    List::from_items(vec![crate::components::content::ListItem::new(
                        1u8,
                        crate::components::content::ListRowProps::new("Row").symbol("no.such"),
                    )])
                    .into()
                })
                .size(300.0, 200.0),
            )
            .theme(theme),
        caps,
    );
    let tints: Vec<_> = ui
        .widgets
        .values()
        .filter(|w| w.kind == WidgetKind::Image)
        .map(|w| w.image_tint)
        .collect();
    assert_eq!(tints, vec![Some(crate::protocol::Rgba::rgb(10, 120, 30))]);
}

/// Under Fluent a row's drawn icon (a backend without `icons`, Win32)
/// follows the row's title colour: the label colour at rest and the
/// system's text on the selection under more contrast (R5-W10). The
/// review-r1 #6 change gave the drawing a theme token, which made its
/// stroke dynamic, and the row then found no stroke to follow and left
/// every icon secondary (`gallery.text` on Windows, run 50301968422).
#[test]
fn a_fluent_rows_drawn_icon_follows_the_rows_title_colour() {
    use crate::components::content::{ListItem, ListRowProps};
    use crate::protocol::{Environment, SystemColor};
    let selection = signal(Some(2u8));
    let mut ui = ui_for(Theme::fluent(), move || {
        List::from_items(vec![
            ListItem::new(1u8, ListRowProps::new("One").icon("play")),
            ListItem::new(2u8, ListRowProps::new("Two").icon("play")),
        ])
        .selection(selection)
        .into()
    });
    let strokes = |ui: &HeadlessUi| -> Vec<_> {
        let mut shapes: Vec<_> = ui
            .widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::Shape && !w.hidden)
            .map(|(&id, w)| (ui.absolute_frame(id).y, w.stroke.map(|s| s.color)))
            .collect();
        shapes.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        shapes.into_iter().map(|(_, c)| c).collect()
    };
    let label = Some(SystemColor::Label.placeholder_rgba().into());
    assert_eq!(
        strokes(&ui),
        vec![label, label],
        "at rest: the label colour"
    );
    ui.set_environment(Environment {
        increase_contrast: true,
        ..Default::default()
    });
    ui.flush();
    let on_selection = Some(SystemColor::SelectedContentText.placeholder_rgba().into());
    assert_eq!(
        strokes(&ui),
        vec![label, on_selection],
        "more contrast: the selected row's icon is text on the selection"
    );
}

/// W6-S2b: the Fluent preset that asks for high contrast follows the OS
/// contrast theme on the mounted path (`ThemeHandle::resolve`), not just
/// in `Theme::resolve_at`: with the OS setting off its selection is the
/// standard one (high contrast there would put WindowText on the user's
/// accent shade, 4.53:1 in light against 14.48:1), on it is the system's
/// Highlight pair, and off again it is standard again.
#[test]
fn a_fluent_app_asking_for_high_contrast_follows_the_os_contrast_theme() {
    use crate::protocol::{Appearance, ColorValue, Environment, SystemColor};
    use crate::theme::{ColorToken as T, Contrast};
    let theme = Theme::fluent().with_contrast(Contrast::High);
    let items = signal(vms(3));
    let selection = signal(Some(1u32));
    let mut ui = ui_for(theme, move || {
        single_list(items, selection, Shared::default())
    });
    ui.set_appearance(Appearance::Light);
    ui.flush();
    // What the backend received for vm 1's selected row: its fill and its
    // title's colour.
    let colours = |ui: &HeadlessUi| {
        let row = row_widget(ui, "vm 1");
        let title = ui
            .widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::Label && w.text == "vm 1" && !w.hidden)
            .min_by(|a, b| {
                let (fa, fb) = (ui.absolute_frame(*a.0), ui.absolute_frame(*b.0));
                fa.y.partial_cmp(&fb.y).unwrap()
            })
            .and_then(|(_, w)| w.text_color)
            .expect("vm 1's title");
        (ui.widgets[&row].background, title)
    };
    let rgba = |value: ColorValue| match value {
        ColorValue::Rgba(c) => c,
        ColorValue::System(c) => c.placeholder_rgba(),
    };
    let standard = Theme::fluent();
    let standard = (
        Some(rgba(
            standard.resolve(T::SelectedBackground, Appearance::Light),
        )),
        rgba(standard.resolve(T::SelectedLabel, Appearance::Light)),
    );
    let contrast_theme = (
        Some(SystemColor::SelectedContentBackground.placeholder_rgba()),
        SystemColor::SelectedContentText.placeholder_rgba(),
    );
    assert_ne!(standard, contrast_theme);
    assert_eq!(colours(&ui), standard, "no OS contrast theme: standard");
    ui.set_environment(Environment {
        increase_contrast: true,
        ..Environment::default()
    });
    ui.flush();
    assert_eq!(
        colours(&ui),
        contrast_theme,
        "an OS contrast theme: Highlight"
    );
    ui.set_environment(Environment {
        increase_contrast: false,
        ..Environment::default()
    });
    ui.flush();
    assert_eq!(
        colours(&ui),
        standard,
        "the contrast theme off again: standard"
    );
}

/// The space between the labels "before" and "after", placed right above
/// and below a list in a column: the list's height, on either path.
fn height_between_labels(ui: &HeadlessUi) -> f32 {
    let frame = |text: &str| {
        let (id, _) = ui
            .widgets
            .iter()
            .find(|(_, w)| w.text == text)
            .unwrap_or_else(|| panic!("the label {text:?}"));
        ui.absolute_frame(*id)
    };
    let (before, after) = (frame("before"), frame("after"));
    after.y - (before.y + before.height)
}

/// A row with a subtitle where the item has a state.
fn row_with_state(vm: &Vm) -> ListRow {
    let row = ListRow::new(vm.name.clone());
    match vm.state {
        "" => row,
        state => row.subtitle(state),
    }
}

/// `MaxVisibleRows(n)` is as tall as the first n rows as they are, on the
/// composed path and the native one: rows with a subtitle show exactly n
/// (not n rows of the platform's height), fewer rows shrink to fit, and a
/// first row growing grows the list. Each height is that of a list fitted
/// to the same rows (`FitContent`, every row built).
#[test]
fn max_visible_rows_follows_the_first_rows_heights() {
    use crate::components::content::{BuildRows, ListSizing};
    use crate::view::{Column, Text};
    let list_of = |items: Signal<Vec<Vm>>, sizing: ListSizing, visible: bool| {
        move || -> View {
            let list = List::new(move || items.get(), |vm| vm.id, row_with_state).sizing(sizing);
            let list = match visible {
                true => list.build_rows(BuildRows::Visible),
                false => list,
            };
            Column::new()
                .child(Text::new("before"))
                .child(list)
                .child(Text::new("after"))
                .into()
        }
    };
    // Where the platform's row is shorter than a row with a subtitle: the
    // case the old cap (n rows of the platform's height) clipped.
    let mut taller = 0;
    for (name, theme) in IDIOMS {
        let fitted = |items: Vec<Vm>| {
            height_between_labels(&ui_for(
                theme(),
                list_of(signal(items), ListSizing::FitContent, false),
            ))
        };
        let (three, two) = (fitted(vms(3)), fitted(vms(2)));
        let plain = theme()
            .layout
            .row_height(crate::protocol::ControlSize::Regular);
        let inset = theme().space(crate::theme::Space::Xxs);
        if three > 3.0 * plain + 2.0 * inset {
            taller += 1;
        }
        let mut plain_first = vms(2);
        plain_first[0].state = "";
        let grown = two;
        let two_plain_first = fitted(plain_first.clone());
        if two_plain_first < grown {
            taller += 1;
        }
        for visible in [false, true] {
            let path = if visible { "native" } else { "composed" };
            let ui = ui_for(
                theme(),
                list_of(signal(vms(10)), ListSizing::MaxVisibleRows(3), visible),
            );
            assert_eq!(
                height_between_labels(&ui),
                three,
                "{name} {path}: exactly three rows"
            );
            let items = signal(plain_first.clone());
            let mut ui = ui_for(
                theme(),
                list_of(items, ListSizing::MaxVisibleRows(3), visible),
            );
            assert_eq!(
                height_between_labels(&ui),
                two_plain_first,
                "{name} {path}: two rows fit"
            );
            // The first row takes a subtitle: the list grows as it did.
            items.update(|v| v[0].state = "Running");
            ui.flush();
            assert_eq!(
                height_between_labels(&ui),
                grown,
                "{name} {path}: grown with its row"
            );
        }
    }
    // Both cases (three tall rows; the first row growing) on some idioms.
    assert!(
        taller >= 2,
        "some idiom's rows with a subtitle are taller than its row height"
    );
}
