//! Menus: the app's menu bar and per-widget context menus.
//!
//! A [`MenuBar`] or [`Menu`] is a description with closures: item handlers
//! and reactive enabled and checked state. The core lowers it to the
//! protocol's plain-data [`NativeMenu`], allocating a [`MenuItemId`] per
//! item, and keeps the handlers. See "Menus" in `docs/BACKEND_CONTRACT.md`.

use super::presentation::HostHandle;
use super::value::{IntoReactive, Reactive};
use crate::protocol::{
    Icon, MenuItemId, MenuItemStyle, MenuPresentation, MenuRole, Mutation, NativeMenu,
    NativeMenuEntry, NativeMenuItem, Shortcut, SubmenuRole, WidgetId,
};
use crate::reactive::effect;
use std::cell::Cell;
use std::rc::Rc;

/// The app's menu bar: its top-level menus, in order. Install it with
/// [`App::menu_bar`](crate::App::menu_bar).
///
/// On macOS the backend also builds the app menu (named after the app)
/// from the About, Settings and Quit items wherever they are in the bar,
/// adding the standard Services, Hide, Hide Others and Show All items.
/// Other platforms show those three items where they are and leave the
/// macOS-only roles out.
#[derive(Default)]
pub struct MenuBar {
    menus: Vec<Menu>,
    presentation: MenuPresentation,
}

impl MenuBar {
    /// An empty menu bar.
    pub fn new() -> Self {
        Self::default()
    }

    /// Append a top-level menu.
    pub fn menu(mut self, menu: Menu) -> Self {
        self.menus.push(menu);
        self
    }

    /// How the bar's menus are drawn, overriding
    /// [`App::menu_presentation`](crate::App::menu_presentation) for the
    /// menus that do not say themselves ([`Menu::presentation`]).
    /// [`MenuPresentation::Auto`] by default: as the app says.
    pub fn presentation(mut self, presentation: MenuPresentation) -> Self {
        self.presentation = presentation;
        self
    }

    /// The bar's own presentation, before it is resolved.
    pub(crate) fn own_presentation(&self) -> MenuPresentation {
        self.presentation
    }

    /// The top-level menus, each with the bar's presentation unless it has
    /// its own.
    pub(crate) fn into_menus(self) -> Vec<Menu> {
        let presentation = self.presentation;
        self.menus
            .into_iter()
            .map(|mut menu| {
                if menu.presentation == MenuPresentation::Auto {
                    menu.presentation = presentation;
                }
                menu
            })
            .collect()
    }

    /// The standard cross-platform menu bar: File (Close Window, Quit),
    /// Edit (Undo, Redo, Cut, Copy, Paste, Delete, Select All), Window
    /// (Minimize, Zoom, Bring All to Front) and Help. Every item has a
    /// standard role, so the platform performs it. Extend it with more
    /// menus, or build your own from [`Menu::standard_edit`] and friends.
    pub fn standard() -> Self {
        Self::new()
            .menu(Menu::standard_file())
            .menu(Menu::standard_edit())
            .menu(Menu::standard_window())
            .menu(Menu::new("Help").role(SubmenuRole::Help))
    }
}

pub(crate) enum Entry {
    Item(MenuItem),
    Submenu(Menu),
    Separator,
}

/// A menu: a titled list of items, submenus and separators. Used for the
/// menu bar's menus, for submenus, and for context menus (whose title is
/// not shown).
pub struct Menu {
    title: String,
    entries: Vec<Entry>,
    role: Option<SubmenuRole>,
    presentation: MenuPresentation,
}

