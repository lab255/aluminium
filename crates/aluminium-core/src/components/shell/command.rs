//! `Command`, `Commands` and `CommandGroup`: what an app can do, declared
//! once (`DESIGN_SYSTEM.md` §5.1, contract 1). The menu bar, toolbar
//! items, context menus and command buttons all derive from the commands;
//! the idiom decides where each surfaces.

use super::app::{use_shell, ShellShared};
use super::dialog::{Alert, AlertProps};
use crate::components::content::Bound;
use crate::protocol::{Icon, Key, MenuItemStyle, MenuRole, Modifiers, Shortcut, SubmenuRole};
use crate::theme::{Idiom, MenuPlacement, Platform};
use crate::view::{Button, ElementBuilder, Menu, MenuBar, MenuItem};
use std::collections::HashMap;
use std::rc::Rc;

/// What kind of command a [`Command`] is. The role decides where the
/// platform puts a command it has a standard place for, and how it is
/// drawn.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum CommandRole {
    /// An ordinary command.
    #[default]
    Normal,
    /// The command destroys data: drawn in the platform's destructive
    /// style where it has one, and never a dialog's default action.
    Destructive,
    /// Shows the app's About window: in the app menu on macOS, Help on
    /// Windows, the primary menu on GNOME.
    About,
    /// Opens the app's settings. Set by [`App::settings`](crate::App::settings);
    /// declare it yourself only to open settings of your own.
    Settings,
    /// Quits the app (Quit on macOS and GNOME, Exit on Windows).
    Quit,
}

/// Where a [`Command`] is grouped. The standard groups are the platform's
/// menus (App, File, Edit, View, Window, Help); each idiom places them
/// where its users expect (`DESIGN_SYSTEM.md` §5.2).
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum CommandGroup {
    /// About, settings and quitting: the app menu on macOS, File and Help on
    /// Windows, the primary menu on GNOME.
    App,
    File,
    Edit,
    View,
    Window,
    Help,
    /// A menu of the app's own, titled with the string, after View.
    Custom(String),
}

impl CommandGroup {
    /// The group's menu title.
    pub fn title(&self) -> &str {
        match self {
            CommandGroup::App => "",
            CommandGroup::File => "File",
            CommandGroup::Edit => "Edit",
            CommandGroup::View => "View",
            CommandGroup::Window => "Window",
            CommandGroup::Help => "Help",
            CommandGroup::Custom(title) => title,
        }
    }
}

/// The props of a [`Command`]: plain data.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct CommandProps {
    /// A stable identifier, unique in the app: `"contact.new"`. Toolbar
    /// items, buttons and context menus refer to the command by it.
    pub id: String,
    /// The title in menus, the toolbar item's label, the button's title.
    pub title: String,
    pub icon: Option<Icon>,
    /// The keyboard shortcut, shown in menus and matched by keyboard
    /// dispatch. Use `Modifiers::PRIMARY` (⌘ on macOS, Ctrl elsewhere).
    pub shortcut: Option<Shortcut>,
    pub role: CommandRole,
    /// Whether the command can be invoked now. Everything that shows the
    /// command shows it disabled while this is false, and invoking it does
    /// nothing.
    pub enabled: Bound<bool>,
    /// `Some` for a command that toggles state: shown checked (a check mark
    /// in menus, a pressed toolbar item) while true.
    pub checked: Option<Bound<bool>>,
    /// A longer description: the tooltip of its toolbar item and button.
    pub help: Option<String>,
    /// Ask before invoking: the command runs only if the user chooses the
    /// alert's default or destructive action.
    pub confirm: Option<AlertProps>,
}

impl CommandProps {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            icon: None,
            shortcut: None,
            role: CommandRole::Normal,
            enabled: Bound::Value(true),
            checked: None,
            help: None,
            confirm: None,
        }
    }
}

