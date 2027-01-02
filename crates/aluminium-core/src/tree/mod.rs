//! The tree-ops layer: the app-side seam of the core (design review §3.3).
//!
//! A client describes its UI as batches of plain-data [`Op`]s over node ids
//! it allocates itself, and receives [`AppEvent`]s back. There are no
//! closures and no thread-locals: handlers are an [`EventMask`] per node,
//! and every failure is an [`OpError`], never a panic. The core does the
//! rest: layout, pixel snapping, native widget creation and destruction,
//! document order, echo suppression for text inputs, and the backend
//! protocol ([`Mutation`] out, [`Event`] in).
//!
//! The Rust builders (`Column`, `Dyn`, `list_keyed`, ...) are a client of
//! this layer: they mount, patch and reconcile through the same node
//! operations. Other languages drive it with ops, directly through [`Ui`]
//! or, inside a running app, through
//! [`UiHandle::post_ops`](crate::runtime::UiHandle::post_ops) from any
//! thread.
//!
//! ```
//! use aluminium_core::runtime::tree::{AppEvent, EventMask, NodeEventKind, NodeId, NodeKind, Op, Ui, WindowOptions};
//! use aluminium_core::{Event, Mutation, Prop, WindowId};
//!
//! let mut ui = Ui::new();
//! let (root, label, button) = (NodeId(1), NodeId(2), NodeId(3));
//! ui.apply(&[
//!     Op::CreateNode { id: root, kind: NodeKind::Column },
//!     Op::CreateNode { id: label, kind: NodeKind::Label },
//!     Op::SetProp { id: label, prop: Prop::Text("0".into()) },
//!     Op::CreateNode { id: button, kind: NodeKind::Button },
//!     Op::SetProp { id: button, prop: Prop::Text("+1".into()) },
//!     Op::Listen { id: button, events: EventMask::CLICKED },
//!     Op::InsertChild { parent: root, child: label, before: None },
//!     Op::InsertChild { parent: root, child: button, before: None },
//!     Op::OpenWindow { window: WindowId(1), options: WindowOptions::new("Counter"), root },
//! ])
//! .unwrap();
//! let batch = ui.take_mutations(); // CreateWindow, Create ×2, SetFrame ×2
//! let widget = ui.widget(button).unwrap();
//! let events = ui.handle_event(Event::Clicked { id: widget });
//! assert!(matches!(events[..], [AppEvent::Node { id, kind: NodeEventKind::Clicked, .. }] if id == button));
//! ui.apply(&[Op::SetProp { id: label, prop: Prop::Text("1".into()) }]).unwrap();
//! # let _ = batch;
//! ```

mod apply;
pub mod composite;
mod events;
pub(crate) mod layout_pass;
pub(crate) mod native_path;
pub(crate) mod order;
pub(crate) mod ring;
pub(crate) mod snapping;
mod spec;
pub(crate) mod store;
#[cfg(feature = "wire")]
pub mod wire;

#[cfg(test)]
mod tests;

use crate::protocol::{
    AlertOptions, AnnouncementPriority, Appearance, CellFrame, CellInput, CellKey, DateTime, Event,
    FileDialogKind, FileDialogOptions, Key, Modifiers, Mutation, PointerEvent, Prop, Rgba,
    SortDirection, TextMeasurer, WidgetId, WindowActivation, WindowAppearance, WindowBackground,
    WindowControls, WindowId, WindowPlacement, WindowStyle,
};
use crate::style::Style;
use crate::view::ElementKind;
use std::fmt;
use std::path::PathBuf;

pub use native_path::NativePath;
pub use spec::{
    CallbackId, CellRequest, ColumnLayout, CommandGroupSpec, CommandRoleSpec, CommandSpec,
    DialogSpec, DismissalSpec, MenuEntrySpec, RowMenuChoice, StandardCommandsSpec, ToastActionSpec,
    ToastSpec, ToolbarItemRoleSpec, ToolbarItemSpec,
};
#[doc(hidden)]
pub use store::prop_defaults;
pub(crate) use store::{moves_focus, TextOutcome, Tree};

