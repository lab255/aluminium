//! The app's own menu bar (`SetMenuBar`): the macOS app menu assembled from
//! the app's items, choosing items, item state, and shortcuts.

use std::cell::Cell;
use std::time::Duration;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{
    Key, MenuRole, Modifiers, Mutation, Shortcut, SubmenuRole, WidgetKind, WindowId,
};

use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSControlStateValueOn, NSMenu, NSTextView};
use objc2_foundation::NSProcessInfo;

use super::common::{driver, make_key, only, wait_for, QUIET, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "app_menu::a_file_menu_holding_only_quit_does_not_name_the_app",
        a_file_menu_holding_only_quit_does_not_name_the_app,
    ),
    (
        "app_menu::a_first_menu_of_app_menu_items_names_the_app",
        a_first_menu_of_app_menu_items_names_the_app,
    ),
    (
        "app_menu::the_app_bar_replaces_the_standard_one_with_an_assembled_app_menu",
        the_app_bar_replaces_the_standard_one_with_an_assembled_app_menu,
    ),
    (
        "app_menu::choosing_an_item_runs_its_handler",
        choosing_an_item_runs_its_handler,
    ),
    (
        "app_menu::a_disabled_item_runs_nothing_until_enabled_and_checks_show",
        a_disabled_item_runs_nothing_until_enabled_and_checks_show,
    ),
    (
        "app_menu::a_shortcut_chooses_its_item_once",
        a_shortcut_chooses_its_item_once,
    ),
    (
        "app_menu::a_disabled_items_shortcut_does_nothing",
        a_disabled_items_shortcut_does_nothing,
    ),
    (
        "app_menu::a_focused_text_field_keeps_its_editing_shortcut",
        a_focused_text_field_keeps_its_editing_shortcut,
    ),
    (
        "app_menu::a_button_key_equivalent_comes_before_a_menu_shortcut",
        a_button_key_equivalent_comes_before_a_menu_shortcut,
    ),
    (
        "app_menu::with_no_windows_menu_items_still_run",
        with_no_windows_menu_items_still_run,
    ),
    (
        "app_menu::the_quit_role_closes_windows_through_the_core",
        the_quit_role_closes_windows_through_the_core,
    ),
    (
        "app_menu::no_bar_restores_the_standard_one",
        no_bar_restores_the_standard_one,
    ),
];

thread_local! {
    static CHOSEN: Cell<u32> = const { Cell::new(0) };
    static ENABLED: Cell<Option<Signal<bool>>> = const { Cell::new(None) };
}

fn chosen() -> u32 {
    CHOSEN.with(Cell::get)
}

fn choose() {
    CHOSEN.with(|c| c.set(c.get() + 1));
}

/// A window with a text field and a Save button, and a bar with File (New,
/// Export with a reactive enabled state, a checkable item, Settings and
/// Quit), Edit, View, Window and Help.
fn app(keep_running: bool) -> App {
    CHOSEN.with(|c| c.set(0));
    App::new()
        .quit_on_last_window_closed(!keep_running)
        .menu_bar(|| {
            let enabled = signal(false);
            ENABLED.with(|slot| slot.set(Some(enabled)));
            MenuBar::new()
                .menu(
                    Menu::new("File")
                        .item(MenuItem::new("New", choose).shortcut(Shortcut::primary('n')))
                        .item(
                            MenuItem::new("Export", choose)
                                .shortcut(Shortcut::primary('e'))
                                .enabled(enabled),
                        )
                        .item(MenuItem::new("Show Hidden", || {}).checked(enabled))
                        .separator()
                        .item(MenuItem::role(MenuRole::Settings).on_select(choose))
                        .separator()
                        .item(MenuItem::role(MenuRole::Quit)),
                )
                // No Select All: View > Archive is the bar's only Command-A.
                .menu(
                    Menu::new("Edit")
                        .item(MenuItem::role(MenuRole::Undo))
                        .item(MenuItem::role(MenuRole::Redo))
                        .separator()
                        .item(MenuItem::role(MenuRole::Cut))
                        .item(MenuItem::role(MenuRole::Copy))
                        .item(MenuItem::role(MenuRole::Paste)),
                )
                .menu(
                    Menu::new("View")
                        .item(MenuItem::new("Archive", choose).shortcut(Shortcut::primary('a'))),
                )
                .menu(Menu::standard_window())
                .menu(Menu::new("Help").role(SubmenuRole::Help))
        })
        .window(
            Window::new("Menus", || {
                Column::new()
                    .padding(16.0)
                    .gap(8.0)
                    .child(TextInput::new().placeholder("Name"))
                    .child(Button::new("Save").on_click(|| {}))
                    .into()
            })
            .size(320.0, 160.0),
        )
}