/// Something the app can do: an identifier, a title, an icon, a shortcut,
/// a role, reactive enabled and checked state, and what invoking it does.
///
/// Declare commands once in [`Commands`], given to
/// [`App::commands`](crate::App::commands). The idiom surfaces each one
/// (the menu bar, the primary menu), and toolbar items
/// ([`ToolbarItem::command`](super::ToolbarItem::command)), buttons
/// ([`CommandButton`]) and context menus ([`CommandMenu`]) refer to it by
/// id, so its title, icon, shortcut and state are the same everywhere.
///
/// ```
/// use aluminium_core::prelude::*;
/// use aluminium_core::components::shell::{Command, CommandRole};
/// use aluminium_core::Icon;
/// let selected = signal(None::<u32>);
/// let delete = Command::new("contact.delete", "Delete Contact")
///     .icon(Icon::Delete)
///     .role(CommandRole::Destructive)
///     .enabled_with(move || selected.get().is_some())
///     .on_invoke(move || selected.set(None));
/// # let _ = delete;
/// ```
#[derive(Clone)]
pub struct Command {
    /// The command's props.
    pub props: CommandProps,
    /// The `invoke` event.
    pub on_invoke: Option<Rc<dyn Fn()>>,
    /// Rust adapter: `enabled` derived from app state.
    pub(crate) enabled_with: Option<Rc<dyn Fn() -> bool>>,
    /// Rust adapter: `checked` derived from app state.
    pub(crate) checked_with: Option<Rc<dyn Fn() -> Option<bool>>>,
    /// The confirmation's "Don't ask again" state, if it has one.
    pub(crate) confirm_suppressed: Option<crate::reactive::Signal<bool>>,
    /// Rust adapter: the confirmation built as the command is invoked.
    pub(crate) confirm_with: Option<Rc<dyn Fn() -> Option<Alert>>>,
    /// `Some` for a submenu entry of [`Commands::submenu`]: not a command
    /// itself (nothing invokes it), the commands it holds.
    pub(crate) submenu: Option<Rc<Vec<Command>>>,
}

impl Command {
    /// A command `id` titled `title`.
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            props: CommandProps::new(id, title),
            on_invoke: None,
            enabled_with: None,
            checked_with: None,
            confirm_suppressed: None,
            confirm_with: None,
            submenu: None,
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.props.icon = Some(icon);
        self
    }

    pub fn shortcut(mut self, shortcut: Shortcut) -> Self {
        self.props.shortcut = Some(shortcut);
        self
    }

    pub fn role(mut self, role: CommandRole) -> Self {
        self.props.role = role;
        self
    }

    /// Whether the command can be invoked: a `bool` or a `Signal<bool>`.
    pub fn enabled(mut self, enabled: impl Into<Bound<bool>>) -> Self {
        self.props.enabled = enabled.into();
        self.enabled_with = None;
        self
    }

    /// Whether the command can be invoked, derived from app state (the
    /// Rust adapter for [`CommandProps::enabled`]).
    pub fn enabled_with(mut self, enabled: impl Fn() -> bool + 'static) -> Self {
        self.enabled_with = Some(Rc::new(enabled));
        self
    }

    /// Make the command a toggle, checked while `checked` is true.
    pub fn checked(mut self, checked: impl Into<Bound<bool>>) -> Self {
        self.props.checked = Some(checked.into());
        self.checked_with = None;
        self
    }

    /// [`Command::checked`] derived from app state.
    pub fn checked_with(mut self, checked: impl Fn() -> bool + 'static) -> Self {
        self.props.checked = Some(Bound::Value(false));
        self.checked_with = Some(Rc::new(move || Some(checked())));
        self
    }

    /// [`Command::checked_with`] for a command that may or may not be a
    /// toggle just now: `None` shows no check at all (an ops client's
    /// `SetCommandState`).
    pub(crate) fn checked_state_with(
        mut self,
        checked: impl Fn() -> Option<bool> + 'static,
    ) -> Self {
        self.checked_with = Some(Rc::new(checked));
        self
    }

    /// A longer description, shown as a tooltip.
    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.props.help = Some(help.into());
        self
    }

    /// Ask with `alert` before invoking: the command runs only if the user
    /// chooses the alert's default or destructive action.
    ///
    /// With [`Alert::suppression`], the command runs without asking while
    /// its signal is true. Checking the box takes effect only when the user
    /// confirms: a cancelled alert asks again next time.
    pub fn confirm(mut self, alert: Alert) -> Self {
        self.props.confirm = Some(alert.props);
        self.confirm_suppressed = alert.suppressed;
        self.confirm_with = None;
        self
    }

    /// [`Command::confirm`] with the alert built each time the command is
    /// invoked, so it can name what it acts on ("Delete “Groceries”?").
    /// `None` runs the command without asking. It replaces a
    /// [`Command::confirm`] alert, and is called untracked.
    pub fn confirm_with(mut self, alert: impl Fn() -> Option<Alert> + 'static) -> Self {
        self.props.confirm = None;
        self.confirm_suppressed = None;
        self.confirm_with = Some(Rc::new(alert));
        self
    }

    /// Run `f` when the command is invoked (from a menu, a toolbar, a
    /// button, a shortcut or [`invoke_command`]) while it is enabled.
    pub fn on_invoke(mut self, f: impl Fn() + 'static) -> Self {
        self.on_invoke = Some(Rc::new(f));
        self
    }

    /// Whether the command is enabled now. Tracked.
    pub(crate) fn is_enabled(&self) -> bool {
        match &self.enabled_with {
            Some(f) => f(),
            None => self.props.enabled.get(),
        }
    }

    /// Whether the command is checked now (`None`: not a toggle). Tracked.
    pub(crate) fn is_checked(&self) -> Option<bool> {
        match (&self.checked_with, &self.props.checked) {
            (Some(f), _) => f(),
            (None, Some(b)) => Some(b.get()),
            (None, None) => None,
        }
    }
}

