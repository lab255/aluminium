//! Menus: the app's menu bar, context menus, role items and menu shortcuts
//! ("Menus" in `docs/BACKEND_CONTRACT.md`).
//!
//! * **Model.** A `NativeMenu` becomes a `GMenu`: separators split it into
//!   sections (so a separator left leading, trailing or doubled by an
//!   omitted macOS-only role disappears), submenus are submenu links, and
//!   each item is bound to a `GAction` named after its id. A checkable item
//!   has a boolean-state action, which GTK draws as a check mark, and a
//!   disabled item a disabled action, which GTK draws dimmed and never
//!   activates. Shortcuts are shown through the item's `accel` attribute;
//!   matching them is keyboard dispatch's job ([`shortcut`]), not GTK's.
//!
//! * **Menu bar.** GTK draws menus inside windows, so every window shows
//!   the same bar in a `GtkPopoverMenuBar` above its content, with its own
//!   action group (`alu.item-<id>`): an activation knows the window it came
//!   from, which is the key window the contract reports. A `SetMenuBar`
//!   rebuilds every window's bar; closing a window does not affect it.
//!   Without an app bar there is none (the GTK standard): Ctrl-Q and Ctrl-W
//!   quit and close through the same paths as the `Quit` and `CloseWindow`
//!   roles.
//!
//! * **An open menu is a snapshot.** While a menu of any window's bar is on
//!   screen, updates of the bar wait until it has closed ([`update_bar`]).
//!   A context menu is built for its opening and never changes.
//!
//! * **Context menus.** A `GtkPopoverMenu` on the widget's window content,
//!   pointing at the requested point, with an action group of its own
//!   (`ctx.item-<id>`). Each opening ends with exactly one report, after
//!   the popover closed: `MenuAction` for an app item, otherwise
//!   `ContextMenuClosed` (performing a role item first). An opening the
//!   core retired (`CloseContextMenu`, a replacement, a destroyed widget)
//!   closes silently.
//!
//! * **Roles.** Editing roles activate GTK's own actions on the focused
//!   widget (`clipboard.copy`, `text.undo`, ...), so they do exactly what
//!   the widget's built-in menu does. A cell grid and a web page have no
//!   such actions: a grid gets the keys that do the same in it, and a page
//!   WebKit's editing command. Window roles act on the key window
//!   (`CloseWindow` through `close-request`, so the core decides); `Quit`
//!   without a handler runs [termination](super::terminate); `About`
//!   without a handler shows GTK's about dialog.

use super::{dispatch, Shared};
use aluminium_core::backend::HeldMenuUpdates;
use aluminium_core::protocol::{
    Event, Key, MenuItemId, MenuRole, Modifiers, Mutation, NativeMenu, NativeMenuEntry,
    NativeMenuItem, Shortcut, StandardMenuBar, WidgetId, WindowId,
};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// The action-group prefix of a window's menu bar.
const BAR_GROUP: &str = "alu";
/// The action-group prefix of a context menu.
const CONTEXT_GROUP: &str = "ctx";

fn action_name(id: MenuItemId) -> String {
    format!("item-{}", id.0)
}

/// The menu state shared by every window.
#[derive(Default)]
pub(crate) struct Menus {
    /// The app's bar as last set, macOS-only roles already left out;
    /// `None` is the standard bar (none on GTK).
    bar: Option<Vec<NativeMenu>>,
    /// Every item of the bar, by id, with its current state.
    bar_items: HashMap<MenuItemId, NativeMenuItem>,
    /// The bar's updates that wait for its open menu to close.
    held: HeldMenuUpdates,
    /// The choices made in the bar whose reports are on their way.
    choices: usize,
    /// The context menu on screen (or about to be shown).
    context: Option<Rc<Context>>,
    /// A `ShowContextMenu` of the current batch, shown once it is applied.
    pending: Option<PendingContext>,
    /// `SetStandardMenuBar`: with `None`, Ctrl-Q and Ctrl-W are the app's.
    standard: StandardMenuBar,
}

/// `Mutation::SetStandardMenuBar`: GTK's standard bar is no bar, Ctrl-Q
/// and Ctrl-W, so `None` gives those two keys to the app.
pub(super) fn set_standard(shared: &Shared, bar: StandardMenuBar) {
    shared.menus.borrow_mut().standard = bar;
}

/// A `ShowContextMenu` waiting for the end of its batch.
struct PendingContext {
    widget: WidgetId,
    opening: u64,
    menu: NativeMenu,
    x: f32,
    y: f32,
}

/// One opening of a context menu.
pub(crate) struct Context {
    pub(crate) widget: WidgetId,
    pub(crate) opening: u64,
    window: WindowId,
    popover: gtk4::PopoverMenu,
    /// Its items, of every submenu, and the actions that choose them.
    items: Vec<NativeMenuItem>,
    actions: gio::SimpleActionGroup,
    /// The item chosen, set by its action before the popover reports
    /// `closed`.
    chosen: RefCell<Option<NativeMenuItem>>,
    /// Closed by the backend for the core (retired, replaced, its widget
    /// destroyed): report nothing.
    retired: Cell<bool>,
    /// Its one report has been made (or it was retired).
    ended: Cell<bool>,
}

