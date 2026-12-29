//! The main menu bar: the standard one, and the app's own from
//! `SetMenuBar`.
//!
//! **The standard bar** ([`install_main_menu`]) is built the way Xcode's app
//! template builds it:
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
//!
//! **The app's bar** ([`Shared::set_menu_bar`]) is built from the
//! `NativeMenu` model. Its first menu is the app menu, assembled from the
//! app's About, Settings and Quit items (moved there from wherever they
//! are) and AppKit's own Services, Hide, Hide Others and Show All, in the
//! platform's order. An item that reports actions sends `aluMenuItem:` to
//! the delegate, which reports `MenuAction`; a role item the platform
//! performs sends its standard selector to a nil target, as in the standard
//! bar. Items are validated by AppKit (`autoenablesItems`): the delegate
//! answers for its items from the model's `enabled`, the responder chain for
//! nil-targeted ones, and a role item the app disabled has no action.
//!
//! **Neither** (`StandardMenuBar::None`): the standard bar and the items
//! AppKit's app menu gets on its own are left out. The editing shortcuts
//! stay, in a hidden menu, since a web page and a save panel's name field
//! have them from the Edit menu alone.
//!
//! Every item built from a model, in the bar or in a context menu (see
//! `context_menu.rs`), is registered by its `MenuItemId`, so
//! `SetMenuItemState` finds it.

use std::rc::Rc;

use aluminium_core::protocol::{
    Event, Key, MenuItemId, MenuRole, Modifiers, NativeMenu, NativeMenuEntry, NativeMenuItem,
    Shortcut, StandardMenuBar, SubmenuRole, WindowId,
};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSControlStateValueOff, NSControlStateValueOn, NSEventModifierFlags, NSMenu,
    NSMenuItem,
};
use objc2_foundation::{NSProcessInfo, NSString};

use super::app::Shared;
use super::delegate::AluDelegate;

/// A menu item built from the app's model.
pub(super) struct MenuItemEntry {
    pub(super) item: Retained<NSMenuItem>,
    pub(super) model: NativeMenuItem,
    /// The standard selector of a role item the platform performs, sent to
    /// a nil target; cleared from the item while the app disables it.
    pub(super) native_action: Option<Sel>,
    /// The context menu opening the item belongs to; `None` for the bar.
    pub(super) opening: Option<u64>,
}