/// The version of the op and event vocabulary, and of its wire encoding.
/// Bumped whenever a change would make an older client misread a batch.
///
/// Version 2 (WS-1 Phase D): `WindowOptions` and `Mutation::CreateWindow`
/// gained `style` and `subtitle`, and the vocabulary gained the Phase D
/// props, mutations and events.
///
/// Version 3 (WS-1 Phase D2): `SystemColor` gained `TextOnAccent` and
/// `SelectedContentText`; `AccessibilityRole` gained `RadioButton` and
/// `Status`; `Mutation::Announce`, `Prop::Modal` and the capabilities
/// `announcements` and `modal_surfaces` are new.
///
/// Version 4 (WS-3 Phase B): composites below the seam. `NodeKind` gained
/// `Shape` and `Composite`; `Op` gained `SetCompositeProp`,
/// `InsertSlotChild` and `SetTheme`; `NodeEventKind` gained the semantic
/// events (`Invoked`, `Selected`, `Activated`, `Dismissed`) and the split
/// and web view events; `EventMask` gained their bits; `OpError` gained
/// the composite errors; and `Style` carries numeric weight, line height,
/// token lengths and the layout primitives' semantics (alignment rects,
/// grid tracks and cells).
///
/// Version 5 (WS-2 Phase C): the capabilities `surface_key_equivalents`
/// (`KeyEquivalent` on a clickable `Surface`, for themed buttons) and
/// `surface_accessibility_state` (a themed control's state reported from
/// its surface) are new.
///
/// Version 6 (WS-4D2): `SplitPane` gained `role`, a new `PaneRole`
/// (content, sidebar or inspector).
///
/// Version 7 (WS-9 Phase D):
/// `Mutation::SetWindowBackground` and
/// `Capabilities::window_background_updates`; a style's grid carries its
/// collapse (`GridCollapse::Stack`) and a grid cell whether it lies
/// behind the others; `MetricToken::RadiusGroup` is a token name.
///
/// Version 8 (WS-2 Phase C2): `Prop::FieldChrome` (a themed text field's
/// chrome surface, so a backend drops the frame of the editor inside it)
/// and `Prop::Borderless` (a plain text editor), and the capability
/// `borderless_text`, are new.
///
/// Version 9 (WS-10B2): `Mutation::SetToolbarSearchText` and
/// `Mutation::FocusToolbarItem` (two-way toolbar search) and
/// `Capabilities::toolbar_search_control` are new, and a style's layout
/// semantics end with a grid floor (a form's control column, as a share
/// of its own grid's width).
///
/// Version 10 (wave 5, phase B2): `WindowOptions` and
/// `Mutation::CreateWindow` end with `autosave` (a frame autosave name);
/// `Mutation::FocusWindow` and `Mutation::ShowAppAlert` (an alert with no
/// window), `ActivationPolicy::Prohibited`, and the capabilities
/// `window_focus`, `window_frame_autosave` and `windowless_alerts` are
/// new.
///
/// Version 11 (wave 5): `Event::MenuBarShown` is new.
///
/// Version 12 (wave 5, phase B3): an alert carries an `AlertBehavior` in
/// place of a `DialogPresentation` (`AlertOptions`, `Mutation::ShowAlert`),
/// and `Mutation::ShowAppAlert` ends with one; `WindowOptions` and
/// `Mutation::CreateWindow` end with a `WindowActivation`; the capability
/// `window_activation` is new.
///
/// Version 13 (wave 5, phase 5b-5): typed overrides. `WindowOptions` and
/// `Mutation::CreateWindow` end with `WindowControls` and a
/// `WindowPlacement`; `Mutation::ShowAlert` ends with an
/// `AlertPresentation` and an optional `AlertSuppression`, and
/// `Mutation::ShowAppAlert` with the latter; `Event::AlertCompleted` ends
/// with `suppressed`. `Mutation::ReloadWebView`,
/// `Mutation::SetStandardMenuBar`, `Event::WebViewLoadFailed`,
/// `NodeEventKind::LoadFailed` and `Prop::MaxRestarts` are new, `Prop::Step`
/// applies to a slider, and so are the capabilities `window_controls`,
/// `window_placement`, `in_window_alerts`, `alert_suppression`,
/// `web_view_failures`, `standard_menu_bar` and `slider_step`.
///
/// Version 14 (wave 5, phase 5b-7): `WindowPlacement::StatusItem` and the
/// capability `status_item_popover` are new.
///
/// Version 15 (wave 5, phase 5d-1): `Prop::ScrollBars` (a scroll view's or
/// text area's `ScrollBars`: `Auto`, `Overlay` or `Classic`) is new.
///
/// Version 16 (wave 6, W6-A1): the wave 6 widgets (`WAVE6.md` §2). The
/// backend protocol gains `WidgetKind::{Table, DatePicker, ColorWell,
/// CellGrid}`, `NativeParent::TableCell`, the table's, pickers', gradient,
/// accessibility range and cell grid's props, mutations and events,
/// `Key::Insert`, seven `AccessibilityRole`s and nine capabilities (all
/// off). The ops vocabulary gains the app shell (`Op::ShowAlert` to
/// `Op::FocusWindow`, with `CallbackId`s and the `*Spec` types), the cell
/// ops (`Op::UpdateCells`, `Op::AttachCell`), `NodeKind::CellGrid`, the
/// matching `AppEvent`s and `NodeEventKind`s, three `EventMask` bits and
/// four `OpError`s.
/// Version 17 (wave 6, phase F1): app-bundled fonts. `Op::RegisterFont`
/// and `OpError::Font` are new; `FontFamily::Named` selects a registered
/// family and travels as the family's name; `Prop::Figures` (proportional
/// or tabular digits) is new, and `TextStyle` gains `figures`.
///
/// Version 18 (wave 6, W6-M1): `NativeMenuItem` ends with `icon` and
/// `style` (a `MenuItemStyle`: `Normal` or `Destructive`), which drawn
/// menus show. The ops vocabulary is unchanged: a `CommandSpec` already
/// carries both.
///
/// Version 19 (wave 6, W6-M1 part 2): `Mutation::SetMenuBar` ends with
/// `presentation`, the bar's own resolved presentation, by which a backend
/// that draws its menu bar draws the strip of titles.
///
/// Version 20 (wave 6, W6-L2): `NodeEventKind::CellsCleared`,
/// `NodeEventKind::AccessibilityAdjusted` and `NodeEventKind::RowMenuShown`
/// are new. In the backend protocol a `Mutation::SetToolbar` may repeat the
/// ids of items that stay, and a backend keeps those items with their text
/// and focus. Its encoding is unchanged, so a backend outside this
/// repository has to be changed by hand.
///
/// Version 21 (wave 6, W6-Q): encoding unchanged; every composite kind takes
/// `subject` ([`Op::SetCompositeProp`]), which a core before it refuses as an
/// unknown prop.
///
/// Version 22 (wave 6, W6-Q2): the value of `subject` is a number the client
/// chooses, and [`AppEvent::Node`] has `subject`, the last one the core had
/// applied to the node when it produced the event. [`AppEvent::Command`] ends
/// with `row_menu`, the rows of the menu it was chosen in. Every composite kind
/// takes `maybeSubject` as well ([`Op::SetCompositeProp`]).
///
/// Version 23 adds web downloads and a file dialog message.
///
/// Version 24 (wave 6, W6-AN): [`Op::Announce`] is new, and
/// `Mutation::Announce` ends with an `AnnouncementPriority`.
///
/// Version 25 (W7-0): `Prop::TextTabKey` (what Tab does in a text area:
/// `MovesFocus`, the default, or `InsertsTab`) is new. Without it Tab now
/// moves the focus on every platform, where macOS and GNOME typed a tab.
///
/// Version 26 (wave 7, RX-1): the outcome of a batch. [`Op::Batch`] names the
/// batch it opens: the core skips an op it refuses, and only that.
/// [`Op::SetRecord`] is new, and the one way to say that a node of a kind with
/// a record stands for something else: only the other kinds still take
/// `subject` and `maybeSubject` as props. [`Op::RemoveChildren`] empties a
/// node. [`AppEvent::Rejected`] ends with the batch, the op's place in it,
/// what it was about and its name. [`Op::Unreadable`], [`OpError::BadBatch`],
/// [`OpError::BadRecord`], [`OpError::Unreadable`] and [`OpError::WindowKept`]
/// are new.
///
/// Version 27 (wave 7, KB-4): what the toolbar does behind a dialog.
/// `Prop::ModalToolbar` (`Blocked`, the default, or `Active`) is new, and
/// [`DialogSpec`] ends with `toolbar`.
///
/// Version 28 (wave 7, WS-7M): a [`Style`]'s grow factor is optional. Without
/// one a view that fills its space does so; 0 is said, and keeps it from that.
///
/// Version 31 (wave 7, WS-7M): `Event::WebDownloadsMissed`,
/// `NodeEventKind::DownloadsMissed` and `EventMask::DOWNLOADS_MISSED`, which is
/// in `EventMask::ALL`, are new.
///
/// Version 32 (wave 7): `Capabilities` has `native_controls_preferred`: the
/// automatic control style gives the platform's own controls, also where they
/// do not follow the theme. No published backend says so.
///
/// Version 33 (wave 7, ROW-1): assistive technology presses and selects the
/// rows of a composed list. `Prop::AccessibilityActions` and
/// `Event::AccessibilityAction` are new in the backend protocol; the ops
/// vocabulary is unchanged, since the core builds such rows itself. (Versions
/// 29 and 30 were never published.)
///
/// Version 34 (wave 7, ROW-2): assistive technology presses a row of a native
/// table. `Event::RowPressed` is new in the backend protocol, and a `Table`
/// takes `Prop::AccessibilityActions`; the ops vocabulary is unchanged.
///
/// Version 35 (wave 7): whether a surface has a focus ring. `Prop::FocusRing`
/// (`Platform`, the default, `Shown` or `Hidden`) is new in the backend
/// protocol, and the kinds `Surface`, `List` and `Sidebar` take `focusRing`.
///
/// Version 36 (wave 7): who gets a key first in a web view's page.
/// `Prop::WebKeys` (`AppFirst`, the default, or `PageFirst`) and
/// `Capabilities::web_view_keys` are new in the backend protocol, and the kind
/// `WebView` takes `keys`.
pub const PROTOCOL_VERSION: u32 = 36;

/// Names a batch of an ops client ([`Op::Batch`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct BatchId {
    /// The client's: one that takes the place of another on the same core
    /// takes a greater one, and what the earlier one still has on its way is
    /// refused.
    pub generation: u64,
    /// Counts up within the generation. Gaps are allowed.
    pub number: u64,
}