/// The standard commands the platform performs itself, in
/// [`Commands::standard`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub struct StandardCommands {
    /// Undo, Redo, Cut, Copy, Paste, Delete and Select All in Edit.
    pub edit: bool,
    /// Close Window in File; Minimize, Zoom and Bring All to Front in
    /// Window (macOS).
    pub window: bool,
    /// Quit (Exit on Windows).
    pub quit: bool,
}

impl StandardCommands {
    /// Every standard command.
    pub const ALL: StandardCommands = StandardCommands {
        edit: true,
        window: true,
        quit: true,
    };
}

/// An app's commands, in groups. Given to
/// [`App::commands`](crate::App::commands).
///
/// ```
/// use aluminium_core::components::shell::{Command, CommandGroup, Commands};
/// use aluminium_core::{Icon, Shortcut};
/// let commands = Commands::standard().group(
///     CommandGroup::File,
///     [Command::new("contact.new", "New Contact")
///         .icon(Icon::Add)
///         .shortcut(Shortcut::primary('n'))],
/// );
/// # let _ = commands;
/// ```
#[derive(Clone, Default)]
pub struct Commands {
    /// The groups, in declaration order; a group declared twice keeps its
    /// first position and gains the later commands.
    pub groups: Vec<(CommandGroup, Vec<Command>)>,
    /// The platform's standard commands to add.
    pub standard: StandardCommands,
}

impl Commands {
    /// No commands, not even the standard ones.
    pub fn new() -> Self {
        Self::default()
    }

    /// The platform's standard commands: editing, window management and
    /// quitting, each performed by the platform.
    pub fn standard() -> Self {
        Self {
            groups: Vec::new(),
            standard: StandardCommands::ALL,
        }
    }

    /// Add `commands` to `group`.
    pub fn group(
        mut self,
        group: CommandGroup,
        commands: impl IntoIterator<Item = Command>,
    ) -> Self {
        let commands: Vec<Command> = commands.into_iter().collect();
        match self.groups.iter_mut().find(|(g, _)| *g == group) {
            Some((_, existing)) => existing.extend(commands),
            None => self.groups.push((group, commands)),
        }
        self
    }

    /// Add one command to `group`.
    pub fn command(self, group: CommandGroup, command: Command) -> Self {
        self.group(group, [command])
    }