pub(super) fn install_main_menu(
    mtm: MainThreadMarker,
    app: &NSApplication,
    delegate: &AluDelegate,
) {
    let name = app_name();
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
    add_standard_quit(mtm, &app_menu, &name, delegate);

    let edit = add_submenu(mtm, &menubar, "Edit");
    for (section, items) in edit_items().into_iter().enumerate() {
        if section > 0 {
            edit.addItem(&NSMenuItem::separatorItem(mtm));
        }
        for (title, _, action, key) in items {
            add_item(mtm, &edit, title, action, key);
        }
    }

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

/// The standard Edit menu's items, by section: the title, the role an
/// app's own item for it has, the selector and the key equivalent. An
/// uppercase key equivalent implies Shift: Shift-Cmd-Z.
fn edit_items() -> [Vec<(&'static str, MenuRole, Sel, &'static str)>; 2] {
    [
        vec![
            ("Undo", MenuRole::Undo, sel!(undo:), "z"),
            ("Redo", MenuRole::Redo, sel!(redo:), "Z"),
        ],
        vec![
            ("Cut", MenuRole::Cut, sel!(cut:), "x"),
            ("Copy", MenuRole::Copy, sel!(copy:), "c"),
            ("Paste", MenuRole::Paste, sel!(paste:), "v"),
            ("Delete", MenuRole::Delete, sel!(delete:), ""),
            ("Select All", MenuRole::SelectAll, sel!(selectAll:), "a"),
        ],
    ]
}

/// `StandardMenuBar::None` without a bar of the app's: the app menu AppKit
/// always shows, empty, and the editing shortcuts.
fn install_bare_menu(mtm: MainThreadMarker, app: &NSApplication) {
    let menubar = NSMenu::new(mtm);
    add_submenu(mtm, &menubar, &app_name());
    add_hidden_editing(mtm, &menubar, &[]);
    app.setServicesMenu(None);
    app.setWindowsMenu(None);
    app.setHelpMenu(None);
    app.setMainMenu(Some(&menubar));
}

/// Add a hidden menu to `menubar` for the editing shortcuts that `menus`, the
/// app's bar, has no item for. The window sends them to our own text
/// fields (`keyboard.rs`), but a web page and a save panel's name field
/// have them from the Edit menu alone. A
/// menu of their own, because AppKit adds AutoFill, Dictation and Emoji to
/// the menu it finds them in.
fn add_hidden_editing(mtm: MainThreadMarker, menubar: &NSMenu, menus: &[NativeMenu]) {
    let menu = add_submenu(mtm, menubar, "Edit");
    let shown = menubar.itemArray().lastObject();
    if let Some(shown) = &shown {
        shown.setHidden(true);
    }
    let items: Vec<&NativeMenuItem> = menus.iter().flat_map(NativeMenu::items).collect();
    for (title, role, action, key) in edit_items().into_iter().flatten() {
        let Some(letter) = key.chars().next() else {
            continue; // the Delete key is the field's own
        };
        let shift = match letter.is_uppercase() {
            true => Modifiers::SHIFT,
            false => Modifiers::NONE,
        };
        let shortcut = Shortcut::new(
            Key::Character(letter.to_ascii_lowercase()),
            Modifiers::META | shift,
        );
        if items
            .iter()
            .any(|item| item.role == Some(role) || item.shortcut == Some(shortcut))
        {
            continue;
        }
        let item = add_item(mtm, &menu, title, action, key);
        item.setHidden(true);
        item.setAllowsKeyEquivalentWhenHidden(true);
    }
    if let Some(unused) = shown.filter(|_| menu.numberOfItems() == 0) {
        menubar.removeItem(&unused);
    }
}

/// The name the app menu and its items use.
fn app_name() -> String {
    NSProcessInfo::processInfo().processName().to_string()
}

/// The name an app bar's app menu and its About, Hide and Quit items use:
/// the title of the app's first menu when that menu holds only app-menu
/// items (About, Settings, Services, Hide, Quit; it is the app's own app
/// menu, which the assembly empties) and at least one only an app menu
/// has (About, Services, Hide, Hide Others), else the process name. A
/// cross-platform File menu holding just Quit (or a Tools menu holding
/// Settings) is not an app menu. The bold
/// title AppKit draws in the menu bar is the bundle's name and is not
/// ours to change; the menu's title is what assistive technology reads.
fn app_menu_name(menus: &[NativeMenu]) -> String {
    let own_app_menu = menus.first().filter(|menu| {
        !menu.title.trim().is_empty()
            && menu
                .entries
                .iter()
                .any(|e| matches!(e, NativeMenuEntry::Item(_)))
            && menu.entries.iter().all(|entry| match entry {
                NativeMenuEntry::Item(item) => is_app_menu_role(item.role),
                NativeMenuEntry::Separator => true,
                _ => false,
            })
            && menu.entries.iter().any(|entry| {
                matches!(
                    entry,
                    NativeMenuEntry::Item(item) if matches!(
                        item.role,
                        Some(MenuRole::About | MenuRole::Services | MenuRole::Hide | MenuRole::HideOthers)
                    )
                )
            })
    });
    match own_app_menu {
        Some(menu) => menu.title.clone(),
        None => app_name(),
    }
}

/// The standard Quit item: `aluQuit:` to the delegate, Command-Q.
fn add_standard_quit(mtm: MainThreadMarker, menu: &NSMenu, name: &str, delegate: &AluDelegate) {
    let quit = add_item(mtm, menu, &format!("Quit {name}"), sel!(aluQuit:), "q");
    // SAFETY: `aluQuit:` is defined on `AluDelegate`, which outlives the
    // menu's use of it (the delegate lives as long as the controller, and
    // the item's target is weak).
    unsafe { quit.setTarget(Some(delegate)) };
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

/// The standard selector a role item sends to a nil target, for the roles
/// the platform performs. `None` for About, Settings and Quit, which have
/// their own handling, and for Services, which is a submenu.
pub(super) fn role_selector(role: MenuRole) -> Option<Sel> {
    Some(match role {
        MenuRole::Undo => sel!(undo:),
        MenuRole::Redo => sel!(redo:),
        MenuRole::Cut => sel!(cut:),
        MenuRole::Copy => sel!(copy:),
        MenuRole::Paste => sel!(paste:),
        MenuRole::Delete => sel!(delete:),
        MenuRole::SelectAll => sel!(selectAll:),
        MenuRole::CloseWindow => sel!(performClose:),
        MenuRole::Minimize => sel!(performMiniaturize:),
        MenuRole::Zoom => sel!(performZoom:),
        MenuRole::BringAllToFront => sel!(arrangeInFront:),
        MenuRole::Hide => sel!(hide:),
        MenuRole::HideOthers => sel!(hideOtherApplications:),
        MenuRole::ShowAll => sel!(unhideAllApplications:),
        MenuRole::About => sel!(orderFrontStandardAboutPanel:),
        _ => return None,
    })
}

/// AppKit's key equivalent string and modifier mask for a shortcut, or
/// `None` for a key a menu item cannot show.
pub(super) fn key_equivalent(shortcut: Shortcut) -> Option<(String, NSEventModifierFlags)> {
    let key = match shortcut.key {
        Key::Character(c) => c.to_lowercase().collect(),
        Key::Enter => "\r".into(),
        Key::Tab => "\t".into(),
        Key::Space => " ".into(),
        Key::Escape => "\u{1b}".into(),
        Key::Backspace => "\u{8}".into(),
        Key::Delete => "\u{7f}".into(),
        Key::ArrowUp => "\u{f700}".into(),
        Key::ArrowDown => "\u{f701}".into(),
        Key::ArrowLeft => "\u{f702}".into(),
        Key::ArrowRight => "\u{f703}".into(),
        Key::Home => "\u{f729}".into(),
        Key::End => "\u{f72b}".into(),
        Key::PageUp => "\u{f72c}".into(),
        Key::PageDown => "\u{f72d}".into(),
        Key::F(n @ 1..=35) => char::from_u32(0xf704 + u32::from(n) - 1)?.to_string(),
        _ => return None,
    };
    let mut mask = NSEventModifierFlags::empty();
    for (modifier, flag) in [
        (Modifiers::SHIFT, NSEventModifierFlags::Shift),
        (Modifiers::CONTROL, NSEventModifierFlags::Control),
        (Modifiers::ALT, NSEventModifierFlags::Option),
        (Modifiers::META, NSEventModifierFlags::Command),
    ] {
        if shortcut.modifiers.contains(modifier) {
            mask |= flag;
        }
    }
    Some((key, mask))
}

/// Builds `NSMenu`s from models, registering each item.
pub(super) struct MenuBuilder<'a> {
    pub(super) mtm: MainThreadMarker,
    pub(super) delegate: &'a AluDelegate,
    /// The context menu opening the items belong to (`None`: the bar).
    pub(super) opening: Option<u64>,
    pub(super) built: Vec<MenuItemEntry>,
}

impl MenuBuilder<'_> {
    /// An `NSMenu` titled and filled from `model`.
    pub(super) fn menu(&mut self, model: &NativeMenu) -> Retained<NSMenu> {
        let menu =
            NSMenu::initWithTitle(NSMenu::alloc(self.mtm), &NSString::from_str(&model.title));
        self.fill(&menu, &model.entries);
        menu
    }

    fn fill(&mut self, menu: &NSMenu, entries: &[NativeMenuEntry]) {
        for entry in entries {
            match entry {
                NativeMenuEntry::Item(item) => {
                    let native = self.item(item);
                    menu.addItem(&native);
                }
                NativeMenuEntry::Submenu(sub) => {
                    let submenu = self.menu(sub);
                    let item = NSMenuItem::new(self.mtm);
                    item.setTitle(&NSString::from_str(&sub.title));
                    item.setSubmenu(Some(&submenu));
                    menu.addItem(&item);
                }
                NativeMenuEntry::Separator => menu.addItem(&NSMenuItem::separatorItem(self.mtm)),
                other => aluminium_core::unhandled!("appkit", "NativeMenuEntry", other),
            }
        }
    }

    /// One registered item for `model`.
    pub(super) fn item(&mut self, model: &NativeMenuItem) -> Retained<NSMenuItem> {
        self.item_titled(model, &model.title)
    }

    fn item_titled(&mut self, model: &NativeMenuItem, title: &str) -> Retained<NSMenuItem> {
        let item = NSMenuItem::new(self.mtm);
        item.setTitle(&NSString::from_str(title));
        if let Some((key, mask)) = model.shortcut.and_then(key_equivalent) {
            item.setKeyEquivalent(&NSString::from_str(&key));
            item.setKeyEquivalentModifierMask(mask);
        }
        let target: &AnyObject = self.delegate;
        let mut native_action = None;
        // SAFETY (every arm): the selectors are one-argument actions
        // defined on `AluDelegate` (the targets here), or standard actions
        // sent to a nil target, where the responder chain validates and
        // performs them; item targets are weak, and the delegate outlives
        // the menus.
        unsafe {
            if model.action {
                item.setTarget(Some(target));
                item.setAction(Some(sel!(aluMenuItem:)));
            } else {
                match model.role {
                    Some(MenuRole::Quit) => {
                        item.setTarget(Some(target));
                        item.setAction(Some(sel!(aluQuit:)));
                    }
                    Some(MenuRole::Services) => {
                        let services = NSMenu::initWithTitle(
                            NSMenu::alloc(self.mtm),
                            &NSString::from_str(title),
                        );
                        item.setSubmenu(Some(&services));
                        NSApplication::sharedApplication(self.mtm).setServicesMenu(Some(&services));
                    }
                    Some(role) => {
                        native_action = role_selector(role);
                        item.setAction(native_action.filter(|_| model.enabled));
                    }
                    // Neither an action nor a role: nothing to perform, so
                    // AppKit draws it disabled.
                    None => {}
                }
            }
        }
        set_checked(&item, model.checked);
        self.built.push(MenuItemEntry {
            item: item.clone(),
            model: model.clone(),
            native_action,
            opening: self.opening,
        });
        item
    }
}