impl Menu {
    /// Whether it has no entry: such a context menu is not shown.
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            entries: Vec::new(),
            role: None,
            presentation: MenuPresentation::Auto,
        }
    }

    /// How this menu is drawn, with its submenus: the platform's menu or
    /// one Aluminium draws in the app's theme. Applies to a menu of the
    /// bar, a context menu and a status item's menu; a submenu is drawn
    /// as its parent is. [`MenuPresentation::Auto`] by default: as the
    /// [`MenuBar`] or the app ([`App::menu_presentation`](crate::App::menu_presentation))
    /// says.
    pub fn presentation(mut self, presentation: MenuPresentation) -> Self {
        self.presentation = presentation;
        self
    }

    /// Append an item.
    pub fn item(mut self, item: MenuItem) -> Self {
        self.entries.push(Entry::Item(item));
        self
    }

    /// Append a submenu.
    pub fn submenu(mut self, menu: Menu) -> Self {
        self.entries.push(Entry::Submenu(menu));
        self
    }

    /// Append a separator line.
    pub fn separator(mut self) -> Self {
        self.entries.push(Entry::Separator);
        self
    }

    /// Mark this as the Window or Help menu, which the platform treats
    /// specially (AppKit lists open windows in the Window menu and adds a
    /// search field to the Help menu).
    pub fn role(mut self, role: SubmenuRole) -> Self {
        self.role = Some(role);
        self
    }

    /// File: Close Window, then Quit (which macOS moves to the app menu).
    pub fn standard_file() -> Self {
        Self::new("File")
            .item(MenuItem::role(MenuRole::CloseWindow))
            .separator()
            .item(MenuItem::role(MenuRole::Quit))
    }

    /// Edit: Undo, Redo, Cut, Copy, Paste, Delete, Select All. The
    /// platform sends each to the focused control.
    pub fn standard_edit() -> Self {
        Self::new("Edit")
            .item(MenuItem::role(MenuRole::Undo))
            .item(MenuItem::role(MenuRole::Redo))
            .separator()
            .item(MenuItem::role(MenuRole::Cut))
            .item(MenuItem::role(MenuRole::Copy))
            .item(MenuItem::role(MenuRole::Paste))
            .item(MenuItem::role(MenuRole::Delete))
            .item(MenuItem::role(MenuRole::SelectAll))
    }

    /// Window: Minimize, Zoom, Bring All to Front (macOS only).
    pub fn standard_window() -> Self {
        Self::new("Window")
            .role(SubmenuRole::Window)
            .item(MenuItem::role(MenuRole::Minimize))
            .item(MenuItem::role(MenuRole::Zoom))
            .separator()
            .item(MenuItem::role(MenuRole::BringAllToFront))
    }
}

/// One menu item: a title, an optional shortcut, reactive enabled and
/// checked state, and the handler that runs when the user chooses it.
pub struct MenuItem {
    title: String,
    /// In the binary's convention (`Shortcut::primary`); sent in the
    /// keyboard platform's when the menu is lowered. `None` on a role
    /// item: the role's shortcut on that platform.
    shortcut: Option<Shortcut>,
    role: Option<MenuRole>,
    enabled: Reactive<bool>,
    checked: Option<Reactive<bool>>,
    icon: Option<Icon>,
    style: MenuItemStyle,
    on_select: Option<Rc<dyn Fn()>>,
}

impl MenuItem {
    /// An enabled item that runs `on_select` when chosen.
    pub fn new(title: impl Into<String>, on_select: impl Fn() + 'static) -> Self {
        Self {
            title: title.into(),
            shortcut: None,
            role: None,
            enabled: Reactive::Static(true),
            checked: None,
            icon: None,
            style: MenuItemStyle::Normal,
            on_select: Some(Rc::new(on_select)),
        }
    }

    /// A standard item with the role's title and shortcut, which the
    /// platform performs itself. For About, Settings and Quit, add
    /// [`MenuItem::on_select`] to handle it in the app instead.
    pub fn role(role: MenuRole) -> Self {
        Self {
            title: role.title().to_string(),
            // The role's shortcut on the keyboard platform, chosen when
            // the menu is lowered (a menu can be built before the core).
            shortcut: None,
            role: Some(role),
            enabled: Reactive::Static(true),
            checked: None,
            icon: None,
            style: MenuItemStyle::Normal,
            on_select: None,
        }
    }

    /// Replace the title.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// The keyboard shortcut that chooses this item while the app is
    /// active, for example `Shortcut::primary('s')`.
    pub fn shortcut(mut self, shortcut: Shortcut) -> Self {
        self.shortcut = Some(shortcut);
        self
    }

    /// Whether the item can be chosen. Takes a `bool`, a closure or a
    /// signal; a disabled item's handler never runs.
    pub fn enabled(mut self, enabled: impl IntoReactive<bool>) -> Self {
        self.enabled = enabled.into_reactive();
        self
    }

    /// Make the item checkable, with a checkmark while `checked` is true.
    /// Takes a `bool`, a closure or a signal.
    pub fn checked(mut self, checked: impl IntoReactive<bool>) -> Self {
        self.checked = Some(checked.into_reactive());
        self
    }

    /// The icon before the title. Drawn menus show it (see
    /// [`MenuPresentation`]); native menus leave it out for now, on every
    /// platform.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// How the item looks: [`MenuItemStyle::Destructive`] for one that
    /// destroys data. Drawn menus show it in the theme's destructive colour
    /// (see [`MenuPresentation`]); native menus show it as an ordinary item
    /// for now, on every platform.
    pub fn style(mut self, style: MenuItemStyle) -> Self {
        self.style = style;
        self
    }

    /// Run `f` when the item is chosen. On a role item (About, Settings,
    /// Quit) this replaces the platform's standard behaviour; roles the
    /// platform always performs (editing, window and macOS app roles)
    /// ignore it.
    pub fn on_select(mut self, f: impl Fn() + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }
}