fn main_menu() -> Retained<NSMenu> {
    let mtm = MainThreadMarker::new().expect("main thread");
    NSApplication::sharedApplication(mtm)
        .mainMenu()
        .expect("a main menu")
}

fn titles(menu: &NSMenu) -> Vec<String> {
    menu.itemArray()
        .iter()
        .map(|item| {
            if item.isSeparatorItem() {
                "-".to_string()
            } else {
                item.title().to_string()
            }
        })
        .collect()
}

fn submenu(index: isize) -> Retained<NSMenu> {
    main_menu()
        .itemAtIndex(index)
        .and_then(|item| item.submenu())
        .expect("a submenu")
}

fn app_name() -> String {
    NSProcessInfo::processInfo().processName().to_string()
}

/// The bar is the app's: the app menu first, assembled in the platform's
/// order from the app's Settings and Quit (moved out of File) and AppKit's
/// own Services, Hide, Hide Others and Show All; then the app's menus, with
/// Window and Help registered with AppKit.
fn the_app_bar_replaces_the_standard_one_with_an_assembled_app_menu() {
    let _driver = driver(app(false));
    let name = app_name();
    let top: Vec<String> = titles(&main_menu());
    assert_eq!(
        top,
        [name.as_str(), "File", "Edit", "View", "Window", "Help"]
    );
    assert_eq!(
        titles(&submenu(0)),
        [
            "Settings…".to_string(),
            "-".into(),
            "Services".into(),
            "-".into(),
            format!("Hide {name}"),
            "Hide Others".into(),
            "Show All".into(),
            "-".into(),
            format!("Quit {name}"),
        ]
    );
    // Settings and Quit moved out; the separators they left are tidied.
    assert_eq!(titles(&submenu(1)), ["New", "Export", "Show Hidden"]);
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    assert_eq!(
        app.windowsMenu().map(|m| m.title().to_string()).as_deref(),
        Some("Window")
    );
    assert_eq!(
        app.helpMenu().map(|m| m.title().to_string()).as_deref(),
        Some("Help")
    );
    // The shortcut shows in the menu as AppKit's key equivalent.
    let new = submenu(1).itemAtIndex(0).expect("New");
    assert_eq!(new.keyEquivalent().to_string(), "n");
}

/// Choosing an enabled item through AppKit's menu path reports it, and the
/// core runs its handler.
fn choosing_an_item_runs_its_handler() {
    let mut driver = driver(app(false));
    driver
        .choose_menu_item(&["File", "New"])
        .expect("New is enabled");
    driver.pump(SETTLE);
    assert_eq!(chosen(), 1);
    let name = app_name();
    driver
        .choose_menu_item(&[&name, "Settings…"])
        .expect("Settings has a handler, so it is enabled");
    driver.pump(SETTLE);
    assert_eq!(chosen(), 2);
}