/// A node, named by the client. Ids are allocated by the client and never
/// reused. Ids with the top bit set are reserved for the core's own Rust
/// builder layer; ops using them fail with [`OpError::ReservedId`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct NodeId(pub u64);

impl NodeId {
    /// The first id of the range reserved for the builder layer.
    pub const RESERVED: u64 = 1 << 63;
}

/// What a node is. Containers (`Column`, `Row`) and `Spacer` take part in
/// layout only; a [`NodeKind::Composite`] is expanded by the core into the
/// subtree its component builds; every other kind is a native widget.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum NodeKind {
    Column,
    Row,
    Spacer,
    Label,
    Button,
    TextInput,
    Checkbox,
    Slider,
    Scroll,
    TextArea,
    Image,
    ProgressBar,
    Select,
    Switch,
    RadioGroup,
    NumberInput,
    Divider,
    Surface,
    SecureInput,
    /// A vector path (`Prop::Path`, `Fill`, `Stroke`, ...).
    Shape,
    /// A component registered with the composite host (themed controls,
    /// layout primitives, semantic components): see [`composite`]. Its
    /// props are set with [`Op::SetCompositeProp`], its slots filled with
    /// [`Op::InsertSlotChild`], and it reports semantic events. It needs
    /// the runtime: a standalone [`Ui`] refuses it
    /// ([`OpError::NeedsRuntime`]).
    Composite(composite::CompositeKind),
    /// A terminal's cell grid, written with [`Op::UpdateCells`]; reports
    /// [`NodeEventKind::CellInput`] and [`NodeEventKind::CellsResized`]
    /// (version 16). The runtime makes it the `CellGrid` composite (W6-D);
    /// a standalone [`Ui`] refuses it ([`OpError::NeedsRuntime`]).
    CellGrid,
}

impl NodeKind {
    /// Every primitive kind, in tag order (composite kinds are listed by
    /// [`composite::registry`]).
    pub const ALL: [NodeKind; 21] = [
        NodeKind::Column,
        NodeKind::Row,
        NodeKind::Spacer,
        NodeKind::Label,
        NodeKind::Button,
        NodeKind::TextInput,
        NodeKind::Checkbox,
        NodeKind::Slider,
        NodeKind::Scroll,
        NodeKind::TextArea,
        NodeKind::Image,
        NodeKind::ProgressBar,
        NodeKind::Select,
        NodeKind::Switch,
        NodeKind::RadioGroup,
        NodeKind::NumberInput,
        NodeKind::Divider,
        NodeKind::Surface,
        NodeKind::SecureInput,
        NodeKind::Shape,
        NodeKind::CellGrid,
    ];

    /// The element a node of this kind is in the tree. A composite is a
    /// virtual column hosting its expansion.
    pub(crate) fn element(self) -> ElementKind {
        match self {
            NodeKind::Column => ElementKind::Column,
            NodeKind::Row => ElementKind::Row,
            NodeKind::Spacer => ElementKind::Spacer,
            NodeKind::Label => ElementKind::Label,
            NodeKind::Button => ElementKind::Button,
            NodeKind::TextInput => ElementKind::TextInput,
            NodeKind::Checkbox => ElementKind::Checkbox,
            NodeKind::Slider => ElementKind::Slider,
            NodeKind::Scroll => ElementKind::Scroll,
            NodeKind::TextArea => ElementKind::TextArea,
            NodeKind::Image => ElementKind::Image,
            NodeKind::ProgressBar => ElementKind::ProgressBar,
            NodeKind::Select => ElementKind::Select,
            NodeKind::Switch => ElementKind::Switch,
            NodeKind::RadioGroup => ElementKind::RadioGroup,
            NodeKind::NumberInput => ElementKind::NumberInput,
            NodeKind::Divider => ElementKind::Divider,
            NodeKind::Surface => ElementKind::Surface,
            NodeKind::SecureInput => ElementKind::SecureInput,
            NodeKind::Shape => ElementKind::Shape,
            NodeKind::Composite(_) => ElementKind::Column,
            // Refused by `apply` until W6-D gives the grid its element.
            NodeKind::CellGrid => ElementKind::Column,
        }
    }
}

/// The events a node reports to its client, set with [`Op::Listen`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct EventMask(pub u32);

impl EventMask {
    pub const NONE: EventMask = EventMask(0);
    /// [`NodeEventKind::Clicked`]. On a `Surface` this also makes it
    /// clickable (and focusable, unless `Focusable` was set).
    pub const CLICKED: EventMask = EventMask(1 << 0);
    /// [`NodeEventKind::TextChanged`].
    pub const TEXT: EventMask = EventMask(1 << 1);
    /// [`NodeEventKind::Submitted`].
    pub const SUBMITTED: EventMask = EventMask(1 << 2);
    /// [`NodeEventKind::Toggled`].
    pub const TOGGLED: EventMask = EventMask(1 << 3);
    /// [`NodeEventKind::ValueChanged`].
    pub const VALUE: EventMask = EventMask(1 << 4);
    /// [`NodeEventKind::SelectionChanged`].
    pub const SELECTION: EventMask = EventMask(1 << 5);
    /// [`NodeEventKind::HoverChanged`]. On a `Surface` this also makes it
    /// hoverable.
    pub const HOVER: EventMask = EventMask(1 << 6);
    /// [`NodeEventKind::FocusChanged`].
    pub const FOCUS: EventMask = EventMask(1 << 7);
    /// [`NodeEventKind::KeyDown`]. On a `Surface` this also makes it
    /// focusable, unless `Focusable` was set.
    pub const KEY_DOWN: EventMask = EventMask(1 << 8);
    /// [`NodeEventKind::Invoked`] (a composite's primary action).
    pub const INVOKED: EventMask = EventMask(1 << 9);
    /// [`NodeEventKind::Activated`] (a list's rows opened).
    pub const ACTIVATED: EventMask = EventMask(1 << 10);
    /// [`NodeEventKind::Dismissed`].
    pub const DISMISSED: EventMask = EventMask(1 << 11);
    /// The split and web view events ([`NodeEventKind::SplitChanged`],
    /// [`NodeEventKind::Navigated`], [`NodeEventKind::TitleChanged`],
    /// [`NodeEventKind::Message`], [`NodeEventKind::LoadFailed`]).
    pub const CONTENT: EventMask = EventMask(1 << 12);
    /// [`NodeEventKind::Pointer`] (version 16). On a `Surface` this also
    /// sets its `PointerEvents` to presses and drags, unless the client set
    /// that prop itself (for moves with no button pressed, say).
    pub const POINTER: EventMask = EventMask(1 << 13);
    /// A table's [`NodeEventKind::SortRequested`] and
    /// [`NodeEventKind::ColumnsChanged`] (version 16). `CellsWanted` and
    /// `CellsReleased` are always reported: every wanted cell is released
    /// exactly once.
    pub const ROWS: EventMask = EventMask(1 << 14);
    /// A cell grid's [`NodeEventKind::CellInput`],
    /// [`NodeEventKind::CellsResized`] (version 16) and
    /// [`NodeEventKind::CellsCleared`] (version 20).
    pub const CELLS: EventMask = EventMask(1 << 15);
    /// Accept responsibility for answering each download request.
    pub const DOWNLOADS: EventMask = EventMask(1 << 16);
    /// [`NodeEventKind::DownloadsMissed`]. Without it the core writes a line
    /// to stderr.
    pub const DOWNLOADS_MISSED: EventMask = EventMask(1 << 17);
    /// All reporting events. Bits that require an answer are always opt-in.
    pub const ALL: EventMask = EventMask(((1 << 16) - 1) | (1 << 17));

