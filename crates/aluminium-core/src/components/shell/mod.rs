//! Shell components: the parts of an app around its content
//! (`DESIGN_SYSTEM.md` §5): commands and the menus, toolbars and buttons
//! that surface them; navigation (a sidebar split, tabs, an inspector);
//! settings; alerts, dialogs and toasts; and a status bar.
//!
//! | Component | What it is |
//! |---|---|
//! | [`Command`], [`Commands`], [`CommandGroup`] | What the app can do, declared once. The menu bar, toolbar items, context menus and [`CommandButton`]s derive from them. |
//! | [`Toolbar`], [`ToolbarItem`] | A window's toolbar of commands, by placement: native where the backend has toolbars, composed where it does not. |
//! | [`NavigationSplit`], [`Sidebar`], [`Inspector`] | A sidebar, content and an optional trailing pane on a split view that collapses at compact width. |
//! | [`Tabs`] | Peer views, one current: a segmented control, a selector bar or a view switcher by idiom. |
//! | [`Settings`], [`SettingsPane`] | The app's settings, presented as a window, a page or a dialog by idiom, from the platform's shortcut and menu entry. |
//! | [`Alert`], [`Dialog`] | Questions with actions by role: ordered, and bound to Return and Escape, by the idiom. |
//! | [`Toast`] | A transient message, queued per window on the overlay layer and announced to assistive technology. |
//! | [`StatusBar`] | Leading and trailing status items along the bottom of a window. |
//!
//! The app-level parts are set on [`App`](crate::App):
//! [`App::name`](crate::App::name), [`App::commands`](crate::App::commands)
//! and [`App::settings`](crate::App::settings). Every component is
//! data-shaped (design review §4.0, rule 10): a props struct, slots and
//! events. See `docs/COMPONENTS.md`.

mod app;
mod command;
mod dialog;
mod navigation;
pub(crate) mod reachability;
mod settings;
mod status;
mod toast;
mod toolbar;

#[cfg(test)]
mod tests;

pub use app::{use_shell, Shell};
pub use command::{
    invoke_command, Command, CommandButton, CommandGroup, CommandMenu, CommandMenuEntry,
    CommandProps, CommandRole, Commands, StandardCommands,
};
pub use dialog::{
    alert_order, ActionRole, Alert, AlertAction, AlertProps, Dialog, DialogHandle, DialogProps,
};
pub use navigation::{
    use_pane_width, Inspector, InspectorProps, NavigationSplit, NavigationSplitProps, Sidebar,
    SidebarItem, SidebarItemProps, SidebarSection, Tab, TabProps, Tabs, TabsStyle, COMPACT_WIDTH,
    INSPECTOR_WIDTH,
};
pub use reachability::{command_reachability, declared_commands};
pub use settings::{
    open_settings, use_settings_page_shown, Settings, SettingsNavigation, SettingsPane,
    SettingsPaneProps, PANE_TEST_ID_PREFIX, SETTINGS_TOOLBAR_MAX_PANES, SETTINGS_WINDOW_SIZE,
};
pub use status::{StatusBar, StatusBarProps};
pub use toast::{use_toasts, Toast, ToastProps, Toasts, DEFAULT_TOAST_TIMEOUT_MS};
pub use toolbar::{Toolbar, ToolbarItem, ToolbarItemProps, ToolbarItemRole};

pub(crate) use app::{menu_less_window, provide_window_shell, AppShell, OpsShell, WindowShell};
pub(crate) use navigation::Shown;
pub(crate) use toolbar::sidebar_toggle_item;

/// The polish tags the shell components put on the widgets they create
/// (see [`content::tags`](crate::components::content::tags)).
pub mod tags {
    /// A dialog's or in-window alert's action button.
    pub const DIALOG_BUTTON: &str = "dialog.button";
    /// The band a Fluent dialog's buttons sit in (R5-W17).
    pub const DIALOG_FOOTER: &str = "dialog.footer";
    /// A dialog's panel.
    pub const DIALOG: &str = "dialog";
    /// A dialog's title.
    pub const DIALOG_TITLE: &str = "dialog.title";
    /// A toast's surface.
    pub const TOAST: &str = "toast";
    /// A toast's action button.
    pub const TOAST_ACTION: &str = "toast.action";
    /// A sidebar's section header.
    pub const SIDEBAR_HEADER: &str = "sidebar.header";
    /// A sidebar item's badge.
    pub const SIDEBAR_BADGE: &str = "sidebar.badge";
    /// A tab of a composed tab bar.
    pub const TAB: &str = "tab";
    /// The current tab's underline (Windows' selector bar).
    pub const TAB_INDICATOR: &str = "tab.indicator";
    /// A status bar's surface.
    pub const STATUS_BAR: &str = "status.bar";
    /// The button that shows a collapsed sidebar at compact width.
    pub const SIDEBAR_SHOW: &str = "sidebar.show";
    /// The primary menu's items, where the idiom has one.
    pub const PRIMARY_MENU_ITEM: &str = "primary.menu.item";
    /// The button that goes back from a stacked detail to the content.
    pub const DETAIL_BACK: &str = "detail.back";
    /// The row of a sidebar's footer actions.
    pub const SIDEBAR_ACTIONS: &str = "sidebar.actions";
    /// A button made from a command ([`CommandButton`](super::CommandButton))
    /// is tagged this, then `:` and the command's id
    /// (`command.button:doc.save`).
    pub const COMMAND_BUTTON: &str = "command.button";
}
