//! Menus: the app's menu bar and context menus, through the headless
//! reference backend.

mod common;
use aluminium_core::{
    MenuItemId, MenuRole, NativeMenu, NativeMenuEntry, Platform, Prop, SubmenuRole, WidgetId,
};
use common::*;
use std::cell::RefCell;
use std::rc::Rc;

type Log = Rc<RefCell<Vec<String>>>;

fn log() -> Log {
    Rc::new(RefCell::new(Vec::new()))
}

fn push(log: &Log, entry: &str) -> impl Fn() + 'static {
    let log = log.clone();
    let entry = entry.to_string();
    move || log.borrow_mut().push(entry.clone())
}

fn menu_app(bar: impl Fn() -> MenuBar + 'static) -> HeadlessUi {
    HeadlessUi::new(
        App::new()
            .window(Window::new("Main", || Text::new("content").into()))
            .menu_bar(bar),
    )
}

fn set_menu_bars(batch: &[Mutation]) -> Vec<Option<Vec<NativeMenu>>> {
    batch
        .iter()
        .filter_map(|m| match m {
            Mutation::SetMenuBar { menus, .. } => Some(menus.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_menu_bar_reaches_the_backend_as_plain_data() {
    let core = UiCore::new(
        App::new()
            .window(Window::new("Main", || Text::new("x").into()))
            .menu_bar(|| {
                MenuBar::new()
                    .menu(
                        Menu::new("File")
                            .item(MenuItem::new("Save", || {}).shortcut(Shortcut::primary('s')))
                            .separator()
                            .submenu(Menu::new("Export").item(MenuItem::new("PDF…", || {})))
                            .item(MenuItem::role(MenuRole::Quit)),
                    )
                    .menu(Menu::standard_edit())
                    .menu(Menu::new("View").item(MenuItem::new("Sidebar", || {}).checked(true)))
            }),
    );
    core.set_capabilities(aluminium_core::headless::headless_capabilities());
    // A backend with macOS' keyboard (as the headless ones), on every host.
    core.set_keyboard_platform(Platform::MacOS);
    let batch = core.init();
    let bars = set_menu_bars(&batch);
    assert_eq!(bars.len(), 1, "one SetMenuBar in the initial batch");
    // After the window: the bar comes once the windows exist.
    let window_at = batch
        .iter()
        .position(|m| matches!(m, Mutation::CreateWindow { .. }))
        .unwrap();
    let bar_at = batch
        .iter()
        .position(|m| matches!(m, Mutation::SetMenuBar { .. }))
        .unwrap();
    assert!(window_at < bar_at);

    let menus = bars[0].clone().expect("an app menu bar");
    let titles: Vec<&str> = menus.iter().map(|m| m.title.as_str()).collect();
    assert_eq!(titles, ["File", "Edit", "View"]);

    let file = &menus[0];
    let NativeMenuEntry::Item(save) = &file.entries[0] else {
        panic!("Save is an item")
    };
    assert_eq!(save.title, "Save");
    // The headless backend is macOS: the host's primary arrives as ⌘.
    assert_eq!(
        save.shortcut,
        Some(Shortcut::primary_for('s', Platform::MacOS))
    );
    assert!(save.enabled && save.action && save.role.is_none());
    assert_eq!(save.checked, None);
    assert_eq!(file.entries[1], NativeMenuEntry::Separator);
    let NativeMenuEntry::Submenu(export) = &file.entries[2] else {
        panic!("Export is a submenu")
    };
    assert_eq!(export.title, "Export");
    assert_eq!(export.items()[0].title, "PDF…");
    // A role item without a handler: the platform performs it.
    let NativeMenuEntry::Item(quit) = &file.entries[3] else {
        panic!("Quit is an item")
    };
    assert_eq!(quit.role, Some(MenuRole::Quit));
    assert_eq!(quit.title, MenuRole::Quit.title());
    assert_eq!(quit.shortcut, MenuRole::Quit.shortcut_for(Platform::MacOS));
    assert!(!quit.action);

    let edit = &menus[1];
    let roles: Vec<Option<MenuRole>> = edit.items().iter().map(|i| i.role).collect();
    assert_eq!(
        roles,
        [
            MenuRole::Undo,
            MenuRole::Redo,
            MenuRole::Cut,
            MenuRole::Copy,
            MenuRole::Paste,
            MenuRole::Delete,
            MenuRole::SelectAll
        ]
        .map(Some)
    );
    assert!(edit.items().iter().all(|i| !i.action));
    assert_eq!(menus[2].items()[0].checked, Some(true));

    // Every item id is distinct.
    let mut ids: Vec<MenuItemId> = menus
        .iter()
        .flat_map(|m| m.items().into_iter().map(|i| i.id))
        .collect();
    let count = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), count);
}

#[test]
fn without_a_menu_bar_the_core_sends_none() {
    let ui = app(|| Text::new("x").into());
    assert_eq!(ui.menu_bar, None, "the backend keeps its standard bar");
    let core = UiCore::new(App::new().window(Window::new("t", || Text::new("x").into())));
    assert!(set_menu_bars(&core.init()).is_empty());
}

#[test]
fn choosing_an_item_runs_its_handler_in_the_key_window() {
    let log = log();
    let l = log.clone();
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("One", || Text::new("1").into()))
            .window(Window::new("Two", || TextInput::new().autofocus().into()))
            .menu_bar(move || {
                MenuBar::new().menu(
                    Menu::new("File")
                        .item(MenuItem::new("Save", push(&l, "save")))
                        .item(MenuItem::new("Ask", || {
                            // Window-scoped APIs work: the handler runs in
                            // the key window.
                            aluminium_core::show_alert(AlertOptions::new("Sure?"), |_| {});
                        })),
                )
            }),
    );
    ui.choose_menu_item(&["File", "Save"]).unwrap();
    assert_eq!(*log.borrow(), ["save"]);
    assert_eq!(ui.key_window(), Some(WindowId(2)));
    ui.choose_menu_item(&["File", "Ask"]).unwrap();
    let (_, alert) = ui.only_alert();
    assert_eq!(alert.window, Some(WindowId(2)));
    assert!(ui.choose_menu_item(&["File", "Nope"]).is_err());
}