    /// Whether every event in `other` is in `self`.
    pub const fn contains(self, other: EventMask) -> bool {
        self.0 & other.0 == other.0
    }
}

impl std::ops::BitOr for EventMask {
    type Output = EventMask;
    fn bitor(self, rhs: EventMask) -> EventMask {
        EventMask(self.0 | rhs.0)
    }
}

impl fmt::Debug for EventMask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "EventMask({:#b})", self.0)
    }
}

/// How a window opened with [`Op::OpenWindow`] looks.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct WindowOptions {
    pub title: String,
    /// Initial content-area size in logical points.
    pub width: f32,
    pub height: f32,
    pub min_width: f32,
    pub min_height: f32,
    pub titlebar_transparent: bool,
    pub background: WindowBackground,
    pub movable_by_background: bool,
    pub appearance: WindowAppearance,
    /// `Plain` when a JSON client leaves it out (it predates styles).
    #[cfg_attr(feature = "wire", serde(default))]
    pub style: WindowStyle,
    /// Empty when a JSON client leaves it out.
    #[cfg_attr(feature = "wire", serde(default))]
    pub subtitle: String,
    /// The name the window's frame is saved under, for the next launch to
    /// restore it; empty (the default) for none. See
    /// [`Window::autosave`](crate::app::Window::autosave).
    #[cfg_attr(feature = "wire", serde(default))]
    pub autosave: String,
    /// Whether opening the window activates the app; see
    /// [`Window::activation`](crate::app::Window::activation).
    #[cfg_attr(feature = "wire", serde(default))]
    pub activation: WindowActivation,
    /// What the user may do to the window; see
    /// [`Window::resizable`](crate::app::Window::resizable) and its
    /// siblings.
    #[cfg_attr(feature = "wire", serde(default))]
    pub controls: WindowControls,
    /// Where the window opens; see
    /// [`Window::placement`](crate::app::Window::placement).
    #[cfg_attr(feature = "wire", serde(default))]
    pub placement: WindowPlacement,
}

impl WindowOptions {
    /// A 480 × 360 window with the default chrome.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            width: 480.0,
            height: 360.0,
            min_width: 200.0,
            min_height: 150.0,
            titlebar_transparent: false,
            background: WindowBackground::Default,
            movable_by_background: false,
            appearance: WindowAppearance::System,
            style: WindowStyle::Plain,
            subtitle: String::new(),
            autosave: String::new(),
            activation: WindowActivation::Auto,
            controls: WindowControls::ALL,
            placement: WindowPlacement::Auto,
        }
    }

    /// Set the initial content size.
    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.width = width;
        self.height = height;
        self
    }
}

impl From<&crate::app::Window> for WindowOptions {
    fn from(w: &crate::app::Window) -> Self {
        Self {
            title: w.title.clone(),
            width: w.width,
            height: w.height,
            min_width: w.min_width,
            min_height: w.min_height,
            titlebar_transparent: w.titlebar_transparent,
            background: w.background,
            movable_by_background: w.movable_by_background,
            appearance: w.appearance,
            style: w.style,
            subtitle: w.subtitle.clone(),
            autosave: w.autosave.clone(),
            activation: w.activation,
            controls: w.controls,
            placement: w.placement,
        }
    }
}

