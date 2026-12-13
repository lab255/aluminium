//! `command_reachability`: every declared command can be reached from a
//! surface the user sees (`DESIGN_SYSTEM.md` §5.1, contract 1; the polish
//! assertion WS-7 Phase D wires into the test kit).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use super::toolbar::PRIMARY_MENU_TITLE;
use super::use_shell;
use crate::headless::HeadlessUi;
use crate::protocol::{Key, Modifiers, NativeMenu, NativeMenuEntry, ToolbarItemKind, WindowId};
use crate::runtime::FocusHandle;

/// A widget made from a command: the command's id, the handle bound to
/// the widget, and whether the handle has been bound (an unbound handle
/// that was bound once belongs to a widget that is gone).
struct Surface {
    id: String,
    handle: FocusHandle,
    bound: Cell<bool>,
}

thread_local! {
    /// The widgets made from commands (command buttons, primary menu
    /// items), so reachability matches them by id, not by title.
    static SURFACES: RefCell<Vec<Surface>> = const { RefCell::new(Vec::new()) };
    /// Toolbar item title to command id, for the toolbar items the shell
    /// lowered from commands.
    static TOOLBAR_COMMANDS: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// Record that the widget `handle` binds to is a surface of command `id`.
pub(crate) fn register_surface(id: &str, handle: &FocusHandle) {
    SURFACES.with(|s| {
        let mut s = s.borrow_mut();
        prune(&mut s);
        s.push(Surface {
            id: id.to_string(),
            handle: handle.clone(),
            bound: Cell::new(false),
        });
    });
}

/// Record that the toolbar item titled `title` invokes command `id`.
pub(crate) fn register_toolbar_command(title: &str, id: &str) {
    TOOLBAR_COMMANDS.with(|t| t.borrow_mut().insert(title.to_string(), id.to_string()));
}

/// Drop the surfaces whose widget is gone.
fn prune(surfaces: &mut Vec<Surface>) {
    surfaces.retain(|s| {
        if s.handle.widget().is_some() {
            s.bound.set(true);
            true
        } else {
            !s.bound.get()
        }
    });
}

fn toolbar_command(title: &str) -> Option<String> {
    TOOLBAR_COMMANDS.with(|t| t.borrow().get(title).cloned())
}

/// The ids of the commands whose registered widgets are shown in `window`.
fn visible_surfaces(ui: &HeadlessUi, window: WindowId) -> Vec<String> {
    SURFACES.with(|s| {
        let mut s = s.borrow_mut();
        prune(&mut s);
        s.iter()
            .filter_map(|surface| {
                let widget = surface.handle.widget()?;
                let shown = ui.widgets.contains_key(&widget)
                    && !ui.is_hidden(widget)
                    && ui.window_of(widget) == window;
                shown.then(|| surface.id.clone())
            })
            .collect()
    })
}

/// The titles of the commands in `declared` (id, title) that no surface of
/// `window` reaches: not the menu bar, not the window's toolbar (native or
/// composed), not a visible button, and not the primary menu. Opens the
/// primary menu to look in it, then closes it again with Escape.
///
/// Empty means every command is reachable.
pub fn command_reachability(
    ui: &mut HeadlessUi,
    window: WindowId,
    declared: &[(String, String)],
) -> Vec<String> {
    // Command ids reached. The menu bar holds only the shell's command
    // items, so its titles map back to ids through `declared`.
    let mut reached: Vec<String> = Vec::new();
    let by_title = |title: &str| -> Vec<String> {
        declared
            .iter()
            .filter(|(_, t)| t == title)
            .map(|(id, _)| id.clone())
            .collect()
    };
    if let Some(menus) = &ui.menu_bar {
        let mut titles = Vec::new();
        for menu in menus {
            menu_titles(menu, &mut titles);
        }
        for title in titles {
            reached.extend(by_title(&title));
        }
    }
    let mut native_primary = None;
    if let Some(toolbar) = ui.windows.get(&window).and_then(|w| w.toolbar.as_ref()) {
        for item in &toolbar.items {
            if item.kind == ToolbarItemKind::Button {
                reached.extend(toolbar_command(&item.title));
                if item.title == PRIMARY_MENU_TITLE {
                    native_primary = Some(item.id);
                }
            }
        }
    }
    // The composed toolbar: buttons the fallback made from toolbar items.
    let composed: Vec<String> = ui
        .core()
        .widgets_with_polish_tag(crate::view::chrome::FALLBACK_TOOLBAR_ITEM)
        .into_iter()
        .filter(|id| !ui.is_hidden(*id) && ui.window_of(*id) == window)
        .filter_map(|id| ui.widgets.get(&id).map(|w| w.text.clone()))
        .collect();
    for title in &composed {
        reached.extend(toolbar_command(title));
    }
    reached.extend(visible_surfaces(ui, window));
    // The primary menu: a native toolbar item, or a composed button.
    let opened = match native_primary {
        Some(item) => ui.click_toolbar(window, item).is_ok(),
        None if composed.iter().any(|t| t == PRIMARY_MENU_TITLE) => {
            ui.click(PRIMARY_MENU_TITLE);
            true
        }
        None => false,
    };
    if opened {
        reached.extend(visible_surfaces(ui, window));
        ui.press_key(window, Key::Escape, Modifiers::NONE);
    }
    declared
        .iter()
        .filter(|(id, _)| !reached.contains(id))
        .map(|(_, title)| title.clone())
        .collect()
}

fn menu_titles(menu: &NativeMenu, out: &mut Vec<String>) {
    for entry in &menu.entries {
        match entry {
            NativeMenuEntry::Item(item) => out.push(item.title.clone()),
            NativeMenuEntry::Submenu(sub) => menu_titles(sub, out),
            _ => {}
        }
    }
}

/// The (id, title) of every command of the app whose window is being
/// built, for [`command_reachability`]; empty outside one.
pub fn declared_commands() -> Vec<(String, String)> {
    use_shell().map(|s| s.commands()).unwrap_or_default()
}
