//! The app shell as plain data, for the ops client (`WAVE6.md` §2.5,
//! protocol version 16): commands and menus, toolbars, dialogs and toasts,
//! with callbacks named by [`CallbackId`]. Each `*Spec` is the props of a
//! shell component (`components/shell/**`) with commands named by id and
//! every closure replaced by an id the client allocates.
//!
//! The shell's own enums ([`CommandGroup`], [`CommandRole`],
//! [`Dismissal`]) are mirrored here so the wire does not depend on the
//! components' types; the `From` conversions are exhaustive, so a variant
//! added there fails to compile until it is mirrored (and, as that changes
//! the encoding, the protocol version is bumped).

use crate::components::shell::{CommandGroup, CommandRole};
use crate::protocol::{AlertButton, AlertOptions, Icon, ModalToolbar, Shortcut, ToolbarPlacement};
use crate::view::Dismissal;

/// One registration of one callback in the client: a command's handler, a
/// toast's action, the factory of a hosted cell. The client allocates it,
/// never reuses it, and allocates a new one whenever the callback is
/// replaced. It keeps the callback until
/// [`AppEvent::CallbacksRetired`](super::AppEvent::CallbacksRetired) names
/// it; each id is retired once, after every event that invokes it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct CallbackId(pub u64);

/// What kind of command a [`CommandSpec`] is: the shell's
/// [`CommandRole`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum CommandRoleSpec {
    #[default]
    Normal,
    Destructive,
    About,
    Settings,
    Quit,
}

impl From<CommandRole> for CommandRoleSpec {
    fn from(role: CommandRole) -> Self {
        match role {
            CommandRole::Normal => Self::Normal,
            CommandRole::Destructive => Self::Destructive,
            CommandRole::About => Self::About,
            CommandRole::Settings => Self::Settings,
            CommandRole::Quit => Self::Quit,
        }
    }
}

impl From<CommandRoleSpec> for CommandRole {
    fn from(role: CommandRoleSpec) -> Self {
        match role {
            CommandRoleSpec::Normal => Self::Normal,
            CommandRoleSpec::Destructive => Self::Destructive,
            CommandRoleSpec::About => Self::About,
            CommandRoleSpec::Settings => Self::Settings,
            CommandRoleSpec::Quit => Self::Quit,
        }
    }
}

/// Where commands are grouped in the menus: the shell's [`CommandGroup`].
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum CommandGroupSpec {
    App,
    File,
    Edit,
    View,
    Window,
    Help,
    /// A menu of the app's own, titled with the string, after View.
    Custom(String),
}

impl From<CommandGroup> for CommandGroupSpec {
    fn from(group: CommandGroup) -> Self {
        match group {
            CommandGroup::App => Self::App,
            CommandGroup::File => Self::File,
            CommandGroup::Edit => Self::Edit,
            CommandGroup::View => Self::View,
            CommandGroup::Window => Self::Window,
            CommandGroup::Help => Self::Help,
            CommandGroup::Custom(title) => Self::Custom(title),
        }
    }
}

impl From<CommandGroupSpec> for CommandGroup {
    fn from(group: CommandGroupSpec) -> Self {
        match group {
            CommandGroupSpec::App => Self::App,
            CommandGroupSpec::File => Self::File,
            CommandGroupSpec::Edit => Self::Edit,
            CommandGroupSpec::View => Self::View,
            CommandGroupSpec::Window => Self::Window,
            CommandGroupSpec::Help => Self::Help,
            CommandGroupSpec::Custom(title) => Self::Custom(title),
        }
    }
}

/// One command the app can do: the shell's `CommandProps` as data. Menus,
/// toolbar items and context menus name it by `id`.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct CommandSpec {
    /// Unique in the app: `"contact.new"`.
    pub id: String,
    pub title: String,
    pub icon: Option<Icon>,
    pub shortcut: Option<Shortcut>,
    pub role: CommandRoleSpec,
    pub enabled: bool,
    /// `Some` for a command that toggles state.
    pub checked: Option<bool>,
    /// The tooltip of its toolbar item; empty for none.
    pub help: String,
    /// Ask before invoking: it runs only if the user chooses the alert's
    /// `Default` or `Destructive` button.
    pub confirm: Option<AlertOptions>,
    /// The handler, reported in [`AppEvent::Command`](super::AppEvent::Command).
    pub callback: CallbackId,
}

impl CommandSpec {
    /// An enabled, ordinary command with no icon, shortcut or help.
    pub fn new(id: impl Into<String>, title: impl Into<String>, callback: CallbackId) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            icon: None,
            shortcut: None,
            role: CommandRoleSpec::Normal,
            enabled: true,
            checked: None,
            help: String::new(),
            confirm: None,
            callback,
        }
    }
}

/// One entry of a menu.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum MenuEntrySpec {
    /// The registered command with this id; an unknown id is refused with
    /// [`OpError::UnknownCommand`](super::OpError::UnknownCommand).
    Command(String),
    /// A separator: context menus only, since the app's groups have none.
    Separator,
    Submenu {
        title: String,
        entries: Vec<MenuEntrySpec>,
    },
}

/// The platform's standard commands the menus add: the shell's
/// `StandardCommands`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct StandardCommandsSpec {
    pub edit: bool,
    pub window: bool,
    pub quit: bool,
}

impl StandardCommandsSpec {
    pub const ALL: Self = Self {
        edit: true,
        window: true,
        quit: true,
    };
    pub const NONE: Self = Self {
        edit: false,
        window: false,
        quit: false,
    };
}