/// One operation on the tree. A batch is applied in order with
/// [`Ui::apply`].
///
/// Nodes start detached. A detached node can be configured (props, style,
/// children, listeners) but has no native widget; its widgets are created
/// when it is inserted under a node that belongs to a window (or becomes a
/// window's root), in document order, with every prop set so far.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum Op {
    /// Create a detached node.
    CreateNode {
        id: NodeId,
        kind: NodeKind,
    },
    /// Set a prop. An unchanged value costs nothing. `Hidden` hides the
    /// node and its subtree: it takes no layout space and keeps its
    /// widgets. For text inputs, prefer [`Op::SetText`].
    SetProp {
        id: NodeId,
        prop: Prop,
    },
    /// Replace the node's layout style.
    SetStyle {
        id: NodeId,
        style: Style,
    },
    /// Insert `child` into `parent`, before its child `before` (last when
    /// `None`). `child` must be detached, or already a child of `parent`,
    /// in which case it moves (its widgets get a `Reorder`). A window root
    /// cannot be inserted.
    InsertChild {
        parent: NodeId,
        child: NodeId,
        before: Option<NodeId>,
    },
    /// Remove a node and its subtree for good, destroying its widgets. The
    /// ids are retired.
    RemoveNode {
        id: NodeId,
    },
    /// Choose which events the node reports (replacing the previous mask).
    Listen {
        id: NodeId,
        events: EventMask,
    },
    /// Open a window whose content is the detached node `root`.
    OpenWindow {
        window: WindowId,
        options: WindowOptions,
        root: NodeId,
    },
    /// Close a window, removing its root and every node under it. The
    /// window id is retired.
    CloseWindow {
        window: WindowId,
    },
    /// Start a timer that reports [`AppEvent::Timer`] every `ms`
    /// milliseconds, or once when `repeat` is false.
    StartTimer {
        id: u64,
        ms: u64,
        repeat: bool,
    },
    /// Stop a timer. Stopping an unknown or finished timer does nothing.
    StopTimer {
        id: u64,
    },
    /// Set a text input's text, unless the user has edited it since the
    /// client saw the edit numbered `seq` (the `seq` of the last
    /// [`AppEvent::Node`] for this node the client has processed; 0 before
    /// any). A stale write is dropped: the user's newer text stands, and
    /// the client hears about it in the event it has not processed yet.
    SetText {
        id: NodeId,
        text: String,
        seq: u64,
    },
    /// Give the node's widget keyboard focus after the batch is applied.
    /// For a composite, the first focusable widget it built.
    Focus {
        id: NodeId,
    },
    /// Set a prop of a composite (see [`composite`]): `name` is one of the
    /// props its kind declares, `value` of the declared type. Colours and
    /// lengths may be theme tokens, resolved by the core against the theme
    /// in scope. A prop the kind binds to a control (a switch's `on`, a
    /// slider's `value`) updates the control in place; any other prop
    /// re-renders the composite, patching its native widgets.
    ///
    /// A part of a widget's record (its rows, say) is written with this while
    /// the node stands for the same thing; [`Op::SetRecord`] makes it stand
    /// for another.
    SetCompositeProp {
        id: NodeId,
        name: String,
        value: composite::Value,
    },
    /// Insert `child` into the slot named `slot` of the composite `parent`,
    /// before its slot sibling `before` (last when `None`). `child` must be
    /// detached, or already in that slot (it moves). A composite child is
    /// part of `parent`'s rendering (a `Section` in a `Form`); any other
    /// node is placed where `parent` puts the slot's content.
    /// [`Op::InsertChild`] into a composite fills its first slot.
    InsertSlotChild {
        parent: NodeId,
        slot: String,
        child: NodeId,
        before: Option<NodeId>,
    },
    /// Theme the app, a window or a subtree: composites (and token-valued
    /// styles) inside resolve through it. Re-theming patches props and
    /// frames; nothing is created or destroyed.
    SetTheme {
        target: composite::ThemeTarget,
        theme: composite::ThemeSpec,
    },
    /// Show an alert, in `window` or (with `None`) belonging to no window,
    /// and report exactly one [`AppEvent::Alert`] with this `id`. Ids are
    /// allocated by the client and never reused
    /// ([`OpError::DuplicateRequest`]). Version 16, as are the ops after
    /// it.
    ShowAlert {
        id: u64,
        window: Option<WindowId>,
        options: AlertOptions,
    },
    /// Show a file panel in `window`; reports one [`AppEvent::FileDialog`].
    ShowFileDialog {
        id: u64,
        window: WindowId,
        kind: FileDialogKind,
        options: FileDialogOptions,
    },
    /// Show a dialog in `window` with the detached node `content` as its
    /// content; reports one [`AppEvent::Dialog`] when it closes.
    ShowDialog {
        id: u64,
        window: WindowId,
        dialog: DialogSpec,
        content: NodeId,
    },
    /// Close dialog `id` as the app, with no action. Closing an unknown or
    /// closed dialog does nothing.
    CloseDialog {
        id: u64,
    },
    /// Queue a toast in `window`.
    ShowToast {
        window: WindowId,
        toast: ToastSpec,
    },
    /// The app's commands and menus, replacing the ones before together:
    /// the ordered groups, their entries (which name registered commands
    /// by id) and the platform's standard commands. What Rust's
    /// `Commands` holds.
    SetCommands {
        commands: Vec<CommandSpec>,
        groups: Vec<(CommandGroupSpec, Vec<MenuEntrySpec>)>,
        standard: StandardCommandsSpec,
    },
    /// Change one command's state without resending the commands.
    SetCommandState {
        command: String,
        enabled: bool,
        checked: Option<bool>,
    },
    /// Replace `window`'s toolbar.
    SetToolbar {
        window: WindowId,
        items: Vec<ToolbarItemSpec>,
    },
    /// Give node `id` a context menu; empty `entries` removes it.
    SetContextMenu {
        id: NodeId,
        entries: Vec<MenuEntrySpec>,
    },
    SetWindowTitle {
        window: WindowId,
        title: String,
    },
    SetWindowAppearance {
        window: WindowId,
        appearance: WindowAppearance,
    },
    /// Bring `window` forward and give it the keyboard.
    FocusWindow {
        window: WindowId,
    },
    /// Write a frame of ordered edits to cell grid `id`, as Rust's
    /// `CellGridSender::update` does.
    UpdateCells {
        id: NodeId,
        frame: CellFrame,
    },
    /// The content built for a hosted cell named by
    /// [`NodeEventKind::CellsWanted`]: `content` is a detached node. If
    /// the cell's key is no longer live, the core disposes of it.
    AttachCell {
        cell: CellKey,
        content: NodeId,
    },
    /// Register a font file under `family` for the process
    /// ([`fonts::register`](crate::fonts::register)), then select it with
    /// `Prop::FontFamily(FontFamily::Named(..))`, which travels as the
    /// family's name. Text already using the family is measured and drawn
    /// again. `figures` says which figures the face has; `None` reads it
    /// from the font's names (a `Tnum` face is tabular). A file that is
    /// not a TTF or OTF font, or a path that cannot be read, fails with
    /// [`OpError::Font`]. Added in version 17.
    RegisterFont {
        family: String,
        source: crate::fonts::FontSource,
        figures: Option<crate::protocol::Figures>,
    },
    AnswerDownload {
        id: NodeId,
        download: u64,
        answer: crate::protocol::DownloadAnswer,
    },
    CancelDownload {
        id: NodeId,
        download: u64,
    },
    EndDownloads,
    /// Have assistive technology read `message` out without moving focus,
    /// as Rust's `announce_with` does. `window` is the window it concerns,
    /// if any. An empty message does nothing, and neither does any without
    /// [`Capabilities::announcements`](crate::Capabilities::announcements).
    /// Added in version 24.
    Announce {
        window: Option<WindowId>,
        message: String,
        priority: AnnouncementPriority,
    },
    /// Names the batch it is the first op of. An op of such a batch that the
    /// core refuses is skipped, with an [`AppEvent::Rejected`] that says which
    /// it was; the others, and the later batches, are carried out. In a batch
    /// without a name the first refusal ends the batch.
    ///
    /// A refused part of a widget's record makes the widget **stale**: see
    /// [`Op::SetRecord`].
    ///
    /// Anywhere else in a batch it fails with [`OpError::BadBatch`]. So does a
    /// whole batch whose number is not greater than the last one of its
    /// generation, or whose generation another one has followed. Of a batch
    /// that waits when the first one of a newer generation is posted, the core
    /// still builds the tree, and drops what it would show or do: alerts, file
    /// panels, dialogs with their content, toasts, announcements and focus.
    /// Added in version 26.
    Batch {
        id: BatchId,
    },
    /// Give the composite `id` a whole record: what it shows and acts on. It
    /// is checked first, and applied whole or not at all. `props` are the
    /// parts of the record that the kind has
    /// ([`CompositeSpec::record`](composite::CompositeSpec::record)), each
    /// once: a list may have its rows in full (`items`) or as edits of those
    /// it has (`rows`). `menu` is the node's context menu, empty for none.
    ///
    /// With another `subject` than before (0 at first) the node stands for
    /// something else from now on. All parts have to be there; `selected`, or
    /// a picker's `value`, may be left out where it is the user's own. `Null`
    /// is a part that is empty, never one that stays. What the user has
    /// open on it (the menu of its rows, a select's choices, a picker's
    /// flyout) closes with nothing chosen, and its events name the new number
    /// ([`AppEvent::Node`]). `maybe` is for a client that cannot tell whether
    /// it is another record: then the views in the rows of a list or table
    /// stay, with the focus and what is typed there.
    ///
    /// **A stale widget.** Where an op of a named batch that writes a part of
    /// the record is refused, the widget may show another record than the
    /// client has. It stays on the screen as it is. An open menu of it closes;
    /// neither it nor anything in it reports what the user does; and writes of
    /// parts of its record are passed over, until this op brings a whole one.
    /// What acts on it instead (a message to a page, a scroll to a row) is
    /// refused with [`OpError::BadRecord`]. A control in it that the user
    /// changed shows again what it did before once the widget is healed, or
    /// what the client writes to it until then.
    /// That must have every part that was refused or passed over, and the rows
    /// in full. If it is refused too, the widget is shown as disabled until
    /// one is accepted. Added in version 26.
    SetRecord {
        id: NodeId,
        subject: u64,
        maybe: bool,
        props: Vec<(String, composite::Value)>,
        menu: Vec<MenuEntrySpec>,
    },
    /// An op of a named batch that a host could not decode, in its place: it
    /// is refused with [`OpError::Unreadable`]. `op` is its name, `prop` the
    /// composite prop it writes, and `node`, `window` and `request` what it is
    /// about, each as far as it can be read. Where that does not tell whether
    /// it is a part of a widget's record, or of which widget's, every widget
    /// with a record that the batch writes to is stale ([`Op::SetRecord`]).
    /// Added in version 26.
    Unreadable {
        op: String,
        prop: Option<String>,
        node: Option<NodeId>,
        window: Option<WindowId>,
        request: Option<u64>,
        error: String,
    },
    /// Remove all that the client has in the node `id`, in every slot of a
    /// composite, and the nodes `also` that are there then: all as
    /// [`Op::RemoveNode`] does, and `id` stays. For a client that is not sure
    /// what arrived and makes the content anew: it need not know what is in
    /// `id`, and one of `also` that is not there is no error. (`also` is for
    /// nodes made for `id` that were perhaps never put in, and must not name
    /// one that `id` is in.) A view in a row of a list or a table stays until
    /// its cell is released ([`NodeEventKind::CellsReleased`]). Added in
    /// version 26.
    RemoveChildren {
        id: NodeId,
        also: Vec<NodeId>,
    },
}