    /// Add a submenu titled `title` holding `commands` to `group`, after
    /// the group's commands so far ("Move to Folder" in a notes app's
    /// File menu). Its commands are declared like the others: toolbar
    /// items, buttons and context menus refer to them by id and their
    /// shortcuts work. Where a menu has no submenus of its own (GNOME's
    /// primary menu, a toolbar's overflow) they are listed in its place.
    ///
    /// ```
    /// use aluminium_core::components::shell::{Command, CommandGroup, Commands};
    /// let commands = Commands::standard().submenu(
    ///     CommandGroup::File,
    ///     "Move to Folder",
    ///     [Command::new("note.move.inbox", "Inbox"), Command::new("note.move.archive", "Archive")],
    /// );
    /// # let _ = commands;
    /// ```
    pub fn submenu(
        self,
        group: CommandGroup,
        title: impl Into<String>,
        commands: impl IntoIterator<Item = Command>,
    ) -> Self {
        let title = title.into();
        let mut entry = Command::new(format!("submenu:{}/{title}", group.title()), title);
        entry.submenu = Some(Rc::new(commands.into_iter().collect()));
        self.group(group, [entry])
    }

    /// Every declared command, in order, those in submenus included.
    pub fn iter(&self) -> impl Iterator<Item = &Command> {
        let mut out = Vec::new();
        for (_, list) in &self.groups {
            leaves_into(list, &mut out);
        }
        out.into_iter()
    }
}

/// The commands of `list` and, recursively, of its submenus, in order.
pub(crate) fn leaves(list: &[Command]) -> Vec<&Command> {
    let mut out = Vec::new();
    leaves_into(list, &mut out);
    out
}

fn leaves_into<'a>(list: &'a [Command], out: &mut Vec<&'a Command>) {
    for c in list {
        match &c.submenu {
            Some(children) => leaves_into(children, out),
            None => out.push(c),
        }
    }
}

// ---------------------------------------------------------------------------
// The live set

/// The commands of a running app, by id.
pub(crate) struct CommandSet {
    pub(crate) commands: Commands,
    /// Every command (submenus' included), by id.
    by_id: HashMap<String, Command>,
}

impl CommandSet {
    pub(crate) fn new(commands: Commands) -> Self {
        let mut by_id = HashMap::new();
        for c in commands.iter() {
            let previous = by_id.insert(c.props.id.clone(), c.clone());
            debug_assert!(
                previous.is_none(),
                "command id {:?} is declared twice",
                c.props.id
            );
        }
        Self { commands, by_id }
    }

    pub(crate) fn get(&self, id: &str) -> Option<&Command> {
        self.by_id.get(id)
    }

    /// The first command with `role`.
    pub(crate) fn with_role(&self, role: CommandRole) -> Option<&Command> {
        self.commands.iter().find(|c| c.props.role == role)
    }
}

/// Invoke `command` if it is enabled: ask first when it has a
/// confirmation, then run its handler. Returns whether it was enabled.
pub(crate) fn invoke(command: &Command) -> bool {
    let enabled = crate::reactive::untrack(|| command.is_enabled());
    if enabled {
        invoke_chosen(command);
    }
    enabled
}

/// Invoke `command`, which the user chose from a menu that showed it
/// enabled: it runs even if it was disabled since the menu opened.
fn invoke_chosen(command: &Command) {
    let Some(run) = command.on_invoke.clone() else {
        return;
    };
    // The confirmation: built now, or declared.
    let confirm: Option<(AlertProps, Option<crate::reactive::Signal<bool>>)> =
        match &command.confirm_with {
            Some(build) => crate::reactive::untrack(|| build()).map(|a| (a.props, a.suppressed)),
            None => command
                .props
                .confirm
                .clone()
                .map(|props| (props, command.confirm_suppressed)),
        };
    match confirm {
        None => crate::reactive::batch(|| run()),
        Some((_, Some(suppressed))) if suppressed.get_untracked() => {
            // "Don't ask again" was confirmed.
            crate::reactive::batch(|| run());
        }
        Some((props, suppressed)) => {
            let alert = Alert {
                props,
                on_choose: None,
                suppressed,
            };
            let recheck = command.clone();
            alert.show_then(move |role| {
                if role.is_some_and(|r| r.confirms()) {
                    // The command may have been disabled while the user
                    // was answering.
                    if crate::reactive::untrack(|| recheck.is_enabled()) {
                        crate::reactive::batch(|| run());
                    }
                } else if let Some(s) = suppressed {
                    // Only a confirmed choice stops the asking.
                    s.set(false);
                }
            });
        }
    }
}