/// A disabled item is drawn disabled and cannot be chosen; when the app
/// enables it (`SetMenuItemState`), it can, and a checkable item shows its
/// check mark.
fn a_disabled_item_runs_nothing_until_enabled_and_checks_show() {
    let mut driver = driver(app(false));
    assert!(driver.choose_menu_item(&["File", "Export"]).is_err());
    driver.run_for(QUIET);
    assert_eq!(chosen(), 0);
    let check = submenu(1).itemAtIndex(2).expect("Show Hidden");
    assert_ne!(check.state(), NSControlStateValueOn);
    let enabled = ENABLED.with(Cell::get).expect("the bar was built");
    enabled.set(true);
    let batch = driver.core().flush();
    assert!(
        batch
            .iter()
            .any(|m| matches!(m, Mutation::SetMenuItemState { .. })),
        "{batch:?}"
    );
    driver.apply(batch);
    driver
        .choose_menu_item(&["File", "Export"])
        .expect("now enabled");
    driver.pump(SETTLE);
    assert_eq!(chosen(), 1);
    assert_eq!(check.state(), NSControlStateValueOn);
}

/// Pressing an item's shortcut in the key window chooses it, exactly once
/// (keyboard dispatch chooses it; AppKit's own key equivalent matching
/// does not choose it again).
fn a_shortcut_chooses_its_item_once() {
    let mut driver = driver(app(false));
    make_key(&mut driver, WindowId(1));
    driver
        .key_press(WindowId(1), Key::Character('n'), Modifiers::PRIMARY)
        .expect("key press");
    driver.run_for(QUIET);
    assert_eq!(chosen(), 1);
}

fn a_disabled_items_shortcut_does_nothing() {
    let mut driver = driver(app(false));
    make_key(&mut driver, WindowId(1));
    driver
        .key_press(WindowId(1), Key::Character('e'), Modifiers::PRIMARY)
        .expect("key press");
    driver.run_for(QUIET);
    assert_eq!(chosen(), 0);
}

/// Text editing keys come first: with the text field focused, Command-A
/// selects its text, although the app's View > Archive uses Command-A, and
/// Archive does not run. Without the focus, Command-A chooses Archive.
fn a_focused_text_field_keeps_its_editing_shortcut() {
    let mut driver = driver(app(false));
    let window = make_key(&mut driver, WindowId(1));
    let field = only(&driver, WidgetKind::TextInput);
    driver.perform(field, NativeAction::Focus);
    driver.perform(field, NativeAction::SetText("Ada Lovelace".into()));
    driver.pump(SETTLE);
    let editor = window
        .firstResponder()
        .and_then(|r| r.downcast::<NSTextView>().ok())
        .expect("the field editor is first responder");
    editor.setSelectedRange(objc2_foundation::NSRange::new(0, 0));
    driver
        .key_press(WindowId(1), Key::Character('a'), Modifiers::PRIMARY)
        .expect("key press");
    driver.run_for(QUIET);
    assert_eq!(editor.selectedRange().length, "Ada Lovelace".len());
    assert_eq!(chosen(), 0, "Archive ran while the field was focused");
    window.makeFirstResponder(None);
    driver.pump(SETTLE);
    driver
        .key_press(WindowId(1), Key::Character('a'), Modifiers::PRIMARY)
        .expect("key press");
    driver.pump(SETTLE);
    assert_eq!(chosen(), 1, "Archive did not run without the focus");
}

/// A button's key equivalent comes before a menu shortcut.
fn a_button_key_equivalent_comes_before_a_menu_shortcut() {
    let clicks = std::rc::Rc::new(Cell::new(0));
    let counted = clicks.clone();
    CHOSEN.with(|c| c.set(0));
    let app = App::new()
        .menu_bar(|| {
            MenuBar::new().menu(
                Menu::new("File")
                    .item(MenuItem::new("New", choose).shortcut(Shortcut::primary('n'))),
            )
        })
        .window(Window::new("Keys", move || {
            let counted = counted.clone();
            Button::new("New Row")
                .shortcut(Shortcut::primary('n'))
                .on_click(move || counted.set(counted.get() + 1))
                .into()
        }));
    let mut driver = driver(app);
    make_key(&mut driver, WindowId(1));
    driver
        .key_press(WindowId(1), Key::Character('n'), Modifiers::PRIMARY)
        .expect("key press");
    driver.run_for(QUIET);
    assert_eq!(clicks.get(), 1);
    assert_eq!(chosen(), 0);
}