/// Which menu a registered item belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum MenuOwner {
    Bar,
    Context(WidgetId),
    /// A status item's menu.
    Status(crate::protocol::StatusItemId),
}

/// The core's record of a live menu item.
pub(crate) struct RegisteredItem {
    pub owner: MenuOwner,
    pub handler: Option<Rc<dyn Fn()>>,
    /// Whether the item has been enabled at any time.
    was_enabled: Rc<Cell<bool>>,
}

impl RegisteredItem {
    /// Whether a reported choice of the item runs. An open menu is a
    /// snapshot, so the backend decides by the state the menu opened with,
    /// and the item may be disabled by now. One that was never enabled
    /// cannot have been chosen from any menu.
    pub fn may_run(&self) -> bool {
        self.was_enabled.get()
    }
}

/// Lower `menu` to plain data, registering each item. Reactive enabled and
/// checked state becomes an effect (owned by the current scope) that emits
/// `SetMenuItemState` through `handle` when it changes.
pub(crate) fn lower(
    menu: Menu,
    owner: MenuOwner,
    ids: &Rc<Cell<u64>>,
    handle: &HostHandle,
    items: &mut Vec<(MenuItemId, RegisteredItem)>,
) -> NativeMenu {
    let mut native = NativeMenu::new(menu.title);
    native.role = menu.role;
    native.presentation = menu.presentation;
    for entry in menu.entries {
        native.entries.push(match entry {
            Entry::Separator => NativeMenuEntry::Separator,
            Entry::Submenu(sub) => NativeMenuEntry::Submenu(lower(sub, owner, ids, handle, items)),
            Entry::Item(item) => NativeMenuEntry::Item(lower_item(item, owner, ids, handle, items)),
        });
    }
    native
}

fn lower_item(
    item: MenuItem,
    owner: MenuOwner,
    ids: &Rc<Cell<u64>>,
    handle: &HostHandle,
    items: &mut Vec<(MenuItemId, RegisteredItem)>,
) -> NativeMenuItem {
    ids.set(ids.get() + 1);
    let id = MenuItemId(ids.get());
    let state = Rc::new(Cell::new((true, None)));
    let was_enabled = Rc::new(Cell::new(false));
    let MenuItem {
        title,
        shortcut,
        role,
        enabled,
        checked,
        icon,
        style,
        on_select,
    } = item;
    // A role the platform always performs never reports an action; About,
    // Settings and Quit report one only when the app handles them.
    let action = match role {
        None => true,
        Some(role) => !role.is_always_native() && on_select.is_some(),
    };
    // Settings has no standard behaviour, so without a handler it is
    // disabled whatever its own state says.
    let forced_off = role == Some(MenuRole::Settings) && !action;
    let reactive =
        matches!(enabled, Reactive::Dynamic(_)) || matches!(checked, Some(Reactive::Dynamic(_)));
    let read = move |enabled: &Reactive<bool>, checked: &Option<Reactive<bool>>| {
        let value = |r: &Reactive<bool>| match r {
            Reactive::Static(v) => *v,
            Reactive::Dynamic(f) => f(),
        };
        (value(enabled) && !forced_off, checked.as_ref().map(value))
    };
    if reactive {
        let state = state.clone();
        let was_enabled = was_enabled.clone();
        let handle = handle.clone();
        let first = Cell::new(true);
        effect(move || {
            let now = read(&enabled, &checked);
            let before = state.replace(now);
            was_enabled.set(was_enabled.get() || now.0);
            if !first.replace(false) && before != now {
                handle(&mut |host| {
                    host.presentation().item_state_sent(id, now.0, now.1);
                    host.emit(Mutation::SetMenuItemState {
                        item: id,
                        enabled: now.0,
                        checked: now.1,
                    })
                });
            }
        });
    } else {
        state.set(read(&enabled, &checked));
        was_enabled.set(state.get().0);
    }
    let (enabled, checked) = state.get();
    let mut native = NativeMenuItem::new(id, title);
    // Resolved now, by the core that sends it: the keyboard platform's.
    native.shortcut = match (shortcut, role) {
        (Some(s), _) => Some(crate::runtime::platform_shortcut(s)),
        (None, Some(role)) => role.shortcut_for(crate::runtime::keyboard_platform()),
        (None, None) => None,
    };
    native.enabled = enabled;
    native.checked = checked;
    native.role = role;
    native.action = action;
    native.icon = icon;
    native.style = style.known();
    items.push((
        id,
        RegisteredItem {
            owner,
            handler: if action { on_select } else { None },
            was_enabled,
        },
    ));
    native
}