/// One window's share of the menu bar: its bar widget and actions.
pub(crate) struct WindowMenu {
    /// The bar, when the app has one.
    pub(crate) bar: Option<gtk4::PopoverMenuBar>,
    pub(crate) actions: gio::SimpleActionGroup,
    /// The last widget focused outside the menus: GTK moves focus into
    /// the bar while the user tracks it, and the edit roles act on this.
    editor: Rc<glib::WeakRef<gtk4::Widget>>,
}

impl WindowMenu {
    pub(crate) fn new(shared: &Rc<Shared>, id: WindowId, window: &gtk4::ApplicationWindow) -> Self {
        let actions = gio::SimpleActionGroup::new();
        window.insert_action_group(BAR_GROUP, Some(&actions));
        let editor: Rc<glib::WeakRef<gtk4::Widget>> = Rc::default();
        let remembered = editor.clone();
        let weak = Rc::downgrade(shared);
        window.connect_focus_widget_notify(move |window| {
            match gtk4::prelude::RootExt::focus(window) {
                Some(focus) if in_menu(&focus) => {
                    // An item under the pointer takes the focus a moment after
                    // the pointer moved, even if its menu has closed by then.
                    let late = !focus.is_mapped();
                    if let Some(shared) = weak.upgrade().filter(|_| late) {
                        give_focus_back_soon(&shared, id);
                    }
                }
                focus => remembered.set(focus.as_ref()),
            }
        });
        WindowMenu {
            bar: None,
            actions,
            editor,
        }
    }
}

/// Whether `widget` is part of a menu bar, a popover, or a menu button
/// (libadwaita's primary menu takes the focus when clicked).
fn in_menu(widget: &gtk4::Widget) -> bool {
    widget
        .ancestor(gtk4::PopoverMenuBar::static_type())
        .is_some()
        || widget.ancestor(gtk4::Popover::static_type()).is_some()
        || widget.ancestor(gtk4::MenuButton::static_type()).is_some()
}

/// The menu without macOS-only roles. Separators left leading, trailing or
/// doubled disappear later, with the sections they would have divided.
fn without_macos_roles(menu: &NativeMenu) -> NativeMenu {
    let mut out = menu.clone();
    out.entries = menu
        .entries
        .iter()
        .filter_map(|entry| match entry {
            NativeMenuEntry::Item(item) if item.role.is_some_and(MenuRole::is_macos_only) => None,
            NativeMenuEntry::Submenu(sub) => {
                Some(NativeMenuEntry::Submenu(without_macos_roles(sub)))
            }
            other => Some(other.clone()),
        })
        .collect();
    out
}

/// A menu title for GTK: underscores are mnemonic markers there.
fn label(title: &str) -> String {
    title.replace('_', "__")
}

/// The GTK accelerator string that displays `shortcut`, if GTK can name its
/// key.
pub(crate) fn accelerator(shortcut: Shortcut) -> Option<String> {
    let key = match shortcut.key {
        Key::Character(c) => {
            use gtk4::glib::translate::FromGlib;
            // SAFETY: any `u32` is a keyval value (unknown ones have no
            // name, and `name` then returns `None`).
            let key = unsafe { gdk::Key::from_glib(gdk::unicode_to_keyval(u32::from(c))) };
            key.name()?.to_string()
        }
        Key::Enter => "Return".into(),
        Key::Tab => "Tab".into(),
        Key::Space => "space".into(),
        Key::Escape => "Escape".into(),
        Key::Backspace => "BackSpace".into(),
        Key::Delete => "Delete".into(),
        Key::ArrowLeft => "Left".into(),
        Key::ArrowRight => "Right".into(),
        Key::ArrowUp => "Up".into(),
        Key::ArrowDown => "Down".into(),
        Key::Home => "Home".into(),
        Key::End => "End".into(),
        Key::PageUp => "Page_Up".into(),
        Key::PageDown => "Page_Down".into(),
        Key::F(n) => format!("F{n}"),
        _ => return None,
    };
    let mods = shortcut.modifiers;
    let mut accel = String::new();
    for (flag, name) in [
        (Modifiers::CONTROL, "<Control>"),
        (Modifiers::SHIFT, "<Shift>"),
        (Modifiers::ALT, "<Alt>"),
        (Modifiers::META, "<Super>"),
    ] {
        if mods.contains(flag) {
            accel.push_str(name);
        }
    }
    accel.push_str(&key);
    Some(accel)
}

/// Whether GTK shows `accel` as the words of `title`.
fn says_the_same(accel: &str, title: &str) -> bool {
    gtk4::accelerator_parse(accel).is_some_and(|(key, modifiers)| {
        let shown = gtk4::accelerator_get_label(key, modifiers);
        shown.to_lowercase() == title.trim().to_lowercase()
    })
}