/// Invoke the command `id` of the app being built or handling an event, as
/// if the user chose it: nothing happens while it is disabled. Returns
/// whether such a command exists and was enabled.
pub fn invoke_command(id: &str) -> bool {
    let Some(shell) = use_shell() else {
        return false;
    };
    let Some(command) = shell.command(id) else {
        warn_unknown(id);
        return false;
    };
    invoke(&command)
}

/// Warn once, in debug builds, about a reference to a command no one
/// declared.
pub(crate) fn warn_unknown(id: &str) {
    if cfg!(debug_assertions) {
        eprintln!("aluminium: no command {id:?} is declared in `App::commands`");
    }
}

// ---------------------------------------------------------------------------
// Menus

/// The menu bar for `commands` under `idiom`, for an app called `name`.
/// Every declared command is in it, so every command is reachable and its
/// shortcut works wherever the platform has a menu bar.
pub(crate) fn menu_bar(shell: &Rc<ShellShared>, idiom: &Idiom) -> MenuBar {
    // The ids the items below carry are the menu bar's, as built now.
    shell.reach.borrow_mut().begin_menu();
    let bar = build_menu_bar(shell, idiom);
    shell.reach.borrow_mut().end_menu();
    bar
}

fn build_menu_bar(shell: &Rc<ShellShared>, idiom: &Idiom) -> MenuBar {
    let set = shell.commands();
    let name = shell.name();
    let commands = set.as_ref().map(|s| &s.commands);
    let standard = commands.map_or(StandardCommands::ALL, |c| c.standard);
    let group = |g: &CommandGroup| -> Vec<Command> {
        commands
            .into_iter()
            .flat_map(|c| c.groups.iter())
            .filter(|(group, _)| group == g)
            .flat_map(|(_, list)| list.iter().cloned())
            .collect()
    };
    let mac = idiom.menu_placement == MenuPlacement::GlobalMenuBar;
    let app_items = app_menu_items(shell, idiom, &group(&CommandGroup::App));
    let mut bar = MenuBar::new();

    if mac {
        // AppKit assembles its app menu from the About, Settings and Quit
        // role items wherever they are; the app's own App-group commands
        // go in the same first menu.
        let mut menu = Menu::new(name.clone());
        for entry in app_items.into_iter().flatten() {
            menu = entry.add_to(menu);
        }
        bar = bar.menu(menu);
    }

    // File.
    let mut file = items_menu("File", &group(&CommandGroup::File), shell);
    if standard.window {
        file = file.separator().item(MenuItem::role(MenuRole::CloseWindow));
    }
    if !mac {
        for section in app_items_for(idiom, AppSlot::File, shell) {
            file = file.separator();
            for entry in section {
                file = entry.add_to(file);
            }
        }
    }
    bar = bar.menu(file);

    // Edit.
    let mut edit = Menu::new("Edit");
    if standard.edit {
        edit = edit
            .item(MenuItem::role(MenuRole::Undo))
            .item(MenuItem::role(MenuRole::Redo))
            .separator()
            .item(MenuItem::role(MenuRole::Cut))
            .item(MenuItem::role(MenuRole::Copy))
            .item(MenuItem::role(MenuRole::Paste))
            .item(MenuItem::role(MenuRole::Delete))
            .item(MenuItem::role(MenuRole::SelectAll));
    }
    let custom_edit = group(&CommandGroup::Edit);
    if !custom_edit.is_empty() {
        if standard.edit {
            edit = edit.separator();
        }
        edit = append(edit, &custom_edit, shell);
    }
    if standard.edit || !custom_edit.is_empty() {
        bar = bar.menu(edit);
    }

    // View and the app's own menus.
    let view = group(&CommandGroup::View);
    if !view.is_empty() {
        bar = bar.menu(items_menu("View", &view, shell));
    }
    if let Some(c) = commands {
        for (g, list) in &c.groups {
            if let CommandGroup::Custom(title) = g {
                bar = bar.menu(items_menu(title, list, shell));
            }
        }
    }

    // Window.
    let window = group(&CommandGroup::Window);
    let mut window_menu = Menu::new("Window").role(SubmenuRole::Window);
    if standard.window && mac {
        window_menu = window_menu
            .item(MenuItem::role(MenuRole::Minimize))
            .item(MenuItem::role(MenuRole::Zoom));
    }
    if !window.is_empty() {
        if standard.window && mac {
            window_menu = window_menu.separator();
        }
        window_menu = append(window_menu, &window, shell);
    }
    if standard.window && mac {
        window_menu = window_menu
            .separator()
            .item(MenuItem::role(MenuRole::BringAllToFront));
    }
    if (standard.window && mac) || !window.is_empty() {
        bar = bar.menu(window_menu);
    }

    // Help.
    let mut help = items_menu("Help", &group(&CommandGroup::Help), shell).role(SubmenuRole::Help);
    if !mac {
        for section in app_items_for(idiom, AppSlot::Help, shell) {
            help = help.separator();
            for entry in section {
                help = entry.add_to(help);
            }
        }
    }
    bar.menu(help)
}