/// The names of the ops, as JSON has them.
pub(crate) const OP_NAMES: [&str; 38] = [
    "AnswerDownload",
    "CancelDownload",
    "EndDownloads",
    "Batch",
    "SetRecord",
    "Unreadable",
    "Announce",
    "CreateNode",
    "SetProp",
    "SetStyle",
    "InsertChild",
    "RemoveNode",
    "RemoveChildren",
    "Listen",
    "OpenWindow",
    "CloseWindow",
    "StartTimer",
    "StopTimer",
    "SetText",
    "Focus",
    "SetCompositeProp",
    "InsertSlotChild",
    "SetTheme",
    "ShowAlert",
    "ShowFileDialog",
    "ShowDialog",
    "CloseDialog",
    "ShowToast",
    "SetCommands",
    "SetCommandState",
    "SetToolbar",
    "SetContextMenu",
    "SetWindowTitle",
    "SetWindowAppearance",
    "FocusWindow",
    "UpdateCells",
    "AttachCell",
    "RegisterFont",
];

impl Op {
    /// The op's name, `"Op::SetProp"`, for errors and logs.
    pub fn name(&self) -> &'static str {
        match self {
            Op::AnswerDownload { .. } => "Op::AnswerDownload",
            Op::CancelDownload { .. } => "Op::CancelDownload",
            Op::EndDownloads => "Op::EndDownloads",
            Op::Batch { .. } => "Op::Batch",
            Op::SetRecord { .. } => "Op::SetRecord",
            Op::Unreadable { .. } => "Op::Unreadable",
            Op::Announce { .. } => "Op::Announce",
            Op::CreateNode { .. } => "Op::CreateNode",
            Op::SetProp { .. } => "Op::SetProp",
            Op::SetStyle { .. } => "Op::SetStyle",
            Op::InsertChild { .. } => "Op::InsertChild",
            Op::RemoveNode { .. } => "Op::RemoveNode",
            Op::RemoveChildren { .. } => "Op::RemoveChildren",
            Op::Listen { .. } => "Op::Listen",
            Op::OpenWindow { .. } => "Op::OpenWindow",
            Op::CloseWindow { .. } => "Op::CloseWindow",
            Op::StartTimer { .. } => "Op::StartTimer",
            Op::StopTimer { .. } => "Op::StopTimer",
            Op::SetText { .. } => "Op::SetText",
            Op::Focus { .. } => "Op::Focus",
            Op::SetCompositeProp { .. } => "Op::SetCompositeProp",
            Op::InsertSlotChild { .. } => "Op::InsertSlotChild",
            Op::SetTheme { .. } => "Op::SetTheme",
            Op::ShowAlert { .. } => "Op::ShowAlert",
            Op::ShowFileDialog { .. } => "Op::ShowFileDialog",
            Op::ShowDialog { .. } => "Op::ShowDialog",
            Op::CloseDialog { .. } => "Op::CloseDialog",
            Op::ShowToast { .. } => "Op::ShowToast",
            Op::SetCommands { .. } => "Op::SetCommands",
            Op::SetCommandState { .. } => "Op::SetCommandState",
            Op::SetToolbar { .. } => "Op::SetToolbar",
            Op::SetContextMenu { .. } => "Op::SetContextMenu",
            Op::SetWindowTitle { .. } => "Op::SetWindowTitle",
            Op::SetWindowAppearance { .. } => "Op::SetWindowAppearance",
            Op::FocusWindow { .. } => "Op::FocusWindow",
            Op::UpdateCells { .. } => "Op::UpdateCells",
            Op::AttachCell { .. } => "Op::AttachCell",
            Op::RegisterFont { .. } => "Op::RegisterFont",
        }
    }
}

/// Something that happened, reported to the client.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum AppEvent {
    /// A node the client listens to reported an event. `seq` numbers the
    /// node's text edits: it is the count of [`NodeEventKind::TextChanged`]
    /// events the node has had, including this one (see [`Op::SetText`]).
    /// `subject` is the last number the client gave the node
    /// ([`Op::SetRecord`], or the prop `subject` of a kind without a record) when the core produced the event, and 0
    /// before the first: where the client has sent another since, the event is
    /// of what the node stood for before.
    Node {
        id: NodeId,
        seq: u64,
        subject: u64,
        kind: NodeEventKind,
    },
    /// A window opened with [`Op::OpenWindow`] reported an event.
    Window {
        window: WindowId,
        kind: WindowEventKind,
    },
    /// A timer started with [`Op::StartTimer`] fired.
    Timer { id: u64 },
    /// The core refused an op of a batch that was posted through a
    /// [`UiHandle`](crate::runtime::UiHandle), or that has a name
    /// ([`Op::Batch`]). `op` is its place in the batch as it was sent, from 0
    /// (an [`Op::Batch`] is op 0, and stands for the whole batch). In a batch
    /// with a name only that op was skipped; without one, those after it too.
    ///
    /// `node` and `request` are what the op was about, if it was about one. An
    /// op that fails only because a node or window was refused is not told by
    /// itself: `lost` counts those of the batch, unless it asked for an answer
    /// (a request). `stale` names the widgets that are stale for this refusal
    /// when the batch is through ([`Op::SetRecord`]). `name` is the op's own
    /// (`"SetProp"`), or what could be read of it.
    ///
    /// All but `error` were added in version 26.
    Rejected {
        error: OpError,
        batch: Option<BatchId>,
        op: u32,
        node: Option<NodeId>,
        request: Option<u64>,
        lost: u32,
        stale: Vec<NodeId>,
        name: String,
    },
    /// The alert shown with [`Op::ShowAlert`] `id` was answered: the
    /// chosen button's index (`None`: closed without one), and whether its
    /// "Don't ask again" box was checked. Version 16, as are the events
    /// after it.
    Alert {
        id: u64,
        button: Option<usize>,
        suppressed: bool,
    },
    /// The file panel of [`Op::ShowFileDialog`] `id` closed; no paths:
    /// cancelled. Each path crosses the wire as a [`NativePath`], so a
    /// file name that is not valid Unicode arrives intact.
    FileDialog {
        id: u64,
        #[cfg_attr(feature = "wire", serde(with = "native_path::paths"))]
        paths: Vec<PathBuf>,
    },
    /// The dialog of [`Op::ShowDialog`] `id` closed: the chosen action's
    /// index (`None`: dismissed without one).
    Dialog { id: u64, action: Option<usize> },
    /// The user invoked command `id` from a menu, a shortcut or the
    /// toolbar. `callback` is the registration as it was shown: an open
    /// menu is a snapshot. `row_menu` is there when it was chosen in the menu
    /// of rows of a list, a table or a sidebar, and in no other case.
    Command {
        id: String,
        callback: CallbackId,
        window: Option<WindowId>,
        row_menu: Option<RowMenuChoice>,
    },
    /// Nothing can invoke these callbacks any more; the client may drop
    /// them. Each id is retired once.
    CallbacksRetired { callbacks: Vec<CallbackId> },
    /// The user edited toolbar search field `item`.
    ToolbarSearch {
        window: WindowId,
        item: String,
        text: String,
    },
    /// The user picked option `selected` of toolbar choice `item`.
    ToolbarChoice {
        window: WindowId,
        item: String,
        selected: usize,
    },
    /// The user chose toast `id`'s action.
    ToastAction {
        window: WindowId,
        id: String,
        callback: CallbackId,
    },
    /// An event the encoder could not encode, delivered in its place so the
    /// rest of its batch still arrives: `event` names its variant
    /// (`"FileDialog"`, ...) and `error` says why. A binding should log it:
    /// it is a bug in the core.
    Undeliverable { event: String, error: String },
}

