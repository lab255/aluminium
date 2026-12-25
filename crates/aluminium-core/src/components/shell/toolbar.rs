//! `Toolbar` and `ToolbarItem`: a window's commands by placement.
//!
//! A shell toolbar lowers to the window toolbar of WS-1 Phase D
//! ([`view::Toolbar`](crate::view::Toolbar)): a native toolbar where the
//! backend has [`Capabilities::toolbars`](crate::Capabilities::toolbars),
//! and otherwise one composed from ordinary widgets above the content.
//! Give it to [`Window::toolbar`](crate::Window::toolbar):
//!
//! ```no_run
//! use aluminium_core::prelude::*;
//! use aluminium_core::components::shell::{Toolbar, ToolbarItem};
//! use aluminium_core::ToolbarPlacement;
//! let window = Window::new("Contacts", || Text::new("…").into()).toolbar(|| {
//!     Toolbar::new()
//!         .item(ToolbarItem::command("contact.new").placement(ToolbarPlacement::Primary))
//!         .item(ToolbarItem::command("contact.delete"))
//!         .into()
//! });
//! # let _ = window;
//! ```

use super::app::{shell_context, ShellShared};
use super::command::{self, Command, CommandGroup, CommandRole};
use super::tags;
use crate::components::content::slot_tagged;
use crate::protocol::{ButtonStyle, Icon, ToolbarPlacement};
use crate::reactive::Signal;
use crate::theme::{MenuPlacement, Space};
use crate::view::{self, Button, Column, OverlayHandle, Popover};
use std::cell::RefCell;
use std::rc::Rc;

/// What a [`ToolbarItem`] is.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum ToolbarItemRole {
    /// The command with this id: its title, icon, help, enabled and checked
    /// state, and invoking it.
    Command(String),
    /// A search field.
    Search {
        placeholder: String,
        /// Bound both ways: written on every edit, and what the field
        /// shows when the app writes it.
        text: Option<Signal<String>>,
    },
    /// Space that pushes the items after it to the far edge.
    FlexibleSpace,
    /// A separator between groups.
    Separator,
    /// One of several options, as a segmented control shows them: a
    /// toggle per option, the selected one shown pressed.
    Choice {
        /// Names the choice for the bindings and tests.
        id: String,
        /// Each option's title (its label and accessible name) and icon.
        options: Vec<(String, Option<Icon>)>,
        /// The selected option's index, written when the user picks one.
        selected: Signal<usize>,
    },
}

/// The props of a [`ToolbarItem`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ToolbarItemProps {
    pub role: ToolbarItemRole,
    /// Where the platform places it; `None`: the default for its role
    /// (`Primary`, or `Search` for a search field).
    pub placement: Option<ToolbarPlacement>,
}

/// One item of a shell [`Toolbar`]: a command by id, a search field, a
/// flexible space or a separator.
#[derive(Clone)]
pub struct ToolbarItem {
    pub props: ToolbarItemProps,
    /// The `search` event: a search field's text on every edit.
    pub on_search: Option<Rc<dyn Fn(String)>>,
    /// Rust adapter: focuses a search field (see
    /// [`ToolbarItem::focus_handle`]).
    pub(crate) focus: Option<crate::runtime::FocusHandle>,
}

impl ToolbarItem {
    fn with_role(role: ToolbarItemRole) -> Self {
        Self {
            props: ToolbarItemProps {
                role,
                placement: None,
            },
            on_search: None,
            focus: None,
        }
    }

    /// The command `id` (declared in [`App::commands`](crate::App::commands)).
    pub fn command(id: impl Into<String>) -> Self {
        Self::with_role(ToolbarItemRole::Command(id.into()))
    }

    /// A search field showing `placeholder` while empty.
    pub fn search(placeholder: impl Into<String>) -> Self {
        Self::with_role(ToolbarItemRole::Search {
            placeholder: placeholder.into(),
            text: None,
        })
    }