/// Where the App group's items go in a menu bar without an app menu.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AppSlot {
    File,
    Help,
}

/// The App group's sections for `slot`: on Windows and GNOME, Settings
/// (or Preferences) and the app's own App commands at the end of File,
/// then Quit (or Exit); About in Help.
fn app_items_for(idiom: &Idiom, slot: AppSlot, shell: &Rc<ShellShared>) -> Vec<Vec<AppEntry>> {
    let set = shell.commands();
    let own: Vec<Command> = set
        .as_ref()
        .map(|s| {
            s.commands
                .groups
                .iter()
                .filter(|(g, _)| *g == CommandGroup::App)
                .flat_map(|(_, l)| l.iter().cloned())
                .collect()
        })
        .unwrap_or_default();
    let [about, settings, middle, quit] = app_menu_items(shell, idiom, &own);
    match slot {
        AppSlot::File => [settings, middle, quit]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect(),
        AppSlot::Help => [about].into_iter().filter(|s| !s.is_empty()).collect(),
    }
}

/// The App group as four sections: About, Settings, the app's own App
/// commands, Quit. Role commands the app declared take their role item's
/// place.
// Four slots: About, Settings, the app's own items, Quit.
fn app_menu_items(shell: &Rc<ShellShared>, idiom: &Idiom, own: &[Command]) -> [Vec<AppEntry>; 4] {
    let name = shell.name();
    let set = shell.commands();
    let standard = set
        .as_ref()
        .map_or(StandardCommands::ALL, |s| s.commands.standard);
    let declared = |role| set.as_ref().and_then(|s| s.with_role(role).cloned());

    let mut about = Vec::new();
    if let Some(command) = declared(CommandRole::About) {
        about.push(AppEntry::Item(role_item(MenuRole::About, &command, shell)));
    } else if idiom.platform == Platform::MacOS {
        about.push(AppEntry::Item(
            MenuItem::role(MenuRole::About).title(format!("About {name}")),
        ));
    }

    let mut settings = Vec::new();
    if let Some(command) = shell.settings_command(idiom) {
        settings.push(AppEntry::Item(role_item(
            MenuRole::Settings,
            &command,
            shell,
        )));
    }

    // The app's own App commands, its submenus kept (only a primary menu
    // or an overflow lists a submenu's commands in its place).
    let middle: Vec<AppEntry> = own
        .iter()
        .filter(|c| {
            !matches!(
                c.props.role,
                CommandRole::About | CommandRole::Settings | CommandRole::Quit
            )
        })
        .map(|c| match &c.submenu {
            Some(children) => AppEntry::Submenu(items_menu(&c.props.title, children, shell)),
            None => AppEntry::Item(item(c, shell)),
        })
        .collect();

    let mut quit = Vec::new();
    if let Some(command) = declared(CommandRole::Quit) {
        quit.push(AppEntry::Item(role_item(MenuRole::Quit, &command, shell)));
    } else if standard.quit {
        quit.push(AppEntry::Item(
            MenuItem::role(MenuRole::Quit).title(quit_title(idiom, &name)),
        ));
    }
    [about, settings, middle, quit]
}