impl AppEvent {
    /// The variant's name, as in its `Debug` output (`"FileDialog"`).
    pub fn variant_name(&self) -> String {
        let debug = format!("{self:?}");
        debug
            .split([' ', '{', '('])
            .next()
            .unwrap_or_default()
            .to_owned()
    }

    /// `events` with every event that `encodes` refuses replaced by an
    /// [`AppEvent::Undeliverable`] naming it and the error, so one event
    /// that cannot be encoded never costs its batch. Borrows when every
    /// event encodes.
    pub fn deliverable<E: std::fmt::Display>(
        events: &[AppEvent],
        mut encodes: impl FnMut(&AppEvent) -> Result<(), E>,
    ) -> std::borrow::Cow<'_, [AppEvent]> {
        let failures: Vec<(usize, String)> = events
            .iter()
            .enumerate()
            .filter_map(|(i, e)| encodes(e).err().map(|err| (i, err.to_string())))
            .collect();
        if failures.is_empty() {
            return std::borrow::Cow::Borrowed(events);
        }
        let mut out = events.to_vec();
        for (i, error) in failures {
            let event = out[i].variant_name();
            out[i] = AppEvent::Undeliverable { event, error };
        }
        std::borrow::Cow::Owned(out)
    }
}

/// A web download awaiting a decision from the client. Boxed in
/// [`NodeEventKind`] so the request strings only cost space on a download.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct DownloadInfo {
    pub download: u64,
    pub url: String,
    pub name: String,
    pub mime: String,
    pub size: Option<u64>,
    pub origin: Option<String>,
    pub trusted: bool,
    pub user_initiated: Option<bool>,
}

/// What happened to a node. See the matching [`Event`] variants.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum NodeEventKind {
    Clicked,
    /// The user edited the text; `composing` while an input method has
    /// marked text.
    TextChanged {
        text: String,
        composing: bool,
    },
    Submitted,
    Toggled(bool),
    ValueChanged(f64),
    SelectionChanged(usize),
    HoverChanged(bool),
    FocusChanged(bool),
    KeyDown {
        key: Key,
        modifiers: Modifiers,
    },
    /// A composite's primary action: a button pressed, a banner's or empty
    /// state's action chosen.
    Invoked,
    /// A list's selection changed: the selected rows' keys.
    Selected(Vec<String>),
    /// A list's rows were opened (double click, Return): their keys.
    Activated(Vec<String>),
    /// The user dismissed a composite (a banner's close button).
    Dismissed,
    /// The user moved a split view's divider or collapsed a pane.
    SplitChanged(crate::protocol::SplitChange),
    /// A web view committed a navigation: it now shows this URL.
    Navigated(String),
    /// A web view's page title changed.
    TitleChanged(String),
    /// A web view's page posted a message to the host.
    Message(String),
    /// A web view could not load a page, or lost the one it showed (see
    /// [`Event::WebViewLoadFailed`]).
    LoadFailed {
        url: String,
        reason: crate::protocol::WebViewFailureReason,
        detail: String,
    },
    /// A pointer event on a surface or cell grid that listens with
    /// [`EventMask::POINTER`]; `id` in it is the node's widget. Version
    /// 16, as are the events after it.
    Pointer(PointerEvent),
    /// A date picker's value changed.
    DateChanged(DateTime),
    /// A colour well's colour changed; `committed`: final, not live.
    ColorChanged {
        color: Rgba,
        committed: bool,
    },
    /// The user asked a table to sort by column `column`, in `direction`
    /// (the core picked it). The client sorts and sends the new order.
    SortRequested {
        column: String,
        direction: SortDirection,
    },
    /// The user resized or moved a table's columns: every column, in
    /// display order.
    ColumnsChanged(Vec<ColumnLayout>),
    /// Build these hosted cells, each with the factory named.
    CellsWanted(Vec<CellRequest>),
    /// Dispose of these cells' content: once per cell of a `CellsWanted`,
    /// whether it was attached, came too late or never came, and before
    /// the factory's retirement.
    CellsReleased(Vec<CellKey>),
    /// What the user did to a cell grid, for its program.
    CellInput(CellInput),
    /// A cell grid now has room for this many whole cells.
    CellsResized {
        columns: u16,
        rows: u16,
    },
    /// The user chose Clear in a cell grid's standard menu: its screen and
    /// history are empty now. A client that keeps a screen of its own
    /// empties it and sends a whole frame, since what it had sent before
    /// it heard of this is written over an empty screen.
    CellsCleared,
    /// An assistive client set the adjustable value of a surface with an
    /// [`Prop::AccessibilityRange`] to this, within the range and on its
    /// step. The client applies it and sends the new range. Listened for
    /// with [`EventMask::VALUE`].
    AccessibilityAdjusted(f64),
    /// The context menu of a list, a table or a sidebar
    /// ([`Op::SetContextMenu`]) opens for the rows with these keys, in row
    /// order. Always sent, before any [`AppEvent::Command`] of that menu.
    RowMenuShown(Vec<String>),
    DownloadRequested(Box<DownloadInfo>),
    DownloadChanged {
        download: u64,
        state: crate::protocol::WebDownloadState,
    },
    /// Downloads that a web view's page asked for and that will not come.
    DownloadsMissed(Box<crate::protocol::DownloadsMissed>),
}

/// What happened to a window. See the matching [`Event`] variants.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum WindowEventKind {
    /// The user asked to close the window. It stays open until the client
    /// sends [`Op::CloseWindow`].
    CloseRequested,
    Resized {
        width: f32,
        height: f32,
    },
    AppearanceChanged(Appearance),
    ScaleChanged(f32),
}

