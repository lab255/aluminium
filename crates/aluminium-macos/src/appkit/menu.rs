//! The main menu bar.
//!
//! The standard macOS menus, built the way Xcode's app template builds them:
//!
//! * the app menu: About, Services, Hide, Hide Others, Show All, Quit;
//! * Edit: Undo, Redo, Cut, Copy, Paste, Delete, Select All;
//! * Window: Close, Minimize, Zoom, Bring All to Front (registered with
//!   `setWindowsMenu:`, so AppKit lists the open windows below);
//! * Help (registered with `setHelpMenu:`, so AppKit adds its search field).
//!
//! Every item except Quit sends a standard selector to a nil target, so it
//! travels the responder chain: Edit items reach the focused text field's
//! field editor, Window items reach the key window. Quit sends `aluQuit:` to
//! the delegate so the core stays in charge of shutdown, and Close
//! (`performClose:`, Cmd+W) asks the window delegate, which asks the core.

use objc2::rc::Retained;
use objc2::runtime::Sel;
use objc2::{sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem};
use objc2_foundation::{NSProcessInfo, NSString};

use super::delegate::AluDelegate;

pub(super) fn install_main_menu(
    mtm: MainThreadMarker,
    app: &NSApplication,
    delegate: &AluDelegate,
) {
    let name = NSProcessInfo::processInfo().processName().to_string();
    let menubar = NSMenu::new(mtm);

    // The app menu's title is replaced by the application name in the menu
    // bar; giving it the name keeps accessibility tools accurate.
    let app_menu = add_submenu(mtm, &menubar, &name);
    add_item(
        mtm,
        &app_menu,
        &format!("About {name}"),
        sel!(orderFrontStandardAboutPanel:),
        "",
    );
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    let services = add_submenu(mtm, &app_menu, "Services");
    app.setServicesMenu(Some(&services));
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(mtm, &app_menu, &format!("Hide {name}"), sel!(hide:), "h");
    let hide_others = add_item(
        mtm,
        &app_menu,
        "Hide Others",
        sel!(hideOtherApplications:),
        "h",
    );
    hide_others
        .setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Option);
    add_item(mtm, &app_menu, "Show All", sel!(unhideAllApplications:), "");
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    let quit = add_item(mtm, &app_menu, &format!("Quit {name}"), sel!(aluQuit:), "q");
    // SAFETY: `aluQuit:` is defined on `AluDelegate`, which outlives the
    // menu's use of it (the delegate lives as long as the controller, and
    // the item's target is weak).
    unsafe { quit.setTarget(Some(delegate)) };

    let edit = add_submenu(mtm, &menubar, "Edit");
    add_item(mtm, &edit, "Undo", sel!(undo:), "z");
    // An uppercase key equivalent implies Shift: Shift-Cmd-Z.
    add_item(mtm, &edit, "Redo", sel!(redo:), "Z");
    edit.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(mtm, &edit, "Cut", sel!(cut:), "x");
    add_item(mtm, &edit, "Copy", sel!(copy:), "c");
    add_item(mtm, &edit, "Paste", sel!(paste:), "v");
    add_item(mtm, &edit, "Delete", sel!(delete:), "");
    add_item(mtm, &edit, "Select All", sel!(selectAll:), "a");

    let window = add_submenu(mtm, &menubar, "Window");
    add_item(mtm, &window, "Close", sel!(performClose:), "w");
    add_item(mtm, &window, "Minimize", sel!(performMiniaturize:), "m");
    add_item(mtm, &window, "Zoom", sel!(performZoom:), "");
    window.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(
        mtm,
        &window,
        "Bring All to Front",
        sel!(arrangeInFront:),
        "",
    );
    app.setWindowsMenu(Some(&window));

    let help = add_submenu(mtm, &menubar, "Help");
    app.setHelpMenu(Some(&help));

    app.setMainMenu(Some(&menubar));
}

/// Append an item titled `title` to `menu` with a submenu of the same
/// title, and return the submenu.
fn add_submenu(mtm: MainThreadMarker, menu: &NSMenu, title: &str) -> Retained<NSMenu> {
    let title = NSString::from_str(title);
    let submenu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &title);
    let item = NSMenuItem::new(mtm);
    item.setTitle(&title);
    item.setSubmenu(Some(&submenu));
    menu.addItem(&item);
    submenu
}

/// Append an item sending `action` to a nil target (the responder chain).
fn add_item(
    mtm: MainThreadMarker,
    menu: &NSMenu,
    title: &str,
    action: Sel,
    key: &str,
) -> Retained<NSMenuItem> {
    // SAFETY: a nil-targeted item sends `action` up the responder chain;
    // every selector used here is a standard one-argument action that
    // AppKit responders implement (or the item is disabled).
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            Some(action),
            &NSString::from_str(key),
        )
    };
    menu.addItem(&item);
    item
}