    /// A choice among `options` (a view mode: Grid, List), like a
    /// segmented control: each option is a toolbar toggle, the one at
    /// `selected` pressed, and picking one writes its index. Composed from
    /// toolbar buttons, so it is native wherever the toolbar is; it goes
    /// in the centre (`Principal`) unless placed. Give the options icons
    /// with [`ToolbarItem::icons`].
    pub fn choice(
        id: impl Into<String>,
        options: impl IntoIterator<Item = impl Into<String>>,
        selected: Signal<usize>,
    ) -> Self {
        Self::with_role(ToolbarItemRole::Choice {
            id: id.into(),
            options: options.into_iter().map(|o| (o.into(), None)).collect(),
            selected,
        })
    }

    /// Icons for a choice's options, in order. Ignored on other items.
    pub fn icons(mut self, icons: impl IntoIterator<Item = Icon>) -> Self {
        if let ToolbarItemRole::Choice { options, .. } = &mut self.props.role {
            for (option, icon) in options.iter_mut().zip(icons) {
                option.1 = Some(icon);
            }
        }
        self
    }

    /// Space that pushes the items after it to the far edge.
    pub fn flexible_space() -> Self {
        Self::with_role(ToolbarItemRole::FlexibleSpace)
    }

    /// A separator between groups.
    pub fn separator() -> Self {
        Self::with_role(ToolbarItemRole::Separator)
    }

    /// Where the platform places the item.
    pub fn placement(mut self, placement: ToolbarPlacement) -> Self {
        self.props.placement = Some(placement);
        self
    }

    /// Bind a search field's text to `text`, both ways: every edit writes
    /// it, and writing it (clearing the search, say) changes the field.
    /// On a native toolbar the second way needs
    /// `Capabilities::toolbar_search_control`; without it the core warns
    /// once and the field only reports its text.
    pub fn bind(mut self, text: Signal<String>) -> Self {
        if let ToolbarItemRole::Search { text: t, .. } = &mut self.props.role {
            *t = Some(text);
        }
        self
    }

    /// Focus a search field through `handle`: call
    /// [`FocusHandle::focus`](crate::runtime::FocusHandle::focus) from a
    /// Find command to move to the toolbar's search. On a native toolbar
    /// it needs `Capabilities::toolbar_search_control`, as for
    /// [`ToolbarItem::bind`]. Ignored on other items.
    pub fn focus_handle(mut self, handle: &crate::runtime::FocusHandle) -> Self {
        if matches!(self.props.role, ToolbarItemRole::Search { .. }) {
            self.focus = Some(handle.clone());
        }
        self
    }

    /// Run `f` with a search field's text on every edit.
    pub fn on_search(mut self, f: impl Fn(String) + 'static) -> Self {
        self.on_search = Some(Rc::new(f));
        self
    }
}

/// A window's toolbar of commands by placement (`DESIGN_SYSTEM.md` §5.2):
/// `NSToolbar` on macOS, the header bar on GNOME, a command bar on Windows,
/// and a bar composed from widgets on a backend without toolbars.
///
/// Where the idiom has a primary menu (GNOME), or the backend has no menu
/// bar, the toolbar ends with a menu button that holds the commands no
/// other surface shows, so every command stays reachable.
#[derive(Clone, Default)]
pub struct Toolbar {
    /// The `items` slot, in order.
    pub items: Vec<ToolbarItem>,
}

impl Toolbar {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append an item.
    pub fn item(mut self, item: ToolbarItem) -> Self {
        self.items.push(item);
        self
    }
}