/// Why an op failed. Ops before the failing one in a batch stay applied;
/// the failing one and those after it are not applied.
#[derive(Clone, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum OpError {
    /// No live node has this id.
    UnknownNode(NodeId),
    /// The id is in use, or was used before (ids are never reused).
    DuplicateNode(NodeId),
    /// The id is in the range reserved for the builder layer: the node, if
    /// any, belongs to the Rust builders and ops cannot create or touch it.
    ReservedId(NodeId),
    /// No open window has this id.
    UnknownWindow(WindowId),
    /// The window id is in use, or was used before.
    DuplicateWindow(WindowId),
    /// `child` is attached somewhere other than `parent`, is a window root,
    /// or is `parent` or one of its ancestors.
    CannotInsert { parent: NodeId, child: NodeId },
    /// `before` is not a child of `parent`.
    NotAChild { parent: NodeId, child: NodeId },
    /// A window root must be a detached node.
    RootNotDetached(NodeId),
    /// A window's root cannot be removed; close the window instead.
    IsWindowRoot(NodeId),
    /// A timer needs a non-zero duration.
    ZeroDuration,
    /// The timer id is already running.
    DuplicateTimer(u64),
    /// The window belongs to the Rust builders, not to the ops client.
    WindowNotOwned(WindowId),
    /// The app is quitting or has quit; the batch was not applied.
    Quitting,
    /// No composite kind is registered with this tag.
    UnknownComposite(composite::CompositeKind),
    /// The op needs a composite node and this one is not.
    NotAComposite(NodeId),
    /// The composite's kind declares no prop of this name.
    UnknownProp { id: NodeId, name: String },
    /// The value does not have the prop's declared type.
    BadPropValue { id: NodeId, name: String },
    /// The composite's kind declares no slot of this name (or no slot at
    /// all, for an [`Op::InsertChild`]).
    UnknownSlot { id: NodeId, slot: String },
    /// Composites and themes need the runtime ([`UiCore`](crate::runtime::UiCore));
    /// a standalone [`Ui`] has no reactive layer to expand them with.
    NeedsRuntime(NodeId),
    /// No registered command has this id (version 16, as are the errors
    /// after it).
    UnknownCommand(String),
    /// An alert, file panel or dialog id is in use, or was used before.
    DuplicateRequest(u64),
    /// The op needs a node of kind `expected` ([`Op::UpdateCells`] a cell
    /// grid).
    WrongKind { id: NodeId, expected: NodeKind },
    /// This tree does not carry out the op (named): a standalone [`Ui`]
    /// has no shell, or this build does not implement it yet.
    Unsupported(String),
    /// [`Op::RegisterFont`] failed: `reason` says why (see
    /// [`FontError`](crate::fonts::FontError)). Added in version 17.
    Font { family: String, reason: String },
    /// An [`Op::Batch`] that is not the first of its batch, or whose number
    /// was used or passed, or whose generation another one has followed.
    /// Added in version 26.
    BadBatch(String),
    /// An [`Op::SetRecord`] that is no whole record: a part is missing or
    /// there twice, or the kind has none. Also an op that acts on a widget
    /// whose own record was refused. Added in version 26.
    BadRecord(String),
    /// The host could not decode the op ([`Op::Unreadable`]). Added in
    /// version 26.
    Unreadable(String),
    /// The window stays open: one that the same batch was to open before was
    /// refused, and this one may be the only one left. Added in version 26.
    WindowKept(WindowId),
}

impl fmt::Display for OpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpError::UnknownNode(id) => write!(f, "no node {id:?}"),
            OpError::DuplicateNode(id) => write!(f, "node {id:?} already exists or existed"),
            OpError::ReservedId(id) => write!(f, "node {id:?} is in the reserved range"),
            OpError::UnknownWindow(w) => write!(f, "no open window {w:?}"),
            OpError::DuplicateWindow(w) => write!(f, "window {w:?} already exists or existed"),
            OpError::CannotInsert { parent, child } => {
                write!(f, "cannot insert {child:?} into {parent:?}")
            }
            OpError::NotAChild { parent, child } => {
                write!(f, "{child:?} is not a child of {parent:?}")
            }
            OpError::RootNotDetached(id) => write!(f, "window root {id:?} is not detached"),
            OpError::IsWindowRoot(id) => write!(f, "{id:?} is a window root"),
            OpError::ZeroDuration => f.write_str("timer duration must be non-zero"),
            OpError::DuplicateTimer(id) => write!(f, "timer {id} is already running"),
            OpError::WindowNotOwned(w) => write!(f, "window {w:?} belongs to the builders"),
            OpError::Quitting => f.write_str("the app is quitting or has quit"),
            OpError::UnknownComposite(kind) => write!(f, "no composite kind {kind:?}"),
            OpError::NotAComposite(id) => write!(f, "{id:?} is not a composite"),
            OpError::UnknownProp { id, name } => write!(f, "{id:?} has no prop {name:?}"),
            OpError::BadPropValue { id, name } => {
                write!(f, "wrong type of value for prop {name:?} of {id:?}")
            }
            OpError::UnknownSlot { id, slot } => write!(f, "{id:?} has no slot {slot:?}"),
            OpError::NeedsRuntime(id) => {
                write!(f, "{id:?}: composites and themes need the runtime")
            }
            OpError::UnknownCommand(id) => write!(f, "no command {id:?}"),
            OpError::DuplicateRequest(id) => {
                write!(f, "request {id} already exists or existed")
            }
            OpError::WrongKind { id, expected } => {
                write!(f, "{id:?} is not a {expected:?}")
            }
            OpError::Unsupported(op) => write!(f, "{op} is not supported here"),
            OpError::Font { family, reason } => {
                write!(f, "cannot register font family {family:?}: {reason}")
            }
            OpError::BadBatch(why) => write!(f, "bad batch: {why}"),
            OpError::BadRecord(why) => write!(f, "not a whole record: {why}"),
            OpError::Unreadable(why) => write!(f, "cannot read the op: {why}"),
            OpError::WindowKept(window) => write!(
                f,
                "window {window:?} stays open, as the one before it was refused"
            ),
        }
    }
}

impl std::error::Error for OpError {}

/// A standalone tree: ops in, mutations and app events out. Embedders that
/// run their own reactive layer (bindings, tests, record and replay) drive
/// one directly; inside a running app, use
/// [`UiHandle`](crate::runtime::UiHandle).
pub struct Ui {
    tree: Tree,
}

impl Default for Ui {
    fn default() -> Self {
        Self::new()
    }
}

impl Ui {
    /// An empty tree using the heuristic text measurer.
    pub fn new() -> Self {
        Self { tree: Tree::new() }
    }

    /// Install the backend's text measurer.
    pub fn set_measurer(&mut self, measurer: impl TextMeasurer + 'static) {
        self.tree.measurer = std::rc::Rc::new(measurer);
    }

    /// Apply a batch of ops in order, stopping at the first that fails.
    pub fn apply(&mut self, ops: &[Op]) -> Result<(), OpError> {
        for op in ops {
            self.tree.apply_client_op(op.clone())?;
        }
        Ok(())
    }

    /// Feed a backend event in; returns what the client should hear.
    /// Mutations the event causes (frames after a resize, say) are returned
    /// by the next [`Ui::take_mutations`].
    pub fn handle_event(&mut self, event: Event) -> Vec<AppEvent> {
        let mut out = Vec::new();
        self.tree.client_event(event, &mut out);
        out
    }

    /// Lay out what changed and drain the mutation batch for the backend.
    pub fn take_mutations(&mut self) -> Vec<Mutation> {
        self.tree.finish()
    }

    /// The widget of a node, once it has one.
    pub fn widget(&self, id: NodeId) -> Option<WidgetId> {
        self.tree.widget(id)
    }

    /// The node behind a widget.
    pub fn node_of(&self, widget: WidgetId) -> Option<NodeId> {
        self.tree.node_of(widget)
    }
}