#[test]
fn a_disabled_item_does_not_run_its_handler() {
    let log = log();
    let l = log.clone();
    let mut ui = menu_app(move || {
        MenuBar::new().menu(
            Menu::new("File").item(MenuItem::new("Revert", push(&l, "revert")).enabled(false)),
        )
    });
    let item = ui.menu_item(&["File", "Revert"]).unwrap().clone();
    assert!(!item.enabled);
    assert!(ui.choose_menu_item(&["File", "Revert"]).is_err());
    // Even a backend that reports the action anyway runs nothing.
    ui.deliver(Event::MenuAction {
        item: item.id,
        window: Some(WindowId(1)),
    });
    assert!(log.borrow().is_empty());
}

/// The backend reports a choice a moment after the user made it: an item
/// disabled in between was enabled when chosen, and runs.
#[test]
fn an_item_disabled_after_the_choice_still_runs_its_handler() {
    let log = log();
    let (l, on) = (log.clone(), signal(true));
    let mut ui = menu_app(move || {
        MenuBar::new()
            .menu(Menu::new("File").item(MenuItem::new("Save", push(&l, "save")).enabled(on)))
    });
    let item = ui.menu_item(&["File", "Save"]).unwrap().id;
    on.set(false);
    ui.flush();
    assert!(ui.choose_menu_item(&["File", "Save"]).is_err());
    ui.deliver(Event::MenuAction {
        item,
        window: Some(WindowId(1)),
    });
    assert_eq!(*log.borrow(), ["save"]);
}

/// The bar the user opened keeps its handlers however often it is rebuilt,
/// so a choice from it runs the item they saw. Once another bar is shown it
/// goes, as a bar that was never shown does at once.
#[test]
fn the_bar_on_screen_keeps_its_handlers_however_often_it_is_rebuilt() {
    let log = log();
    let (l, polls) = (log.clone(), signal(0u32));
    let mut ui = menu_app(move || {
        let n = polls.get();
        MenuBar::new().menu(Menu::new("File").item(MenuItem::new("Run", push(&l, &n.to_string()))))
    });
    let run = |ui: &HeadlessUi| ui.menu_item(&["File", "Run"]).unwrap().id;
    let choose = |ui: &mut HeadlessUi, item| ui.deliver(Event::MenuAction { item, window: None });
    let seen = run(&ui);
    ui.deliver(Event::MenuBarShown { item: seen });
    let mut later = Vec::new();
    for n in 1..=50 {
        polls.set(n);
        ui.flush();
        later.push(run(&ui));
    }
    choose(&mut ui, seen);
    assert_eq!(*log.borrow(), ["0"], "the command on screen ran");
    choose(&mut ui, later[10]);
    assert_eq!(*log.borrow(), ["0"], "a replaced bar nobody saw is gone");
    let next = later[49];
    ui.deliver(Event::MenuBarShown { item: next });
    polls.set(51);
    ui.flush();
    choose(&mut ui, seen);
    assert_eq!(*log.borrow(), ["0"], "the bar shown before is gone");
    choose(&mut ui, next);
    assert_eq!(*log.borrow(), ["0", "50"]);
}