/// The toggle of a collapsed sidebar in `window`, while there is one. It
/// leads, as AppKit, libadwaita and the Windows command bar place it.
/// Tracked.
// TODO(WS-4D2): `toggleSidebar:` on AppKit once #55 maps a Navigation item
// with the sidebar icon to it.
pub(crate) fn sidebar_toggle_item(window: &super::app::WindowShell) -> Option<view::ToolbarItem> {
    let slot = window.sidebar_toggle;
    let toggle = slot.get()?;
    let (owner, show) = (toggle.owner, toggle.show.clone());
    Some(
        view::ToolbarItem::button(toggle.title)
            .icon(Icon::Sidebar)
            .placement(ToolbarPlacement::Navigation)
            // An open overflow menu keeps the item it showed: by now its
            // split may be gone, or its sidebar back in its pane.
            .on_action(move || {
                if slot.try_with(|t| t.as_ref().is_some_and(|t| t.owner == owner)) == Ok(true) {
                    show()
                }
            }),
    )
}

/// The title of the primary menu's button.
pub(crate) const PRIMARY_MENU_TITLE: &str = "Main Menu";

impl From<Toolbar> for view::Toolbar {
    /// The window toolbar. Convert inside the closure given to
    /// [`Window::toolbar`](crate::Window::toolbar), where the app's
    /// commands are known.
    fn from(toolbar: Toolbar) -> view::Toolbar {
        let context = shell_context();
        let shell = context.as_ref().and_then(|c| c.app.clone());
        let mut out = view::Toolbar::new();
        if let Some(context) = &context {
            let window = &context.window;
            if !window.shell_toolbar.get_untracked() {
                window.shell_toolbar.set(true);
            }
            if let Some(item) = sidebar_toggle_item(window) {
                out = out.item(item);
            }
        }
        let mut shown: Vec<String> = Vec::new();
        for item in toolbar.items {
            let placement = item.props.placement;
            let lowered: Vec<view::ToolbarItem> = match item.props.role {
                ToolbarItemRole::Choice {
                    options, selected, ..
                } => options
                    .into_iter()
                    .enumerate()
                    .map(|(i, (title, icon))| {
                        let mut button = view::ToolbarItem::button(title)
                            .placement(ToolbarPlacement::Principal)
                            .checked(move || selected.get() == i)
                            .on_action(move || {
                                if selected.get_untracked() != i {
                                    selected.set(i);
                                }
                            });
                        if let Some(icon) = icon {
                            button = button.icon(icon);
                        }
                        button
                    })
                    .collect(),
                ToolbarItemRole::Command(id) => {
                    let command = shell.as_ref().and_then(|s| s.command(&id));
                    match (command, &shell) {
                        (Some(command), Some(shell)) => {
                            shown.push(id);
                            vec![command_item(&command, shell)]
                        }
                        _ => {
                            command::warn_unknown(&id);
                            continue;
                        }
                    }
                }
                ToolbarItemRole::Search { placeholder, text } => {
                    let on_search = item.on_search.clone();
                    let mut search =
                        view::ToolbarItem::search(placeholder).on_change(move |s: String| {
                            if let Some(t) = text {
                                if t.get_untracked() != s {
                                    t.set(s.clone());
                                }
                            }
                            if let Some(f) = &on_search {
                                f(s);
                            }
                        });
                    if let Some(t) = text {
                        search = search.text(move || t.get());
                    }
                    if let Some(focus) = &item.focus {
                        search = search.focus_handle(focus);
                    }
                    vec![search]
                }
                ToolbarItemRole::FlexibleSpace => vec![view::ToolbarItem::flexible_space()],
                ToolbarItemRole::Separator => vec![view::ToolbarItem::separator()],
            };
            for lowered in lowered {
                out = out.item(match placement {
                    Some(p) => lowered.placement(p),
                    None => lowered,
                });
            }
        }
        if let Some(shell) = shell {
            let menu = primary_menu_commands(&shell, &shown);
            let in_menu: Vec<String> = menu.iter().map(|c| c.props.id.clone()).collect();
            if !menu.is_empty() {
                out = out.item(primary_menu_item(&shell, menu));
            }
            // This window's toolbar, as lowered now (a rebuild replaces it).
            if let Some(window) = crate::runtime::WindowHandle::current() {
                shell
                    .reach
                    .borrow_mut()
                    .set_toolbar(window.id(), shown, in_menu);
            }
        }
        out
    }
}