fn set_checked(item: &NSMenuItem, checked: Option<bool>) {
    item.setState(if checked == Some(true) {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });
}

/// The app menu's roles: moved there from wherever the app put them.
fn is_app_menu_role(role: Option<MenuRole>) -> bool {
    matches!(
        role,
        Some(
            MenuRole::About
                | MenuRole::Settings
                | MenuRole::Services
                | MenuRole::Hide
                | MenuRole::HideOthers
                | MenuRole::ShowAll
                | MenuRole::Quit
        )
    )
}

/// Take the app menu's role items out of `entries` (recursively), into
/// `found`, then drop separators left leading, trailing or doubled, and
/// submenus left empty.
fn take_app_menu_items(entries: &mut Vec<NativeMenuEntry>, found: &mut Vec<NativeMenuItem>) {
    let mut kept = Vec::with_capacity(entries.len());
    for entry in entries.drain(..) {
        match entry {
            NativeMenuEntry::Item(item) if is_app_menu_role(item.role) => found.push(item),
            NativeMenuEntry::Submenu(mut sub) => {
                let before = sub.entries.len();
                take_app_menu_items(&mut sub.entries, found);
                // A submenu the move emptied goes; one the app sent empty
                // stays as the app built it.
                if before == 0 || !sub.entries.is_empty() {
                    kept.push(NativeMenuEntry::Submenu(sub));
                }
            }
            other => kept.push(other),
        }
    }
    *entries = tidy_separators(kept);
}