/// What a toolbar item is: the shell's `ToolbarItemRole` as data.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum ToolbarItemRoleSpec {
    /// The command with this id.
    Command(String),
    /// A search field named `id`, showing `placeholder` while empty and
    /// `text` now. Edits arrive as
    /// [`AppEvent::ToolbarSearch`](super::AppEvent::ToolbarSearch).
    Search {
        id: String,
        placeholder: String,
        text: String,
    },
    FlexibleSpace,
    Separator,
    /// One of several options, named `id`: each option's title and icon,
    /// and the selected index. A choice arrives as
    /// [`AppEvent::ToolbarChoice`](super::AppEvent::ToolbarChoice).
    Choice {
        id: String,
        options: Vec<(String, Option<Icon>)>,
        selected: u32,
    },
}

/// One toolbar item: the shell's `ToolbarItemProps` as data.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct ToolbarItemSpec {
    pub role: ToolbarItemRoleSpec,
    /// `None`: the default for its role.
    pub placement: Option<ToolbarPlacement>,
}

impl ToolbarItemSpec {
    pub fn new(role: ToolbarItemRoleSpec) -> Self {
        Self {
            role,
            placement: None,
        }
    }
}

/// What dismisses a dialog besides its buttons and the app: the view
/// layer's [`Dismissal`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum DismissalSpec {
    /// A click outside it, or Escape.
    #[default]
    OutsideOrEscape,
    EscapeOnly,
    /// Neither: give the user a way out.
    Explicit,
}

impl From<Dismissal> for DismissalSpec {
    fn from(d: Dismissal) -> Self {
        match d {
            Dismissal::OutsideOrEscape => Self::OutsideOrEscape,
            Dismissal::EscapeOnly => Self::EscapeOnly,
            Dismissal::Explicit => Self::Explicit,
        }
    }
}

impl From<DismissalSpec> for Dismissal {
    fn from(d: DismissalSpec) -> Self {
        match d {
            DismissalSpec::OutsideOrEscape => Self::OutsideOrEscape,
            DismissalSpec::EscapeOnly => Self::EscapeOnly,
            DismissalSpec::Explicit => Self::Explicit,
        }
    }
}

/// A dialog with custom content: the shell's `DialogProps` as data. Its
/// actions carry their roles as buttons do (`Default` for Return, `Cancel`
/// for Escape); the answer is the chosen action's index in `actions`.
#[derive(Clone, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct DialogSpec {
    pub title: String,
    /// In declaration order; the idiom decides the display order.
    pub actions: Vec<AlertButton>,
    pub dismissal: DismissalSpec,
    /// What the window's toolbar does meanwhile. Added in version 27.
    pub toolbar: ModalToolbar,
}

impl DialogSpec {
    pub fn new(title: impl Into<String>, actions: Vec<AlertButton>) -> Self {
        Self {
            title: title.into(),
            actions,
            dismissal: DismissalSpec::OutsideOrEscape,
            toolbar: ModalToolbar::default(),
        }
    }
}

/// A toast's one action.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct ToastActionSpec {
    /// "Undo".
    pub title: String,
    pub callback: CallbackId,
}

impl ToastActionSpec {
    pub fn new(title: impl Into<String>, callback: CallbackId) -> Self {
        Self {
            title: title.into(),
            callback,
        }
    }
}

/// A transient message: the shell's `ToastProps` as data.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct ToastSpec {
    /// Names the toast in [`AppEvent::ToastAction`](super::AppEvent::ToastAction).
    pub id: String,
    pub message: String,
    pub action: Option<ToastActionSpec>,
    /// How long it stays, in milliseconds.
    pub timeout_ms: u64,
}

impl ToastSpec {
    /// A toast with no action that stays for the shell's default time.
    pub fn new(id: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            message: message.into(),
            action: None,
            timeout_ms: crate::components::shell::DEFAULT_TOAST_TIMEOUT_MS,
        }
    }
}

/// A hosted cell the core wants built, and the factory the row's record
/// registered for it ([`NodeEventKind::CellsWanted`](super::NodeEventKind::CellsWanted)).
/// The client answers with [`Op::AttachCell`](super::Op::AttachCell)
/// echoing `cell`.
///
/// That is all the client is told: a factory names one view of one row, so a
/// row edited to a record with the same key and factory keeps its view.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct CellRequest {
    pub cell: crate::protocol::CellKey,
    pub factory: CallbackId,
}

impl CellRequest {
    pub const fn new(cell: crate::protocol::CellKey, factory: CallbackId) -> Self {
        Self { cell, factory }
    }
}

/// Whose menu a command was chosen in ([`AppEvent::Command`](super::AppEvent::Command)),
/// as it was when the menu opened: the user may answer a confirmation, and the
/// client may change the rows, before the command runs.
#[derive(Clone, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct RowMenuChoice {
    /// The list, table or sidebar.
    pub node: super::NodeId,
    /// Its `subject`, as in [`AppEvent::Node`](super::AppEvent::Node).
    pub subject: u64,
    /// The keys of the rows, as [`NodeEventKind::RowMenuShown`](super::NodeEventKind::RowMenuShown) named them.
    pub keys: Vec<String>,
}

impl RowMenuChoice {
    pub const fn new(node: super::NodeId, subject: u64, keys: Vec<String>) -> Self {
        Self {
            node,
            subject,
            keys,
        }
    }
}

/// A column's id and width, in display order
/// ([`NodeEventKind::ColumnsChanged`](super::NodeEventKind::ColumnsChanged)).
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct ColumnLayout {
    pub id: String,
    /// In points; 0 is the width the column has of its own (the user has
    /// not resized it).
    pub width: f32,
}

impl ColumnLayout {
    pub fn new(id: impl Into<String>, width: f32) -> Self {
        Self {
            id: id.into(),
            width,
        }
    }
}
