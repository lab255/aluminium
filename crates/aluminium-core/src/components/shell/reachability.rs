//! `command_reachability`: every declared command can be reached from a
//! surface the user sees (`DESIGN_SYSTEM.md` §5.1, contract 1; the polish
//! assertion WS-7 Phase D wires into the test kit).

use super::toolbar::PRIMARY_MENU_TITLE;
use super::{tags, use_shell};
use crate::headless::HeadlessUi;
use crate::protocol::{
    Key, Modifiers, NativeMenu, NativeMenuEntry, ToolbarItemKind, WidgetKind, WindowId,
};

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
    let mut seen: Vec<String> = Vec::new();
    if let Some(menus) = &ui.menu_bar {
        for menu in menus {
            menu_titles(menu, &mut seen);
        }
    }
    let mut native_primary = None;
    if let Some(toolbar) = ui.windows.get(&window).and_then(|w| w.toolbar.as_ref()) {
        for item in &toolbar.items {
            if item.kind == ToolbarItemKind::Button {
                seen.push(item.title.clone());
                if item.title == PRIMARY_MENU_TITLE {
                    native_primary = Some(item.id);
                }
            }
        }
    }
    seen.extend(visible_buttons(ui, window));
    // The primary menu: a native toolbar item, or a composed button.
    let opened = match native_primary {
        Some(item) => ui.click_toolbar(window, item).is_ok(),
        None if ui.find_by_text(PRIMARY_MENU_TITLE).is_some() => {
            ui.click(PRIMARY_MENU_TITLE);
            true
        }
        None => false,
    };
    if opened {
        let items: Vec<String> = ui
            .widgets
            .iter()
            .filter(|(id, _)| {
                ui.core().polish_tag(**id) == Some(tags::PRIMARY_MENU_ITEM) && !ui.is_hidden(**id)
            })
            .map(|(_, w)| w.text.clone())
            .collect();
        seen.extend(items);
        ui.press_key(window, Key::Escape, Modifiers::NONE);
    }
    declared
        .iter()
        .filter(|(_, title)| !seen.contains(title))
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

fn visible_buttons(ui: &HeadlessUi, window: WindowId) -> Vec<String> {
    ui.widgets
        .iter()
        .filter(|(id, w)| {
            w.kind == WidgetKind::Button && !ui.is_hidden(**id) && ui.window_of(**id) == window
        })
        .map(|(_, w)| w.text.clone())
        .collect()
}

/// The (id, title) of every command of the app whose window is being
/// built, for [`command_reachability`]; empty outside one.
pub fn declared_commands() -> Vec<(String, String)> {
    use_shell().map(|s| s.commands()).unwrap_or_default()
}
