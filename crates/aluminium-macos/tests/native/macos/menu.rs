//! The main menu bar.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{WidgetKind, WindowId};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{sel, MainThreadMarker};
use objc2_app_kit::{
    NSApplication, NSControl, NSEvent, NSEventModifierFlags, NSEventType, NSMenu, NSMenuItem,
    NSTextView,
};
use objc2_foundation::{NSPoint, NSString};

use super::common::{driver, make_key, only, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "menu::main_menu_has_app_edit_window_and_help_with_standard_actions",
        main_menu_has_app_edit_window_and_help_with_standard_actions,
    ),
    (
        "menu::select_all_reaches_the_focused_text_field",
        select_all_reaches_the_focused_text_field,
    ),
    (
        "menu::command_w_closes_the_key_window_through_the_core",
        command_w_closes_the_key_window_through_the_core,
    ),
];

fn app() -> App {
    App::new().window(
        Window::new("Menu", || {
            let text = signal(String::from("hello world"));
            Column::new()
                .padding(16.0)
                .child(TextInput::new().bind(text))
                .into()
        })
        .size(320.0, 120.0),
    )
}

fn main_menu() -> Retained<NSMenu> {
    let mtm = MainThreadMarker::new().expect("main thread");
    NSApplication::sharedApplication(mtm)
        .mainMenu()
        .expect("a main menu is installed")
}

fn submenu_titles(menu: &NSMenu) -> Vec<String> {
    menu.itemArray()
        .iter()
        .map(|item| item.title().to_string())
        .collect()
}

fn submenu(menu: &NSMenu, title: &str) -> Retained<NSMenu> {
    menu.itemArray()
        .iter()
        .find(|item| item.title().to_string() == title)
        .and_then(|item| item.submenu())
        .unwrap_or_else(|| panic!("no {title:?} menu in {:?}", submenu_titles(menu)))
}

/// The item sending `action`, checked to have `key` (with Command and
/// `extra` modifiers) and a nil target unless `targeted`.
fn item(
    menu: &NSMenu,
    action: Sel,
    key: &str,
    extra: NSEventModifierFlags,
) -> Retained<NSMenuItem> {
    let item = menu
        .itemArray()
        .iter()
        .find(|item| item.action() == Some(action))
        .unwrap_or_else(|| panic!("no item sending {action:?} in {}", menu.title()));
    assert_eq!(item.keyEquivalent().to_string(), key, "key of {action:?}");
    if !key.is_empty() {
        assert_eq!(
            item.keyEquivalentModifierMask(),
            NSEventModifierFlags::Command | extra,
            "modifiers of {action:?}"
        );
    }
    item
}

fn assert_nil_target(item: &NSMenuItem) {
    let target: Option<Retained<AnyObject>> = item.target();
    assert!(
        target.is_none(),
        "{} should travel the responder chain",
        item.title()
    );
}

fn main_menu_has_app_edit_window_and_help_with_standard_actions() {
    let _driver = driver(app());
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    let menubar = main_menu();
    let titles = submenu_titles(&menubar);
    assert_eq!(titles.len(), 4, "menus: {titles:?}");
    assert_eq!(
        &titles[1..],
        ["Edit", "Window", "Help"],
        "menus: {titles:?}"
    );

    let none = NSEventModifierFlags::empty();
    let app_menu = menubar
        .itemAtIndex(0)
        .and_then(|i| i.submenu())
        .expect("app menu");
    for (action, key, extra) in [
        (sel!(orderFrontStandardAboutPanel:), "", none),
        (sel!(hide:), "h", none),
        (
            sel!(hideOtherApplications:),
            "h",
            NSEventModifierFlags::Option,
        ),
        (sel!(unhideAllApplications:), "", none),
    ] {
        assert_nil_target(&item(&app_menu, action, key, extra));
    }
    let quit = item(&app_menu, sel!(aluQuit:), "q", none);
    assert!(quit.target().is_some(), "Quit goes to the delegate");
    assert!(app.servicesMenu().is_some(), "Services menu registered");

    let edit = submenu(&menubar, "Edit");
    for (action, key, extra) in [
        (sel!(undo:), "z", none),
        // Uppercase means Shift-Cmd-Z.
        (sel!(redo:), "Z", none),
        (sel!(cut:), "x", none),
        (sel!(copy:), "c", none),
        (sel!(paste:), "v", none),
        (sel!(delete:), "", none),
        (sel!(selectAll:), "a", none),
    ] {
        assert_nil_target(&item(&edit, action, key, extra));
    }

    let window = submenu(&menubar, "Window");
    for (action, key) in [
        (sel!(performClose:), "w"),
        (sel!(performMiniaturize:), "m"),
        (sel!(performZoom:), ""),
        (sel!(arrangeInFront:), ""),
    ] {
        assert_nil_target(&item(&window, action, key, none));
    }
    let windows_menu = app.windowsMenu().expect("Window menu registered");
    assert_eq!(Retained::as_ptr(&windows_menu), Retained::as_ptr(&window));

    let help = submenu(&menubar, "Help");
    let help_menu = app.helpMenu().expect("Help menu registered");
    assert_eq!(Retained::as_ptr(&help_menu), Retained::as_ptr(&help));
}

/// The bug this menu fixes: without an Edit menu, Cmd+A/C/V/X never reach
/// text fields. Focus a field, invoke Select All from the menu, and check
/// the field editor selected everything.
fn select_all_reaches_the_focused_text_field() {
    let mut driver = driver(app());
    let input = only(&driver, WidgetKind::TextInput);
    make_key(&mut driver, WindowId(1));
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);

    let field = driver.input_view(input).expect("field");
    let field = field.downcast::<NSControl>().expect("a control");
    let editor = field.currentEditor().expect("focused field has an editor");
    let editor = editor.downcast::<NSTextView>().expect("field editor");
    // Collapse the selection first, so the menu item has something to do.
    editor.setSelectedRange(objc2_foundation::NSRange::new(0, 0));

    let edit = submenu(&main_menu(), "Edit");
    let index = edit.indexOfItemWithTitle(&NSString::from_str("Select All"));
    assert!(index >= 0);
    edit.performActionForItemAtIndex(index);

    let selected = editor.selectedRange();
    assert_eq!(
        (selected.location, selected.length),
        (0, "hello world".len())
    );
}

/// Cmd+W is `performClose:` on the key window. The window delegate asks the
/// core, which closes the window (and, as it is the last, quits).
fn command_w_closes_the_key_window_through_the_core() {
    let mut driver = driver(app());
    let window = make_key(&mut driver, WindowId(1));

    // A real Cmd+W key-down: the menu bar matches it against the key
    // equivalents and sends the Close item's action to the key window.
    let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,
        NSPoint::new(0.0, 0.0),
        NSEventModifierFlags::Command,
        0.0,
        window.windowNumber(),
        None,
        &NSString::from_str("w"),
        &NSString::from_str("w"),
        false,
        13,
    )
    .expect("key event");
    assert!(
        main_menu().performKeyEquivalent(&event),
        "Cmd+W is a key equivalent"
    );
    driver.pump(SETTLE);
    assert!(
        driver.window(WindowId(1)).is_none(),
        "the core closed the window"
    );
    assert!(!window.isVisible());
    assert!(driver.is_quit(), "closing the last window quits");
}