/// An open context menu is a snapshot: it keeps the states it opened with,
/// and they decide what may be chosen.
#[test]
fn an_open_context_menu_keeps_the_state_it_opened_with() {
    let log = log();
    let (on, off) = (signal(true), signal(false));
    let l = log.clone();
    let mut ui = app(move || {
        let l = l.clone();
        Surface::new()
            .height(20.0)
            .test_id("s")
            .context_menu(move || {
                Menu::new("")
                    .item(MenuItem::new("On", push(&l, "on")).enabled(on))
                    .item(MenuItem::new("Off", push(&l, "off")).enabled(off))
            })
            .into()
    });
    let s = ui.find_by_test_id("s").unwrap();
    ui.request_context_menu(s, 0.0, 0.0);
    on.set(false);
    off.set(true);
    ui.flush();
    assert!(ui.choose_context_menu_item(&["Off"]).is_err());
    ui.choose_context_menu_item(&["On"]).unwrap();
    assert_eq!(*log.borrow(), ["on"]);
    ui.request_context_menu(s, 0.0, 0.0);
    assert!(ui.choose_context_menu_item(&["On"]).is_err());
}

#[test]
fn reactive_enabled_and_checked_state_updates_just_the_item() {
    let log = log();
    let can_save = signal(false);
    let sidebar = signal(true);
    let builds = Rc::new(std::cell::Cell::new(0));
    let l = log.clone();
    let b = builds.clone();
    let core = UiCore::new(
        App::new()
            .window(Window::new("Main", || Text::new("x").into()))
            .menu_bar(move || {
                b.set(b.get() + 1);
                MenuBar::new().menu(
                    Menu::new("File")
                        .item(MenuItem::new("Save", push(&l, "save")).enabled(can_save))
                        .item(MenuItem::new("Sidebar", || {}).checked(sidebar)),
                )
            }),
    );
    core.set_capabilities(aluminium_core::headless::headless_capabilities());
    let menus = set_menu_bars(&core.init())[0].clone().unwrap();
    let items = menus[0].items();
    let (save, side) = (items[0].clone(), items[1].clone());
    assert!(!save.enabled);
    assert_eq!(side.checked, Some(true));

    // Disabled: the action does nothing.
    core.handle_event(Event::MenuAction {
        item: save.id,
        window: None,
    });
    assert!(log.borrow().is_empty());

    can_save.set(true);
    let batch = core.flush();
    assert_eq!(
        batch,
        [Mutation::SetMenuItemState {
            item: save.id,
            enabled: true,
            checked: None
        }]
    );
    sidebar.set(false);
    assert_eq!(
        core.flush(),
        [Mutation::SetMenuItemState {
            item: side.id,
            enabled: true,
            checked: Some(false)
        }]
    );
    assert_eq!(builds.get(), 1, "item state never rebuilds the bar");

    core.handle_event(Event::MenuAction {
        item: save.id,
        window: None,
    });
    assert_eq!(*log.borrow(), ["save"]);
}

#[test]
fn headless_applies_item_state_updates() {
    let enabled = signal(true);
    let mut ui = menu_app(move || {
        MenuBar::new().menu(Menu::new("Edit").item(MenuItem::new("Go", || {}).enabled(enabled)))
    });
    enabled.set(false);
    ui.flush();
    assert!(!ui.menu_item(&["Edit", "Go"]).unwrap().enabled);
    assert!(ui.choose_menu_item(&["Edit", "Go"]).is_err());
}