/// The toolbar item for `command`.
fn command_item(command: &Command, shell: &Rc<ShellShared>) -> view::ToolbarItem {
    let mut item = view::ToolbarItem::button(command.props.title.clone());
    if let Some(icon) = command.props.icon {
        item = item.icon(icon);
    }
    if let Some(help) = &command.props.help {
        item = item.tooltip(help.clone());
    }
    {
        let c = command.clone();
        item = item.enabled(move || c.is_enabled());
    }
    if crate::reactive::untrack(|| command.is_checked()).is_some() {
        let c = command.clone();
        item = item.checked(move || c.is_checked().unwrap_or(false));
    }
    let weak = Rc::downgrade(shell);
    let id = command.props.id.clone();
    item.on_action(move || {
        if let Some(command) = weak.upgrade().and_then(|s| s.command(&id)) {
            command::invoke(&command);
        }
    })
}

/// The commands the primary menu holds, given the commands the toolbar
/// shows: on GNOME, the App and Help groups (Preferences, About, the app's
/// own app-level commands); on a backend without a menu bar, every command
/// the toolbar does not show. Quit is left to its shortcut on GNOME, as
/// GNOME apps do.
pub(crate) fn primary_menu_commands(shell: &Rc<ShellShared>, shown: &[String]) -> Vec<Command> {
    let Some(set) = shell.commands() else {
        return Vec::new();
    };
    let idiom = super::app::platform_idiom();
    let menu_bar = crate::view::chrome::supports(|c| c.menu_bar, "menu_bar", "a menu bar");
    let gnome = idiom.menu_placement == MenuPlacement::PrimaryMenu;
    set.commands
        .groups
        .iter()
        .filter(|(g, _)| {
            !menu_bar || (gnome && matches!(g, CommandGroup::App | CommandGroup::Help))
        })
        // A primary menu lists a submenu's commands in its place.
        .flat_map(|(_, list)| super::command::leaves(list))
        .filter(|c| !shown.contains(&c.props.id))
        .filter(|c| !(gnome && menu_bar && c.props.role == CommandRole::Quit))
        .cloned()
        .collect()
}

/// The primary menu's button: shows `commands` in a popover, each a button
/// that invokes its command.
pub(crate) fn primary_menu_item(
    shell: &Rc<ShellShared>,
    commands: Vec<Command>,
) -> view::ToolbarItem {
    let weak = Rc::downgrade(shell);
    let open: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    view::ToolbarItem::button(PRIMARY_MENU_TITLE)
        .icon(Icon::Menu)
        .placement(ToolbarPlacement::Primary)
        .on_action(move || {
            if open.borrow().as_ref().is_some_and(|h| h.is_open()) {
                return;
            }
            let (weak, commands) = (weak.clone(), commands.clone());
            let close: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
            let close_inner = close.clone();
            let handle = Popover::new(move || {
                let mut column = Column::new().gap(Space::Xxs);
                for c in &commands {
                    let (weak, id, close) = (weak.clone(), c.props.id.clone(), close_inner.clone());
                    let enabled = c.clone();
                    column = column.child(slot_tagged(
                        Button::new(c.props.title.clone())
                            .button_style(ButtonStyle::Plain)
                            .enabled(move || enabled.is_enabled())
                            .on_click(move || {
                                let handle = close.borrow().clone();
                                if let Some(h) = handle {
                                    h.close();
                                }
                                if let Some(command) = weak.upgrade().and_then(|s| s.command(&id)) {
                                    command::invoke(&command);
                                }
                            }),
                        tags::PRIMARY_MENU_ITEM,
                    ));
                }
                column.into()
            })
            .show();
            *close.borrow_mut() = Some(handle.clone());
            *open.borrow_mut() = Some(handle);
        })
}
