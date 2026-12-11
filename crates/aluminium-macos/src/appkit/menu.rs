//! The main menu bar.

use objc2::{sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSMenu, NSMenuItem};
use objc2_foundation::{ns_string, NSProcessInfo, NSString};

use super::delegate::AluDelegate;

/// A minimal main menu: one App menu containing Quit (Cmd+Q). Quit routes
/// through `aluQuit:` so the core stays in charge of shutdown.
pub(super) fn install_main_menu(
    mtm: MainThreadMarker,
    app: &NSApplication,
    delegate: &AluDelegate,
) {
    let menubar = NSMenu::new(mtm);
    let app_item = NSMenuItem::new(mtm);
    menubar.addItem(&app_item);

    let app_menu = NSMenu::new(mtm);
    let process_name = NSProcessInfo::processInfo().processName();
    let quit_title = NSString::from_str(&format!("Quit {process_name}"));
    // SAFETY: `aluQuit:` is defined on `AluDelegate`, set as target below.
    let quit_item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &quit_title,
            Some(sel!(aluQuit:)),
            ns_string!("q"),
        )
    };
    // SAFETY: the target implements the item's action selector.
    unsafe { quit_item.setTarget(Some(delegate)) };
    app_menu.addItem(&quit_item);
    app_item.setSubmenu(Some(&app_menu));

    app.setMainMenu(Some(&menubar));
}