#[test]
fn a_signal_read_by_the_builder_rebuilds_the_bar_with_new_ids() {
    let log = log();
    let recent = signal(vec!["a.txt".to_string()]);
    let l = log.clone();
    let mut ui = menu_app(move || {
        let mut open_recent = Menu::new("Open Recent");
        for name in recent.get() {
            open_recent = open_recent.item(MenuItem::new(name.clone(), push(&l, &name)));
        }
        MenuBar::new().menu(Menu::new("File").submenu(open_recent))
    });
    let old = ui.menu_item(&["File", "Open Recent", "a.txt"]).unwrap().id;
    recent.set(vec!["a.txt".into(), "b.txt".into()]);
    ui.flush();
    let new = ui.menu_item(&["File", "Open Recent", "a.txt"]).unwrap().id;
    assert_ne!(old, new, "a rebuilt bar gets new ids");
    assert!(ui.menu_item(&["File", "Open Recent", "b.txt"]).is_some());
    // The old id is stale: nothing runs, nothing panics.
    ui.deliver(Event::MenuAction {
        item: old,
        window: None,
    });
    assert!(log.borrow().is_empty());
    ui.choose_menu_item(&["File", "Open Recent", "b.txt"])
        .unwrap();
    assert_eq!(*log.borrow(), ["b.txt"]);
}

#[test]
fn role_items_follow_the_platform_unless_the_app_handles_them() {
    let log = log();
    let l = log.clone();
    let mut ui = menu_app(move || {
        MenuBar::new()
            .menu(
                Menu::new("App")
                    .item(MenuItem::role(MenuRole::About).on_select(push(&l, "about")))
                    .item(MenuItem::role(MenuRole::Settings))
                    // Editing roles ignore a handler: the platform performs
                    // them on the focused control.
                    .item(MenuItem::role(MenuRole::Copy).on_select(push(&l, "copy"))),
            )
            .menu(Menu::standard_window())
    });
    let about = ui.menu_item(&["App", "About"]).unwrap();
    assert!(about.action);
    let settings = ui.menu_item(&["App", "Settings…"]).unwrap();
    assert!(
        !settings.enabled && !settings.action,
        "Settings has no standard behaviour, so without a handler it is disabled"
    );
    let copy = ui.menu_item(&["App", "Copy"]).unwrap();
    assert!(!copy.action);
    assert_eq!(
        ui.menu_bar.as_ref().unwrap()[1].role,
        Some(SubmenuRole::Window)
    );

    ui.choose_menu_item(&["App", "About"]).unwrap();
    ui.choose_menu_item(&["App", "Copy"]).unwrap();
    assert_eq!(*log.borrow(), ["about"], "Copy reports no action");
}

#[test]
fn quit_without_a_handler_closes_every_window_and_quits() {
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("One", || Text::new("1").into()))
            .window(Window::new("Two", || Text::new("2").into()))
            .menu_bar(MenuBar::standard),
    );
    ui.choose_menu_item(&["File", "Quit"]).unwrap();
    assert!(ui.is_quit());
    assert!(ui.windows.values().all(|w| !w.open));
}

#[test]
fn quit_with_a_handler_is_the_apps_to_decide() {
    let log = log();
    let l = log.clone();
    let mut ui = menu_app(move || {
        MenuBar::new()
            .menu(Menu::new("File").item(MenuItem::role(MenuRole::Quit).on_select(push(&l, "ask"))))
    });
    ui.choose_menu_item(&["File", "Quit"]).unwrap();
    assert_eq!(*log.borrow(), ["ask"]);
    assert!(!ui.is_quit(), "the app did not quit");
}

#[test]
fn close_window_asks_to_close_the_key_window() {
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("One", || Text::new("1").into()))
            .window(Window::new("Two", || TextInput::new().autofocus().into()))
            .menu_bar(MenuBar::standard),
    );
    // The focused widget's window is key.
    assert_eq!(ui.key_window(), Some(WindowId(2)));
    ui.choose_menu_item(&["File", "Close Window"]).unwrap();
    assert!(ui.windows[&WindowId(1)].open);
    assert!(!ui.windows[&WindowId(2)].open);
}

#[test]
fn a_menu_shortcut_chooses_its_item() {
    let log = log();
    let l = log.clone();
    let mut ui = menu_app(move || {
        MenuBar::new().menu(
            Menu::new("File")
                .item(MenuItem::new("Save", push(&l, "save")).shortcut(Shortcut::primary('s')))
                .item(
                    MenuItem::new("Off", push(&l, "off"))
                        .shortcut(Shortcut::primary('o'))
                        .enabled(false),
                ),
        )
    });
    ui.press_key(WindowId(1), Key::Character('s'), Modifiers::PRIMARY);
    assert_eq!(*log.borrow(), ["save"]);
    // A disabled item's shortcut does nothing.
    ui.press_key(WindowId(1), Key::Character('o'), Modifiers::PRIMARY);
    assert_eq!(*log.borrow(), ["save"]);
}