/// Build the `GMenu` for `menu`, collecting its items.
fn model(menu: &NativeMenu, group: &str, items: &mut Vec<NativeMenuItem>) -> gio::Menu {
    let out = gio::Menu::new();
    let mut section = gio::Menu::new();
    let flush = |section: &mut gio::Menu, out: &gio::Menu| {
        if section.n_items() > 0 {
            out.append_section(None, section);
            *section = gio::Menu::new();
        }
    };
    for entry in &menu.entries {
        match entry {
            NativeMenuEntry::Item(item) => {
                let gitem = gio::MenuItem::new(
                    Some(&label(&item.title)),
                    Some(&format!("{group}.{}", action_name(item.id))),
                );
                let accel = item.shortcut.and_then(accelerator);
                // "Delete" on the Delete key is not written twice in a
                // context menu. The key works all the same.
                let shown = accel
                    .filter(|accel| group != CONTEXT_GROUP || !says_the_same(accel, &item.title));
                if let Some(accel) = shown {
                    gitem.set_attribute_value("accel", Some(&accel.to_variant()));
                }
                section.append_item(&gitem);
                items.push(item.clone());
            }
            NativeMenuEntry::Submenu(sub) => {
                let submodel = model(sub, group, items);
                section.append_submenu(Some(&label(&sub.title)), &submodel);
            }
            NativeMenuEntry::Separator => flush(&mut section, &out),
            other => aluminium_core::unhandled!("gtk", "NativeMenuEntry", other),
        }
    }
    flush(&mut section, &out);
    out
}

/// A `GAction` for `item`, which runs `on_activate` with the item's id.
fn action(item: &NativeMenuItem, on_activate: impl Fn(MenuItemId) + 'static) -> gio::SimpleAction {
    let action = match item.checked {
        Some(checked) => {
            gio::SimpleAction::new_stateful(&action_name(item.id), None, &checked.to_variant())
        }
        None => gio::SimpleAction::new(&action_name(item.id), None),
    };
    action.set_enabled(item.enabled);
    let id = item.id;
    // The state changes only through `SetMenuItemState`: a choice reports
    // the action and the app decides.
    action.connect_activate(move |_, _| on_activate(id));
    action
}

fn apply_state(group: &gio::SimpleActionGroup, item: &NativeMenuItem) {
    let Some(action) = group
        .lookup_action(&action_name(item.id))
        .and_then(|a| a.downcast::<gio::SimpleAction>().ok())
    else {
        return;
    };
    action.set_enabled(item.enabled);
    if let Some(checked) = item.checked {
        if action.state().is_some() {
            action.set_state(&checked.to_variant());
        }
    }
}

/// `Mutation::SetMenuBar`, or `SetMenuItemState` for the bar's items: apply
/// it, or hold it while a menu of the bar is open in any window.
pub(super) fn update_bar(shared: &Rc<Shared>, update: Mutation) {
    {
        let menus = &mut *shared.menus.borrow_mut();
        let applied = |item| menus.bar_items.contains_key(&item);
        menus.held.hold(update, applied);
    }
    release_bar(shared);
}

/// Apply the bar updates that waited, unless a menu of the bar is open or a
/// choice from it is yet to be reported.
fn release_bar(shared: &Rc<Shared>) {
    {
        let menus = shared.menus.borrow();
        if menus.held.is_empty() || menus.choices > 0 {
            return;
        }
    }
    if bar_is_open(shared) {
        return;
    }
    let held = shared.menus.borrow_mut().held.take();
    for update in held {
        match update {
            Mutation::SetMenuBar { menus, .. } => set_bar(shared, menus),
            Mutation::SetMenuItemState {
                item,
                enabled,
                checked,
            } => set_bar_item_state(shared, item, enabled, checked),
            other => aluminium_core::unhandled!("gtk", "Mutation", &other),
        }
    }
}

/// A menu of the bar closed, or a choice from it was reported. Once neither
/// is left: apply what waited, and have the core drop the commands of a bar
/// replaced meanwhile.
fn bar_settled(shared: &Rc<Shared>) {
    release_bar(shared);
    if shared.menus.borrow().choices > 0 || bar_is_open(shared) {
        return;
    }
    let batch = shared.core.menu_bar_closed();
    if !batch.is_empty() {
        super::apply(shared, batch);
    }
}

/// [`bar_settled`], from the loop: not inside a popover's own signal, but
/// before the next click.
pub(super) fn bar_settled_soon(shared: &Rc<Shared>) {
    soon(shared, bar_settled);
}

/// [`give_focus_back`], from the loop, as [`bar_settled_soon`].
fn give_focus_back_soon(shared: &Rc<Shared>, window: WindowId) {
    soon(shared, move |shared| give_focus_back(shared, window));
}

fn soon(shared: &Rc<Shared>, run: impl Fn(&Rc<Shared>) + 'static) {
    let weak = Rc::downgrade(shared);
    glib::idle_add_local_full(glib::Priority::HIGH, move || {
        if let Some(shared) = weak.upgrade() {
            run(&shared);
        }
        glib::ControlFlow::Break
    });
}