fn tidy_separators(entries: Vec<NativeMenuEntry>) -> Vec<NativeMenuEntry> {
    let mut out: Vec<NativeMenuEntry> = Vec::with_capacity(entries.len());
    for entry in entries {
        let separator = matches!(entry, NativeMenuEntry::Separator);
        if separator
            && out
                .last()
                .is_none_or(|last| matches!(last, NativeMenuEntry::Separator))
        {
            continue;
        }
        out.push(entry);
    }
    if matches!(out.last(), Some(NativeMenuEntry::Separator)) {
        out.pop();
    }
    out
}

impl Shared {
    /// `SetMenuBar`: install the app's bar, or the standard one for `None`.
    pub(super) fn set_menu_bar(self: &Rc<Self>, menus: Option<Vec<NativeMenu>>) {
        let (mtm, delegate, bare) = {
            let st = self.state.borrow();
            let bare = st.standard_menu_bar == StandardMenuBar::None;
            (st.mtm, st.delegate.clone(), bare)
        };
        let Some(delegate) = delegate else { return };
        let app = NSApplication::sharedApplication(mtm);
        // The bar's items, not the status items' menus (`status_item.rs`).
        let status_items: Vec<MenuItemId> = {
            let st = self.state.borrow();
            st.menu_items
                .keys()
                .copied()
                .filter(|id| self.is_status_menu_item(*id))
                .collect()
        };
        self.unregister_menu_items(|entry| {
            entry.opening.is_none() && !status_items.contains(&entry.model.id)
        });
        let Some(menus) = menus else {
            self.state.borrow_mut().menu_bar = None;
            match bare {
                true => install_bare_menu(mtm, &app),
                false => install_main_menu(mtm, &app, &delegate),
            }
            return;
        };
        let name = app_menu_name(&menus);
        let mut rest = Vec::with_capacity(menus.len());
        let mut moved = Vec::new();
        for menu in &menus {
            let mut menu = menu.clone();
            let sent_empty = menu.entries.is_empty();
            take_app_menu_items(&mut menu.entries, &mut moved);
            // A top-level menu the move emptied goes; one sent empty stays.
            if sent_empty || !menu.entries.is_empty() {
                rest.push(menu);
            }
        }

        let mut builder = MenuBuilder {
            mtm,
            delegate: &delegate,
            opening: None,
            built: Vec::new(),
        };
        let menubar = NSMenu::new(mtm);
        let app_menu = add_submenu(mtm, &menubar, &name);
        let find = |role: MenuRole| moved.iter().find(|item| item.role == Some(role));
        // The platform's order: About, Settings, Services, Hide group, Quit,
        // in sections. Sections the app gave nothing for are left out.
        let mut sections: Vec<Vec<Retained<NSMenuItem>>> = Vec::new();
        let titled = |item: &NativeMenuItem, role: MenuRole| -> String {
            // The core fills in the role's English title; AppKit's own
            // items name the app.
            if item.title == role.title()
                && matches!(role, MenuRole::About | MenuRole::Hide | MenuRole::Quit)
            {
                format!("{} {name}", item.title)
            } else {
                item.title.clone()
            }
        };
        if let Some(about) = find(MenuRole::About) {
            sections.push(vec![
                builder.item_titled(about, &titled(about, MenuRole::About))
            ]);
        }
        if let Some(settings) = find(MenuRole::Settings) {
            sections.push(vec![builder.item(settings)]);
        }
        match find(MenuRole::Services) {
            Some(services) => sections.push(vec![builder.item(services)]),
            None if bare => app.setServicesMenu(None),
            None => {
                let services =
                    NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("Services"));
                app.setServicesMenu(Some(&services));
                let item = NSMenuItem::new(mtm);
                item.setTitle(&NSString::from_str("Services"));
                item.setSubmenu(Some(&services));
                sections.push(vec![item]);
            }
        }
        let mut hide_group = Vec::new();
        for (role, title, action, key, mask) in [
            (
                MenuRole::Hide,
                format!("Hide {name}"),
                sel!(hide:),
                "h",
                NSEventModifierFlags::Command,
            ),
            (
                MenuRole::HideOthers,
                "Hide Others".to_string(),
                sel!(hideOtherApplications:),
                "h",
                NSEventModifierFlags::Command | NSEventModifierFlags::Option,
            ),
            (
                MenuRole::ShowAll,
                "Show All".to_string(),
                sel!(unhideAllApplications:),
                "",
                NSEventModifierFlags::Command,
            ),
        ] {
            hide_group.push(match find(role) {
                Some(item) => builder.item_titled(item, &titled(item, role)),
                None if bare => continue,
                None => {
                    // SAFETY: a standard action sent to a nil target.
                    let item = unsafe {
                        NSMenuItem::initWithTitle_action_keyEquivalent(
                            NSMenuItem::alloc(mtm),
                            &NSString::from_str(&title),
                            Some(action),
                            &NSString::from_str(key),
                        )
                    };
                    item.setKeyEquivalentModifierMask(mask);
                    item
                }
            });
        }
        if !hide_group.is_empty() {
            sections.push(hide_group);
        }
        let quit = find(MenuRole::Quit)
            .map(|item| builder.item_titled(item, &titled(item, MenuRole::Quit)));
        for (i, section) in sections.iter().enumerate() {
            if i > 0 {
                app_menu.addItem(&NSMenuItem::separatorItem(mtm));
            }
            for item in section {
                app_menu.addItem(item);
            }
        }
        if !sections.is_empty() && (quit.is_some() || !bare) {
            app_menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        match quit {
            Some(quit) => app_menu.addItem(&quit),
            None if bare => {}
            None => add_standard_quit(mtm, &app_menu, &name, &delegate),
        }

        let mut windows_menu = None;
        let mut help_menu = None;
        for model in &rest {
            let menu = builder.menu(model);
            let item = NSMenuItem::new(mtm);
            item.setTitle(&NSString::from_str(&model.title));
            item.setSubmenu(Some(&menu));
            menubar.addItem(&item);
            match model.role {
                Some(SubmenuRole::Window) => windows_menu = Some(menu),
                Some(SubmenuRole::Help) => help_menu = Some(menu),
                Some(other) => aluminium_core::unhandled!("appkit", "SubmenuRole", &other),
                None => {}
            }
        }
        if bare {
            // Last: an Edit menu of the app's comes before it.
            add_hidden_editing(mtm, &menubar, &menus);
        }
        let built = std::mem::take(&mut builder.built);
        drop(builder);
        self.register_menu_items(built);
        app.setWindowsMenu(windows_menu.as_deref());
        app.setHelpMenu(help_menu.as_deref());
        app.setMainMenu(Some(&menubar));
        self.state.borrow_mut().menu_bar = Some(menus);
    }