#[test]
fn a_focused_text_field_and_a_button_shortcut_come_before_the_menu() {
    let log = log();
    let (l1, l2) = (log.clone(), log.clone());
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("Main", move || {
                Column::new()
                    .child(TextInput::new().a11y_label("name"))
                    .child(
                        Button::new("Send")
                            .shortcut(Shortcut::primary('s'))
                            .on_click(push(&l1, "button")),
                    )
                    .into()
            }))
            .menu_bar(move || {
                MenuBar::new().menu(
                    Menu::new("Edit")
                        .item(
                            MenuItem::new("Mine", push(&l2, "menu-a"))
                                .shortcut(Shortcut::primary('a')),
                        )
                        .item(
                            MenuItem::new("Send", push(&l2, "menu-s"))
                                .shortcut(Shortcut::primary('s')),
                        ),
                )
            }),
    );
    // The button's key equivalent wins over the menu item.
    ui.press_key(WindowId(1), Key::Character('s'), Modifiers::PRIMARY);
    assert_eq!(*log.borrow(), ["button"]);
    // A focused text field consumes Select All; unfocused, the menu gets it.
    let input = ui.only(WidgetKind::TextInput);
    ui.focus(input);
    ui.press_key(WindowId(1), Key::Character('a'), Modifiers::PRIMARY);
    assert_eq!(*log.borrow(), ["button"]);
    ui.blur();
    ui.press_key(WindowId(1), Key::Character('a'), Modifiers::PRIMARY);
    assert_eq!(*log.borrow(), ["button", "menu-a"]);
}

// ---- context menus --------------------------------------------------------

fn context_app(log: &Log, present: Signal<bool>) -> HeadlessUi {
    let l = log.clone();
    app(move || {
        let l = l.clone();
        show(
            move || present.get(),
            move || {
                let l = l.clone();
                Surface::new()
                    .height(40.0)
                    .test_id("card")
                    .context_menu(move || {
                        let l2 = l.clone();
                        Menu::new("")
                            .item(MenuItem::new("Rename", push(&l, "rename")))
                            .item(MenuItem::new("Delete", push(&l2, "delete")).enabled(false))
                            .separator()
                            .item(MenuItem::role(MenuRole::Copy))
                    })
                    .into()
            },
        )
    })
}

fn card(ui: &HeadlessUi) -> WidgetId {
    ui.find_by_test_id("card").unwrap()
}

#[test]
fn a_context_menu_request_shows_the_widgets_menu_and_runs_its_choice() {
    let log = log();
    let mut ui = context_app(&log, signal(true));
    let card = card(&ui);
    assert!(
        ui.widget(card).context_menu,
        "Prop::ContextMenu reached the backend"
    );
    assert!(ui.request_context_menu(card, 10.0, 12.0));
    let shown = ui.context_menu.clone().expect("a context menu");
    assert_eq!((shown.widget, shown.x, shown.y), (card, 10.0, 12.0));
    let titles: Vec<&str> = shown
        .menu
        .items()
        .iter()
        .map(|i| i.title.as_str())
        .collect();
    assert_eq!(titles, ["Rename", "Delete", "Copy"]);

    assert!(
        ui.choose_context_menu_item(&["Delete"]).is_err(),
        "disabled"
    );
    ui.choose_context_menu_item(&["Rename"]).unwrap();
    assert_eq!(*log.borrow(), ["rename"]);
    assert!(ui.context_menu.is_none(), "choosing closes the menu");
}

#[test]
fn a_dismissed_context_menu_reports_nothing_and_a_new_one_replaces_it() {
    let log = log();
    let mut ui = context_app(&log, signal(true));
    let card = card(&ui);
    ui.request_context_menu(card, 1.0, 1.0);
    let first = ui.context_menu_item(&["Rename"]).unwrap().id;
    ui.dismiss_context_menu();
    ui.request_context_menu(card, 2.0, 2.0);
    let second = ui.context_menu_item(&["Rename"]).unwrap().id;
    assert_ne!(first, second, "each menu gets new ids");
    // The first menu's items are gone.
    ui.deliver(Event::MenuAction {
        item: first,
        window: None,
    });
    assert!(log.borrow().is_empty());
}