/// The popovers of a window's bar, one per top-level menu, or the primary
/// menu's.
fn bar_popovers(entry: &super::WindowEntry) -> Vec<gtk4::Popover> {
    let mut found: Vec<gtk4::Popover> = entry
        .chrome
        .primary_menu()
        .and_then(|button| button.popover())
        .into_iter()
        .collect();
    let mut title = entry.menu.bar.as_ref().and_then(|bar| bar.first_child());
    while let Some(widget) = title {
        let mut child = widget.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            found.extend(c.downcast::<gtk4::Popover>());
        }
        title = widget.next_sibling();
    }
    found
}

/// Once a menu of `window` has closed, GTK leaves the focus in it or gives it
/// to another widget. It goes back to what had it before, so that one can type
/// on. What was chosen comes after this (see [`build_bar`]), and may move it.
fn give_focus_back(shared: &Shared, window: WindowId) {
    if bar_is_open(shared) {
        // On to the next menu of the bar.
        return;
    }
    let (gtk_window, editor, menus) = {
        let state = shared.state.borrow();
        let Some(entry) = state.windows.get(&window) else {
            return;
        };
        if gtk4::prelude::RootExt::focus(&entry.window).is_none() {
            return;
        }
        let menus: Option<gtk4::Widget> = match &entry.menu.bar {
            Some(bar) => bar.first_child(),
            None => entry.chrome.primary_menu().map(|button| button.upcast()),
        };
        (entry.window.clone(), entry.menu.editor.upgrade(), menus)
    };
    if let Some(editor) = editor {
        return super::behind::give_back(&editor);
    }
    // Nothing had it. GTK would still move the focus out of the closed menu in
    // the next frame, unless something on screen has taken it by then.
    if let Some(menus) = menus {
        menus.grab_focus();
    }
    gtk4::prelude::GtkWindowExt::set_focus(&gtk_window, None::<&gtk4::Widget>);
}

fn bar_is_open(shared: &Shared) -> bool {
    let state = shared.state.borrow();
    let mut popovers = state.windows.values().flat_map(bar_popovers);
    popovers.any(|popover| popover.is_visible())
}

/// Follow the menus of `window`'s bar, just built: the core hears when one
/// opens, and what waited is applied once it has closed.
pub(super) fn watch_bar(shared: &Rc<Shared>, window: WindowId) {
    let popovers = {
        let state = shared.state.borrow();
        state.windows.get(&window).map(bar_popovers)
    };
    for popover in popovers.into_iter().flatten() {
        let weak = Rc::downgrade(shared);
        popover.connect_map(move |popover| {
            let Some(shared) = weak.upgrade() else { return };
            if super::refuse::keep_closed(&shared, popover) {
                return;
            }
            let item = {
                let menus = shared.menus.borrow();
                let mut items = menus.bar.iter().flatten().flat_map(NativeMenu::items);
                items.next().map(|item| item.id)
            };
            if let Some(item) = item {
                super::status_item::defer_dispatch(&shared, Event::MenuBarShown { item });
            }
        });
        let weak = Rc::downgrade(shared);
        popover.connect_closed(move |_| {
            if let Some(shared) = weak.upgrade() {
                give_focus_back_soon(&shared, window);
                bar_settled_soon(&shared);
            }
        });
    }
}

/// Replace the bar in every window.
fn set_bar(shared: &Rc<Shared>, menus: Option<Vec<NativeMenu>>) {
    let menus = menus.map(|menus| menus.iter().map(without_macos_roles).collect::<Vec<_>>());
    {
        let mut state = shared.menus.borrow_mut();
        state.bar_items.clear();
        if let Some(menus) = &menus {
            for menu in menus {
                for item in menu.items() {
                    state.bar_items.insert(item.id, item.clone());
                }
            }
        }
        state.bar = menus;
    }
    let windows: Vec<WindowId> = shared.state.borrow().windows.keys().copied().collect();
    for window in windows {
        install_bar(shared, window);
    }
}

/// (Re)build `window`'s bar and actions from the current model.
pub(super) fn install_bar(shared: &Rc<Shared>, window: WindowId) {
    build_bar(shared, window);
    watch_bar(shared, window);
}