/// An entry of the App group's sections: an item, or a submenu of the
/// app's own.
enum AppEntry {
    Item(MenuItem),
    Submenu(Menu),
}

impl AppEntry {
    fn add_to(self, menu: Menu) -> Menu {
        match self {
            AppEntry::Item(item) => menu.item(item),
            AppEntry::Submenu(sub) => menu.submenu(sub),
        }
    }
}

/// The platform's title for Quit.
fn quit_title(idiom: &Idiom, name: &str) -> String {
    match idiom.platform {
        Platform::MacOS => format!("Quit {name}"),
        Platform::Windows => "Exit".to_string(),
        _ => "Quit".to_string(),
    }
}

/// The platform's Settings shortcut: ⌘, on macOS, Ctrl+, elsewhere (the
/// GNOME convention; Windows has none of its own, and Ctrl+, is what
/// Windows apps with settings use).
pub(crate) fn settings_shortcut() -> Shortcut {
    // In this binary's convention, like an app's own shortcuts: menus and
    // buttons send it in the backend's.
    Shortcut::new(Key::Character(','), Modifiers::PRIMARY)
}

/// The platform's title for the Settings command.
pub(crate) fn settings_title(idiom: &Idiom) -> &'static str {
    match idiom.platform {
        Platform::MacOS => "Settings…",
        Platform::Windows => "Settings",
        _ => "Preferences",
    }
}

/// A role item that runs `command`.
fn role_item(role: MenuRole, command: &Command, shell: &Rc<ShellShared>) -> MenuItem {
    let mut it = MenuItem::role(role).title(command.props.title.clone());
    if let Some(shortcut) = command.props.shortcut {
        it = it.shortcut(shortcut);
    }
    with_state(it, command, shell)
}

/// A menu titled `title` holding `commands`.
fn items_menu(title: &str, commands: &[Command], shell: &Rc<ShellShared>) -> Menu {
    append(Menu::new(title), commands, shell)
}

fn append(mut menu: Menu, commands: &[Command], shell: &Rc<ShellShared>) -> Menu {
    for c in commands {
        menu = match &c.submenu {
            Some(children) => menu.submenu(items_menu(&c.props.title, children, shell)),
            None => menu.item(item(c, shell)),
        };
    }
    menu
}

/// The menu item for `command`.
pub(crate) fn item(command: &Command, shell: &Rc<ShellShared>) -> MenuItem {
    let mut it = MenuItem::new(command.props.title.clone(), || {});
    if let Some(shortcut) = command.props.shortcut {
        it = it.shortcut(shortcut);
    }
    with_state(it, command, shell)
}

/// Give `it` the command's icon, destructive style and reactive state, and
/// make it invoke the command.
fn with_state(mut it: MenuItem, command: &Command, shell: &Rc<ShellShared>) -> MenuItem {
    let id = command.props.id.clone();
    shell.reach.borrow_mut().menu_item(&id);
    {
        let c = command.clone();
        it = it.enabled(move || c.is_enabled());
    }
    if command.is_checked_untracked().is_some() {
        let c = command.clone();
        it = it.checked(move || c.is_checked().unwrap_or(false));
    }
    if let Some(icon) = command.props.icon {
        it = it.icon(icon);
    }
    if command.props.role == CommandRole::Destructive {
        it = it.style(MenuItemStyle::Destructive);
    }
    // An open menu is a snapshot: the item runs the command it was built
    // from, even if the app's commands were replaced since (an ops
    // client's `SetCommands`, W6-A2).
    let command = command.clone();
    it.on_select(move || invoke_chosen(&command))
}

impl Command {
    fn is_checked_untracked(&self) -> Option<bool> {
        crate::reactive::untrack(|| self.is_checked())
    }
}