#[test]
fn an_item_of_a_destroyed_widgets_menu_runs_nothing() {
    let log = log();
    let present = signal(true);
    let mut ui = context_app(&log, present);
    let card = card(&ui);
    ui.request_context_menu(card, 1.0, 1.0);
    let rename = ui.context_menu_item(&["Rename"]).unwrap().id;
    present.set(false);
    ui.flush();
    assert!(
        ui.context_menu.is_none(),
        "the widget's menu closed with it"
    );
    // A late action from the backend is stale.
    ui.deliver(Event::MenuAction {
        item: rename,
        window: Some(WindowId(1)),
    });
    assert!(log.borrow().is_empty());
}

#[test]
fn hiding_the_widget_closes_its_context_menu() {
    let log = log();
    let hidden = signal(false);
    let l = log.clone();
    let mut ui = app(move || {
        let l = l.clone();
        Surface::new()
            .height(20.0)
            .test_id("s")
            .hidden(hidden)
            .context_menu(move || Menu::new("").item(MenuItem::new("Go", push(&l, "go"))))
            .into()
    });
    let s = ui.find_by_test_id("s").unwrap();
    ui.request_context_menu(s, 0.0, 0.0);
    assert!(ui.context_menu.is_some());
    hidden.set(true);
    ui.flush();
    assert!(ui.context_menu.is_none());
    assert!(
        !ui.request_context_menu(s, 0.0, 0.0),
        "a hidden widget gets none"
    );
    assert!(log.borrow().is_empty());
}

#[test]
fn an_empty_context_menu_shows_nothing() {
    let mut ui = app(|| {
        Surface::new()
            .height(20.0)
            .test_id("s")
            .context_menu(|| Menu::new(""))
            .into()
    });
    let s = ui.find_by_test_id("s").unwrap();
    let before = ui.deliver(Event::ContextMenuRequested {
        id: s,
        x: 0.0,
        y: 0.0,
    });
    assert_eq!(before, 0, "no ShowContextMenu");
    assert!(ui.context_menu.is_none());
}

#[test]
fn a_widget_without_a_context_menu_does_not_get_one() {
    let mut ui = app(|| Surface::new().height(20.0).test_id("s").into());
    let s = ui.find_by_test_id("s").unwrap();
    assert!(!ui.widget(s).context_menu);
    assert!(!ui.request_context_menu(s, 0.0, 0.0));
    // A backend that asks anyway gets no menu.
    assert_eq!(
        ui.deliver(Event::ContextMenuRequested {
            id: s,
            x: 0.0,
            y: 0.0
        }),
        0
    );
}