fn build_bar(shared: &Rc<Shared>, window: WindowId) {
    let bar = shared.menus.borrow().bar.clone();
    let mut state = shared.state.borrow_mut();
    let Some(entry) = state.windows.get_mut(&window) else {
        return;
    };
    let menu = &mut entry.menu;
    for name in menu.actions.list_actions() {
        menu.actions.remove_action(&name);
    }
    let Some(bar) = bar.filter(|bar| !bar.is_empty()) else {
        if let Some(widget) = menu.bar.take() {
            entry.layout.remove(&widget);
        }
        entry.chrome.set_app_menus(None);
        return;
    };
    let top = gio::Menu::new();
    let mut items = Vec::new();
    for sub in &bar {
        top.append_submenu(Some(&label(&sub.title)), &model(sub, BAR_GROUP, &mut items));
    }
    let weak = Rc::downgrade(shared);
    let current = shared.menus.borrow().bar_items.clone();
    for item in &items {
        // The item's state now, not as first built: `SetMenuItemState`
        // since then must reach a window opened later too.
        let item = current.get(&item.id).unwrap_or(item);
        let weak = weak.clone();
        menu.actions.add_action(&action(item, move |id| {
            let Some(shared) = weak.upgrade() else { return };
            let item = shared.menus.borrow().bar_items.get(&id).cloned();
            if let Some(item) = item {
                // After the menu has closed, from the loop.
                shared.menus.borrow_mut().choices += 1;
                glib::idle_add_local_once(move || {
                    choose_bar_item(&shared, &item, window);
                    shared.menus.borrow_mut().choices -= 1;
                    bar_settled(&shared);
                });
            }
        }));
    }
    if entry.chrome.uses_primary_menu() {
        // libadwaita: no menu bar; the menus are the primary menu's.
        entry.chrome.set_app_menus(Some(top.upcast()));
        return;
    }
    match &menu.bar {
        Some(widget) => widget.set_menu_model(Some(&top)),
        None => {
            let widget = gtk4::PopoverMenuBar::from_model(Some(&top));
            entry.layout.prepend(&widget);
            menu.bar = Some(widget);
        }
    }
}

/// The user chose `item` from `window`'s bar: report it or perform its
/// role. GTK activates only an item its menu shows enabled.
fn choose_bar_item(shared: &Rc<Shared>, item: &NativeMenuItem, window: WindowId) {
    // The key window: the one whose bar was used, if it is still open.
    let window = Some(window).filter(|w| shared.state.borrow().windows.contains_key(w));
    activate(shared, item, window);
}

/// Report an app item, or perform a role item natively.
pub(super) fn activate(shared: &Rc<Shared>, item: &NativeMenuItem, window: Option<WindowId>) {
    if shared.quit.get() {
        return;
    }
    if item.action {
        dispatch(
            shared,
            Event::MenuAction {
                item: item.id,
                window,
            },
        );
    } else if let Some(role) = item.role {
        perform_role(shared, role, window);
    }
}

/// `Mutation::SetMenuItemState` for a bar item.
fn set_bar_item_state(shared: &Shared, item: MenuItemId, enabled: bool, checked: Option<bool>) {
    let mut menus = shared.menus.borrow_mut();
    if let Some(found) = menus.bar_items.get_mut(&item) {
        found.enabled = enabled;
        found.checked = checked;
        for entry in shared.state.borrow().windows.values() {
            apply_state(&entry.menu.actions, found);
        }
    }
}

/// `Mutation::SetMenuItemState` for an item of a context menu shown earlier
/// in the batch: it is updated before it appears.
pub(super) fn set_pending_item_state(
    shared: &Shared,
    item: MenuItemId,
    enabled: bool,
    checked: Option<bool>,
) {
    let mut menus = shared.menus.borrow_mut();
    let pending = menus.pending.as_mut();
    if let Some(found) = pending.and_then(|p| find_item_mut(&mut p.menu, item)) {
        found.enabled = enabled;
        found.checked = checked;
    }
}

