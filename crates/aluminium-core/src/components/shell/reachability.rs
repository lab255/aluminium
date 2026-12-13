//! `command_reachability`: every declared command can be reached from a
//! surface the user sees (`DESIGN_SYSTEM.md` §5.1, contract 1; the polish
//! assertion WS-7 Phase D wires into the test kit).
//!
//! Surfaces are matched by command id, never by title: the shell records
//! the ids it put in the menu bar and in each window's toolbar and primary
//! menu as it builds them (a rebuild replaces the record, so nothing
//! accumulates), and a command button carries its id in its polish tag.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
#[cfg(test)]
use std::rc::Rc;

#[cfg(test)]
use super::app::ShellShared;
use super::toolbar::PRIMARY_MENU_TITLE;
use super::use_shell;
use crate::headless::HeadlessUi;
use crate::protocol::{ToolbarItemKind, WindowId};

/// Where the shell put each command, by id.
#[derive(Default)]
pub(crate) struct Reach {
    /// The ids in the menu bar as last built.
    menu: HashSet<String>,
    /// The menu bar being built: its ids so far.
    building: Option<HashSet<String>>,
    /// Per window: the ids its toolbar shows, and those its primary menu
    /// holds, as last lowered.
    toolbars: HashMap<WindowId, (Vec<String>, Vec<String>)>,
}

impl Reach {
    pub(crate) fn begin_menu(&mut self) {
        self.building = Some(HashSet::new());
    }

    /// A menu item for command `id` (recorded only while the menu bar is
    /// being built: a context menu is not a menu bar).
    pub(crate) fn menu_item(&mut self, id: &str) {
        if let Some(ids) = &mut self.building {
            ids.insert(id.to_string());
        }
    }

    pub(crate) fn end_menu(&mut self) {
        if let Some(ids) = self.building.take() {
            self.menu = ids;
        }
    }

    pub(crate) fn set_toolbar(&mut self, window: WindowId, shown: Vec<String>, menu: Vec<String>) {
        self.toolbars.insert(window, (shown, menu));
    }
}

thread_local! {
    /// The polish tag of each command button, by command id: one string
    /// per declared id, interned for the `&'static str` a tag is.
    static TAGS: RefCell<HashMap<String, &'static str>> = RefCell::new(HashMap::new());
}

/// How many command-button tags are interned, for the test that
/// rebuilding a button interns none.
#[cfg(test)]
pub(crate) fn interned_tags() -> usize {
    TAGS.with(|t| t.borrow().len())
}

/// The current shell, for tests that look at its state.
#[cfg(test)]
pub(crate) fn current_shell() -> Option<Rc<ShellShared>> {
    super::app::thread_shell()
}

/// The prefix of a command button's polish tag; the command id follows.
const COMMAND_BUTTON_PREFIX: &str = "command.button:"; // tags::COMMAND_BUTTON + ':'

/// The polish tag of a button made from command `id`:
/// `command.button:<id>`.
pub(crate) fn command_button_tag(id: &str) -> &'static str {
    TAGS.with(|t| {
        *t.borrow_mut()
            .entry(id.to_string())
            .or_insert_with(|| Box::leak(format!("{COMMAND_BUTTON_PREFIX}{id}").into_boxed_str()))
    })
}

/// The titles of the commands in `declared` (id, title) that no surface of
/// `window` reaches: not the menu bar, not the window's toolbar (native or
/// composed) or its primary menu, and not a visible command button.
///
/// Empty means every command is reachable.
pub fn command_reachability(
    ui: &mut HeadlessUi,
    window: WindowId,
    declared: &[(String, String)],
) -> Vec<String> {
    let shell = super::app::thread_shell();
    let mut reached: HashSet<String> = HashSet::new();
    if let Some(shell) = &shell {
        let reach = shell.reach.borrow();
        if ui.menu_bar.is_some() {
            reached.extend(reach.menu.iter().cloned());
        }
        // The toolbar is shown natively, or composed into the window.
        let native = ui.windows.get(&window).and_then(|w| w.toolbar.as_ref());
        let composed: Vec<String> = ui
            .core()
            .widgets_with_polish_tag(crate::view::chrome::FALLBACK_TOOLBAR_ITEM)
            .into_iter()
            .filter(|id| !ui.is_hidden(*id) && ui.window_of(*id) == window)
            // A button's title, or an icon item's accessible name.
            .filter_map(|id| {
                ui.widgets.get(&id).map(|w| match &w.a11y_label {
                    Some(label) if w.text.is_empty() => label.clone(),
                    _ => w.text.clone(),
                })
            })
            .collect();
        if let Some((shown, menu)) = reach.toolbars.get(&window) {
            if native.is_some() || !composed.is_empty() {
                reached.extend(shown.iter().cloned());
            }
            // The primary menu's button is the shell's own item.
            let primary = native.is_some_and(|t| {
                t.items
                    .iter()
                    .any(|i| i.kind == ToolbarItemKind::Button && i.title == PRIMARY_MENU_TITLE)
            }) || composed.iter().any(|t| t == PRIMARY_MENU_TITLE);
            if primary {
                reached.extend(menu.iter().cloned());
            }
        }
    }
    // Command buttons shown in the window.
    for id in ui.widgets.keys() {
        let Some(tag) = ui.core().polish_tag(*id) else {
            continue;
        };
        if let Some(command) = tag.strip_prefix(COMMAND_BUTTON_PREFIX) {
            if !ui.is_hidden(*id) && ui.window_of(*id) == window {
                reached.insert(command.to_string());
            }
        }
    }
    declared
        .iter()
        .filter(|(id, _)| !reached.contains(id))
        .map(|(_, title)| title.clone())
        .collect()
}

/// The (id, title) of every command of the app whose window is being
/// built, for [`command_reachability`]; empty outside one.
pub fn declared_commands() -> Vec<(String, String)> {
    use_shell().map(|s| s.commands()).unwrap_or_default()
}