    pub(super) fn register_menu_items(&self, built: Vec<MenuItemEntry>) {
        let mut st = self.state.borrow_mut();
        for entry in built {
            st.menu_item_by_ptr
                .insert(Retained::as_ptr(&entry.item) as usize, entry.model.id);
            st.menu_items.insert(entry.model.id, entry);
        }
    }

    /// Forget the registered items `which` selects.
    pub(super) fn unregister_menu_items(&self, which: impl Fn(&MenuItemEntry) -> bool) {
        let mut st = self.state.borrow_mut();
        let gone: Vec<MenuItemId> = st
            .menu_items
            .iter()
            .filter(|(_, entry)| which(entry))
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            if let Some(entry) = st.menu_items.remove(&id) {
                st.menu_item_by_ptr
                    .remove(&(Retained::as_ptr(&entry.item) as usize));
            }
        }
    }

    /// `SetMenuItemState`: apply `enabled` and `checked` to a registered
    /// item; an unknown id (a menu since replaced or closed) is ignored.
    pub(super) fn set_menu_item_state(&self, id: MenuItemId, enabled: bool, checked: Option<bool>) {
        let item = {
            let mut st = self.state.borrow_mut();
            let Some(entry) = st.menu_items.get_mut(&id) else {
                return;
            };
            entry.model.enabled = enabled;
            entry.model.checked = checked;
            (entry.item.clone(), entry.native_action)
        };
        let (item, native_action) = item;
        if native_action.is_some() {
            // SAFETY: a standard action sent to a nil target, as built.
            unsafe { item.setAction(native_action.filter(|_| enabled)) };
        }
        set_checked(&item, checked);
        // SAFETY: `menu` is a plain (weak) property read on the main thread;
        // the menu is retained for the call.
        if let Some(menu) = unsafe { item.menu() } {
            menu.update();
        }
    }

    /// Whether the delegate's item `item` may be chosen (AppKit's
    /// validation): the model's `enabled` for a registered item; items the
    /// backend made itself (the standard Quit) are always enabled. While an
    /// alert with no window is up, only status items' menus are: the alert
    /// is modal to the rest of the app. A menu open since before it stays as
    /// it was.
    pub(super) fn menu_item_enabled(&self, item: &NSMenuItem) -> bool {
        let st = self.state.borrow();
        let entry = st
            .menu_item_by_ptr
            .get(&(item as *const NSMenuItem as usize))
            .and_then(|id| st.menu_items.get(id));
        let blocked = st.menu_tracking.blocked_by_alert(st.app_alert.is_some());
        if blocked && !entry.is_some_and(|e| self.is_status_menu_item(e.model.id)) {
            return false;
        }
        entry.is_none_or(|entry| entry.model.enabled)
    }

    /// The registered item for a native item, if it is one.
    pub(super) fn menu_item_id(&self, item: &AnyObject) -> Option<(MenuItemId, Option<u64>)> {
        let st = self.state.borrow();
        let id = *st
            .menu_item_by_ptr
            .get(&(item as *const AnyObject as usize))?;
        let entry = st.menu_items.get(&id)?;
        Some((id, entry.opening))
    }

    /// The app's window that is key, if one is. Under a `NonBlocking`
    /// alert, which leaves the app usable, the one it would be without it:
    /// the main window.
    pub(super) fn key_window_id(&self) -> Option<WindowId> {
        let app = NSApplication::sharedApplication(self.state.borrow().mtm);
        let mut key = app.keyWindow()?;
        if self.is_notice(&key) {
            key = app.mainWindow()?;
        }
        let st = self.state.borrow();
        st.window_by_ptr
            .get(&(Retained::as_ptr(&key) as usize))
            .copied()
    }

    /// A menu bar or status item menu item was chosen (`aluMenuItem:`):
    /// report it.
    pub(super) fn menu_bar_item_chosen(self: &Rc<Self>, id: MenuItemId) {
        // A status item's menu belongs to no window.
        let window = if self.is_status_menu_item(id) {
            None
        } else {
            self.key_window_id()
        };
        self.dispatch(Event::MenuAction { item: id, window });
    }

    /// Keyboard dispatch's menu step: choose the first enabled item of the
    /// app's bar, depth first in menu order, whose shortcut is exactly
    /// `key` with `modifiers`, as if clicked. Returns whether one was
    /// chosen and performed. Without an app bar, AppKit's own key
    /// equivalents handle the standard bar.
    pub(super) fn perform_menu_shortcut(
        self: &Rc<Self>,
        key: Key,
        modifiers: Modifiers,
        allow_responder: bool,
    ) -> bool {
        let shortcut = Shortcut::new(key, modifiers);
        let item = {
            let st = self.state.borrow();
            let Some(menus) = &st.menu_bar else {
                return false;
            };
            menus
                .iter()
                .flat_map(NativeMenu::items)
                .find(|item| {
                    item.shortcut == Some(shortcut)
                        && st.menu_items.get(&item.id).is_some_and(|e| e.model.enabled)
                })
                .cloned()
        };
        let Some(item) = item else {
            return false;
        };
        if item.action {
            self.menu_bar_item_chosen(item.id);
            return true;
        }
        if !allow_responder
            && matches!(
                item.role,
                Some(
                    MenuRole::Undo
                        | MenuRole::Redo
                        | MenuRole::Copy
                        | MenuRole::Cut
                        | MenuRole::Paste
                        | MenuRole::Delete
                        | MenuRole::SelectAll
                )
            )
        {
            return false;
        }
        self.perform_role(item.role)
    }

    /// Perform a role item the platform handles, as choosing it does.
    /// Returns whether something performed it.
    pub(super) fn perform_role(self: &Rc<Self>, role: Option<MenuRole>) -> bool {
        let mtm = self.state.borrow().mtm;
        let app = NSApplication::sharedApplication(mtm);
        match role {
            Some(MenuRole::Quit) => {
                self.request_app_quit();
                true
            }
            Some(role) => match role_selector(role) {
                // SAFETY: a standard one-argument action sent up the
                // responder chain, as the item would send it.
                Some(action) => unsafe { app.sendAction_to_from(action, None, None) },
                None => false,
            },
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u64, role: Option<MenuRole>) -> NativeMenuEntry {
        let mut item = NativeMenuItem::new(MenuItemId(id), format!("item {id}"));
        item.role = role;
        NativeMenuEntry::Item(item)
    }

    #[test]
    fn app_menu_roles_move_out_and_leave_tidy_menus() {
        let mut entries = vec![
            item(1, None),
            NativeMenuEntry::Separator,
            item(2, Some(MenuRole::Settings)),
            NativeMenuEntry::Separator,
            item(3, Some(MenuRole::Quit)),
        ];
        let mut found = Vec::new();
        take_app_menu_items(&mut entries, &mut found);
        assert_eq!(found.len(), 2);
        assert_eq!(entries.len(), 1, "{entries:?}");
    }

    #[test]
    fn a_submenu_the_move_empties_goes() {
        let mut sub = NativeMenu::new("Sub");
        sub.entries.push(item(4, Some(MenuRole::About)));
        let mut entries = vec![item(1, None), NativeMenuEntry::Submenu(sub)];
        let mut found = Vec::new();
        take_app_menu_items(&mut entries, &mut found);
        assert_eq!(entries.len(), 1);
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn shortcuts_map_to_key_equivalents() {
        let (key, mask) = key_equivalent(Shortcut::new(
            Key::Character('Z'),
            Modifiers::META | Modifiers::SHIFT,
        ))
        .expect("a key");
        assert_eq!(key, "z");
        assert_eq!(
            mask,
            NSEventModifierFlags::Command | NSEventModifierFlags::Shift
        );
        let (key, _) = key_equivalent(Shortcut::new(Key::F(5), Modifiers::NONE)).expect("F5");
        assert_eq!(key, "\u{f708}");
    }
}