fn find_item_mut(menu: &mut NativeMenu, id: MenuItemId) -> Option<&mut NativeMenuItem> {
    for entry in &mut menu.entries {
        match entry {
            NativeMenuEntry::Item(item) if item.id == id => return Some(item),
            NativeMenuEntry::Submenu(sub) => {
                if let Some(found) = find_item_mut(sub, id) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

/// Keyboard dispatch's menu step (between key equivalents and button
/// roles): the first enabled bar item, depth first, whose shortcut matches
/// exactly is chosen as if clicked. Without an app bar, and unless the app
/// turned the standard bar off, the standard shortcuts: Ctrl-Q quits and
/// Ctrl-W closes `window`. `true` when the key was consumed.
pub(super) fn shortcut(
    shared: &Rc<Shared>,
    window: WindowId,
    key: Key,
    modifiers: Modifiers,
) -> bool {
    let shortcut = Shortcut::new(key, modifiers);
    let (has_bar, standard, item) = {
        let menus = shared.menus.borrow();
        // Menu order from the model, state from the latest updates.
        let item = menus
            .bar
            .iter()
            .flatten()
            .flat_map(NativeMenu::items)
            .filter_map(|item| menus.bar_items.get(&item.id))
            .find(|item| item.enabled && item.shortcut == Some(shortcut))
            .cloned();
        (menus.bar.is_some(), menus.standard, item)
    };
    if let Some(item) = item {
        // As if clicked.
        activate(shared, &item, Some(window));
        return true;
    }
    if has_bar || standard == StandardMenuBar::None {
        return false;
    }
    let role = if shortcut == Shortcut::primary('q') {
        MenuRole::Quit
    } else if shortcut == Shortcut::primary('w') {
        MenuRole::CloseWindow
    } else {
        return false;
    };
    perform_role(shared, role, Some(window));
    true
}

/// Perform a role item's standard behaviour.
fn perform_role(shared: &Rc<Shared>, role: MenuRole, window: Option<WindowId>) {
    if window.is_some_and(|window| super::refuse::window_blocked(shared, window)) {
        return;
    }
    let (gtk_window, rest) = window
        .and_then(|w| {
            shared.state.borrow().windows.get(&w).map(|entry| {
                (
                    entry.window.clone(),
                    (entry.menu.editor.upgrade(), entry.controls),
                )
            })
        })
        .unzip();
    let (editor, controls) = rest.unzip();
    // A control the app turned off is off by this route too: the role
    // item, and its shortcut, do nothing.
    let controls = controls.unwrap_or(aluminium_core::protocol::WindowControls::ALL);
    let editor = editor.flatten();
    let edit = |name: &str| {
        // The focus, unless it is in the menu the user just used: then
        // the widget focused before.
        let focus = gtk_window
            .as_ref()
            .and_then(gtk4::prelude::RootExt::focus)
            .filter(|f| !in_menu(f))
            .or_else(|| editor.clone());
        // What is behind a dialog is not edited by way of the menu either.
        let behind = |focus: &gtk4::Widget| {
            window.is_some_and(|window| super::keys::is_behind_modal(shared, window, focus))
        };
        let Some(focus) = focus.filter(|focus| !behind(focus)) else {
            return;
        };
        if let Some(view) = focus.downcast_ref() {
            super::cell_grid::edit(shared, view, role);
        } else if !edit_page(shared, &focus, role) {
            // Looks the action up on the focus widget and its ancestors:
            // `GtkText` and `GtkTextView` (and selectable labels, for copy
            // and select-all) install these.
            let _ = focus.activate_action(name, None);
        }
    };
    match role {
        MenuRole::Undo => edit("text.undo"),
        MenuRole::Redo => edit("text.redo"),
        MenuRole::Cut => edit("clipboard.cut"),
        MenuRole::Copy => edit("clipboard.copy"),
        MenuRole::Paste => edit("clipboard.paste"),
        MenuRole::Delete => edit("selection.delete"),
        MenuRole::SelectAll => edit("selection.select-all"),
        // Through `close-request`, so the core sees
        // `WindowCloseRequested` and decides.
        MenuRole::CloseWindow => {
            if let Some(w) = &gtk_window {
                w.close();
            }
        }
        MenuRole::Minimize => {
            if let Some(w) = gtk_window.as_ref().filter(|_| controls.minimizable) {
                w.minimize();
            }
        }
        MenuRole::Zoom => {
            if let Some(w) = gtk_window.as_ref().filter(|_| controls.zoomable) {
                if w.is_maximized() {
                    w.unmaximize();
                } else {
                    w.maximize();
                }
            }
        }
        MenuRole::Quit => super::terminate(shared),
        MenuRole::About => {
            let about = gtk4::AboutDialog::new();
            if let Some(name) = glib::application_name() {
                about.set_program_name(Some(&name));
            }
            about.set_transient_for(gtk_window.as_ref());
            about.set_modal(true);
            about.present();
        }
        // Settings has no standard behaviour (the core sends it disabled
        // without a handler); the macOS-only roles are never installed.
        _ => {}
    }
}

/// `role` in the page that `focus` is in, if it is in one.
#[cfg(feature = "webkit")]
fn edit_page(shared: &Shared, focus: &gtk4::Widget, role: MenuRole) -> bool {
    let edit = {
        let state = shared.state.borrow();
        let entry = super::focus::widget_for(&state, focus).and_then(|id| state.widgets.get(&id));
        let Some(super::native::Native::Web(web)) = entry.map(|entry| &entry.native) else {
            return false;
        };
        web.edit(role)
    };
    if let Some(edit) = edit {
        edit();
    }
    true
}

#[cfg(not(feature = "webkit"))]
fn edit_page(_: &Shared, _: &gtk4::Widget, _: MenuRole) -> bool {
    false
}

// ---------------------------------------------------------------------------
// Context menus

/// `Mutation::ShowContextMenu`: remember it; it is shown after the batch.
/// It replaces any menu on screen, whose opening the core already dropped.
pub(super) fn show_context(
    shared: &Shared,
    widget: WidgetId,
    menu: NativeMenu,
    x: f32,
    y: f32,
    opening: u64,
) {
    if !shared.state.borrow().widgets.contains_key(&widget) {
        // An unknown widget: ignored, per contract.
        return;
    }
    let old = {
        let mut menus = shared.menus.borrow_mut();
        menus.pending = Some(PendingContext {
            widget,
            opening,
            menu: without_macos_roles(&menu),
            x,
            y,
        });
        menus.context.take()
    };
    if let Some(old) = old {
        retire(&old);
    }
}

/// `Mutation::CloseContextMenu`: take the opening down without a report.
pub(super) fn close_context(shared: &Shared, widget: WidgetId, opening: u64) {
    let shown = {
        let mut menus = shared.menus.borrow_mut();
        if menus
            .pending
            .as_ref()
            .is_some_and(|p| p.widget == widget && p.opening == opening)
        {
            menus.pending = None;
        }
        match &menus.context {
            Some(c) if c.widget == widget && c.opening == opening => menus.context.take(),
            _ => None,
        }
    };
    if let Some(context) = shown {
        retire(&context);
    }
}

/// Widget `id` is being destroyed: its menu closes with no report.
pub(super) fn forget_widget(shared: &Shared, id: WidgetId) {
    let shown = {
        let mut menus = shared.menus.borrow_mut();
        if menus.pending.as_ref().is_some_and(|p| p.widget == id) {
            menus.pending = None;
        }
        match &menus.context {
            Some(c) if c.widget == id => menus.context.take(),
            _ => None,
        }
    };
    if let Some(context) = shown {
        retire(&context);
    }
}

/// Close a menu for the core: no report.
fn retire(context: &Context) {
    context.retired.set(true);
    context.ended.set(true);
    context.popover.popdown();
    // `closed` unparents it.
}

/// After a batch: close the menu on screen if its widget was hidden
/// (reporting `ContextMenuClosed`), then show the batch's pending menu, or
/// report it closed when its widget is hidden by now. Bar updates that
/// waited for a window that is gone are applied.
pub(super) fn after_batch(shared: &Rc<Shared>) {
    release_bar(shared);
    let hidden_shown = {
        let menus = shared.menus.borrow();
        menus
            .context
            .as_ref()
            .filter(|c| !c.ended.get() && super::widget_hidden(shared, c.widget))
            .cloned()
    };
    if let Some(context) = hidden_shown {
        shared.menus.borrow_mut().context = None;
        context.ended.set(true);
        context.retired.set(true);
        context.popover.popdown();
        dispatch(
            shared,
            Event::ContextMenuClosed {
                id: context.widget,
                opening: context.opening,
            },
        );
    }
    let pending = shared.menus.borrow_mut().pending.take();
    if let Some(pending) = pending {
        present_context(shared, pending);
    }
}

fn present_context(shared: &Rc<Shared>, pending: PendingContext) {
    let PendingContext {
        widget,
        opening,
        menu,
        x,
        y,
    } = pending;
    let located = {
        let state = shared.state.borrow();
        state.widgets.get(&widget).and_then(|entry| {
            let root = entry.native.root();
            let gtk_window = root.root()?.downcast::<gtk4::Window>().ok()?;
            let (window, canvas) = state
                .windows
                .iter()
                .find(|(_, w)| w.window.upcast_ref::<gtk4::Window>() == &gtk_window)
                .map(|(id, w)| (*id, w.root.clone()))?;
            Some((root, window, canvas))
        })
    };
    let Some((root, window, canvas)) = located.filter(|_| !super::widget_hidden(shared, widget))
    else {
        // Hidden (or detached) by the time the batch was applied: not
        // shown, and reported closed.
        if shared.state.borrow().widgets.contains_key(&widget) {
            dispatch(
                shared,
                Event::ContextMenuClosed {
                    id: widget,
                    opening,
                },
            );
        }
        return;
    };
    let mut items = Vec::new();
    let model = model(&menu, CONTEXT_GROUP, &mut items);
    let popover = gtk4::PopoverMenu::from_model(Some(&model));
    popover.set_has_arrow(false);
    popover.set_position(gtk4::PositionType::Bottom);
    popover.set_halign(gtk4::Align::Start);
    let actions = gio::SimpleActionGroup::new();
    popover.insert_action_group(CONTEXT_GROUP, Some(&actions));
    let context = Rc::new(Context {
        widget,
        opening,
        window,
        popover: popover.clone(),
        items: items.clone(),
        actions: actions.clone(),
        chosen: RefCell::new(None),
        retired: Cell::new(false),
        ended: Cell::new(false),
    });
    for item in &items {
        let weak = Rc::downgrade(&context);
        let chosen = item.clone();
        actions.add_action(&action(item, move |_| {
            if let Some(context) = weak.upgrade() {
                context.chosen.replace(Some(chosen.clone()));
            }
        }));
    }
    let point = root
        .compute_point(&canvas, &gtk4::graphene::Point::new(x, y))
        .unwrap_or_else(|| gtk4::graphene::Point::new(x, y));
    popover.set_pointing_to(Some(&gdk::Rectangle::new(
        point.x().round() as i32,
        point.y().round() as i32,
        1,
        1,
    )));
    // The keyboard is the popover's while it is up: the window's own
    // controller hears nothing.
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak_context = Rc::downgrade(&context);
    let weak_shared = Rc::downgrade(shared);
    keys.connect_key_pressed(move |keys, keyval, keycode, state| {
        let key = super::keys::translate(keys, keyval, keycode, state);
        if let Some(shared) = weak_shared.upgrade() {
            let moves = key.is_some_and(|(key, _)| moves_in_menu(key));
            super::cues::menu_key(&shared, window, Some(keyval), moves);
        }
        match (weak_context.upgrade(), key) {
            (Some(context), Some((key, modifiers))) if context.key(key, modifiers) => {
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        }
    });
    let weak_shared = Rc::downgrade(shared);
    keys.connect_key_released(move |_, _, _, _| {
        if let Some(shared) = weak_shared.upgrade() {
            super::cues::menu_key(&shared, window, None, false);
        }
    });
    popover.add_controller(keys);
    canvas.add_popover(&popover);
    let weak_shared = Rc::downgrade(shared);
    let weak_context = Rc::downgrade(&context);
    popover.connect_closed(move |popover| {
        let popover = popover.clone();
        if let Some(shared) = weak_shared.upgrade() {
            if weak_context.upgrade().is_some_and(|c| !c.retired.get()) {
                super::cues::menu_closed(&shared, window);
            }
            // Before the next frame, in which GTK moves it.
            give_focus_back_soon(&shared, window);
        }
        let weak_shared = weak_shared.clone();
        let weak_context = weak_context.clone();
        // The chosen item's action runs during the same click; finish once
        // both are in, from the loop.
        glib::idle_add_local_once(move || {
            popover.unparent();
            let (Some(shared), Some(context)) = (weak_shared.upgrade(), weak_context.upgrade())
            else {
                return;
            };
            finish(&shared, &context);
        });
    });
    shared.menus.borrow_mut().context = Some(context);
    popover.popup();
}

/// The popover of `context` closed: make its one report.
fn finish(shared: &Rc<Shared>, context: &Rc<Context>) {
    {
        let mut menus = shared.menus.borrow_mut();
        if menus
            .context
            .as_ref()
            .is_some_and(|c| Rc::ptr_eq(c, context))
        {
            menus.context = None;
        }
    }
    if context.ended.replace(true) || context.retired.get() {
        return;
    }
    let chosen = context.chosen.take();
    let window = Some(context.window).filter(|w| shared.state.borrow().windows.contains_key(w));
    // Chosen under an alert that came up over the menu: refused, so it only
    // closed.
    let refused = window.is_some_and(|window| super::refuse::window_blocked(shared, window));
    let chosen = chosen.filter(|_| !refused);
    match chosen {
        Some(item) if item.action => activate(shared, &item, window),
        other => {
            if let Some(role) = other.and_then(|item| item.role) {
                perform_role(shared, role, window);
            }
            // The widget may have gone meanwhile (destroyed by the role's
            // consequences): then the core retired the opening already.
            if shared.state.borrow().widgets.contains_key(&context.widget) {
                dispatch(
                    shared,
                    Event::ContextMenuClosed {
                        id: context.widget,
                        opening: context.opening,
                    },
                );
            }
        }
    }
}

/// The context menu on screen, for the test driver.
pub(crate) fn shown_context(shared: &Shared) -> Option<Rc<Context>> {
    shared
        .menus
        .borrow()
        .context
        .clone()
        .filter(|c| !c.ended.get())
}

/// Whether `key` walks a menu, rather than choosing from it or closing it.
fn moves_in_menu(key: Key) -> bool {
    matches!(
        key,
        Key::Tab
            | Key::ArrowLeft
            | Key::ArrowRight
            | Key::ArrowUp
            | Key::ArrowDown
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
    )
}

impl Context {
    /// A key pressed while the menu is open: whether it is an item's. The
    /// key of an item, in any submenu, chooses it, as on macOS; a disabled
    /// one's does nothing. The keys that walk a menu stay GTK's, unless
    /// Control is held.
    fn key(&self, key: Key, modifiers: Modifiers) -> bool {
        let walks = matches!(
            key,
            Key::Enter
                | Key::Space
                | Key::Escape
                | Key::Tab
                | Key::F(10)
                | Key::ArrowLeft
                | Key::ArrowRight
                | Key::ArrowUp
                | Key::ArrowDown
                | Key::Home
                | Key::End
                | Key::PageUp
                | Key::PageDown
        );
        if walks && !modifiers.contains(Modifiers::CONTROL) {
            return false;
        }
        let shortcut = Some(Shortcut::new(key, modifiers));
        let mut items = self.items.iter().filter(|i| i.shortcut == shortcut);
        let Some(first) = items.next() else {
            return false;
        };
        let enabled =
            |item: &&NativeMenuItem| self.actions.is_action_enabled(&action_name(item.id));
        if let Some(item) = std::iter::once(first).chain(items).find(enabled) {
            self.actions.activate_action(&action_name(item.id), None);
            self.popover.popdown();
        }
        true
    }

    pub(crate) fn popover(&self) -> &gtk4::PopoverMenu {
        &self.popover
    }
}

/// Before `window` is first shown: grow its default height by its menu
/// bar's, so the content area keeps the size the app asked for.
pub(super) fn fit_default_size(shared: &Shared, window: &gtk4::ApplicationWindow) {
    let bar = shared
        .state
        .borrow()
        .windows
        .values()
        .find(|entry| &entry.window == window)
        .map(|entry| (entry.menu.bar.clone(), entry.chrome.band_height()));
    let Some((bar, band)) = bar else {
        return;
    };
    // The header bar is part of the default size too (the title bar, or
    // libadwaita's top bar), but not of the content.
    let natural = bar.map_or(0, |bar| bar.measure(gtk4::Orientation::Vertical, -1).1);
    let (width, height) = window.default_size();
    if height > 0 && natural + band > 0 {
        window.set_default_size(width, height + natural + band);
    }
}