/// The menu-bar companion case: with every window closed and the core kept
/// running, the bar still works.
fn with_no_windows_menu_items_still_run() {
    let mut driver = driver(app(true));
    driver
        .window(WindowId(1))
        .expect("window")
        .performClose(None);
    wait_for(&mut driver, "the window closed", |d| {
        d.window(WindowId(1)).is_none()
    });
    driver.run_for(QUIET);
    assert!(driver.window(WindowId(1)).is_none());
    assert!(!driver.is_quit());
    driver
        .choose_menu_item(&["File", "New"])
        .expect("New is enabled");
    driver.pump(SETTLE);
    assert_eq!(chosen(), 1);
}

/// The app's Quit item without a handler is the standard quit: every
/// window is asked to close, through the core.
fn the_quit_role_closes_windows_through_the_core() {
    let mut driver = driver(app(false));
    let name = app_name();
    driver
        .choose_menu_item(&[&name, &format!("Quit {name}")])
        .expect("Quit is enabled");
    wait_for(&mut driver, "the app quit", |d| d.is_quit());
    assert!(driver.is_quit());
}

/// `SetMenuBar { menus: None }` restores AppKit's standard bar.
fn no_bar_restores_the_standard_one() {
    let mut driver = driver(app(false));
    driver.apply(vec![Mutation::SetMenuBar {
        menus: None,
        presentation: aluminium_core::protocol::MenuPresentation::Native,
    }]);
    let top = titles(&main_menu());
    assert_eq!(top[1..], ["Edit", "Window", "Help"]);
    driver.pump(Duration::from_millis(10));
}

/// A first menu holding only app-menu items is the app's own app menu: its
/// title names the app in the app menu and its About, Hide and Quit items,
/// and it is not left in the bar as well.
fn a_first_menu_of_app_menu_items_names_the_app() {
    let app = App::new()
        .menu_bar(|| {
            MenuBar::new()
                .menu(
                    Menu::new("Notes")
                        .item(MenuItem::role(MenuRole::About))
                        .separator()
                        .item(MenuItem::role(MenuRole::Quit)),
                )
                .menu(Menu::new("File").item(MenuItem::new("New", || {})))
        })
        .window(Window::new("Named", || Text::new("x").into()).size(200.0, 100.0));
    let _driver = driver(app);
    assert_eq!(titles(&main_menu()), ["Notes", "File"]);
    let items = titles(&submenu(0));
    assert_eq!(items.first().map(String::as_str), Some("About Notes"));
    assert!(items.contains(&"Hide Notes".to_string()), "{items:?}");
    assert_eq!(items.last().map(String::as_str), Some("Quit Notes"));
}

/// A cross-platform `File` menu holding only the standard Quit item is not
/// the app's own app menu: the app menu keeps the process name, and no
/// item says "Quit File".
fn a_file_menu_holding_only_quit_does_not_name_the_app() {
    let app = App::new()
        .menu_bar(|| MenuBar::new().menu(Menu::new("File").item(MenuItem::role(MenuRole::Quit))))
        .window(Window::new("Named", || Text::new("x").into()).size(200.0, 100.0));
    let _driver = driver(app);
    let process = objc2_foundation::NSProcessInfo::processInfo()
        .processName()
        .to_string();
    let items = titles(&submenu(0));
    assert!(
        items.iter().all(|i| !i.contains("File")),
        "the app menu took the File menu's name: {items:?}"
    );
    assert_eq!(items.last(), Some(&format!("Quit {process}")));
}