// ---------------------------------------------------------------------------
// Context menus and buttons

/// A context menu of commands, by id, for
/// [`List::context_menu`](crate::components::content::List::context_menu)
/// and the like. Each item has its command's title, shortcut and state,
/// and invokes it.
///
/// ```no_run
/// use aluminium_core::components::shell::CommandMenu;
/// let menu = CommandMenu::new().command("edit.copy").separator().command("contact.delete");
/// # let _ = menu;
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommandMenu {
    pub entries: Vec<CommandMenuEntry>,
}

/// One entry of a [`CommandMenu`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum CommandMenuEntry {
    /// The command with this id.
    Command(String),
    Separator,
    /// A submenu with this title.
    Submenu(String, CommandMenu),
}

impl CommandMenu {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append the command `id`.
    pub fn command(mut self, id: impl Into<String>) -> Self {
        self.entries.push(CommandMenuEntry::Command(id.into()));
        self
    }

    /// Append a separator.
    pub fn separator(mut self) -> Self {
        self.entries.push(CommandMenuEntry::Separator);
        self
    }

    /// Append a submenu titled `title` ("Move to Folder"). For items that
    /// are not commands (one per folder, say), build the [`Menu`] and add
    /// a [`Menu::submenu`] of your own.
    pub fn submenu(mut self, title: impl Into<String>, menu: CommandMenu) -> Self {
        self.entries
            .push(CommandMenuEntry::Submenu(title.into(), menu));
        self
    }
}

impl From<CommandMenu> for Menu {
    /// The menu, built from the app's commands. Build it while building a
    /// view or handling an event of a window of the app (a context-menu
    /// hook runs then). Unknown ids are left out, with a warning.
    fn from(menu: CommandMenu) -> Menu {
        let shell = use_shell().map(|s| s.0);
        command_menu(Menu::new(""), menu, shell.as_ref())
    }
}

fn command_menu(mut out: Menu, menu: CommandMenu, shell: Option<&Rc<ShellShared>>) -> Menu {
    for entry in menu.entries {
        match entry {
            CommandMenuEntry::Separator => out = out.separator(),
            CommandMenuEntry::Submenu(title, menu) => {
                out = out.submenu(command_menu(Menu::new(title), menu, shell));
            }
            CommandMenuEntry::Command(id) => {
                match shell.and_then(|s| s.command(&id).map(|c| (s, c))) {
                    Some((shell, command)) => out = out.item(item(&command, shell)),
                    None => warn_unknown(&id),
                }
            }
        }
    }
    out
}

/// A push button made from a command: its title, enabled state, help and
/// destructive style, and a click that invokes it.
///
/// ```no_run
/// use aluminium_core::view::Button;
/// use aluminium_core::components::shell::CommandButton;
/// let button = Button::command("contact.new");
/// # let _ = button;
/// ```
pub trait CommandButton: Sized {
    /// A button for the command `id` of the app being built.
    fn command(id: &str) -> Self;
}

impl CommandButton for Button {
    fn command(id: &str) -> Button {
        let shell = use_shell().map(|s| s.0);
        let Some((shell, command)) = shell.and_then(|s| s.command(id).map(|c| (s, c))) else {
            warn_unknown(id);
            return Button::new(id).enabled(false);
        };
        let mut button = Button::new(command.props.title.clone());
        if let Some(help) = &command.props.help {
            button = button.tooltip(help.clone());
        }
        if command.props.role == CommandRole::Destructive {
            button = button.role(crate::protocol::ButtonRole::Destructive);
        }
        let c = command.clone();
        let weak = Rc::downgrade(&shell);
        let id = id.to_string();
        let mut button = button.enabled(move || c.is_enabled()).on_click(move || {
            if let Some(command) = weak.upgrade().and_then(|s| s.command(&id)) {
                invoke(&command);
            }
        });
        // The command's id rides on the widget, for reachability.
        crate::components::content::slot_tag(
            button.el_mut(),
            super::reachability::command_button_tag(&command.props.id),
        );
        button
    }
}