#[test]
fn the_context_menu_prop_is_sent_once_at_creation() {
    let core = UiCore::new(App::new().window(Window::new("t", || {
        Button::new("b")
            .context_menu(|| Menu::new("").item(MenuItem::new("x", || {})))
            .into()
    })));
    let batch = core.init();
    let props = batch
        .iter()
        .find_map(|m| match m {
            Mutation::Create { props, .. } => Some(props.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        props
            .iter()
            .filter(|p| matches!(p, Prop::ContextMenu(true)))
            .count(),
        1
    );
}

// ---- context menu lifetime (review of ef4a406) ------------------------------

#[test]
fn a_dismissed_menus_items_run_nothing_even_with_no_menu_open() {
    let log = log();
    let mut ui = context_app(&log, signal(true));
    let card = card(&ui);
    ui.request_context_menu(card, 1.0, 1.0);
    let rename = ui.context_menu_item(&["Rename"]).unwrap().id;
    ui.dismiss_context_menu();
    assert!(ui.context_menu.is_none());
    // No replacement menu: the dismissed menu's item is dead all the same.
    ui.deliver(Event::MenuAction {
        item: rename,
        window: Some(WindowId(1)),
    });
    assert!(log.borrow().is_empty());
}

#[test]
fn a_chosen_menus_items_are_dead_afterwards() {
    let log = log();
    let mut ui = context_app(&log, signal(true));
    let card = card(&ui);
    ui.request_context_menu(card, 1.0, 1.0);
    let rename = ui.context_menu_item(&["Rename"]).unwrap().id;
    ui.choose_context_menu_item(&["Rename"]).unwrap();
    assert_eq!(*log.borrow(), ["rename"]);
    ui.deliver(Event::MenuAction {
        item: rename,
        window: Some(WindowId(1)),
    });
    assert_eq!(*log.borrow(), ["rename"], "choosing closed the menu");
}

#[test]
fn removing_the_widget_disposes_its_open_menus_reactive_state() {
    // An item's `enabled` reads a signal local to the widget and one of the
    // app's. Once the widget is gone, the app signal changing must not run
    // the item's effect (it would read the dead local signal).
    let present = signal(true);
    let app_flag = signal(true);
    let mut ui = app(move || {
        show(
            move || present.get(),
            move || {
                let local = signal(true);
                Surface::new()
                    .height(20.0)
                    .test_id("row")
                    .context_menu(move || {
                        Menu::new("").item(
                            MenuItem::new("Go", || {})
                                .enabled(move || local.get() && app_flag.get()),
                        )
                    })
                    .into()
            },
        )
    });
    let row = ui.find_by_test_id("row").unwrap();
    ui.request_context_menu(row, 0.0, 0.0);
    let go = ui.context_menu_item(&["Go"]).unwrap().id;
    present.set(false);
    ui.flush();
    assert!(ui.context_menu.is_none());
    app_flag.set(false);
    ui.flush();
    ui.deliver(Event::MenuAction {
        item: go,
        window: Some(WindowId(1)),
    });
}

#[test]
fn hiding_the_widget_reports_the_menu_closed_and_retires_it() {
    let log = log();
    let hidden = signal(false);
    let l = log.clone();
    let mut ui = app(move || {
        let l = l.clone();
        Surface::new()
            .height(20.0)
            .test_id("s")
            .hidden(hidden)
            .context_menu(move || Menu::new("").item(MenuItem::new("Go", push(&l, "go"))))
            .into()
    });
    let s = ui.find_by_test_id("s").unwrap();
    ui.request_context_menu(s, 0.0, 0.0);
    let go = ui.context_menu_item(&["Go"]).unwrap().id;
    hidden.set(true);
    ui.flush();
    hidden.set(false);
    ui.flush();
    ui.deliver(Event::MenuAction {
        item: go,
        window: Some(WindowId(1)),
    });
    assert!(log.borrow().is_empty());
}

#[test]
fn item_state_applies_to_a_menu_shown_earlier_in_the_same_batch() {
    let mut ui = context_app(&log(), signal(true));
    let card = card(&ui);
    let item = MenuItemId(9_000);
    let mut menu = NativeMenu::new("");
    // As the core sends it: decided (phase 5b-5).
    menu.presentation = aluminium_core::MenuPresentation::Native;
    menu.entries
        .push(NativeMenuEntry::Item(aluminium_core::NativeMenuItem::new(
            item, "Late",
        )));
    ui.apply_mutations(vec![
        Mutation::ShowContextMenu {
            id: card,
            menu,
            x: 0.0,
            y: 0.0,
            opening: 9_000,
        },
        Mutation::SetMenuItemState {
            item,
            enabled: false,
            checked: None,
        },
    ]);
    assert!(!ui.context_menu_item(&["Late"]).unwrap().enabled);
}

#[test]
fn a_late_close_of_an_earlier_opening_leaves_the_new_menu_working() {
    let log = log();
    let mut ui = context_app(&log, signal(true));
    let card = card(&ui);
    ui.request_context_menu(card, 0.0, 0.0);
    let first = ui.context_menu.as_ref().unwrap().opening;
    ui.request_context_menu(card, 0.0, 0.0);
    let second = ui.context_menu.as_ref().unwrap().opening;
    assert_ne!(first, second, "each opening has its own id");
    // The backend reports the first menu's end after the second opened.
    ui.deliver(Event::ContextMenuClosed {
        id: card,
        opening: first,
    });
    ui.choose_context_menu_item(&["Rename"]).unwrap();
    assert_eq!(*log.borrow(), ["rename"]);
}

#[test]
fn a_native_role_item_ends_the_menu_and_its_siblings_are_dead() {
    let log = log();
    let l = log.clone();
    let mut ui = app(move || {
        let l = l.clone();
        Surface::new()
            .height(20.0)
            .test_id("s")
            .context_menu(move || {
                let ended = push(&l, "ended");
                aluminium_core::reactive::on_cleanup(ended);
                Menu::new("")
                    .item(MenuItem::role(MenuRole::Copy))
                    .item(MenuItem::new("Go", push(&l, "go")))
            })
            .into()
    });
    let s = ui.find_by_test_id("s").unwrap();
    ui.request_context_menu(s, 0.0, 0.0);
    let go = ui.context_menu_item(&["Go"]).unwrap().id;
    ui.choose_context_menu_item(&["Copy"]).unwrap();
    assert_eq!(*log.borrow(), ["ended"], "the role item reported the end");
    ui.deliver(Event::MenuAction {
        item: go,
        window: Some(WindowId(1)),
    });
    assert_eq!(*log.borrow(), ["ended"], "its sibling is dead");
}

#[test]
fn rebuilding_the_anchor_in_place_takes_its_open_menu_down() {
    let version = signal(0);
    let log = log();
    let l = log.clone();
    let mut ui = app(move || {
        let l = l.clone();
        Dyn::new(move || {
            let _ = version.get();
            let l = l.clone();
            Surface::new()
                .height(20.0)
                .test_id("s")
                .context_menu(move || Menu::new("").item(MenuItem::new("Go", push(&l, "go"))))
                .into()
        })
        .into()
    });
    let s = ui.find_by_test_id("s").unwrap();
    ui.request_context_menu(s, 0.0, 0.0);
    let go = ui.context_menu_item(&["Go"]).unwrap().id;
    version.set(1);
    ui.flush();
    assert_eq!(ui.find_by_test_id("s"), Some(s), "the widget was reused");
    assert!(ui.context_menu.is_none(), "the dead menu came down");
    ui.deliver(Event::MenuAction {
        item: go,
        window: Some(WindowId(1)),
    });
    assert!(log.borrow().is_empty());
    // The rebuilt widget's menu works.
    ui.request_context_menu(s, 0.0, 0.0);
    ui.choose_context_menu_item(&["Go"]).unwrap();
    assert_eq!(*log.borrow(), ["go"]);
}

#[test]
fn a_menu_bar_is_not_sent_to_a_backend_without_menus() {
    let core = UiCore::new(
        App::new()
            .window(Window::new("Main", || Text::new("x").into()))
            .menu_bar(|| MenuBar::new().menu(Menu::standard_edit())),
    );
    let mut caps = aluminium_core::headless::headless_capabilities();
    caps.menu_bar = false;
    core.set_capabilities(caps);
    assert!(set_menu_bars(&core.init()).is_empty());
}

/// A status menu opened by a click stays as it opened, as on screen: the
/// choice is of its item, with its handler and state. The next opening is
/// of the newest menu, and a removed item's menu is gone.
#[test]
fn an_open_status_menu_is_a_snapshot() {
    use aluminium_core::inspect::BackendTestDriver;
    use aluminium_core::protocol::{Mutation, PointerButton};
    let (n, on) = (signal(0), signal(true));
    let log = log();
    let l = log.clone();
    let mut ui = HeadlessUi::new(App::new().quit_on_last_window_closed(false).status_item(
        move || {
            let apply = MenuItem::new("Apply", push(&l, &format!("apply {}", n.get())));
            StatusItem::new("Tray").menu(Menu::new("").item(apply.enabled(on)))
        },
    ));
    let (id, _) = ui.status_item("Tray").expect("the item");
    let open = |ui: &mut HeadlessUi| ui.click_status_item(id, PointerButton::Primary).unwrap();
    open(&mut ui);
    for i in 1..=40 {
        n.set(i);
        ui.flush();
    }
    on.set(false);
    ui.flush();
    ui.choose_status_menu_item(id, &["Apply"]).unwrap();
    assert_eq!(*log.borrow(), ["apply 0"]);

    open(&mut ui);
    on.set(true);
    ui.flush();
    let chosen = ui.choose_status_menu_item(id, &["Apply"]);
    assert!(chosen.is_err(), "it was disabled when the menu opened");
    ui.choose_status_menu_item(id, &["Apply"]).unwrap();
    assert_eq!(*log.borrow(), ["apply 0", "apply 40"]);

    open(&mut ui);
    ui.apply_mutations(vec![Mutation::SetStatusItem { id, item: None }]);
    assert!(ui.choose_status_menu_item(id, &["Apply"]).is_err());
    assert_eq!(log.borrow().len(), 2);
}
