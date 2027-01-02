//! The core ↔ backend protocol.
//!
//! The core owns the widget tree, reactivity, and layout. Backends own native
//! resources and the platform event loop. All communication happens through
//! two plain data types:
//!
//! * [`Mutation`] — instructions from core to backend ("create a button",
//!   "move widget 7 to this frame").
//! * [`Event`] — notifications from backend to core ("button 7 was clicked",
//!   "the window resized").
//!
//! Backends hold **no layout logic and no widget hierarchy** beyond a flat
//! `WidgetId → native handle` map plus each widget's native parent. The core
//! computes every widget's frame centrally with the same layout engine on all
//! platforms.
//!
//! See `docs/BACKEND_CONTRACT.md` for the full behavioral contract.

use std::fmt;
use std::path::PathBuf;

mod cells;
mod pickers;
mod table;
mod untold;
pub use cells::*;
pub use pickers::*;
pub use table::*;
pub use untold::UntoldValues;

/// Identifies a native widget. Allocated by the core; never reused.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct WidgetId(pub u64);

/// Identifies a window. Allocated by the core; never reused.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct WindowId(pub u32);

impl fmt::Display for WidgetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// The set of native widgets a backend must provide. Deliberately small: each
/// maps to a first-class control on every target platform.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum WidgetKind {
    /// Static text. AppKit: `NSTextField` (label config). GTK: `GtkLabel`.
    /// Win32: `STATIC`.
    Label,
    /// Push button. AppKit: `NSButton`. GTK: `GtkButton`. Win32: `BUTTON`.
    Button,
    /// Single-line text entry. AppKit: `NSTextField`. GTK: `GtkEntry`.
    /// Win32: `EDIT`.
    TextInput,
    /// Checkbox with built-in label. AppKit: `NSButton` (checkbox style).
    /// GTK: `GtkCheckButton`. Win32: `BUTTON` with `BS_AUTOCHECKBOX`.
    Checkbox,
    /// Horizontal slider. AppKit: `NSSlider`. GTK: `GtkScale`.
    /// Win32: `msctls_trackbar32`.
    Slider,
    /// Scrollable viewport with a single content area that child widgets are
    /// placed into. AppKit: `NSScrollView`. GTK: `GtkScrolledWindow` +
    /// `GtkFixed`. Win32: custom child window with scroll bars.
    Scroll,
    /// Multi-line editable text. AppKit: `NSTextView` in an `NSScrollView`.
    /// GTK: `GtkTextView` in a `GtkScrolledWindow`. Win32: `EDIT` with
    /// `ES_MULTILINE`.
    TextArea,
    /// Image loaded from a file path. AppKit: layer-backed `NSView`. GTK:
    /// `GtkPicture`. Win32: `STATIC` with a WIC-decoded, pre-scaled bitmap.
    Image,
    /// Horizontal progress bar, determinate or indeterminate. AppKit:
    /// `NSProgressIndicator` (bar style). GTK: `GtkProgressBar`. Win32:
    /// `msctls_progress32`.
    ProgressBar,
    /// Drop-down list of exclusive options. AppKit: `NSPopUpButton`. GTK:
    /// `GtkDropDown`. Win32: `COMBOBOX` with `CBS_DROPDOWNLIST`.
    Select,
    /// Bare on/off toggle with no built-in label. AppKit: `NSSwitch`. GTK:
    /// `GtkSwitch`. Win32: `BUTTON` with `BS_AUTOCHECKBOX` and empty text
    /// (documented fallback — Win32 has no native switch control).
    Switch,
    /// Vertical stack of mutually exclusive radio buttons — ONE logical
    /// widget with one id. Selection follows the same clamping rules as
    /// `Select`. AppKit: radio-style `NSButton`s in a dedicated container
    /// view. GTK: grouped `GtkCheckButton`s in a `GtkFixed`. Win32:
    /// owner-managed `BS_RADIOBUTTON` children.
    RadioGroup,
    /// Editable numeric field with increment/decrement arrows (a spin box).
    /// AppKit: `NSTextField` + `NSStepper` composite. GTK: `GtkSpinButton`.
    /// Win32: `EDIT` + `msctls_updown32` buddy.
    NumberInput,
    /// Thin separator line. Orientation is inferred from the frame at
    /// `SetFrame` time: width >= height is horizontal, else vertical.
    /// AppKit: `NSBox` (separator). GTK: `GtkSeparator`. Win32: `STATIC`
    /// with `SS_ETCHEDHORZ`/`SS_ETCHEDVERT`.
    Divider,
    /// Renderable container which may paint a color, border, radius, or material.
    Surface,
    /// Single-line password entry.
    SecureInput,
    /// A vector path with a fill and a stroke ([`Prop::Path`],
    /// [`Prop::Fill`], [`Prop::Stroke`]), drawn scaled to its frame: the
    /// themed tier's checkmarks, chevrons, radio dots and thumbs. A leaf.
    /// AppKit: `CAShapeLayer`. GTK: snapshot drawing. Win32: Direct2D.
    Shape,
    /// Two or three side-by-side panes separated by draggable dividers
    /// ([`Prop::SplitPanes`]). Each pane is a native container: widgets
    /// placed in pane `i` have the parent [`NativeParent::SplitPane`].
    /// AppKit: `NSSplitView` (or `NSSplitViewController` items). GTK:
    /// nested `GtkPaned`, or `AdwNavigationSplitView`/`AdwOverlaySplitView`.
    /// Win32: a drawn divider host. See "Split view" in the contract.
    SplitView,
    /// An embedded web page ([`Prop::Url`]), with a navigation policy the
    /// core answers and a string message channel to its JavaScript. A leaf.
    /// AppKit: `WKWebView`. Win32: WebView2 (Evergreen). GTK: WebKitGTK 6.
    /// See "Web view" in the contract.
    WebView,
    /// Read-only, monospaced, append-only text: a log. Text arrives with
    /// [`Mutation::AppendText`]; [`Prop::MaxLines`] caps it by dropping the
    /// oldest lines and [`Prop::FollowTail`] keeps the newest line in view.
    /// A leaf with its own scrolling. AppKit: `NSTextView` in an
    /// `NSScrollView`. GTK: `GtkTextView`. Win32: a read-only `EDIT` or
    /// RichEdit control. See "Log view" in the contract.
    LogView,
    /// A list or table whose rows are data ([`Prop::TableModel`],
    /// [`Mutation::EditRows`], [`Mutation::PutRows`]): the backend asks for
    /// the rows it is about to show and draws their cells natively; only
    /// an app's own views in cells are widgets, under
    /// [`NativeParent::TableCell`]. AppKit: `NSTableView`. GTK:
    /// `GtkListView`, `GtkColumnView`. Win32: drawn in one window. Needs
    /// `Capabilities::tables`. See "Tables" in the contract. Protocol
    /// version 16.
    Table,
    /// A date, a time or both ([`Prop::DateValue`], [`Prop::DateParts`],
    /// [`Prop::DateStyle`]), reporting [`Event::DateChanged`]. AppKit:
    /// `NSDatePicker`. GTK: `GtkCalendar` for a calendar. Needs
    /// `Capabilities::date_picker` (`DateStyle::Field`) or
    /// `Capabilities::calendar` (`DateStyle::Calendar`); without them the
    /// core draws one. Protocol version 16.
    DatePicker,
    /// A colour well that opens the platform's colour panel
    /// ([`Prop::WellColor`]), reporting [`Event::ColorChanged`]. AppKit:
    /// `NSColorWell`. GTK: `GtkColorDialogButton`. Needs
    /// `Capabilities::color_well`; without it the core draws one. Protocol
    /// version 16.
    ColorWell,
    /// A grid of character cells with a history, for a terminal's screen
    /// ([`Mutation::UpdateCells`]), reporting typed text, composition and
    /// keys. Drawn by each backend in one view. Needs
    /// `Capabilities::cell_grid`; without it the core shows read-only
    /// text. See "Cell grids" in the contract. Protocol version 16.
    CellGrid,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum Material {
    Glass,
    Sidebar,
    Popover,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum WindowBackground {
    #[default]
    Default,
    Solid(ColorValue),
    Glass,
}

/// Whether opening a window activates the app: brings it forward, taking
/// the keyboard from the app the user is in. Set with
/// [`Window::activation`](crate::app::Window::activation). See "Window focus
/// and activation" in `docs/BACKEND_CONTRACT.md`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum WindowActivation {
    /// The windows of the app's launch activate it, and every window of an
    /// [`ActivationPolicy::Accessory`] app. A window a regular app opens
    /// later does not: it may come from background work. The default.
    #[default]
    Auto,
    /// Opening the window activates the app, within what the platform
    /// allows. An [`ActivationPolicy::Prohibited`] app is never activated.
    Always,
    /// Opening the window never activates the app. It still opens in front
    /// and focused when the app is already the active one.
    Never,
}

/// What the user may do to a window: resize, minimise, zoom and close it.
/// Set with [`Window::resizable`](crate::app::Window::resizable) and its
/// siblings; everything is on by default. What is off is off by every path:
/// the window's edges and title-bar buttons, the menus, the keyboard and
/// assistive technology. The app itself is not bound by it: it can always
/// close the window. See "Window controls" in `docs/BACKEND_CONTRACT.md`.
///
/// ```
/// use aluminium_core::protocol::WindowControls;
/// let fixed = WindowControls::ALL.resizable(false);
/// assert!(!fixed.effective().zoomable, "a window of fixed size cannot be zoomed");
/// assert!(fixed.closable);
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct WindowControls {
    /// The user can change its size: drag its edges, tile or snap it to
    /// part of the screen.
    pub resizable: bool,
    /// The user can minimise it.
    pub minimizable: bool,
    /// The user can zoom or maximise it, or put it in full screen. Never
    /// on in a window that is not `resizable`, as sent by the core.
    pub zoomable: bool,
    /// The user can close it.
    pub closable: bool,
}

impl WindowControls {
    /// Everything on: the default.
    pub const ALL: Self = Self {
        resizable: true,
        minimizable: true,
        zoomable: true,
        closable: true,
    };

    /// Whether the user can resize the window.
    pub fn resizable(mut self, on: bool) -> Self {
        self.resizable = on;
        self
    }

    /// Whether the user can minimise the window.
    pub fn minimizable(mut self, on: bool) -> Self {
        self.minimizable = on;
        self
    }

    /// Whether the user can zoom or maximise the window, or put it in full
    /// screen. Has no effect in a window that is not resizable.
    pub fn zoomable(mut self, on: bool) -> Self {
        self.zoomable = on;
        self
    }

    /// Whether the user can close the window.
    pub fn closable(mut self, on: bool) -> Self {
        self.closable = on;
        self
    }

    /// These controls as they apply: a window of fixed size is not
    /// zoomable, whatever its field says.
    pub fn effective(self) -> Self {
        Self {
            zoomable: self.zoomable && self.resizable,
            ..self
        }
    }
}

impl Default for WindowControls {
    fn default() -> Self {
        Self::ALL
    }
}

/// Where a window opens. Set with
/// [`Window::placement`](crate::app::Window::placement). A frame restored
/// under the window's `autosave` name comes first: the user put the window
/// there. See "Window placement" in `docs/BACKEND_CONTRACT.md`.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum WindowPlacement {
    /// Where the platform puts a new window. The default.
    #[default]
    Auto,
    /// In the middle of the display's work area (the display less its menu
    /// bar, Dock or taskbar). The display, here and for `At`, is the one
    /// holding the app's key window, or, with none, the primary display.
    Centered,
    /// With its top-left corner, title bar included, `x` points right of
    /// and `y` points below the top-left corner of the display's work area.
    /// A window that would leave the work area, even in part, is moved back
    /// just inside it.
    At { x: f32, y: f32 },
    /// Hanging from status item `id`, as its popover: below the item in a
    /// menu bar or a tray at the top of the display, above it in a taskbar
    /// at the bottom, its leading edge at the item's, kept inside the work
    /// area. A window placed so is transient: the backend sends
    /// `WindowCloseRequested` when it stops being the key (active) window,
    /// even when it is not closable, and the core decides. Where the item
    /// cannot be found (it is hidden, or the platform does not say where
    /// it is) the window is `Centered`. Needs only
    /// [`Capabilities::status_items`], not `window_placement`; with
    /// [`Capabilities::status_item_popover`] the window is shown as the
    /// item's popover. See "Status item popovers" in
    /// `docs/BACKEND_CONTRACT.md`. Added in version 14.
    StatusItem { id: StatusItemId },
}

/// How urgent an announcement is ([`announce_with`](crate::view::announce_with),
/// `Mutation::Announce`). Added in version 24.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum AnnouncementPriority {
    /// Read after what the screen reader is reading: a saved file, a
    /// finished task.
    #[default]
    Polite,
    /// Read as soon as the screen reader can, before what waits. Only for
    /// what the user has to hear now, such as a lost connection.
    Assertive,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum WindowAppearance {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum Appearance {
    #[default]
    Light,
    Dark,
}

/// The family a text element draws in.
///
/// The first three are the platform's own fonts. [`FontFamily::Named`]
/// is a family the app registered ([`crate::fonts`]); one nobody
/// registered draws and measures as `System`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum FontFamily {
    #[default]
    System,
    Mono,
    /// System UI font with tabular numeral advances.
    MonoDigits,
    /// A family registered by name with
    /// [`fonts::register_font`](crate::fonts::register_font). On the wire
    /// it is the family's name. Until the family is registered it draws
    /// and measures as [`FontFamily::System`] (a debug build warns once);
    /// a registration made later re-lays out the text that uses it. Added
    /// in version 17.
    Named(crate::fonts::FamilyId),
}

impl FontFamily {
    /// The registered family `name` ([`FontFamily::Named`]).
    pub fn named(name: &str) -> Self {
        FontFamily::Named(crate::fonts::FamilyId::new(name))
    }
}

/// Which figures (digits) text draws with.
///
/// `Proportional` is every font's default. `Tabular` gives every digit the
/// same advance, so columns of numbers line up and a changing number keeps
/// its width. For a registered family, Win32 (GDI) draws tabular figures
/// with the family's tabular static instance (a face whose name says
/// `Tnum`, see [`crate::fonts`]); the other backends turn on the OpenType
/// `tnum` feature. The platform's own fonts take it as
/// [`FontFamily::MonoDigits`] does. Added in version 17.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum Figures {
    #[default]
    Proportional,
    Tabular,
}

/// How an [`WidgetKind::Image`] scales into its frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum ImageFit {
    /// Scale preserving aspect ratio so the whole image fits (letterboxed).
    #[default]
    Contain,
    /// Scale preserving aspect ratio so the frame is covered (cropped).
    Cover,
    /// Scale each axis independently to fill the frame exactly.
    Stretch,
}

/// Which native file panel to present.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum FileDialogKind {
    Open,
    Save,
}

/// Options shared by native open and save panels.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct FileDialogOptions {
    pub title: String,
    /// Filename extensions without a leading dot (a leading dot is accepted
    /// and stripped by native backends).
    pub allowed_extensions: Vec<String>,
    /// Initial filename for save panels. Ignored by open panels.
    pub default_filename: Option<String>,
    /// Open panels: the user may choose several items. Ignored by save
    /// panels. A backend without [`Capabilities::file_dialog_multiple`]
    /// lets the user choose one.
    pub multiple: bool,
    /// Open panels: the user chooses directories instead of files
    /// ([`Capabilities::file_dialog_directories`]). `allowed_extensions` is
    /// then ignored. Ignored by save panels.
    pub directories: bool,
    /// App-modal (the default) or a sheet on the requesting window.
    pub presentation: DialogPresentation,
    /// Additional explanation where the platform supports it.
    #[cfg_attr(feature = "wire", serde(default))]
    pub message: Option<String>,
}

impl FileDialogOptions {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    pub fn allowed_extensions(
        mut self,
        extensions: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.allowed_extensions = extensions.into_iter().map(Into::into).collect();
        self
    }

    pub fn default_filename(mut self, filename: impl Into<String>) -> Self {
        self.default_filename = Some(filename.into());
        self
    }

    /// Let the user choose several items in an open panel.
    pub fn multiple(mut self, multiple: bool) -> Self {
        self.multiple = multiple;
        self
    }

    /// Choose directories instead of files in an open panel.
    pub fn directories(mut self, directories: bool) -> Self {
        self.directories = directories;
        self
    }

    pub fn presentation(mut self, presentation: DialogPresentation) -> Self {
        self.presentation = presentation;
        self
    }
}

/// Horizontal text alignment within a label's frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum TextAlign {
    #[default]
    Start,
    Center,
    End,
}

/// 8-bit RGBA color.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
}

/// A platform colour that the backend resolves itself, so it follows the
/// system's light/dark appearance, accent colour and contrast settings.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum SystemColor {
    /// Primary text.
    Label,
    /// Secondary text, such as captions and subtitles.
    SecondaryLabel,
    /// Tertiary text, such as disabled or de-emphasised labels.
    TertiaryLabel,
    /// Placeholder text in empty inputs.
    PlaceholderText,
    /// Link text, and the accent used as a text colour: text and glyphs
    /// in the accent hue on the window or a control background (a link, a
    /// plain button's title, an accent-tinted label). Unlike
    /// [`SystemColor::Accent`], which is a fill, it is tuned to read as
    /// text on the window in each appearance (AppKit `linkColor`, WinUI
    /// `AccentTextFillColorPrimary`, libadwaita `accent_color`).
    Link,
    /// The user's accent colour.
    Accent,
    /// The window's background.
    WindowBackground,
    /// The background of controls and content areas.
    ControlBackground,
    /// Separator lines.
    Separator,
    /// The background of selected content.
    SelectedContentBackground,
    /// Text and glyphs drawn on an accent fill (a prominent button's
    /// label): AppKit `alternateSelectedControlTextColor`, WinUI
    /// `TextOnAccentFillColorPrimary`, libadwaita `accent_fg_color`.
    TextOnAccent,
    /// Text drawn on [`SystemColor::SelectedContentBackground`] (a selected
    /// row's title): AppKit `alternateSelectedControlTextColor`, Win32
    /// `COLOR_HIGHLIGHTTEXT`, GTK `theme_selected_fg_color`.
    SelectedContentText,
}

impl SystemColor {
    /// A static light-appearance approximation of this colour.
    ///
    /// This is a placeholder: the headless backend uses it, and native
    /// backends use it until they map system colours to the platform's own
    /// dynamic colours (WS-4, WS-5 and WS-6 replace it).
    pub const fn placeholder_rgba(self) -> Rgba {
        match self {
            SystemColor::Label => Rgba::new(0, 0, 0, 217),
            SystemColor::SecondaryLabel => Rgba::new(0, 0, 0, 128),
            SystemColor::TertiaryLabel => Rgba::new(0, 0, 0, 66),
            SystemColor::PlaceholderText => Rgba::new(0, 0, 0, 63),
            SystemColor::Link => Rgba::rgb(0, 104, 218),
            SystemColor::Accent => Rgba::rgb(0, 122, 255),
            SystemColor::WindowBackground => Rgba::rgb(236, 236, 236),
            SystemColor::ControlBackground => Rgba::rgb(255, 255, 255),
            SystemColor::Separator => Rgba::new(0, 0, 0, 26),
            SystemColor::SelectedContentBackground => Rgba::rgb(0, 99, 225),
            SystemColor::TextOnAccent => Rgba::rgb(255, 255, 255),
            SystemColor::SelectedContentText => Rgba::rgb(255, 255, 255),
        }
    }
}

/// A colour as carried by the protocol: either a concrete sRGB value or a
/// [`SystemColor`] the backend resolves. Existing `Rgba` call sites convert
/// through `From<Rgba>`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum ColorValue {
    Rgba(Rgba),
    System(SystemColor),
}

impl ColorValue {
    /// The concrete colour, resolving system colours through
    /// [`SystemColor::placeholder_rgba`].
    pub const fn placeholder_rgba(self) -> Rgba {
        match self {
            ColorValue::Rgba(rgba) => rgba,
            ColorValue::System(system) => system.placeholder_rgba(),
        }
    }
}

impl From<Rgba> for ColorValue {
    fn from(rgba: Rgba) -> Self {
        ColorValue::Rgba(rgba)
    }
}

impl From<SystemColor> for ColorValue {
    fn from(system: SystemColor) -> Self {
        ColorValue::System(system)
    }
}

/// The size class of a control, carried by [`Prop::ControlSize`]. Native
/// backends map it to the platform's control sizes (`NSControlSize` on
/// AppKit, CSS classes on GTK); the themed tier picks metrics by it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum ControlSize {
    /// For dense places a pointer is used in. On Windows and GNOME a small
    /// control is 24 points high, or as high as its text needs: below the
    /// platform's usual minimum target (32 and 34) and never below WCAG
    /// 2.5.8's least. A size to ask for, never the default.
    Small,
    #[default]
    Regular,
    Large,
}

/// The visual style of a push button. Native backends map it to the
/// platform's own button styles; the themed tier maps it to a component
/// variant.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum ButtonStyle {
    /// The platform's standard bordered push button.
    #[default]
    Bordered,
    /// An accent-filled button for the primary action.
    Prominent,
    /// A borderless button that shows only its label.
    Plain,
    /// A borderless button styled as a hyperlink.
    Link,
}

/// What a push button does in its window's keyboard model.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum ButtonRole {
    /// An ordinary button.
    #[default]
    Normal,
    /// The window's default button: Return activates it (unless the focused
    /// control consumes Return itself, as a text area does), and native
    /// backends draw it with the platform's default-button emphasis.
    Default,
    /// The window's cancel button: Escape activates it.
    Cancel,
    /// A button whose action destroys data. Backends that have a
    /// destructive style use it; it does not change keyboard behaviour.
    Destructive,
}

/// Where a single-line label that does not fit its frame is cut, with an
/// ellipsis.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum Truncation {
    /// Do not truncate: text that does not fit is clipped.
    #[default]
    None,
    /// Keep the start of the text and end with an ellipsis.
    End,
    /// Keep the start and the end and put the ellipsis in the middle.
    Middle,
}

/// The role a widget plays in the platform accessibility tree.
///
/// Every [`WidgetKind`] has an implicit role
/// ([`WidgetKind::accessibility_role`]). [`Prop::AccessibilityRole`] sets the
/// role of a `Surface` or `Image` explicitly, so a composite control built
/// from surfaces (a themed button, say) is exposed as the control it is.
/// Backends map each role to the closest platform role (`NSAccessibility`
/// roles on AppKit, UI Automation control types on Win32, `GtkAccessibleRole`
/// on GTK).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum AccessibilityRole {
    /// A container that groups its children and has no semantics of its own.
    Group,
    /// Static text.
    Text,
    /// A section heading.
    Heading,
    Button,
    Link,
    Checkbox,
    Switch,
    RadioGroup,
    Slider,
    ProgressIndicator,
    /// A pop-up menu button: the closed face of a drop-down list.
    PopUpButton,
    TextField,
    SecureTextField,
    TextArea,
    /// A numeric field with increment and decrement arrows.
    SpinButton,
    Image,
    ScrollArea,
    Separator,
    List,
    ListItem,
    /// The content area of a web view.
    WebArea,
    /// A log: read-only text that grows as entries are appended.
    Log,
    /// A container of panes separated by dividers.
    SplitGroup,
    /// One option of a radio group: a native `RadioGroup`'s options are
    /// exposed as `RadioButton` children of it, and a themed radio
    /// option carries this role on its own surface.
    RadioButton,
    /// A status message: a toast, a banner's text, a status bar item.
    /// Assistive technology finds it as a status (AppKit: a group with
    /// the `AXApplicationStatus` subrole, as WebKit has it; UIA: a group
    /// with the localized control type "status" and `LiveSetting::Polite`;
    /// GTK: `GTK_ACCESSIBLE_ROLE_STATUS`). A change of its text is not
    /// read out by itself on any backend: to have a message read, call
    /// [`announce`](crate::view::announce), which reads it once.
    Status,
    /// A table: rows of cells under column headers (version 16).
    Table,
    /// A table's row.
    Row,
    /// A table's cell.
    Cell,
    /// A column's header in a table.
    ColumnHeader,
    /// A terminal's screen: text with a caret that takes typing.
    Terminal,
    /// A month calendar.
    Calendar,
    /// A colour well.
    ColorWell,
}

impl AccessibilityRole {
    /// A stable lower-case name, used by text dumps of the accessibility
    /// tree such as [`HeadlessUi::a11y_tree`](crate::headless::HeadlessUi::a11y_tree).
    pub const fn name(self) -> &'static str {
        match self {
            AccessibilityRole::Group => "group",
            AccessibilityRole::Text => "text",
            AccessibilityRole::Heading => "heading",
            AccessibilityRole::Button => "button",
            AccessibilityRole::Link => "link",
            AccessibilityRole::Checkbox => "checkbox",
            AccessibilityRole::Switch => "switch",
            AccessibilityRole::RadioGroup => "radio-group",
            AccessibilityRole::Slider => "slider",
            AccessibilityRole::ProgressIndicator => "progress",
            AccessibilityRole::PopUpButton => "pop-up-button",
            AccessibilityRole::TextField => "text-field",
            AccessibilityRole::SecureTextField => "secure-text-field",
            AccessibilityRole::TextArea => "text-area",
            AccessibilityRole::SpinButton => "spin-button",
            AccessibilityRole::Image => "image",
            AccessibilityRole::ScrollArea => "scroll-area",
            AccessibilityRole::Separator => "separator",
            AccessibilityRole::List => "list",
            AccessibilityRole::ListItem => "list-item",
            AccessibilityRole::WebArea => "web-area",
            AccessibilityRole::Log => "log",
            AccessibilityRole::SplitGroup => "split-group",
            AccessibilityRole::RadioButton => "radio-button",
            AccessibilityRole::Status => "status",
            AccessibilityRole::Table => "table",
            AccessibilityRole::Row => "row",
            AccessibilityRole::Cell => "cell",
            AccessibilityRole::ColumnHeader => "column-header",
            AccessibilityRole::Terminal => "terminal",
            AccessibilityRole::Calendar => "calendar",
            AccessibilityRole::ColorWell => "color-well",
        }
    }

    /// Whether a widget with this role is one the user operates. Such a
    /// widget needs an accessible name: visible text or an
    /// [`Prop::AccessibilityLabel`].
    pub const fn is_interactive(self) -> bool {
        matches!(
            self,
            AccessibilityRole::Button
                | AccessibilityRole::Link
                | AccessibilityRole::Checkbox
                | AccessibilityRole::Switch
                | AccessibilityRole::RadioGroup
                | AccessibilityRole::RadioButton
                | AccessibilityRole::Slider
                | AccessibilityRole::PopUpButton
                | AccessibilityRole::TextField
                | AccessibilityRole::SecureTextField
                | AccessibilityRole::TextArea
                | AccessibilityRole::SpinButton
                | AccessibilityRole::Table
                | AccessibilityRole::Terminal
                | AccessibilityRole::Calendar
                | AccessibilityRole::ColorWell
        )
    }
}

impl WidgetKind {
    /// The accessibility role a widget of this kind has when no
    /// [`Prop::AccessibilityRole`] overrides it.
    pub const fn accessibility_role(self) -> AccessibilityRole {
        match self {
            WidgetKind::Label => AccessibilityRole::Text,
            WidgetKind::Button => AccessibilityRole::Button,
            WidgetKind::TextInput => AccessibilityRole::TextField,
            WidgetKind::Checkbox => AccessibilityRole::Checkbox,
            WidgetKind::Slider => AccessibilityRole::Slider,
            WidgetKind::Scroll => AccessibilityRole::ScrollArea,
            WidgetKind::TextArea => AccessibilityRole::TextArea,
            WidgetKind::Image => AccessibilityRole::Image,
            WidgetKind::ProgressBar => AccessibilityRole::ProgressIndicator,
            WidgetKind::Select => AccessibilityRole::PopUpButton,
            WidgetKind::Switch => AccessibilityRole::Switch,
            WidgetKind::RadioGroup => AccessibilityRole::RadioGroup,
            WidgetKind::NumberInput => AccessibilityRole::SpinButton,
            WidgetKind::Divider => AccessibilityRole::Separator,
            WidgetKind::Surface => AccessibilityRole::Group,
            WidgetKind::SecureInput => AccessibilityRole::SecureTextField,
            WidgetKind::Shape => AccessibilityRole::Image,
            WidgetKind::SplitView => AccessibilityRole::SplitGroup,
            WidgetKind::WebView => AccessibilityRole::WebArea,
            WidgetKind::LogView => AccessibilityRole::Log,
            WidgetKind::Table => AccessibilityRole::Table,
            WidgetKind::DatePicker => AccessibilityRole::Calendar,
            WidgetKind::ColorWell => AccessibilityRole::ColorWell,
            WidgetKind::CellGrid => AccessibilityRole::Terminal,
        }
    }
}

/// A key, as reported by [`Event::KeyDown`] and named by a [`Shortcut`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum Key {
    /// A key that produces a character. Letters are reported lower-case
    /// whatever the Shift and Caps Lock state (Shift is in the
    /// [`Modifiers`]); the space bar is [`Key::Space`], never
    /// `Character(' ')`.
    Character(char),
    Enter,
    Tab,
    Space,
    Escape,
    Backspace,
    /// Forward delete.
    Delete,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowDown,
    Home,
    End,
    PageUp,
    PageDown,
    /// A function key, `F(1)` to `F(24)`.
    F(u8),
    /// Insert (version 16): a cell grid's program takes it, and
    /// Ctrl-Insert and Shift-Insert copy and paste there.
    Insert,
}

/// A set of keyboard modifiers.
///
/// Combine flags with `|`: `Modifiers::SHIFT | Modifiers::PRIMARY`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct Modifiers(u8);

impl Modifiers {
    /// No modifiers.
    pub const NONE: Modifiers = Modifiers(0);
    pub const SHIFT: Modifiers = Modifiers(1);
    pub const CONTROL: Modifiers = Modifiers(1 << 1);
    /// Option on macOS, Alt elsewhere.
    pub const ALT: Modifiers = Modifiers(1 << 2);
    /// Command on macOS, the Windows or Super key elsewhere.
    pub const META: Modifiers = Modifiers(1 << 3);
    /// The platform's primary shortcut modifier: [`Modifiers::META`]
    /// (Command) on Apple platforms, [`Modifiers::CONTROL`] elsewhere.
    /// Resolved at compile time, so events and shortcuts only ever carry the
    /// four physical flags. The core reads it as this binary's convention:
    /// a shortcut built with it is sent to a backend of another platform
    /// (a headless backend reporting macOS on a Linux host) with that
    /// platform's primary modifier instead ([`Modifiers::for_platform`]).
    pub const PRIMARY: Modifiers = if cfg!(any(target_os = "macos", target_os = "ios")) {
        Modifiers::META
    } else {
        Modifiers::CONTROL
    };

    /// The primary shortcut modifier of `platform`: Command on macOS,
    /// Control elsewhere.
    pub const fn primary_for(platform: crate::theme::Platform) -> Modifiers {
        match platform {
            crate::theme::Platform::MacOS => Modifiers::META,
            _ => Modifiers::CONTROL,
        }
    }

    /// `self`, written in `host`'s convention, in `platform`'s: where their
    /// primary modifiers differ, Command and Control trade places. Only a
    /// backend reporting another platform than the one the binary runs on
    /// (a headless one) sees a difference.
    pub const fn for_platform(
        self,
        host: crate::theme::Platform,
        platform: crate::theme::Platform,
    ) -> Modifiers {
        if Modifiers::primary_for(host).0 == Modifiers::primary_for(platform).0 {
            return self;
        }
        let swap = Modifiers::META.0 | Modifiers::CONTROL.0;
        let both = self.0 & swap;
        let traded = if both == swap || both == 0 {
            both
        } else {
            both ^ swap
        };
        Modifiers((self.0 & !swap) | traded)
    }

    /// Whether every flag in `other` is set in `self`.
    pub const fn contains(self, other: Modifiers) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Whether Control or Command ([`Modifiers::META`]) is held, whatever
    /// else is: a text area then leaves Return to the window's shortcuts
    /// ("Keyboard dispatch" in `docs/BACKEND_CONTRACT.md`, step 2).
    pub const fn has_control_or_meta(self) -> bool {
        self.contains(Modifiers::CONTROL) || self.contains(Modifiers::META)
    }

    /// The raw bits (shift 1, control 2, alt 4, meta 8).
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Modifiers from raw bits; unknown bits are dropped.
    pub const fn from_bits(bits: u8) -> Modifiers {
        Modifiers(bits & 0b1111)
    }
}

impl std::ops::BitOr for Modifiers {
    type Output = Modifiers;
    fn bitor(self, rhs: Modifiers) -> Modifiers {
        Modifiers(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for Modifiers {
    fn bitor_assign(&mut self, rhs: Modifiers) {
        self.0 |= rhs.0;
    }
}

/// A keyboard shortcut: a key plus the modifiers held with it. Build one
/// with [`Shortcut::new`] or [`Shortcut::primary`]; the struct is
/// `#[non_exhaustive]` (§3.4) so fields can be added without breaking
/// backends or bindings, which therefore cannot use a struct literal:
///
/// ```compile_fail
/// use aluminium_core::{Key, Modifiers, Shortcut};
/// let _ = Shortcut { key: Key::Enter, modifiers: Modifiers::NONE };
/// ```
///
/// ```
/// use aluminium_core::{Key, Modifiers, Shortcut};
/// let save = Shortcut::new(Key::Character('s'), Modifiers::PRIMARY);
/// assert_eq!(save, Shortcut::primary('s'));
/// assert_eq!((save.key, save.modifiers), (Key::Character('s'), Modifiers::PRIMARY));
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct Shortcut {
    pub key: Key,
    pub modifiers: Modifiers,
}

impl Shortcut {
    pub const fn new(key: Key, modifiers: Modifiers) -> Self {
        Self { key, modifiers }
    }

    /// The character key `c` with the platform's primary modifier
    /// (Command-`c` on macOS, Control-`c` elsewhere).
    pub const fn primary(c: char) -> Self {
        Self::new(Key::Character(c), Modifiers::PRIMARY)
    }

    /// The character key `c` with `platform`'s primary modifier.
    pub const fn primary_for(c: char, platform: crate::theme::Platform) -> Self {
        Self::new(Key::Character(c), Modifiers::primary_for(platform))
    }

    /// `self`, written in `host`'s convention, in `platform`'s (see
    /// [`Modifiers::for_platform`]).
    pub const fn for_platform(
        self,
        host: crate::theme::Platform,
        platform: crate::theme::Platform,
    ) -> Self {
        Self::new(self.key, self.modifiers.for_platform(host, platform))
    }
}

/// One user edit of a text input, text area or secure input, reported by
/// [`Event::TextEdited`]. Build one with [`TextEdit::new`]; new fields
/// (such as a sequence number) may be added without breaking backends.
#[derive(Clone, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct TextEdit {
    pub id: WidgetId,
    /// The widget's full native text after the edit, including any marked
    /// (uncommitted) IME text.
    pub text: String,
    /// The input method has marked text: the user is still composing, and
    /// `text` contains provisional characters.
    pub composing: bool,
    /// Set on the edit that ends a composition (`composing: false`) when the
    /// backend received a `Text` for this widget while it had marked text
    /// and discarded it. The core answers with the text it wants the input
    /// to show, so a write the core sent before it learnt about the
    /// composition is not lost.
    pub discarded_text: bool,
    /// Set on the edit that ends a composition (`composing: false`) when the
    /// input method cancelled it rather than committing it: `text` is what
    /// the input shows after the cancel (normally its text from before the
    /// composition). A cancel is not a user edit: if the app wrote text
    /// while the user composed, the core applies that write instead of
    /// reporting the restored text. Leave it false on a commit.
    pub cancelled: bool,
}

impl TextEdit {
    /// A committed edit (`composing: false`).
    pub fn new(id: WidgetId, text: impl Into<String>) -> Self {
        Self {
            id,
            text: text.into(),
            composing: false,
            discarded_text: false,
            cancelled: false,
        }
    }

    /// Set whether the input method is composing.
    pub fn composing(mut self, composing: bool) -> Self {
        self.composing = composing;
        self
    }

    /// Set whether the backend discarded a `Text` it held during the
    /// composition this edit ends (see [`TextEdit::discarded_text`]).
    pub fn discarded_text(mut self, discarded: bool) -> Self {
        self.discarded_text = discarded;
        self
    }

    /// Set whether this edit ends a composition the input method cancelled
    /// (see [`TextEdit::cancelled`]).
    pub fn cancelled(mut self, cancelled: bool) -> Self {
        self.cancelled = cancelled;
        self
    }
}

/// What a backend supports beyond the base protocol. A backend declares it
/// with [`UiCore::set_capabilities`](crate::UiCore::set_capabilities) before
/// `init`; apps and tests read it back with
/// [`UiCore::capabilities`](crate::UiCore::capabilities). Every field
/// defaults to `false`, so a backend that declares nothing claims nothing.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct Capabilities {
    /// Reports each window's effective light/dark appearance with
    /// `WindowAppearanceChanged` (on creation and whenever it changes).
    pub window_appearance_reports: bool,
    /// Honours `SetWindowAppearance` and `CreateWindow`'s `appearance`,
    /// forcing a window light or dark. Independent of reporting: a platform
    /// may follow the system appearance without allowing a per-window
    /// override, or the reverse.
    pub window_appearance_override: bool,
    /// Honours `CreateWindow`'s transparent titlebar, `WindowBackground` and
    /// background dragging.
    pub window_chrome: bool,
    /// Renders `Prop::Material` on surfaces.
    pub materials: bool,
    /// Clips surfaces to `Prop::CornerRadius`.
    pub surface_corner_radius: bool,
    /// Blends translucent surface backgrounds (alpha below 255).
    pub surface_alpha: bool,
    /// Delivers `Clicked` and `HoverChanged` for clickable and hoverable
    /// surfaces.
    pub surface_pointer: bool,
    /// Presents native file panels (otherwise every request completes as
    /// cancelled).
    pub file_dialogs: bool,
    /// Renders `Prop::Symbol` images.
    pub symbol_images: bool,
    /// Applies `Prop::ImageTint`.
    pub image_tint: bool,
    /// Resolves `ColorValue::System` to the platform's dynamic colours
    /// rather than static placeholders.
    pub system_colors: bool,
    /// Runs `StartTimer` timers.
    pub timers: bool,
    /// Places native siblings in document order: honours `Create`'s
    /// `before` and `Mutation::Reorder`.
    pub sibling_order: bool,
    /// Hides widgets on `Prop::Hidden` (layout space is the core's job).
    pub hidden: bool,
    /// Exposes the accessibility props (`AccessibilityLabel`, `Help`,
    /// `Role`, `Hidden` and `Identifier`) to the platform accessibility
    /// tree.
    pub accessibility: bool,
    /// Honours `Mutation::Focus` and reports `Event::FocusChanged`.
    pub focus: bool,
    /// Makes surfaces with `Prop::Focusable` keyboard-focusable and reports
    /// `Event::KeyDown` for them.
    pub key_events: bool,
    /// Activates buttons through `Prop::KeyEquivalent`.
    pub key_equivalents: bool,
    /// Honours `Prop::ButtonRole`: Return activates the default button,
    /// Escape the cancel button.
    pub button_roles: bool,
    /// Renders `Prop::ButtonStyle`.
    pub button_styles: bool,
    /// Renders `Prop::ControlSize`.
    pub control_sizes: bool,
    /// Shows `Prop::Tooltip`.
    pub tooltips: bool,
    /// Renders `Prop::LineLimit` and `Prop::Truncation` on labels.
    pub text_truncation: bool,
    /// Makes labels with `Prop::Selectable` selectable and copyable.
    pub selectable_text: bool,
    /// Reports IME composition through `TextEdit::composing`, holds a
    /// programmatic `Text` that arrives while marked text exists, and reports
    /// discarding it through `TextEdit::discarded_text`.
    pub ime_composition: bool,
    /// Reports each window's backing scale with `Event::WindowScaleChanged`.
    pub window_scale: bool,
    /// Installs `Mutation::SetMenuBar` menus, applies `SetMenuItemState`
    /// and reports `Event::MenuAction` for them.
    pub menu_bar: bool,
    /// Reports `Event::ContextMenuRequested` for widgets with
    /// `Prop::ContextMenu` and presents `Mutation::ShowContextMenu`.
    pub context_menus: bool,
    /// Presents `Mutation::ShowAlert` natively (otherwise every alert
    /// completes at once with no button).
    pub alerts: bool,
    /// Presents `AlertBehavior::Block` alerts and
    /// `DialogPresentation::Sheet` file panels as sheets on their window.
    pub sheets: bool,
    /// Honours `FileDialogOptions::multiple`.
    pub file_dialog_multiple: bool,
    /// Honours `FileDialogOptions::directories`.
    pub file_dialog_directories: bool,
    /// Reports `Event::Pointer` for widgets with `Prop::PointerEvents`, with
    /// capture between `Down` and `Up`.
    pub pointer_events: bool,
    /// Shows `Prop::Cursor`.
    pub cursors: bool,
    /// Draws `Prop::Shadow` on surfaces.
    pub surface_shadow: bool,
    /// Applies `Prop::Opacity` to surfaces and shapes.
    pub surface_opacity: bool,
    /// Draws and clips surfaces to `Prop::CornerRadii`.
    pub surface_corner_radii: bool,
    /// Draws `WidgetKind::Shape`.
    pub shapes: bool,
    /// Animates the changes after a `Mutation::Transaction`.
    pub transactions: bool,
    /// Reports `Event::EnvironmentChanged`.
    pub environment: bool,
    /// Honours `CreateWindow`'s `style` ([`WindowStyle::Unified`] and
    /// [`WindowStyle::FullSizeContent`]) and `subtitle`, and
    /// `SetWindowSubtitle`.
    pub window_styles: bool,
    /// Reports `Event::WindowInsetsChanged` for windows whose content runs
    /// under the title bar.
    pub window_insets: bool,
    /// Installs `Mutation::SetToolbar` toolbars natively, applies
    /// `SetToolbarItemState` and reports `ToolbarAction` and
    /// `ToolbarSearchChanged`. Without it the core composes a toolbar from
    /// ordinary widgets.
    pub toolbars: bool,
    /// Creates `WidgetKind::SplitView` with native dividers and reports
    /// `Event::SplitChanged`. Without it the core composes the split view
    /// from surfaces (fixed dividers the user cannot drag).
    pub split_views: bool,
    /// Paints the platform's own background for `Prop::SurfaceRole`.
    /// Without it the core sends the theme's colours, border and radius as
    /// ordinary surface props instead of the role.
    pub surface_roles: bool,
    /// Renders `Prop::Icon` images from the platform's icon set (SF
    /// Symbols, Segoe Fluent Icons, the symbolic icon theme). Without it
    /// the core draws icons from its bundled fallback set as shapes.
    pub icons: bool,
    /// Renders `Prop::FontWeight` with intermediate weights (otherwise
    /// weights of 600 and above are bold and the rest regular).
    pub font_weights: bool,
    /// Applies `Prop::LineHeight`.
    pub line_height: bool,
    /// Creates `WidgetKind::WebView`, asks the core about navigations and
    /// carries web messages both ways.
    pub web_view: bool,
    /// Creates `WidgetKind::LogView` and applies `AppendText`.
    pub log_view: bool,
    /// Shows `Mutation::SetStatusItem` items in the menu bar or system
    /// tray and reports `StatusItemClicked`.
    pub status_items: bool,
    /// Honours `Mutation::SetActivationPolicy`.
    pub activation_policy: bool,
    /// Reports `Event::Reopen`.
    pub reopen: bool,
    /// Writes text to the system clipboard on `SetClipboardText`.
    pub clipboard_write: bool,
    /// Opens URLs in the user's default browser on `OpenUrl`.
    pub open_url: bool,
    /// Reports platform quit requests (the Quit menu item, logout,
    /// shutdown, the Dock's Quit) as `Event::QuitRequested` and honours the
    /// core's answer.
    pub quit_requests: bool,
    /// Accepts `ButtonRole::Default` and `ButtonRole::Cancel` on a clickable
    /// `Surface`: plain Return or Escape clicks the topmost visible,
    /// enabled such surface before any button, unless the focused widget
    /// took the key (see "Keyboard dispatch"). The core gives a popover's
    /// scrim the Cancel role, so Escape dismisses it, and themed buttons
    /// their own role, so Return and Escape reach them as native ones.
    pub surface_button_roles: bool,
    /// Accepts `Prop::KeyEquivalent` on a clickable `Surface`: its shortcut
    /// clicks it as a button's does (keyboard dispatch step 3, in document
    /// order with the buttons). Themed buttons carry their shortcut so.
    pub surface_key_equivalents: bool,
    /// Reports a clickable `Surface`'s accessibility state from the props a
    /// themed control sets on it, as for its native twin: `Checked` and
    /// `Indeterminate`, `Value` and `Range`, `Items` and `Selected`, and
    /// `Enabled`. Without it, `Auto` keeps controls with such state
    /// (checkbox, switch, radio group, slider, progress bar, select)
    /// native.
    pub surface_accessibility_state: bool,
    /// Reads `Mutation::Announce` messages out through assistive
    /// technology (AppKit `NSAccessibilityAnnouncementRequestedNotification`,
    /// UIA `RaiseNotificationEvent`, GTK `gtk_accessible_announce`).
    pub announcements: bool,
    /// Honours `Prop::Modal`: key equivalents and button roles stay inside
    /// the topmost visible modal surface of the window.
    pub modal_surfaces: bool,
    /// Honours `Mutation::SetWindowBackground`, repainting an open window
    /// (and its title bar where the platform allows). Without it the core
    /// does not send it, and a design kit's window keeps the platform's
    /// background.
    pub window_background_updates: bool,
    /// Honours `Prop::Borderless` on `TextInput`, `SecureInput` and
    /// `TextArea`: a plain editor with no field box (AppKit: not bordered
    /// or bezelled, no background; GTK: a `.flat` entry, a text view with
    /// no frame; Win32: no `WS_BORDER` or client edge). Without it the
    /// prop is ignored and the editor keeps its frame.
    pub borderless_text: bool,
    /// Applies `Mutation::SetToolbarSearchText` and
    /// `Mutation::FocusToolbarItem` to a native toolbar's search field.
    /// Without it the core sends neither: a search field's text is only
    /// reported, never written, and focusing it warns once.
    // Appended in protocol version 9: it changes `Capabilities`' encoding.
    pub toolbar_search_control: bool,
    /// Honours `Mutation::FocusWindow`: brings the window to the front,
    /// makes it the key (focused) window and activates the app, within
    /// what the platform allows (see "Window focus and activation" in
    /// `docs/BACKEND_CONTRACT.md`). Without it the core does not send it
    /// and `WindowHandle::focus` warns once.
    // Appended in protocol version 10, as are the two below.
    pub window_focus: bool,
    /// Saves and restores the frame of a window whose `CreateWindow`
    /// names an `autosave` key. Without it windows always open at their
    /// requested size and the name is ignored.
    pub window_frame_autosave: bool,
    /// Presents `Mutation::ShowAppAlert`, an alert with no window.
    /// Without it the core completes such an alert at once with no
    /// button, as for an app without `alerts`.
    pub windowless_alerts: bool,
    /// Honours `CreateWindow`'s `activation`. Without it the core sends
    /// [`WindowActivation::Auto`] for every window.
    // Appended in protocol version 12.
    pub window_activation: bool,
    /// Honours `CreateWindow`'s `controls` by every path the user has.
    /// Without it the core sends [`WindowControls::ALL`], the window keeps
    /// the platform's buttons, and the core alone refuses a user's close of
    /// a window that is not closable.
    // Appended in protocol version 13, as are those below.
    pub window_controls: bool,
    /// Honours `CreateWindow`'s `placement`. Without it (a Wayland session,
    /// whose compositor places windows) the core sends
    /// [`WindowPlacement::Auto`] for every window.
    pub window_placement: bool,
    /// Draws `ShowAlert`'s `AlertPresentation::InWindow` inside the window,
    /// with the rules of a native alert. Without it the core sends
    /// `Native` for every alert.
    pub in_window_alerts: bool,
    /// Shows `ShowAlert`'s and `ShowAppAlert`'s `suppression` checkbox for
    /// every alert that has one (any behaviour, window or size) and reports
    /// its state; never `suppressed: true` for a box the user could not
    /// see. Without it the core sends none and shows its own in-window
    /// dialog with the checkbox in place of the native alert.
    pub alert_suppression: bool,
    /// Reports `Event::WebViewLoadFailed`, starts a page whose process
    /// ended again as `Prop::MaxRestarts` says, and honours
    /// `Mutation::ReloadWebView`. Without it the core sends neither, and
    /// the app hears of no failure.
    pub web_view_failures: bool,
    /// Honours `Mutation::SetStandardMenuBar`. Without it the core does
    /// not send it and the platform's standard bar and shortcuts stay.
    pub standard_menu_bar: bool,
    /// Honours `Prop::Step` on a `Slider`, for every way the user has to
    /// move it. Without it the core rounds the values the app gets, and
    /// the thumb may rest between two steps.
    pub slider_step: bool,
    /// Draws a menu whose `presentation` is [`MenuPresentation::Drawn`]
    /// (and a toolbar's overflow menu, by its `overflow`) itself, in the
    /// app's theme. No backend has it yet. Without it the core sends
    /// `Native` for every menu, and warns once if the app asked for
    /// `Drawn`.
    pub drawn_menus: bool,
    /// Shows a window placed at [`WindowPlacement::StatusItem`] as the
    /// status item's popover: no title bar, the platform's popover
    /// material and corners, attached under the item, out of the window
    /// list and the window cycle, announced as a dialog of the app that
    /// assistive apps reach from the item. Closing it gives the keyboard
    /// back to the app that had it before. Without it such a window is a
    /// small ordinary one near the item. See "Status item popovers" in
    /// `docs/BACKEND_CONTRACT.md`.
    pub status_item_popover: bool,
    /// Draws [`ScrollBars::Overlay`]: a bar over the content's edge that
    /// takes no room. Without it `Overlay` shows as `Auto` (the platform's
    /// own bars).
    pub overlay_scroll_bars: bool,
    /// Honours [`ScrollBars::Classic`]: a bar beside the content, in a
    /// gutter the layout reserves. Without it `Classic` shows as `Auto`.
    pub classic_scroll_bars: bool,
    /// Follows a `TextArea`'s [`Prop::ScrollBars`] after the text area is
    /// created. Without it a text area keeps the presentation it was
    /// created with (a Win32 `EDIT` reads its scroll bar style once); a
    /// scroll view follows changes wherever the presentation is honoured.
    pub text_area_scroll_bars_after_creation: bool,
    /// Shows `WidgetKind::Table` and honours its props, mutations and
    /// events. Without it the core composes a list or table of ordinary
    /// widgets. Version 16; no backend has it yet.
    pub tables: bool,
    /// Shows a `DatePicker` with `DateStyle::Field` natively. Without it
    /// the core draws the field.
    pub date_picker: bool,
    /// Shows a `DatePicker` with `DateStyle::Calendar` natively. Without it
    /// the core draws the calendar.
    pub calendar: bool,
    /// Shows `Prop::DateLimits` in a native calendar as days that cannot
    /// be chosen. Without it a picker with limits is drawn by the core.
    pub calendar_limits: bool,
    /// Shows `WidgetKind::ColorWell` natively. Without it the core draws
    /// the well and its panel.
    pub color_well: bool,
    /// Reports `Event::ColorChanged` while the user drags in the native
    /// colour panel, not only when they commit. Without it a well with
    /// `ColorUpdate::Live` reports as one with `OnCommit` does.
    pub color_live: bool,
    /// Fills a `Shape` with `Prop::Gradient`. Without it the core sends
    /// the gradient's middle colour as the `Fill`.
    pub shape_gradients: bool,
    /// Exposes `Prop::AccessibilityRange` on a surface as an adjustable
    /// value and reports `Event::AccessibilityAdjusted`. Without it the
    /// surface is only pressable.
    pub accessibility_range: bool,
    /// Offers assistive technology what `Prop::AccessibilityActions` names
    /// and reports `Event::AccessibilityAction`. Without it a drawn list's
    /// rows are neither selected nor pressed that way.
    pub accessibility_actions: bool,
    /// Gives a web view's page its keys as `Prop::WebKeys` says. Without it
    /// the core does not send it, and the platform decides.
    pub web_view_keys: bool,
    /// Shows `WidgetKind::CellGrid` and honours its props, mutations and
    /// events. Without it the core shows read-only text, one label per
    /// line.
    pub cell_grid: bool,
    pub web_downloads: bool,
    pub web_navigation_downloads: bool,
    pub web_download_export: bool,
    /// The platform's own controls are what `ControlStyle::Auto` means here,
    /// also where they do not follow the theme's variants or sizes. A theme or
    /// a control that asks for `Themed` is still drawn.
    pub native_controls_preferred: bool,
}

impl Capabilities {
    /// Whether `bars` shows as asked, not as `Auto`: `Auto` always does,
    /// `Overlay` with [`overlay_scroll_bars`](Self::overlay_scroll_bars),
    /// `Classic` with [`classic_scroll_bars`](Self::classic_scroll_bars).
    pub fn honours_scroll_bars(&self, bars: ScrollBars) -> bool {
        match bars.known() {
            ScrollBars::Overlay => self.overlay_scroll_bars,
            ScrollBars::Classic => self.classic_scroll_bars,
            _ => true,
        }
    }
}

/// A settable property of a native widget.
///
/// Which props apply to which kinds (this table is the source of truth;
/// `docs/BACKEND_CONTRACT.md` and the TS `index.d.ts` mirror it):
/// * `Label`: `Text`, `FontSize`, `Bold`, `TextColor`, `Align`, `Wrap`
/// * `Button`: `Text`, `FontSize`, `Enabled`
/// * `TextInput`: `Text`, `Placeholder`, `FontSize`, `Enabled`, `Borderless`
/// * `Checkbox`: `Text`, `Checked`, `FontSize`, `Enabled`
/// * `Slider`: `Value`, `Range`, `Step`, `Enabled`
/// * `Scroll`: none
/// * `TextArea`: `Text`, `FontSize`, `Enabled`, `Borderless`
/// * `Image`: `Source`, `Symbol`, `ImageTint`, `Fit`
/// * `ProgressBar`: `Value`, `Range`, `Indeterminate`
/// * `Select`: `Items`, `Selected`, `Enabled`
/// * `Switch`: `Checked`, `Enabled`
/// * `RadioGroup`: `Items`, `Selected`, `Enabled`, `FontSize`
/// * `NumberInput`: `Value`, `Range`, `Step`, `Enabled`, `FontSize`
/// * `Divider`: none
/// * `Surface`: `Background`, `BorderColor`, `BorderWidth`, `CornerRadius`,
///   `Material`, `Clickable`, `Hoverable`, `Focusable`, `AccessibilityRole`
/// * `SecureInput`: as `TextInput`, plus `FontFamily`
/// * `Surface` also: `Shadow`, `Opacity`, `CornerRadii`, `PointerEvents`
/// * `Shape`: `Path`, `Fill`, `Stroke`, `Opacity`, `PointerEvents`
///
/// Every kind also takes `Hidden`, `Tooltip`, `AccessibilityLabel`,
/// `AccessibilityHelp`, `AccessibilityHidden`, `AccessibilityIdentifier`,
/// `ContextMenu` and `Cursor`.
/// `Image` takes `AccessibilityRole`; `Label` takes `LineLimit`,
/// `Truncation` and `Selectable`; `Button` takes `ButtonRole`, `ButtonStyle`
/// and `KeyEquivalent`; the controls (`Button`, `TextInput`, `SecureInput`,
/// `Checkbox`, `Slider`, `Select`, `Switch`, `RadioGroup`, `NumberInput`)
/// take `ControlSize`.
///
/// Added by WS-1 Phase D: `Label` takes `FontWeight` and `LineHeight`;
/// `Image` takes `Icon`; `Surface` takes `SurfaceRole`; `SplitView` takes
/// `SplitPanes` and `SplitAutosave`; `WebView` takes `Url` and (wave 5)
/// `MaxRestarts`; `LogView` takes `Text` (replacing everything),
/// `FontSize`, `MaxLines` and `FollowTail`.
///
/// Added in wave 5 (Phase B1): `LogView` takes `Wrap` (`false`: long lines
/// stay on one line and the view scrolls sideways).
///
/// Added by WS-2 Phase C2: `Surface` takes `FieldChrome`; `TextInput`,
/// `SecureInput` and `TextArea` take `Borderless`.
///
/// Added in wave 5 (phase 5d-1, wire 15): `Scroll` and `TextArea` take
/// `ScrollBars`.
///
/// Added in wave 6 (W6-A1, wire 16): `Table` takes `TableModel`,
/// `TableLook` and `TableActivates`; `DatePicker` takes `DateValue`,
/// `DateLimits`, `DateParts` and `DateStyle`; `ColorWell` takes
/// `WellColor`, `WellAlpha` and `WellUpdate` (both also take `Text`, their
/// accessible value, `Enabled` and `ControlSize`); `Shape` takes `Gradient`;
/// `Surface` takes `AccessibilityRange`; `CellGrid` takes `CellMetrics`,
/// `CellInput`, `OptionAsMeta` and `PointerEvents`.
///
/// Added before wave 7 (W7-0, wire 25): `TextArea` takes `TextTabKey`.
///
/// Added in wave 7 (wire 27): `Surface` takes `ModalToolbar`.
///
/// Added in wave 7 (wire 33): `Surface` takes `AccessibilityActions`.
///
/// Added in wave 7 (wire 34): `Table` takes `AccessibilityActions`, of which
/// `PRESS` says that its enabled rows may be pressed
/// ([`Event::RowPressed`]).
///
/// Added in wave 7 (wire 35): `Surface` takes `FocusRing`.
///
/// Added in wave 7 (wire 36): `WebView` takes `WebKeys`.
///
/// Backends must ignore props that don't apply to a widget's kind.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum Prop {
    /// Label/button/checkbox text, or the text input/area's current value.
    /// For `TextInput` and `TextArea`, backends MUST NOT reset
    /// caret/selection when the new value equals the widget's current native
    /// value (see the contract's controlled-input rule). On a `Surface`
    /// with the `Group` role it is the group's accessible value (the drawn
    /// date field's whole date in words) and is not drawn. The same on a
    /// `DatePicker` and a `ColorWell`: the value in words, for assistive
    /// technology.
    Text(String),
    Placeholder(String),
    Checked(bool),
    Value(f64),
    Range {
        min: f64,
        max: f64,
    },
    Enabled(bool),
    /// Font size in logical units: the same units as frames, on every
    /// platform (Win32 converts with `dpi / 96`, GTK sets an absolute pixel
    /// size; see the contract's font-units rule).
    FontSize(f32),
    Bold(bool),
    /// `None` restores the platform default text color.
    TextColor(Option<ColorValue>),
    Wrap(bool),
    Align(TextAlign),
    /// Image file path (absolute, or relative to the process working
    /// directory). A path that fails to load must render as empty — log at
    /// most, never panic.
    Source(String),
    /// An SF Symbol name on Apple platforms. Other backends render empty.
    Symbol(String),
    /// Tint for an SF Symbol. Ignored for path-backed images.
    ImageTint(ColorValue),
    Fit(ImageFit),
    /// Show the platform's indeterminate/marquee animation. While `true`,
    /// `Value` is ignored.
    Indeterminate(bool),
    /// Replace a `Select`'s or `RadioGroup`'s option list. The backend must
    /// keep the current selection when its index is still in range,
    /// otherwise clamp to the last item (first if empty) — without emitting
    /// `SelectionChanged`.
    Items(Vec<String>),
    /// Select the option at this index, clamped by the backend to the
    /// current item count. No `SelectionChanged` is emitted for it.
    Selected(usize),
    /// A `NumberInput`'s arrow-click increment (default 1.0 when never
    /// applied). Applying it never emits `ValueChanged`.
    Step(f64),
    Background(ColorValue),
    BorderColor(ColorValue),
    BorderWidth(f32),
    CornerRadius(f32),
    Material(Option<Material>),
    FontFamily(FontFamily),
    /// Backend-internal interaction capability. Emitted only when a Surface
    /// has a click handler, so native backends need not intercept mouse input
    /// for inert surfaces.
    Clickable(bool),
    /// Backend-internal interaction capability. Emitted only when a Surface
    /// has a hover handler, so native tracking resources are created lazily.
    Hoverable(bool),
    /// The accessible name, replacing the visible text for assistive
    /// technology. An empty string removes it.
    AccessibilityLabel(String),
    /// A longer description of what the widget does (a VoiceOver hint, a
    /// UI Automation help text). An empty string removes it.
    AccessibilityHelp(String),
    /// The accessibility role of a `Surface` or `Image`; other kinds keep
    /// their implicit role ([`WidgetKind::accessibility_role`]).
    AccessibilityRole(AccessibilityRole),
    /// Remove the widget (and, for a `Surface` or `Scroll`, its descendants)
    /// from the accessibility tree. It stays visible.
    AccessibilityHidden(bool),
    /// A stable identifier for UI tests (`accessibilityIdentifier`,
    /// `AutomationId`, the GTK widget name). Never read aloud.
    AccessibilityIdentifier(String),
    /// Hide the widget, and everything parented to it, without destroying
    /// it. The core gives hidden widgets no layout space and sends no
    /// `SetFrame` while they are hidden; the backend keeps the native
    /// widget and its state, and must not let it take focus.
    Hidden(bool),
    /// A `Surface` can take keyboard focus and receives `KeyDown` events.
    Focusable(bool),
    /// A key equivalent that activates the button (emitting `Clicked`) while
    /// its window is key, unless the focused control consumes the key.
    KeyEquivalent(Shortcut),
    /// The button's role in its window's keyboard model.
    ButtonRole(ButtonRole),
    /// The button's visual style.
    ButtonStyle(ButtonStyle),
    /// The control's size class.
    ControlSize(ControlSize),
    /// Help text shown when the pointer rests on the widget. An empty string
    /// removes the tooltip.
    Tooltip(String),
    /// The most lines a label shows; `0` means no limit. The core measures
    /// at most this many lines; a backend draws at most this many and
    /// truncates the last according to `Truncation`.
    LineLimit(u32),
    /// Where a label that does not fit its frame is cut. A truncating label
    /// can shrink below its text width, so the core measures its minimum
    /// width as zero.
    Truncation(Truncation),
    /// The user can select and copy a label's text.
    Selectable(bool),
    /// The widget has a context menu: when the user asks for one on it
    /// (secondary click, Control-click on macOS, the Menu key or Shift-F10),
    /// report `Event::ContextMenuRequested`. Text inputs, secure inputs and
    /// text areas ignore it and keep the platform's editing menu.
    ContextMenu(bool),
    /// Which pointer events the widget reports (`Surface` and `Shape`).
    PointerEvents(PointerMask),
    /// The pointer's appearance while it is over the widget.
    Cursor(CursorKind),
    /// A `Surface`'s drop shadow; `None` removes it. Animatable.
    Shadow(Option<Shadow>),
    /// The opacity of a `Surface` (with its content, as one group) or a
    /// `Shape`, from 0.0 (invisible, still hit-testable) to 1.0. Animatable.
    Opacity(f32),
    /// A `Surface`'s per-corner radii. Replaces any earlier `CornerRadius`
    /// (which sets all four corners), and `CornerRadius` replaces it: the
    /// later prop wins. Animatable.
    CornerRadii(CornerRadii),
    /// A `Shape`'s path.
    Path(ShapePath),
    /// A `Shape`'s fill; `None` draws no fill. Animatable.
    Fill(Option<ColorValue>),
    /// A `Shape`'s outline; `None` draws no outline. Animatable.
    Stroke(Option<Stroke>),
    /// A label's numeric font weight. Supersedes `Bold`: the later of the
    /// two wins. A backend without [`Capabilities::font_weights`] renders
    /// weights of 600 and above bold ([`FontWeight::is_bold`]).
    FontWeight(FontWeight),
    /// A label's line height as a multiple of the font's natural line
    /// height (`1.0`); `None` restores the natural height. The core
    /// measures with it; see "Text" in the contract.
    LineHeight(Option<f32>),
    /// An `Image` showing a semantic icon, rendered from the platform's
    /// icon set and tinted with `ImageTint`; `None` removes it. Sent only
    /// to a backend with [`Capabilities::icons`]; otherwise the core draws
    /// the icon itself as a `Shape`.
    Icon(Option<Icon>),
    /// What a `Surface` is, so a backend can paint the platform's own
    /// background for it (a sidebar's vibrancy, a card's fill). Sent only
    /// to a backend with [`Capabilities::surface_roles`]; `None` removes
    /// it.
    SurfaceRole(Option<SurfaceRole>),
    /// A `SplitView`'s panes, in order: each pane's current size along the
    /// split axis and its limits. Resent whole on any change. See "Split
    /// view" in the contract.
    SplitPanes(Vec<SplitPane>),
    /// A name under which the backend may persist the divider positions
    /// across launches (`NSSplitView.autosaveName`). Empty for none. The
    /// core does not read it back: positions return through `SplitChanged`.
    SplitAutosave(String),
    /// The page a `WebView` shows. Setting it starts a navigation the
    /// backend performs without asking the core (it is the app's own).
    Url(String),
    /// A `LogView`'s line cap: when appending makes it longer, the oldest
    /// lines are dropped. `0` (the default) keeps everything.
    MaxLines(u32),
    /// A `LogView` keeps its last line in view as text is appended, unless
    /// the user has scrolled away from the end (then it stays put until
    /// they scroll back). Defaults to `true`.
    FollowTail(bool),
    /// The widget is the selected one of its group (a list row, a tab, a
    /// segment): AppKit's `accessibilitySelected`, ATK's `SELECTED` state,
    /// UIA's `SelectionItem.IsSelected`. Any native widget takes it.
    AccessibilitySelected(bool),
    /// The control must be filled in before its form is submitted: AppKit's
    /// `accessibilityRequired`, ATK's `REQUIRED` state, UIA's
    /// `IsRequiredForForm`. Any native widget takes it.
    AccessibilityRequired(bool),
    /// A `Surface` that lies behind the later siblings overlapping it (a
    /// form section's background behind its rows). It is never focusable
    /// and is hidden from assistive technology. Sibling order already draws
    /// it below them where z-order follows sibling order (AppKit, GTK); a
    /// backend whose z-order runs the other way (Win32, where the first
    /// sibling is topmost for Tab and UI Automation order) keeps it at the
    /// bottom of its siblings' z-order. Only `Surface` takes it.
    Backdrop(bool),
    /// A `Surface` that is modal in its window (an in-window dialog on the
    /// overlay layer): while the topmost visible modal surface is shown,
    /// key equivalents and button roles consider only the widgets inside
    /// it, so the dialog's default button beats the content's (see
    /// "Keyboard dispatch"). Needs `Capabilities::modal_surfaces`. Only
    /// `Surface` takes it.
    Modal(bool),
    /// A `Surface` that is a themed text field's chrome: the box the core
    /// draws around a native editor (its child, under
    /// `NativeParent::SurfaceContent`) for a themed `TextInput`,
    /// `SecureInput`, `NumberInput` or search field. The chrome is the
    /// field's frame, so the editor inside draws none of its own (no
    /// bezel, border or background), whatever the chrome paints now: a
    /// theme may leave it transparent at rest and paint only a focus
    /// border. It is structural, set once when the chrome is built, and
    /// presentational for assistive technology (an unnamed group). A
    /// plain native editor in any other surface keeps its frame. Only
    /// `Surface` takes it.
    FieldChrome(bool),
    /// A plain text editor: no field box (bezel, border or background),
    /// so the text sits on the content behind it, as a note's title or
    /// body does. Focus shows as the platform does for such an editor
    /// (the caret; no focus ring on AppKit). Needs
    /// `Capabilities::borderless_text`. `TextInput`, `SecureInput` and
    /// `TextArea` take it.
    Borderless(bool),
    /// How many times in a row a `WebView` starts its page again after the
    /// process showing it ended, before it gives up and reports
    /// [`WebViewFailureReason::ProcessEnded`]; `0`: at once. Defaults to
    /// [`DEFAULT_WEB_VIEW_RESTARTS`]. See "Web views" in the contract.
    MaxRestarts(u32),
    /// How a `Scroll` or `TextArea` shows its scroll bars
    /// ([`ScrollBars`]); `Auto` when never sent.
    ScrollBars(ScrollBars),
    /// A `Table`'s columns, header, selection mode, style and row
    /// estimate: everything but the rows, resent whole on any change.
    /// Boxed to keep `Prop` small; the encoding is the model's. Version 16.
    TableModel(Box<TableModel>),
    /// How a `Table` is drawn when the theme in scope is not the
    /// platform's own preset (always on Win32); `None`: the platform's
    /// look.
    TableLook(Option<Box<TableLook>>),
    /// Whether a focused `Table` claims plain Return now: it has an
    /// activation handler and its selection (or, in a table that does not
    /// select, the row last clicked) contains an enabled row. Otherwise
    /// Return goes on to the default button. See "Who owns Return".
    TableActivates(bool),
    /// A `DatePicker`'s value.
    DateValue(DateTime),
    /// The earliest and latest values a `DatePicker` lets the user choose.
    DateLimits {
        min: Option<DateTime>,
        max: Option<DateTime>,
    },
    /// Which parts a `DatePicker` shows; `Date` when never sent.
    DateParts(DateParts),
    /// Whether a `DatePicker` is a field or a calendar; `Field` when never
    /// sent.
    DateStyle(DateStyle),
    /// A `ColorWell`'s colour.
    WellColor(Rgba),
    /// Whether a `ColorWell`'s panel offers opacity; `false` when never
    /// sent.
    WellAlpha(bool),
    /// When a `ColorWell` reports the colour being chosen; `Live` when
    /// never sent.
    WellUpdate(ColorUpdate),
    /// A `Shape`'s fill as a linear gradient, in place of `Fill` while
    /// set. Needs `Capabilities::shape_gradients`.
    Gradient(Option<LinearGradient>),
    /// A value a `Surface` with a `Slider` or `SpinButton` role exposes to
    /// assistive technology to read and adjust; `None`: not adjustable.
    /// Needs `Capabilities::accessibility_range`. Boxed to keep `Prop`
    /// small; the encoding is the range's.
    AccessibilityRange(Option<Box<AccessibilityRange>>),
    /// A `CellGrid`'s cell size and baseline, from the measurer.
    CellMetrics(CellMetrics),
    /// Whether a `CellGrid` takes text and keys; `false`: read-only, and
    /// keys go on to the window.
    CellInput(bool),
    /// Whether Option on macOS is Meta in a `CellGrid` (sent as a key with
    /// the Alt modifier) rather than typing the layout's characters.
    OptionAsMeta(bool),
    /// Which figures text draws with ([`Figures`]); `Proportional` when
    /// never sent. Text kinds that take `FontFamily` take it. Added in
    /// version 17.
    Figures(Figures),
    /// What Tab does in a `TextArea` ([`TextTabKey`]); `MovesFocus` when
    /// never sent. Added in version 25.
    TextTabKey(TextTabKey),
    /// What the window's toolbar does behind a `Modal` surface
    /// ([`ModalToolbar`]); `Blocked` when never sent. Only `Surface` takes
    /// it, and it means nothing on one that is not modal. Added in version
    /// 27.
    ModalToolbar(ModalToolbar),
    /// What assistive technology may do with a `Surface` as with a row of a
    /// native table ([`AccessibilityActions`]): press it, select it. `NONE`
    /// when never sent. Only `Surface` takes it, and reports what is asked
    /// for with [`Event::AccessibilityAction`]. Added in version 33.
    AccessibilityActions(AccessibilityActions),
    /// Whether a `Surface` has a focus ring ([`FocusRingVisibility`]); `Platform` when
    /// never sent. Only `Surface` takes it. Of a list it is also the ring of
    /// the row that shows the list's focus. Added in version 35.
    FocusRing(FocusRingVisibility),
    /// Who gets a key first that is pressed in a web view's page
    /// ([`WebKeys`]); `AppFirst` when never sent. Only `WebView` takes it.
    /// Needs `Capabilities::web_view_keys`. Added in version 36.
    WebKeys(WebKeys),
}

/// Who gets a key first that is pressed while the page of a web view has the
/// keyboard focus ([`Prop::WebKeys`], [`WebView::keys`](crate::view::WebView::keys)).
///
/// It is about keys that both could use. What one types, and the keys that edit
/// text, are the page's either way. F6 and Shift+F6 are the app's either way: they
/// leave the page, which could not be left by the keyboard without them.
///
/// More may be added, so the wire leaves room: a value this build does not
/// know reads as `AppFirst`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum WebKeys {
    /// The app: a shortcut of its menus, buttons and toolbar works in the page
    /// too, and the page does not hear of that key. The default.
    #[default]
    AppFirst,
    /// The page, for one that is an app itself, such as an editor. What becomes
    /// of an app's shortcut that the page does not use differs by platform:
    /// see [`WebView::keys`](crate::view::WebView::keys).
    PageFirst,
    /// A value from a newer peer that this build does not know. Never
    /// sent; read as `AppFirst`. Stays last: new variants go before it.
    #[doc(hidden)]
    #[cfg_attr(feature = "wire", serde(other))]
    Unknown,
}

impl WebKeys {
    /// Whether the page is asked before the app.
    pub fn page_first(self) -> bool {
        self == Self::PageFirst
    }
}

/// Whether a surface that can have the keyboard focus has a focus ring
/// ([`Prop::FocusRing`], [`Surface::focus_ring`](crate::view::Surface::focus_ring),
/// [`List::focus_ring`](crate::components::content::List::focus_ring),
/// [`Sidebar::focus_ring`](crate::components::shell::Sidebar::focus_ring)).
///
/// It says whether there is one, not when: a ring that there is shows by the
/// platform's rule, after the keyboard was used and not after a press of the
/// pointer.
///
/// It has no effect on iPad, where Aluminium draws no ring.
///
/// More may be added, so the wire leaves room: a value this build does not
/// know reads as `Platform`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum FocusRingVisibility {
    /// As the platform has it for such a surface. The default.
    #[default]
    Platform,
    /// It has one, also where the platform would have none. The ring still
    /// shows only when a ring would: not after a press of the pointer.
    Shown,
    /// It has none. The app then has to show in another way where the focus
    /// is, or people who use the keyboard cannot tell.
    Hidden,
    /// A value from a newer peer that this build does not know. Never
    /// sent; read as `Platform`. Stays last: new variants go before it.
    #[doc(hidden)]
    #[cfg_attr(feature = "wire", serde(other))]
    Unknown,
}

impl FocusRingVisibility {
    /// Whether a surface has a ring where `platform` says whether the
    /// platform gives it one.
    pub fn or_platform(self, platform: bool) -> bool {
        match self {
            Self::Shown => true,
            Self::Hidden => false,
            _ => platform,
        }
    }
}

/// What the window's toolbar does while a modal surface is shown
/// ([`Prop::ModalToolbar`],
/// [`Dialog::toolbar`](crate::components::shell::Dialog::toolbar),
/// [`ModalOverlay::toolbar`](crate::view::ModalOverlay::toolbar)). With
/// several shown, the toolbar is `Active` only if each of them says so.
///
/// More may be added, so the wire leaves room: a value this build does not
/// know reads as `Blocked`, under which nothing runs behind a dialog.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum ModalToolbar {
    /// Nothing in it reacts, and it looks disabled, as under a dialog of the
    /// system's own. The default.
    #[default]
    Blocked,
    /// Its buttons, toggles and menus take a click, and a press by assistive
    /// technology. The keyboard stays in the dialog, so a search field takes
    /// nothing.
    Active,
    /// A value from a newer peer that this build does not know. Never
    /// sent; read as `Blocked`. Stays last: new variants go before it.
    #[doc(hidden)]
    #[cfg_attr(feature = "wire", serde(other))]
    Unknown,
}

impl ModalToolbar {
    /// What `shown`, the choice of each modal surface shown in a window,
    /// comes to; `None` when none is shown.
    pub fn together(shown: impl IntoIterator<Item = Self>) -> Option<Self> {
        let strictest = |a, b| if a == Self::Active { b } else { a };
        let known = |choice| match choice {
            Self::Active => Self::Active,
            _ => Self::Blocked,
        };
        shown.into_iter().map(known).reduce(strictest)
    }

    /// Whether a toolbar item (`search`: a search field) takes input, as far
    /// as the modal surfaces shown go, which come to `over`
    /// ([`together`](Self::together)).
    pub fn lets_through(over: Option<Self>, search: bool) -> bool {
        match over {
            None => true,
            Some(Self::Active) => !search,
            Some(_) => false,
        }
    }
}

/// What Tab does in a multi-line text field ([`Prop::TextTabKey`],
/// [`TextArea::tab_key`](crate::view::TextArea::tab_key)).
///
/// Whatever is chosen, an input method that is composing has the key first,
/// a field that takes no typing (disabled) always lets Tab leave, and
/// Ctrl-Tab and Ctrl-Shift-Tab leave. A read-only log view always lets Tab
/// leave and takes no such choice. A cell grid has its own,
/// [`TabKey`](crate::cells::TabKey), whose default is the other way round:
/// a terminal's program needs Tab.
///
/// More may be added, so the wire leaves room: a value this build does not
/// know reads as `MovesFocus`, which never traps the keyboard.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum TextTabKey {
    /// Tab and Shift-Tab move the focus, as in every other field. The
    /// default.
    #[default]
    MovesFocus,
    /// Tab types a tab, for an editor of code or tables. Shift-Tab stays in
    /// the field and changes nothing. Ctrl-Tab and Ctrl-Shift-Tab leave, and
    /// the field has them before the window's shortcuts.
    InsertsTab,
    /// A value from a newer peer that this build does not know. Never
    /// sent; read as `MovesFocus` ([`known`](Self::known)). Stays last: new
    /// variants go before it.
    #[doc(hidden)]
    #[cfg_attr(feature = "wire", serde(other))]
    Unknown,
}

/// What a press of Tab does in a text area ([`TextTabKey::press`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TextTabPress {
    /// Not the field's: shortcuts and menus have their turn, and then the
    /// focus moves on (`forward`) or back.
    Leaves { forward: bool },
    /// The field's own way out: the focus moves on or back at once, before
    /// any shortcut.
    LeavesFirst { forward: bool },
    /// A tab is typed.
    Types,
    /// The field takes the press and nothing changes.
    Nothing,
}

impl TextTabKey {
    /// This value, or `MovesFocus` for one this build does not know,
    /// warning once (in debug builds) when it is so.
    pub fn known(self) -> Self {
        if self != Self::Unknown {
            return self;
        }
        static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) && cfg!(debug_assertions) {
            eprintln!("aluminium: a Tab choice this build does not know was read as `MovesFocus`");
        }
        Self::MovesFocus
    }

    /// The rule every backend follows for `key` in a text area that is not
    /// composing. `editable`: the field takes typing. `None`: not Tab, or
    /// Tab with a modifier that has no meaning here (Alt, Command).
    pub fn press(self, key: Key, modifiers: Modifiers, editable: bool) -> Option<TextTabPress> {
        if key != Key::Tab
            || (modifiers | Modifiers::CONTROL | Modifiers::SHIFT)
                != (Modifiers::CONTROL | Modifiers::SHIFT)
        {
            return None;
        }
        let forward = !modifiers.contains(Modifiers::SHIFT);
        let types = editable && self.known() == Self::InsertsTab;
        Some(match (types, modifiers.contains(Modifiers::CONTROL)) {
            (false, _) => TextTabPress::Leaves { forward },
            (true, true) => TextTabPress::LeavesFirst { forward },
            (true, false) if forward => TextTabPress::Types,
            (true, false) => TextTabPress::Nothing,
        })
    }
}

/// How a scroll view or text area shows its scroll bars
/// ([`Prop::ScrollBars`]).
///
/// The default, `Auto`, is the platform's: Fluent's overlay bars on
/// Windows, which float over the content and take no room; the system's
/// setting on macOS and GNOME. `Overlay` and `Classic` are honoured where
/// the backend can draw both (Win32); elsewhere they read as `Auto`. More
/// may be added, so the wire leaves room: a value this build does not know
/// reads as `Auto`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum ScrollBars {
    /// As the platform shows them. The default.
    #[default]
    Auto,
    /// Thin bars over the content's edge, shown while it overflows; the
    /// content keeps its whole width.
    Overlay,
    /// A classic bar beside the content, in a gutter of its own that the
    /// layout reserves (Win32: the themed `WS_VSCROLL` bar).
    Classic,
    /// A value from a newer peer that this build does not know. Never
    /// sent; read as `Auto` ([`known`](Self::known)). Stays last: new
    /// variants go before it.
    #[doc(hidden)]
    #[cfg_attr(feature = "wire", serde(other))]
    Unknown,
}

impl ScrollBars {
    /// This value, or `Auto` for one this build does not know, warning
    /// once (in debug builds) when it is so.
    pub fn known(self) -> Self {
        if self != Self::Unknown {
            return self;
        }
        static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) && cfg!(debug_assertions) {
            eprintln!(
                "aluminium: a scroll bar presentation this build does not know was read as `Auto`"
            );
        }
        Self::Auto
    }

    /// The presentation `props` set (the last `ScrollBars`), else `Auto`.
    pub fn of(props: &[Prop]) -> Self {
        props
            .iter()
            .rev()
            .find_map(|p| match p {
                Prop::ScrollBars(b) => Some(b.known()),
                _ => None,
            })
            .unwrap_or_default()
    }
}

/// [`Prop::MaxRestarts`] of a web view the app set none for.
pub const DEFAULT_WEB_VIEW_RESTARTS: u32 = 3;

/// A number input's range from the bounds an app gave: a NaN bound is no
/// bound on that side (`f64::MIN`, `f64::MAX`), and an empty range (`max`
/// below `min`) is `min` alone. `NumberInput::new` sends only such ranges;
/// a backend whose control misbehaves on others (AppKit's `NSStepper`
/// reports NaN for a NaN bound on some macOS versions) applies it to a
/// range a client sent raw.
pub fn number_range(min: f64, max: f64) -> (f64, f64) {
    let min = if min.is_nan() { f64::MIN } else { min };
    let max = if max.is_nan() { f64::MAX } else { max };
    (min, max.max(min))
}

/// `value` held to the range `min` to `max`, as a number input holds it,
/// without `f64::clamp`'s panic on a range that is empty or not a number:
/// an empty range (`max` below `min`) holds `min`, as AppKit's stepper
/// does; a NaN bound is no bound; a NaN value becomes `max`.
pub fn clamp_to_range(value: f64, min: f64, max: f64) -> f64 {
    value.min(max).max(min)
}

/// `value` as a slider from `min` to `max` in steps of `step` takes it from
/// the user: the nearest of `min`, `min + step`, `min + 2 * step`... and
/// `max`, which can always be reached even when the steps miss it. A `step`
/// that is not a positive number means no steps.
pub fn snap_to_step(value: f64, min: f64, max: f64, step: f64) -> f64 {
    let max = max.max(min);
    let value = if value.is_nan() {
        min
    } else {
        value.clamp(min, max)
    };
    if !(step.is_finite() && step > 0.0) {
        return value;
    }
    let count = ((value - min) / step).round();
    let mut snapped = min + count * step;
    if snapped > max {
        snapped = min + (count - 1.0) * step;
    }
    if max - value < (value - snapped).abs() {
        max
    } else {
        snapped.clamp(min, max)
    }
}

/// Where one step up (`up`) or down takes a slider at `value`: to the next
/// value a user can choose ([`snap_to_step`]) in that direction, also from
/// a value the app set between two. `step` must be positive.
pub fn next_step(value: f64, min: f64, max: f64, step: f64, up: bool) -> f64 {
    let max = max.max(min);
    // A value this close to a step is on it: `0.1 + 0.2` is not `0.3`.
    let at = (value.clamp(min, max) - min) / step;
    let near = if (at - at.round()).abs() < 1e-6 {
        at.round()
    } else {
        at
    };
    let next = if up {
        near.floor() + 1.0
    } else {
        near.ceil() - 1.0
    };
    (min + next * step).clamp(min, max)
}

/// Where a native widget is attached and what its frames are relative to.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum NativeParent {
    /// Direct child of the window's content area. Frames are relative to the
    /// content area's top-left corner, in logical points, y-down.
    Window(WindowId),
    /// Child of a `Scroll` widget's content area. Frames are relative to the
    /// scrollable content's top-left corner (unaffected by scroll position).
    ScrollContent(WidgetId),
    /// Child of a Surface. Frames are relative to the surface's bounds.
    SurfaceContent(WidgetId),
    /// Child of pane `pane` (from 0, in order) of a `SplitView`. Frames are
    /// relative to the pane's top-left corner, which the backend places
    /// from [`Prop::SplitPanes`].
    SplitPane { split: WidgetId, pane: u32 },
    /// Hosted in a cell of a `Table`, in the table's host layer (never in
    /// a recycled native cell). Frames are relative to the cell's content
    /// box. The host exists from the first `Create` with this key until
    /// the core destroys that content or ends the row. Version 16.
    TableCell(CellKey),
}

impl NativeParent {
    /// The widget whose content this is: the scroll view, surface or split
    /// view. `None` for a window's content area.
    pub fn container(self) -> Option<WidgetId> {
        match self {
            NativeParent::ScrollContent(w) | NativeParent::SurfaceContent(w) => Some(w),
            NativeParent::SplitPane { split, .. } => Some(split),
            NativeParent::TableCell(cell) => Some(cell.table),
            _ => None,
        }
    }
}

/// A rectangle in logical points, y-down, relative to the widget's
/// [`NativeParent`] coordinate space.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// A size in logical points.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

/// An instruction from the core to the backend. Backends apply each batch in
/// order, then return control to the event loop.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum Mutation {
    /// Create a top-level window. Emitted before any `Create` targeting it.
    /// The backend should show the window after applying the full initial
    /// batch (so the first layout is already in place).
    CreateWindow {
        window: WindowId,
        title: String,
        /// Initial content-area size in logical points.
        width: f32,
        height: f32,
        min_width: f32,
        min_height: f32,
        titlebar_transparent: bool,
        background: WindowBackground,
        movable_by_background: bool,
        appearance: WindowAppearance,
        /// How the title bar and the content relate. `Plain` is the
        /// classic separate title bar.
        style: WindowStyle,
        /// A secondary line under (or beside) the title, where the
        /// platform has one; empty for none.
        subtitle: String,
        /// The app-chosen name the window's frame is saved under and
        /// restored from (macOS `setFrameAutosaveName:`), with
        /// `Capabilities::window_frame_autosave`. Empty for none: the
        /// window opens at `width` and `height` and nothing is saved.
        /// Appended in protocol version 10.
        autosave: String,
        /// Whether opening it activates the app, with
        /// `Capabilities::window_activation`.
        activation: WindowActivation,
        /// What the user may do to the window, with
        /// `Capabilities::window_controls`. `zoomable` is never on without
        /// `resizable`. This and `placement` are from protocol version 13.
        controls: WindowControls,
        /// Where it opens when no frame is restored under `autosave`, with
        /// `Capabilities::window_placement`.
        placement: WindowPlacement,
    },
    SetWindowTitle {
        window: WindowId,
        title: String,
    },
    /// Create a native widget. Always followed in the same batch by a
    /// `SetFrame` for the same id. Children are created after their native
    /// parents.
    ///
    /// The new widget goes immediately before the existing sibling `before`
    /// in its parent, or last when `before` is `None`, so native sibling
    /// order always equals document order.
    Create {
        id: WidgetId,
        kind: WidgetKind,
        parent: NativeParent,
        props: Vec<Prop>,
        /// An existing widget with the same native parent.
        before: Option<WidgetId>,
    },
    SetProp {
        id: WidgetId,
        prop: Prop,
    },
    SetFrame {
        id: WidgetId,
        frame: Rect,
    },
    /// Set the total scrollable content size of a `Scroll` widget.
    SetScrollContentSize {
        id: WidgetId,
        width: f32,
        height: f32,
    },
    /// Destroy a native widget. The core emits these leaf-first, so a
    /// widget's native children are always destroyed before it is.
    Destroy {
        id: WidgetId,
    },
    CloseWindow {
        window: WindowId,
    },
    /// Exit the event loop. Always the last mutation of its batch.
    Quit,
    SetWindowAppearance {
        window: WindowId,
        appearance: WindowAppearance,
    },
    StartTimer {
        id: u64,
        ms: u64,
    },
    StopTimer {
        id: u64,
    },
    /// Present a native file panel. The backend eventually returns exactly
    /// one `FileDialogCompleted` event, including cancellation as `None`.
    ShowFileDialog {
        id: u64,
        window: WindowId,
        kind: FileDialogKind,
        options: FileDialogOptions,
    },
    /// Move an existing widget within its native parent so that it sits
    /// immediately before the sibling `before`, or last when `before` is
    /// `None`. The widget keeps its identity and state; frames are
    /// unaffected.
    Reorder {
        id: WidgetId,
        before: Option<WidgetId>,
    },
    /// Give the widget keyboard focus, after the current batch is fully
    /// applied. A request for a hidden, disabled or unfocusable widget is
    /// ignored. The backend reports the resulting change with
    /// `FocusChanged`.
    Focus {
        id: WidgetId,
    },
    /// Replace the app's menu bar with `menus`, one per top-level menu, or
    /// restore the platform's standard bar with `None`. Every item id in it
    /// is new. Destructure with `..`: fields may be added.
    SetMenuBar {
        menus: Option<Vec<NativeMenu>>,
        /// How the bar itself is drawn, resolved as a menu's is: `Native`
        /// or `Drawn` ([`MenuBar::presentation`](crate::MenuBar::presentation),
        /// else the app's). A backend that draws its bar draws the strip of
        /// titles by this, whatever its menus say; one that does not
        /// ignores it. From protocol version 19.
        presentation: MenuPresentation,
    },
    /// Update the state of an item of the current menu bar or of the
    /// context menu being shown. Ignore an id that is in neither (a menu
    /// replaced since).
    SetMenuItemState {
        item: MenuItemId,
        enabled: bool,
        checked: Option<bool>,
    },
    /// After the batch is applied, pop up `menu` as a context menu for
    /// widget `id`, at `(x, y)` relative to its frame origin, replacing any
    /// shown. `opening` identifies this opening in `ContextMenuClosed` and
    /// `CloseContextMenu`. A widget hidden by then gets no menu and the
    /// opening is reported closed. Each opening ends with exactly one
    /// `MenuAction` (an item with `action: true` was chosen) or one
    /// `ContextMenuClosed` (anything else), unless the core closes it or
    /// its widget is destroyed.
    ShowContextMenu {
        id: WidgetId,
        menu: NativeMenu,
        x: f32,
        y: f32,
        opening: u64,
    },
    /// Take down the context menu `opening` of widget `id` if it is still
    /// shown, reporting nothing: the core has dropped its handlers (the
    /// view that owned them was rebuilt, and has another menu now).
    CloseContextMenu {
        id: WidgetId,
        opening: u64,
    },
    /// After the batch is applied, present an alert for `window`, then
    /// report exactly one `AlertCompleted { id }`, unless the window closes
    /// first. `buttons` is never empty. Destructure with `..`: fields may
    /// be added.
    ShowAlert {
        id: u64,
        window: WindowId,
        style: AlertStyle,
        title: String,
        message: String,
        buttons: Vec<AlertButton>,
        behavior: AlertBehavior,
        /// `Native` or `InWindow`, never `Auto`: the core has decided.
        /// `InWindow` only with `Capabilities::in_window_alerts`. This and
        /// `suppression` are from protocol version 13.
        presentation: AlertPresentation,
        /// The "Don't ask again" checkbox to show; `None` without
        /// `Capabilities::alert_suppression`.
        suppression: Option<AlertSuppression>,
    },
    /// Animate: the frame and animatable prop changes after this mutation
    /// in the same batch, up to the next `Transaction`, move to their new
    /// values over `duration_ms` along `curve`. A `duration_ms` of 0 ends
    /// animation for the changes after it. See "Transactions" in
    /// `docs/BACKEND_CONTRACT.md`.
    Transaction {
        duration_ms: u32,
        curve: AnimationCurve,
    },
    /// Replace the window's subtitle (empty removes it).
    SetWindowSubtitle {
        window: WindowId,
        subtitle: String,
    },
    /// Replace the window's toolbar, or remove it with `None`. An item whose
    /// id is on the window's current toolbar stays: keep its native item,
    /// with a search field's text, selection, focus and composition, and
    /// give it its new properties and order. It is of the same kind (a
    /// toggle, with `checked` set, is not a plain button) and in the same
    /// placement. Every other id is new. Destructure with `..`: fields may
    /// be added.
    SetToolbar {
        window: WindowId,
        toolbar: Option<NativeToolbar>,
    },
    /// Update the state of an item of the window's current toolbar. Ignore
    /// an id that is not in it (a toolbar replaced since).
    SetToolbarItemState {
        window: WindowId,
        item: ToolbarItemId,
        enabled: bool,
        checked: Option<bool>,
    },
    /// Answer `Event::NavigationRequested` for web view `id`: let the
    /// navigation `navigation` proceed, or cancel it. Exactly one per
    /// request, in the batch that answers its event.
    DecideNavigation {
        id: WidgetId,
        navigation: u64,
        allow: bool,
    },
    /// Deliver `message` to the JavaScript of web view `id` (see "Web
    /// view" in the contract for the page-side API). Messages are delivered
    /// in order; one sent before the page loads waits for it.
    PostWebMessage {
        id: WidgetId,
        message: String,
    },
    /// Append `text` to log view `id`, then drop the oldest lines beyond
    /// its `MaxLines`. Only the new text crosses the protocol: a log never
    /// resends what it already shows.
    AppendText {
        id: WidgetId,
        text: String,
    },
    /// Show, update or (with `None`) remove the status item `id` in the
    /// menu bar (macOS) or the system tray (Windows, Linux). Item ids of
    /// its menu are new, as for `SetMenuBar`.
    SetStatusItem {
        id: StatusItemId,
        item: Option<NativeStatusItem>,
    },
    /// How the app appears in the Dock or taskbar. Sent in `init`'s batch
    /// when it is not `Regular`.
    SetActivationPolicy {
        policy: ActivationPolicy,
    },
    /// Replace the system clipboard's contents with `text`.
    SetClipboardText {
        text: String,
    },
    /// Open `url` in the user's default browser (or the app registered for
    /// its scheme). Nothing is reported back.
    OpenUrl {
        url: String,
    },
    /// Scroll every scroll view containing `id` the least distance that
    /// brings the widget's frame into view (none if it already is), after
    /// the whole batch is applied, so its frames are current. Ignored for a
    /// widget in no scroll view. Always supported.
    ScrollToVisible {
        id: WidgetId,
    },
    /// Have assistive technology read `message` out without moving focus:
    /// a toast appearing, a task finishing. `priority` says whether it
    /// waits for what is being read. `window` is the window it concerns,
    /// if any (some platforms post it on that window's element). Nothing
    /// is reported back; with no screen reader running it does nothing.
    Announce {
        window: Option<WindowId>,
        message: String,
        priority: AnnouncementPriority,
    },
    /// Replace a window's background, as `CreateWindow`'s `background` sets
    /// it (WS-9 Phase D). `Solid` paints the window, title bar included
    /// where the platform allows, with the colour; `Default` gives the
    /// window back to the platform. The core sends it for a window whose
    /// theme paints its own window ([`Theme::window_background`]) when that
    /// colour or the window's appearance changes, and only to a backend
    /// with [`Capabilities::window_background_updates`].
    ///
    /// [`Theme::window_background`]: crate::theme::Theme::window_background
    SetWindowBackground {
        window: WindowId,
        background: WindowBackground,
    },
    /// Replace the text of search field `item` on the window's current
    /// toolbar, as the app wrote it (sent right after `SetToolbar` for a
    /// field that starts with text). Do not report it back with
    /// `ToolbarSearchChanged`; keep the insertion point at the end. Ignore
    /// an id that is not a search field of the current toolbar. Needs
    /// `Capabilities::toolbar_search_control`.
    SetToolbarSearchText {
        window: WindowId,
        item: ToolbarItemId,
        text: String,
    },
    /// Give keyboard focus to search field `item` on the window's current
    /// toolbar (AppKit: make its field first responder, revealing it from
    /// the overflow or an expanding search item; Win32: focus its edit
    /// control; GTK: grab the entry's focus, opening its search bar). Like
    /// `Mutation::Focus`, it does not activate the window. The field takes
    /// focus from the window's focused widget (one focus owner), which
    /// reports `FocusChanged { focused: false }`. Ignore an id that is not
    /// a search field of the current toolbar, and a disabled field: the
    /// focus stays where it is. Needs
    /// `Capabilities::toolbar_search_control`.
    FocusToolbarItem {
        window: WindowId,
        item: ToolbarItemId,
    },
    /// Bring window `window` to the front, make it the key window and
    /// activate the app (deminiaturising or restoring it first), as far as
    /// the platform lets a running app take the foreground; an app with
    /// [`ActivationPolicy::Prohibited`] is not activated. Applied after
    /// the batch, so a window created in the same batch is shown first.
    /// Ignore an unknown window. Needs `Capabilities::window_focus`.
    /// Appended in protocol version 10.
    FocusWindow {
        window: WindowId,
    },
    /// After the batch is applied, present an alert that belongs to no
    /// window, then report exactly one `AlertCompleted { id }`. `behavior`
    /// says what it blocks: every window of the app (`Block` and
    /// `BlockApp`; those show one at a time in the app) or nothing
    /// (`NonBlocking`). Status-item menus keep working under each.
    /// `buttons` is never empty. Needs
    /// `Capabilities::windowless_alerts`. Destructure with `..`: fields
    /// may be added. Appended in protocol version 10.
    ShowAppAlert {
        id: u64,
        style: AlertStyle,
        title: String,
        message: String,
        buttons: Vec<AlertButton>,
        behavior: AlertBehavior,
        /// As in `ShowAlert`. Such an alert has no presentation: with no
        /// window to be drawn in it is native.
        suppression: Option<AlertSuppression>,
    },
    /// Load web view `id`'s page again, as the user's Reload would: the
    /// page shown, or the one that failed to load or lost its process
    /// (whose count of restarts begins again). The app's own load, so the
    /// core is not asked. Needs `Capabilities::web_view_failures`.
    ReloadWebView {
        id: WidgetId,
    },
    /// Whether the platform adds a menu bar, menu items and shortcuts of
    /// its own. Sent once, first in `init`'s batch, when the app asked for
    /// [`StandardMenuBar::None`]; see "The standard bar" in the contract.
    /// Needs `Capabilities::standard_menu_bar`.
    SetStandardMenuBar {
        bar: StandardMenuBar,
    },
    /// Edit table `id`'s rows: the model reaches `revision`, one more than
    /// before. The backend shifts the rows, heights and selection it holds
    /// and keeps the anchor as `anchor` says. Needs `Capabilities::tables`;
    /// see "Tables" in the contract. Version 16.
    EditRows {
        id: WidgetId,
        revision: u64,
        edit: RowEdit,
        anchor: AnchorRule,
    },
    /// Supply or replace rows' content, at the revision reached at this
    /// point of the batch.
    PutRows {
        id: WidgetId,
        rows: Vec<TableRow>,
    },
    /// The core no longer keeps these rows: drop their content and keep
    /// their heights.
    ReleaseRows {
        id: WidgetId,
        rows: Vec<RowId>,
    },
    /// Every row height of table `id` is an estimate again (a column's
    /// width, the font, the scale or the row style changed).
    ForgetRowHeights {
        id: WidgetId,
    },
    /// The selection, as the core decided it; never echoed.
    SelectRows {
        id: WidgetId,
        ranges: Vec<RowRange>,
        lead: Option<u32>,
    },
    /// Scroll so row `index` is in view at `align`.
    ScrollToRow {
        id: WidgetId,
        index: u32,
        align: RowAlign,
    },
    /// The answer to `Event::LocateRow` number `request`, holding at
    /// `revision`; `row: None`: the id left the model, or no later row
    /// matches.
    RowLocated {
        id: WidgetId,
        request: u64,
        revision: u64,
        row: Option<RowRef>,
    },
    /// Change cell grid `id`'s viewport by `patch`. A patch whose `base`
    /// is not the revision shown is ignored until a snapshot comes, and
    /// asked for once with `Event::CellSnapshotRequested`. Boxed to keep
    /// `Mutation` small. Needs `Capabilities::cell_grid`; see "Cell grids"
    /// in the contract.
    UpdateCells {
        id: WidgetId,
        patch: Box<CellPatch>,
    },
    /// Read the clipboard's text and answer with `Event::CellPaste`.
    PasteCells {
        id: WidgetId,
    },
    AnswerWebDownload {
        id: WidgetId,
        download: u64,
        answer: WebDownloadAnswer,
    },
    CancelWebDownload {
        id: WidgetId,
        download: u64,
    },
    DownloadNavigation {
        id: WidgetId,
        navigation: u64,
    },
}

/// A notification from the backend to the core.
///
/// Backends deliver events one at a time from the main thread and apply the
/// returned mutation batch before delivering the next event.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum Event {
    /// The window's content area changed size (logical points). Also deliver
    /// once after the window is first shown if the actual content size
    /// differs from the requested size.
    WindowResized {
        window: WindowId,
        width: f32,
        height: f32,
    },
    /// The user asked to close the window. The core decides whether a
    /// `CloseWindow`/`Quit` follows; the backend must not close on its own.
    WindowCloseRequested {
        window: WindowId,
    },
    Clicked {
        id: WidgetId,
    },
    /// Every user edit to a text input, after the fact. Equivalent to
    /// [`Event::TextEdited`] with `composing: false`; backends that report
    /// IME composition send `TextEdited` instead.
    TextChanged {
        id: WidgetId,
        text: String,
    },
    /// Enter pressed in a text input.
    Submitted {
        id: WidgetId,
    },
    Toggled {
        id: WidgetId,
        value: bool,
    },
    ValueChanged {
        id: WidgetId,
        value: f64,
    },
    /// The user picked an option in a `Select` or `RadioGroup`. Only user
    /// interactions emit this — never `Items`/`Selected` prop applications
    /// or clamping.
    SelectionChanged {
        id: WidgetId,
        index: usize,
    },
    HoverChanged {
        id: WidgetId,
        hovered: bool,
    },
    AppearanceChanged(Appearance),
    Tick {
        id: u64,
    },
    /// The effective appearance of one native window changed. Appended for
    /// protocol compatibility; new backends must prefer this over the legacy
    /// process-wide `AppearanceChanged` event.
    WindowAppearanceChanged {
        window: WindowId,
        appearance: Appearance,
    },
    FileDialogCompleted {
        id: u64,
        /// Crosses the wire as a [`NativePath`](crate::tree::NativePath),
        /// so a file name that is not valid Unicode arrives intact
        /// (version 16).
        #[cfg_attr(
            feature = "wire",
            serde(with = "crate::tree::native_path::optional_path")
        )]
        path: Option<PathBuf>,
    },
    /// Every user edit to a text input, with its IME composition state. See
    /// "Text input and IME composition" in `docs/BACKEND_CONTRACT.md` for who
    /// owns a `Text` held during composition.
    TextEdited(TextEdit),
    /// A widget gained (`focused: true`) or lost keyboard focus. Sent for
    /// user focus changes and for those caused by `Mutation::Focus`.
    FocusChanged {
        id: WidgetId,
        focused: bool,
    },
    /// A key was pressed while a focusable `Surface` had focus. Text
    /// controls handle their own keys and do not report them.
    KeyDown {
        id: WidgetId,
        key: Key,
        modifiers: Modifiers,
    },
    /// The window's backing scale factor (device pixels per logical point)
    /// is now `scale`. Sent after the window is created when the scale is not
    /// 1.0, and whenever it changes (moving to another display, changing the
    /// display's resolution). The core snaps frame edges to this grid.
    WindowScaleChanged {
        window: WindowId,
        scale: f32,
    },
    /// The user chose an enabled menu item that reports actions
    /// ([`NativeMenuItem::action`]). `window` is the key window for a menu
    /// bar item (`None` when no window of the app is key) and the widget's
    /// window for a context menu item.
    MenuAction {
        item: MenuItemId,
        window: Option<WindowId>,
    },
    /// The user asked for a context menu on a widget with
    /// `Prop::ContextMenu(true)`, at `(x, y)` relative to its frame origin
    /// (the frame's centre when asked from the keyboard). The core answers
    /// with `ShowContextMenu` for it, or with nothing.
    ContextMenuRequested {
        id: WidgetId,
        x: f32,
        y: f32,
    },
    /// The context menu `opening` of widget `id` ended without a
    /// `MenuAction`: the user dismissed it, chose a role item the platform
    /// performs itself (Copy, ...), or the widget was hidden. Not sent for a
    /// destroyed widget or after `CloseContextMenu`. The core drops the
    /// opening's handlers; a report for an older opening is ignored.
    ContextMenuClosed {
        id: WidgetId,
        opening: u64,
    },
    /// The alert `id` closed: `button` is the index of the chosen button,
    /// or `None` when it closed without one. `suppressed` is the state of
    /// its suppression checkbox then, whichever way it closed; `false` for
    /// an alert without one.
    AlertCompleted {
        id: u64,
        button: Option<usize>,
        suppressed: bool,
    },
    /// A file dialog's result, with every chosen path. Supersedes
    /// `FileDialogCompleted`, which means the same with at most one path.
    FileDialogFinished(FileDialogResult),
    /// A pointer event for a widget with `Prop::PointerEvents`.
    Pointer(PointerEvent),
    /// The platform's accessibility or display settings changed. Sent after
    /// `init`'s batch is applied when they differ from
    /// `Environment::default()`, and on every change after that, always
    /// with every field.
    EnvironmentChanged(Environment),
    /// The waker the backend installed with
    /// [`UiCore::set_waker`](crate::UiCore::set_waker) fired, and the
    /// backend is back on the UI thread: run the work posted through
    /// [`UiHandle`](crate::UiHandle)s. Same as
    /// [`UiCore::wake`](crate::UiCore::wake); a backend may call either.
    Wake,
    /// The part of the window's content area the title bar, toolbar and
    /// window buttons cover changed. Sent after the window is created when
    /// the insets are not zero (a [`WindowStyle::FullSizeContent`] window),
    /// and whenever they change (a toolbar appears, the window enters full
    /// screen). Never sent for a `Plain` window, whose content starts below
    /// the title bar.
    WindowInsetsChanged {
        window: WindowId,
        insets: WindowInsets,
    },
    /// The user activated toolbar item `item` of `window` (a click, its
    /// keyboard shortcut, or Return in a search item).
    ToolbarAction {
        window: WindowId,
        item: ToolbarItemId,
    },
    /// The user edited the text of the toolbar search item `item`. Report
    /// what the user committed (an input method's result) while the field
    /// took input also when the item is disabled by then, once; for an item
    /// that is gone, nothing.
    ToolbarSearchChanged {
        window: WindowId,
        item: ToolbarItemId,
        text: String,
    },
    /// The user moved a split view's divider or collapsed or expanded a
    /// pane.
    SplitChanged(SplitChange),
    /// A web view is about to navigate somewhere the app did not ask for
    /// (a link, a redirect, a script, a request for a new window). The
    /// backend holds the navigation until the core answers with
    /// `DecideNavigation`.
    NavigationRequested(NavigationRequest),
    /// A web view committed a navigation: it now shows `url`.
    WebViewNavigated {
        id: WidgetId,
        url: String,
    },
    /// The title of a web view's page changed.
    WebViewTitleChanged {
        id: WidgetId,
        title: String,
    },
    /// The page in a web view posted `message` to the host.
    WebViewMessage {
        id: WidgetId,
        message: String,
    },
    /// The user clicked status item `id` (one without a menu: a status
    /// item with a menu opens it instead, and reports its choice as
    /// `MenuAction`).
    StatusItemClicked {
        id: StatusItemId,
        button: PointerButton,
    },
    /// The user asked to reopen the app while it was running: clicked its
    /// Dock icon or launched it again. `has_visible_windows` says whether
    /// any of its windows was visible.
    Reopen {
        has_visible_windows: bool,
    },
    /// The platform asked the app to quit: its Quit command, logout,
    /// restart or shutdown. The core asks every open window to close, in
    /// ascending id order, as `WindowCloseRequested` would. If none
    /// refuses, the batch ends with `Quit`, whether or not the app keeps
    /// running without windows; a batch without `Quit` means the app
    /// refused. See "Termination" in the contract.
    QuitRequested,
    /// The menu of status item `id` came on screen; `item` is any item of
    /// it. The core keeps the handlers of that menu's items, however many
    /// newer menus it sends, until it hears that another is shown. Not
    /// needed for a menu without items.
    StatusMenuShown {
        id: StatusItemId,
        item: MenuItemId,
    },
    /// The user opened a menu of the app's menu bar; `item` is any item of
    /// the bar. The core keeps the handlers of that bar's items, whatever
    /// bars it sends, until another bar is shown. Not needed for a bar
    /// without items.
    MenuBarShown {
        item: MenuItemId,
    },
    /// A web view could not load a page, or lost the one it showed for
    /// good. Not for a navigation that was refused, stopped or replaced by
    /// another, nor for a page the server answered with an HTTP error: that
    /// is a page.
    WebViewLoadFailed(WebViewFailure),
    /// A toolbar overflow menu the backend draws itself (a snapshot of the
    /// toolbar as it opened, as Win32's command bar shows) opened or
    /// closed. While it is open the core keeps the toolbar it showed, its
    /// items' handlers and reactive state, however often the app rebuilds
    /// the toolbar, and runs a `ToolbarAction` for an item it showed
    /// enabled. The backend reports the item chosen from it before the
    /// closing. Not sent by a backend whose overflow menu is built from the
    /// live toolbar (AppKit's), nor one without an overflow menu.
    ToolbarOverflowShown {
        window: WindowId,
        open: bool,
    },
    /// Table `id` shows `rows` at `revision`, after layout and before the
    /// frame is drawn: sent by the backend's row step when the range or
    /// the revision differs from the last one it sent. The core answers
    /// with `PutRows` and `ReleaseRows`. Version 16.
    RowsVisible {
        id: WidgetId,
        revision: u64,
        rows: RowRange,
    },
    /// A row out of view is needed (by an accessibility client or
    /// `ScrollToRow`).
    RowWanted {
        id: WidgetId,
        revision: u64,
        index: u32,
    },
    /// The user selected rows with the pointer (native on AppKit and GTK).
    /// The core takes out disabled rows and answers with `SelectRows` if
    /// the result differs. A click in a table that does not select reports
    /// empty ranges with the clicked row as `lead`.
    RowSelectionChanged {
        id: WidgetId,
        revision: u64,
        ranges: Vec<RowRange>,
        lead: Option<RowRef>,
    },
    /// A key that moves or extends the selection, or Select All. The core
    /// decides and answers with `SelectRows` and `ScrollToRow`.
    RowSelectIntent {
        id: WidgetId,
        intent: SelectIntent,
    },
    /// The user activated rows (Return, a double or single click), named
    /// as they were at the key press or click.
    RowsActivated {
        id: WidgetId,
        revision: u64,
        targets: ActivationTargets,
    },
    /// Where is a row the backend knows only by id, name or identifier?
    /// Answered with `Mutation::RowLocated` carrying `request`.
    LocateRow {
        id: WidgetId,
        request: u64,
        query: RowQuery,
    },
    /// The user asked for a context menu on a row (`None`: on the empty
    /// area), at (`x`, `y`) in the table.
    RowMenuRequested {
        id: WidgetId,
        revision: u64,
        row: Option<RowRef>,
        x: f32,
        y: f32,
    },
    /// A native interaction the core cannot see started (`held`) or ended
    /// in a row (a native slider dragged, a pop-up open): the core pins
    /// the row meanwhile.
    RowHeld {
        id: WidgetId,
        row: RowId,
        held: bool,
    },
    /// The user typed to select a row by its name.
    TableTypeSelect {
        id: WidgetId,
        text: String,
    },
    /// The user resized a column.
    ColumnResized {
        id: WidgetId,
        column: ColumnId,
        width: f32,
    },
    /// The user moved a column to display position `to`.
    ColumnMoved {
        id: WidgetId,
        column: ColumnId,
        to: u32,
    },
    /// The user clicked a sortable column's header; the core picks the
    /// direction.
    SortRequested {
        id: WidgetId,
        column: ColumnId,
    },
    /// The user changed a `DatePicker`'s value.
    DateChanged {
        id: WidgetId,
        value: DateTime,
    },
    /// The user chose a colour in a `ColorWell`'s panel; `committed`:
    /// final (the panel closed, the drag ended), not live.
    ColorChanged {
        id: WidgetId,
        color: Rgba,
        committed: bool,
    },
    /// An assistive client set or stepped a surface's
    /// `Prop::AccessibilityRange` to `value`; the core clamps.
    AccessibilityAdjusted {
        id: WidgetId,
        value: f64,
    },
    /// Text committed in a `CellGrid`, by typing or an input method, once.
    CellText {
        id: WidgetId,
        text: String,
    },
    /// A `CellGrid`'s marked text; `caret` in characters (Unicode scalar
    /// values) from its start. Empty text: the composition ended.
    CellComposition {
        id: WidgetId,
        text: String,
        caret: u32,
    },
    /// The clipboard's text, the answer to `Mutation::PasteCells`.
    CellPaste {
        id: WidgetId,
        text: String,
    },
    /// The user scrolled a `CellGrid`: `line` is at its top edge now. The
    /// core answers with a patch for the new `top_line`.
    CellScrolled {
        id: WidgetId,
        line: f64,
    },
    /// A patch's `base` is missing; `have` is the revision shown. Sent
    /// once until a snapshot answers it.
    CellSnapshotRequested {
        id: WidgetId,
        have: Option<u64>,
    },
    /// An assistive client asked to select a grid's text from `start` to
    /// `end`. The core owns the selection and answers with a patch.
    CellSelectRequested {
        id: WidgetId,
        start: TextPoint,
        end: TextPoint,
    },
    // Keep the strings for this rare event out of every input event.
    WebDownloadRequested(Box<WebDownloadRequest>),
    WebDownloadChanged(WebDownloadChange),
    /// Downloads that the page in `id` asked for and that will not come. No
    /// [`Event::WebDownloadRequested`] was sent for them, and none will be.
    /// Collected: one report for each reason, at most every 100 ms.
    WebDownloadsMissed {
        id: WidgetId,
        missed: Box<DownloadsMissed>,
    },
    /// Assistive technology asked for `action` on a surface that offers it
    /// ([`Prop::AccessibilityActions`]). An action the surface does not
    /// offer now, or that the core does not know, does nothing.
    AccessibilityAction {
        id: WidgetId,
        action: AccessibilityAction,
    },
    /// Assistive technology pressed `row` of table `id`, which offers that
    /// ([`Prop::AccessibilityActions`]). The core does what a click that
    /// activates the row does: the focus, the selection, the activation.
    RowPressed {
        id: WidgetId,
        revision: u64,
        row: RowRef,
    },
}

/// Font parameters that affect text measurement.
///
/// `#[non_exhaustive]` (§3.4): build one with [`TextStyle::new`] and the
/// builder methods, or start from [`TextStyle::default`].
///
/// ```
/// use aluminium_core::{FontFamily, FontWeight, TextStyle};
/// let style = TextStyle::new(13.0).weight(FontWeight::SEMIBOLD).family(FontFamily::Mono);
/// assert!(style.is_bold());
/// assert_eq!(TextStyle::new(13.0).bold(true).weight, FontWeight::BOLD);
/// ```
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct TextStyle {
    /// Size in logical units, the same units as geometry.
    pub size: f32,
    /// The numeric weight (400 regular, 700 bold). A measurer or backend
    /// that has only regular and bold uses [`TextStyle::is_bold`].
    pub weight: FontWeight,
    pub family: FontFamily,
    /// Line height as a multiple of the font's natural line height;
    /// `None` is the natural height. A measurer that honours it scales
    /// each line's height (the [`HeuristicMeasurer`] does).
    pub line_height: Option<f32>,
    /// Proportional or tabular digits ([`Prop::Figures`]).
    pub figures: Figures,
}

impl TextStyle {
    /// Regular system text at `size`.
    pub fn new(size: f32) -> Self {
        Self {
            size,
            ..Self::default()
        }
    }

    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.weight = weight;
        self
    }

    /// Bold (700) or regular (400).
    pub fn bold(mut self, bold: bool) -> Self {
        self.weight = if bold {
            FontWeight::BOLD
        } else {
            FontWeight::REGULAR
        };
        self
    }

    pub fn family(mut self, family: FontFamily) -> Self {
        self.family = family;
        self
    }

    pub fn line_height(mut self, line_height: Option<f32>) -> Self {
        self.line_height = line_height;
        self
    }

    pub fn figures(mut self, figures: Figures) -> Self {
        self.figures = figures;
        self
    }

    /// Whether a font with only regular and bold faces should use bold:
    /// weights of 600 (semibold) and above.
    pub const fn is_bold(&self) -> bool {
        self.weight.is_bold()
    }
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            size: crate::style::DEFAULT_FONT_SIZE,
            weight: FontWeight::REGULAR,
            family: FontFamily::System,
            line_height: None,
            figures: Figures::Proportional,
        }
    }
}

/// A numeric font weight, 1 to 1000, as in CSS and OpenType: 400 is
/// regular and 700 bold.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct FontWeight(pub u16);

impl FontWeight {
    pub const THIN: FontWeight = FontWeight(100);
    pub const EXTRA_LIGHT: FontWeight = FontWeight(200);
    pub const LIGHT: FontWeight = FontWeight(300);
    pub const REGULAR: FontWeight = FontWeight(400);
    pub const MEDIUM: FontWeight = FontWeight(500);
    pub const SEMIBOLD: FontWeight = FontWeight(600);
    pub const BOLD: FontWeight = FontWeight(700);
    pub const HEAVY: FontWeight = FontWeight(800);
    pub const BLACK: FontWeight = FontWeight(900);

    /// Weights of 600 and above: what a font with only regular and bold
    /// faces draws bold.
    pub const fn is_bold(self) -> bool {
        self.0 >= 600
    }

    /// Whether the weight is in CSS's range, 1 to 1000.
    pub const fn is_valid(self) -> bool {
        self.0 >= 1 && self.0 <= 1000
    }
}

impl Default for FontWeight {
    fn default() -> Self {
        FontWeight::REGULAR
    }
}

/// The vertical metrics of a font at a [`TextStyle`], in logical points:
/// what first-baseline alignment needs. A line of text is `ascent +
/// descent + line_gap` tall, and its baseline is `ascent` below the top of
/// its text box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FontMetrics {
    /// From the top of the line to the baseline.
    pub ascent: f32,
    /// From the baseline to the bottom of the glyphs (positive).
    pub descent: f32,
    /// Extra leading below the descent, to the next line.
    pub line_gap: f32,
}

/// Measures text so the layout engine can size labels, buttons, and
/// checkboxes. Provided by the backend (platform text APIs give exact
/// results); the headless backend uses a heuristic.
pub trait TextMeasurer {
    /// Measure `text` at `style`. `max_width` is `Some` when the text may
    /// wrap; the result must then fit that width (wrapping onto multiple
    /// lines) — though never narrower than the longest word (words don't
    /// break). Empty text measures as (0, line-height).
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size;

    /// Width in logical points that a vertical scrollbar permanently steals
    /// from a `Scroll` widget's content area. Platforms with overlay
    /// scrollers (macOS, GTK, iOS) return 0 (the default); Win32 returns the
    /// classic scrollbar width (`SM_CXVSCROLL` at the window's DPI). The
    /// core reserves this gutter during layout so content is never clipped
    /// behind the scrollbar.
    fn scrollbar_inset(&self) -> f32 {
        0.0
    }

    /// [`scrollbar_inset`](Self::scrollbar_inset) for a scroll view whose
    /// bars are `bars` ([`Prop::ScrollBars`]). The default ignores the
    /// presentation; a backend that draws overlay bars by default and
    /// classic ones on request (Win32) answers per presentation.
    fn scrollbar_inset_for(&self, bars: ScrollBars) -> f32 {
        let _ = bars;
        self.scrollbar_inset()
    }

    /// Whether the backend renders `family` (the default says yes). For a
    /// family it does not support, the backend leaves the native font as it
    /// is, so the core keeps measuring with the previous family (the system
    /// font at creation) and layout matches what is drawn. Backends that
    /// ignore families entirely can keep the default: they render and
    /// measure every family the same way.
    ///
    /// A backend that registers app fonts ([`crate::fonts`]) supports every
    /// [`FontFamily::Named`] family, registered or not: it draws and
    /// measures an unregistered one in the system font, and re-resolves it
    /// when [`fonts::generation`](crate::fonts::generation) changes.
    fn supports_family(&self, family: FontFamily) -> bool {
        let _ = family;
        true
    }

    /// The vertical metrics of the font at `style`. Backends with real
    /// fonts report the font's own (Core Text, Pango, DirectWrite). The
    /// default approximates a system UI font (ascent 0.95 em, descent
    /// 0.25 em) and gives the rest of the measured empty-line height to the
    /// line gap, so the three add up to the line height `measure` reports.
    /// When that line is shorter than 1.2 em, the ascent and descent are
    /// scaled down in proportion to fill it exactly, with no gap: a
    /// baseline never falls below the line box it belongs to.
    fn font_metrics(&self, style: &TextStyle) -> FontMetrics {
        approximate_font_metrics(style, self.measure("", style, None).height)
    }

    /// The cell of a monospaced grid at `style`, for a window at `scale`
    /// device pixels per point: the advance of `0` wide, a line of
    /// [`font_metrics`](Self::font_metrics) tall, each rounded up to whole
    /// device pixels, with the baseline on a device pixel. Backends with
    /// exact font data override it.
    ///
    /// The advance is the glyph's own, not a measured box: a measurer may
    /// round a width up to whole points (AppKit does), which would round
    /// twice. So it measures a run of [`CELL_ADVANCE_RUN`] zeros and
    /// divides, which is within `1 / CELL_ADVANCE_RUN` points of the glyph
    /// advance, and forgives up to [`CELL_ADVANCE_SLACK`] device pixels of
    /// that error before rounding up: the 13-point system monospaced `0`
    /// (8.036 pt) is 8.5 pt wide at 2×, not 9.
    fn cell_metrics(&self, style: &TextStyle, scale: f32) -> CellMetrics {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let up = |v: f32| (v * scale).ceil() / scale;
        let metrics = self.font_metrics(style);
        let line = metrics.ascent + metrics.descent + metrics.line_gap;
        let run = "0".repeat(CELL_ADVANCE_RUN);
        let advance = self.measure(&run, style, None).width / CELL_ADVANCE_RUN as f32;
        let width = ((advance * scale - CELL_ADVANCE_SLACK).ceil() / scale).max(1.0 / scale);
        let height = up(line);
        let baseline = ((metrics.ascent + (height - line) / 2.0) * scale).round() / scale;
        CellMetrics::new(width, height, baseline, style.size)
    }
}

/// [`TextMeasurer::font_metrics`]' default: a system UI font's ascent and
/// descent fitted to a measured empty line of height `line`.
fn approximate_font_metrics(style: &TextStyle, line: f32) -> FontMetrics {
    let (ascent, descent) = (style.size * 0.95, style.size * 0.25);
    let line = line.max(0.0);
    let glyphs = ascent + descent;
    if glyphs > line {
        let scale = if glyphs > 0.0 { line / glyphs } else { 0.0 };
        return FontMetrics {
            ascent: ascent * scale,
            descent: descent * scale,
            line_gap: 0.0,
        };
    }
    FontMetrics {
        ascent,
        descent,
        line_gap: line - glyphs,
    }
}

/// How many zeros [`TextMeasurer::cell_metrics`] measures to find the
/// advance of one.
pub const CELL_ADVANCE_RUN: usize = 1000;

/// The measuring error, in device pixels, that
/// [`TextMeasurer::cell_metrics`] forgives before it rounds a cell's width
/// up. A measurer that rounds a box up to whole points adds under one
/// point over [`CELL_ADVANCE_RUN`] zeros, so under 0.001 pt per cell,
/// 0.004 px at 4×; forgiving that much can make a cell at most 0.004 px
/// narrower than its glyph, which no display shows.
pub const CELL_ADVANCE_SLACK: f32 = 0.004;

/// What the core asks a backend about its native widgets while it handles
/// an event, synchronously and outside the wire (like [`TextMeasurer`]).
/// Installed with [`UiCore::set_native_geometry`](crate::UiCore::set_native_geometry);
/// without one, every answer is `None` and the core uses its own layout.
///
/// The core calls it only from inside `handle_event`, `flush` or
/// [`UiCore::focus_ring`](crate::UiCore::focus_ring), so a backend must not
/// hold a borrow of its own state across those calls
/// (the backends here release theirs before dispatching).
pub trait NativeGeometry {
    /// How far the `Scroll` widget `scroll` is scrolled: the point of its
    /// content at the viewport's top-left corner, in logical points (`x`
    /// to the right, `y` down). A `Table` answers the same for its rows,
    /// from the top of the first row (W6-C): the point at the *widget's*
    /// top-left corner, so how far the rows are scrolled less the height of
    /// a shown header, which is negative at rest. `None` when the widget is
    /// unknown or neither, which the core takes as `(0, 0)`. The core subtracts
    /// it from the frames of what is inside, so an overlay anchored to a
    /// widget in a scrolled view opens at the widget's on-screen box.
    fn scroll_offset(&self, scroll: WidgetId) -> Option<(f32, f32)>;
}

/// Character-metrics approximation used by the headless backend and as a
/// fallback. Not pixel-accurate, but stable and monotonic, which is all the
/// layout tests need.
pub struct HeuristicMeasurer;

impl TextMeasurer for HeuristicMeasurer {
    /// A registered family ([`FontFamily::Named`]) is measured with its
    /// face's own metrics.
    fn font_metrics(&self, style: &TextStyle) -> FontMetrics {
        let stack = crate::fonts::TextStack::Shaping;
        if let Some(face) = crate::fonts::measuring_face(style, stack) {
            return face.font_metrics(style, stack);
        }
        approximate_font_metrics(style, self.measure("", style, None).height)
    }

    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        // A registered family measures with the real advances and kerning
        // of the instance Core Text and Pango draw (`fonts::select_face`);
        // an unregistered one falls through to the system-font heuristic,
        // as it is drawn in the system font.
        let stack = crate::fonts::TextStack::Shaping;
        if let Some(face) = crate::fonts::measuring_face(style, stack) {
            return face.measure(text, style, max_width, stack);
        }
        // The heuristic has no font faces, so MonoDigits intentionally uses
        // the same metrics as System (with stable equal-width characters).
        // Wider glyphs as the weight grows: 0.58 em at regular (400),
        // 0.62 em at bold (700), and in proportion between and beyond, so
        // a semibold label measures between the two.
        // The two classic weights keep their exact factors, so existing
        // layouts do not move.
        let em = match style.weight {
            FontWeight::REGULAR => 0.58,
            FontWeight::BOLD => 0.62,
            w => 0.58 + (f32::from(w.0.clamp(100, 900)) - 400.0) * (0.04 / 300.0),
        };
        let char_w = style.size * em;
        let line_h = (style.size * 1.4 * style.line_height.unwrap_or(1.0)).ceil();
        if text.is_empty() {
            return Size::new(0.0, line_h);
        }
        let longest_line = |s: &str| {
            s.lines()
                .map(|l| l.chars().count() as f32 * char_w)
                .fold(0.0f32, f32::max)
        };
        let natural = longest_line(text);
        match max_width {
            Some(max) if natural > max => {
                // Words don't break: the narrowest useful wrap is the
                // longest word, even when `max` is smaller (min-content
                // measurement passes a tiny width on purpose).
                let longest_word = text
                    .split_whitespace()
                    .map(|w| w.chars().count())
                    .max()
                    .unwrap_or(1) as f32
                    * char_w;
                let width = max.max(longest_word).min(natural);
                let chars_per_line = (width / char_w).floor().max(1.0);
                let total_lines: f32 = text
                    .lines()
                    .map(|l| (l.chars().count() as f32 / chars_per_line).ceil().max(1.0))
                    .sum();
                Size::new(width.ceil(), (total_lines * line_h).ceil())
            }
            _ => {
                let lines = text.lines().count().max(1) as f32;
                Size::new(natural.ceil(), (lines * line_h).ceil())
            }
        }
    }
}

/// The [`HeuristicMeasurer`] for Windows: text in a registered family
/// measures as GDI draws it at 100% scale, in the family's static faces
/// (tabular figures in its tabular static), with whole-pixel advances and
/// kerning, and lines of the font's Windows metrics (`usWinAscent` +
/// `usWinDescent`). Everything else measures as the [`HeuristicMeasurer`]
/// has it. [`HeuristicMeasurer::for_platform`] gives it for Windows.
pub struct GdiHeuristicMeasurer;

impl TextMeasurer for GdiHeuristicMeasurer {
    fn font_metrics(&self, style: &TextStyle) -> FontMetrics {
        let stack = crate::fonts::TextStack::Gdi;
        match crate::fonts::measuring_face(style, stack) {
            Some(face) => face.font_metrics(style, stack),
            None => HeuristicMeasurer.font_metrics(style),
        }
    }

    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        let stack = crate::fonts::TextStack::Gdi;
        match crate::fonts::measuring_face(style, stack) {
            Some(face) => face.measure(text, style, max_width, stack),
            None => HeuristicMeasurer.measure(text, style, max_width),
        }
    }
}

impl HeuristicMeasurer {
    /// The headless measurer that stands in for `platform`'s text stack.
    /// Everything headless that is laid out for a platform installs this
    /// one, so that a registered font measures alike in all of it.
    pub fn for_platform(platform: crate::Platform) -> PlatformHeuristicMeasurer {
        PlatformHeuristicMeasurer(match platform {
            crate::Platform::Windows => &GdiHeuristicMeasurer,
            _ => &HeuristicMeasurer,
        })
    }
}

/// The deterministic measurer for one platform
/// ([`HeuristicMeasurer::for_platform`]).
#[derive(Clone, Copy)]
pub struct PlatformHeuristicMeasurer(&'static dyn TextMeasurer);

impl TextMeasurer for PlatformHeuristicMeasurer {
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        self.0.measure(text, style, max_width)
    }
    fn scrollbar_inset(&self) -> f32 {
        self.0.scrollbar_inset()
    }
    fn scrollbar_inset_for(&self, bars: ScrollBars) -> f32 {
        self.0.scrollbar_inset_for(bars)
    }
    fn supports_family(&self, family: FontFamily) -> bool {
        self.0.supports_family(family)
    }
    fn font_metrics(&self, style: &TextStyle) -> FontMetrics {
        self.0.font_metrics(style)
    }
    fn cell_metrics(&self, style: &TextStyle, scale: f32) -> CellMetrics {
        self.0.cell_metrics(style, scale)
    }
}

// ---- Menus -----------------------------------------------------------------

/// Identifies one item of a menu the core sent with [`Mutation::SetMenuBar`]
/// or [`Mutation::ShowContextMenu`]. Allocated by the core, unique across
/// the menu bar and every context menu, and never reused: a menu that is
/// replaced gets new ids, so an action reported for an old id is stale and
/// the core ignores it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct MenuItemId(pub u64);

/// A standard menu item whose behaviour the platform defines. The core
/// fills in a role item's title and shortcut ([`MenuRole::title`],
/// [`MenuRole::shortcut`]); a backend may replace both with the platform's
/// own, localized ones.
///
/// What activating a role item does depends on its role and on
/// [`NativeMenuItem::action`]; see "Menus" in `docs/BACKEND_CONTRACT.md`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum MenuRole {
    /// Show the app's About panel. Without an app action, the platform's
    /// standard panel (AppKit `orderFrontStandardAboutPanel:`).
    About,
    /// Open the app's settings. Without an app action the item is
    /// disabled.
    Settings,
    /// Quit the app. Without an app action, the backend asks the core to
    /// close every window, as the platform's own quit command does.
    Quit,
    /// macOS only: hide the app.
    Hide,
    /// macOS only: hide the other apps.
    HideOthers,
    /// macOS only: show every app.
    ShowAll,
    /// macOS only: the Services submenu.
    Services,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    /// Delete the selection.
    Delete,
    SelectAll,
    /// Ask to close the key window (a `WindowCloseRequested`).
    CloseWindow,
    /// Minimize the key window.
    Minimize,
    /// Zoom (maximize or restore) the key window.
    Zoom,
    /// macOS only: bring every window of the app to the front.
    BringAllToFront,
}

impl MenuRole {
    /// The default English title. `…` follows a title whose action asks for
    /// more input.
    pub const fn title(self) -> &'static str {
        match self {
            MenuRole::About => "About",
            MenuRole::Settings => "Settings…",
            MenuRole::Quit => "Quit",
            MenuRole::Hide => "Hide",
            MenuRole::HideOthers => "Hide Others",
            MenuRole::ShowAll => "Show All",
            MenuRole::Services => "Services",
            MenuRole::Undo => "Undo",
            MenuRole::Redo => "Redo",
            MenuRole::Cut => "Cut",
            MenuRole::Copy => "Copy",
            MenuRole::Paste => "Paste",
            MenuRole::Delete => "Delete",
            MenuRole::SelectAll => "Select All",
            MenuRole::CloseWindow => "Close Window",
            MenuRole::Minimize => "Minimize",
            MenuRole::Zoom => "Zoom",
            MenuRole::BringAllToFront => "Bring All to Front",
        }
    }

    /// The standard shortcut on the platform this binary was built for
    /// ([`MenuRole::shortcut_for`]).
    pub const fn shortcut(self) -> Option<Shortcut> {
        self.shortcut_for(crate::theme::Platform::current())
    }

    /// The standard shortcut on `platform`, with its primary modifier. The
    /// core gives a [`MenuItem::role`](crate::view::MenuItem::role) the
    /// shortcut of its backend's platform.
    pub const fn shortcut_for(self, platform: crate::theme::Platform) -> Option<Shortcut> {
        let primary = Modifiers::primary_for(platform);
        let primary_shift = Modifiers(primary.0 | Modifiers::SHIFT.0);
        let apple = matches!(platform, crate::theme::Platform::MacOS);
        Some(match self {
            MenuRole::Settings if apple => Shortcut::primary_for(',', platform),
            MenuRole::Quit if apple => Shortcut::primary_for('q', platform),
            MenuRole::Hide if apple => Shortcut::primary_for('h', platform),
            MenuRole::HideOthers if apple => Shortcut::new(
                Key::Character('h'),
                Modifiers(Modifiers::META.0 | Modifiers::ALT.0),
            ),
            MenuRole::Undo => Shortcut::primary_for('z', platform),
            MenuRole::Redo if apple => Shortcut::new(Key::Character('z'), primary_shift),
            MenuRole::Redo => Shortcut::primary_for('y', platform),
            MenuRole::Cut => Shortcut::primary_for('x', platform),
            MenuRole::Copy => Shortcut::primary_for('c', platform),
            MenuRole::Paste => Shortcut::primary_for('v', platform),
            MenuRole::SelectAll => Shortcut::primary_for('a', platform),
            MenuRole::CloseWindow => Shortcut::primary_for('w', platform),
            MenuRole::Minimize if apple => Shortcut::primary_for('m', platform),
            _ => return None,
        })
    }

    /// Whether the role exists only on macOS. Other backends leave such
    /// items out.
    pub const fn is_macos_only(self) -> bool {
        matches!(
            self,
            MenuRole::Hide
                | MenuRole::HideOthers
                | MenuRole::ShowAll
                | MenuRole::Services
                | MenuRole::BringAllToFront
        )
    }

    /// Whether the platform always performs this role itself: editing roles
    /// act on the focused control, window roles on the key window, and the
    /// macOS app roles on the app. Such items never report
    /// [`Event::MenuAction`]. About, Settings and Quit report it when the
    /// app handles them ([`NativeMenuItem::action`]).
    pub const fn is_always_native(self) -> bool {
        !matches!(self, MenuRole::About | MenuRole::Settings | MenuRole::Quit)
    }
}

/// A submenu the platform gives special treatment.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum SubmenuRole {
    /// The Window menu: AppKit lists the open windows in it
    /// (`setWindowsMenu:`).
    Window,
    /// The Help menu: AppKit adds its search field (`setHelpMenu:`).
    Help,
}

/// One item of a [`NativeMenu`].
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct NativeMenuItem {
    pub id: MenuItemId,
    pub title: String,
    pub shortcut: Option<Shortcut>,
    /// A disabled item is shown dimmed; choosing it, or pressing its
    /// shortcut, does nothing.
    pub enabled: bool,
    /// `Some` for a checkable item: shown with a checkmark when `true`.
    pub checked: Option<bool>,
    pub role: Option<MenuRole>,
    /// The app handles activation: the backend reports
    /// [`Event::MenuAction`]. Always `true` for an item without a role. For
    /// a role item, `false` means the platform's standard behaviour (see
    /// [`MenuRole`]).
    pub action: bool,
    /// The icon before the title. A drawn menu shows it
    /// ([`MenuPresentation::Drawn`]); the native menus of every platform
    /// leave it out for now. From protocol version 18.
    pub icon: Option<Icon>,
    /// `Destructive` for an item that destroys data. A drawn menu shows it
    /// in the theme's destructive colour; the native menus of every
    /// platform show it as an ordinary item for now. A backend that reads a
    /// value it does not know takes it as [`MenuItemStyle::known`] says.
    /// From protocol version 18.
    pub style: MenuItemStyle,
}

/// What a menu item's look says about it. It does not change what choosing
/// the item does, nor its place in the menu.
///
/// More styles may be added, so the wire leaves room: a value this build
/// does not know reads as `Normal`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum MenuItemStyle {
    /// An ordinary item. The default.
    #[default]
    Normal,
    /// The item destroys data, as [`CommandRole::Destructive`](crate::components::shell::CommandRole::Destructive)
    /// and [`ButtonRole::Destructive`] do.
    Destructive,
    /// A value from a newer peer that this build does not know. Never
    /// sent; read as `Normal` ([`known`](Self::known)). Stays last: new
    /// variants go before it.
    #[doc(hidden)]
    #[cfg_attr(feature = "wire", serde(other))]
    Unknown,
}

impl MenuItemStyle {
    /// This value, or `Normal` for one this build does not know.
    pub const fn known(self) -> Self {
        match self {
            Self::Unknown => Self::Normal,
            known => known,
        }
    }
}

impl NativeMenuItem {
    /// An enabled, uncheckable item without a role or shortcut that reports
    /// [`Event::MenuAction`].
    pub fn new(id: MenuItemId, title: impl Into<String>) -> Self {
        Self {
            id,
            title: title.into(),
            shortcut: None,
            enabled: true,
            checked: None,
            role: None,
            action: true,
            icon: None,
            style: MenuItemStyle::Normal,
        }
    }
}

/// An entry of a [`NativeMenu`].
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum NativeMenuEntry {
    Item(NativeMenuItem),
    Submenu(NativeMenu),
    Separator,
}

/// A menu as the core sends it: plain data, every item with its current
/// state. A menu bar is a list of these, one per top-level menu.
#[derive(Clone, PartialEq, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct NativeMenu {
    /// The menu's title in the menu bar or its parent menu. Ignored for a
    /// context menu.
    pub title: String,
    pub entries: Vec<NativeMenuEntry>,
    pub role: Option<SubmenuRole>,
    /// How the menu is drawn: `Native` or `Drawn`, never `Auto`, the same
    /// for a menu and all its submenus; `Drawn` only with
    /// [`Capabilities::drawn_menus`]. A backend that reads a value it does
    /// not know takes it as [`MenuPresentation::known`] says. From protocol
    /// version 13.
    pub presentation: MenuPresentation,
}

/// How a menu is drawn: by the platform, or by Aluminium in the app's
/// theme. Set for the whole app with
/// [`App::menu_presentation`](crate::App::menu_presentation), and for one
/// menu with [`MenuBar::presentation`](crate::MenuBar::presentation),
/// [`Menu::presentation`](crate::Menu::presentation) or
/// [`Toolbar::overflow_presentation`](crate::Toolbar::overflow_presentation).
/// The items, their shortcuts, roles and state and what assistive
/// technology hears do not depend on it.
///
/// The Win32 backend draws menus ([`Capabilities::drawn_menus`]): context
/// menus, status item menus and a toolbar's overflow menu. It does not draw
/// the menu bar's yet: those stay native, whatever this says. More ways may
/// be added, so the wire leaves room: a value this build does not know reads
/// as `Auto`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum MenuPresentation {
    /// As menus look on the platform: drawn on Windows, with
    /// [`Capabilities::drawn_menus`]; native on macOS and GTK. For one
    /// menu: as the app says. The default.
    #[default]
    Auto,
    /// Drawn by Aluminium, in the app's theme, on a backend with
    /// [`Capabilities::drawn_menus`]; native on any other.
    Drawn,
    /// The platform's own menu: an `NSMenu`, a Win32 `HMENU`, a GTK
    /// `PopoverMenu`.
    Native,
    /// A value from a newer peer that this build does not know. Never
    /// sent; read as `Auto` ([`known`](Self::known)). Stays last: new
    /// variants go before it.
    #[doc(hidden)]
    #[cfg_attr(feature = "wire", serde(other))]
    Unknown,
}

impl MenuPresentation {
    /// This value, or `Auto` for one this build does not know, warning
    /// once (in debug builds) when it is so.
    pub fn known(self) -> Self {
        if self != Self::Unknown {
            return self;
        }
        static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) && cfg!(debug_assertions) {
            eprintln!("aluminium: a menu presentation this build does not know was read as `Auto`");
        }
        Self::Auto
    }
}

impl NativeMenu {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    /// Every item in this menu and its submenus, depth first.
    pub fn items(&self) -> Vec<&NativeMenuItem> {
        let mut out = Vec::new();
        fn walk<'a>(menu: &'a NativeMenu, out: &mut Vec<&'a NativeMenuItem>) {
            for entry in &menu.entries {
                match entry {
                    NativeMenuEntry::Item(item) => out.push(item),
                    NativeMenuEntry::Submenu(sub) => walk(sub, out),
                    NativeMenuEntry::Separator => {}
                }
            }
        }
        walk(self, &mut out);
        out
    }

    /// Give the item `id` of this menu, at any depth, this state. Returns
    /// whether the menu has it.
    pub fn set_item_state(&mut self, id: MenuItemId, enabled: bool, checked: Option<bool>) -> bool {
        self.entries.iter_mut().any(|entry| match entry {
            NativeMenuEntry::Item(item) if item.id == id => {
                item.enabled = enabled;
                item.checked = checked;
                true
            }
            NativeMenuEntry::Submenu(menu) => menu.set_item_state(id, enabled, checked),
            _ => false,
        })
    }
}

// ---- Alerts and dialogs ----------------------------------------------------

/// How severe an alert is. Backends pick the platform's icon and sound for
/// it (`NSAlertStyle`, the task-dialog icon, the GTK message type).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum AlertStyle {
    #[default]
    Informational,
    Warning,
    /// The action cannot be undone or data may be lost.
    Critical,
}

/// One button of an alert. Build it with [`AlertButton::new`].
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct AlertButton {
    pub title: String,
    /// `Default` answers Return, `Cancel` answers Escape (and closing the
    /// alert by other means where the platform allows it), `Destructive`
    /// gets the platform's destructive style.
    pub role: ButtonRole,
}

impl AlertButton {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            role: ButtonRole::Normal,
        }
    }

    pub fn role(mut self, role: ButtonRole) -> Self {
        self.role = role;
        self
    }
}

/// What an alert keeps the user from using until it is answered, set with
/// [`AlertOptions::behavior`]. See "Alerts" in `docs/BACKEND_CONTRACT.md`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum AlertBehavior {
    /// Blocks what the alert is about: its window, or every window of the
    /// app for an alert with no window. The app's status-item menus keep
    /// working. The default.
    #[default]
    Block,
    /// Blocks every window of the app, also when the alert belongs to one
    /// of them.
    BlockApp,
    /// Blocks nothing. The alert stays above its window (or above the
    /// app's windows) until it is answered, while the user goes on
    /// working. An alert that blocks does not wait for it.
    NonBlocking,
}

/// How an alert is drawn, set with [`AlertOptions::presentation`]. It is the
/// same alert either way: what it blocks ([`AlertBehavior`]), Return and
/// Escape, the order of its buttons and what assistive technology hears do
/// not depend on it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum AlertPresentation {
    /// As alerts look on the platform: the native alert on macOS and GTK,
    /// [`InWindow`](Self::InWindow) on Windows. The default.
    #[default]
    Auto,
    /// The platform's own alert: an `NSAlert`, a task dialog, an
    /// `AdwAlertDialog`.
    Native,
    /// Drawn inside its window, in the app's theme, on a backend with
    /// [`Capabilities::in_window_alerts`]; native on any other, and for an
    /// alert with no window to be drawn in.
    InWindow,
}

/// The "Don't ask again" checkbox of an alert, set with
/// [`AlertOptions::suppression`]: the suppression button of an `NSAlert`,
/// the verification box of a task dialog, a check button in an
/// `AdwAlertDialog`.
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct AlertSuppression {
    pub title: String,
    /// Whether it is checked as the alert opens.
    pub checked: bool,
}

impl AlertSuppression {
    /// A checkbox titled `title`, not checked.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            checked: false,
        }
    }

    /// Whether it is checked as the alert opens.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
}

/// How an alert was answered, for [`crate::show_alert_with_answer`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub struct AlertAnswer {
    /// The index of the chosen button in [`AlertOptions::buttons`], or
    /// `None` when the alert closed without one.
    pub button: Option<usize>,
    /// Whether the alert's [`suppression`](AlertOptions::suppression)
    /// checkbox was checked as it closed, whichever way it closed; `false`
    /// without one, and on a backend that shows no checkbox (never `true`
    /// for a box the user could not see).
    pub suppressed: bool,
}

/// Where a file dialog appears.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum DialogPresentation {
    /// App-modal, centred on its window: every window of the app is
    /// blocked until it is answered. The default.
    #[default]
    Modal,
    /// Attached to its window and modal to that window only (an AppKit
    /// sheet; a dialog owned by the window that disables just it on
    /// Windows and GTK).
    /// [`Capabilities::sheets`] says whether it is drawn attached to the
    /// window (AppKit) or as a dialog over it.
    Sheet,
}

/// Everything an alert shows, for [`crate::show_alert`]. The core turns it
/// into a [`Mutation::ShowAlert`], or a [`Mutation::ShowAppAlert`] when
/// there is no window.
///
/// The default [`behavior`](AlertOptions::behavior) is
/// [`AlertBehavior::Block`]: an alert blocks what it is about, its window
/// or, with no window, the app's windows. Choose
/// [`AlertBehavior::BlockApp`] to block the whole app from a window's
/// alert, [`AlertBehavior::NonBlocking`] to block nothing.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct AlertOptions {
    pub style: AlertStyle,
    pub title: String,
    /// Informative text below the title; empty for none.
    pub message: String,
    /// In display order. Empty means a single "OK" button with the
    /// `Default` role.
    pub buttons: Vec<AlertButton>,
    /// What the alert blocks until it is answered.
    pub behavior: AlertBehavior,
    /// How it is drawn.
    pub presentation: AlertPresentation,
    /// Its "Don't ask again" checkbox, if it has one.
    pub suppression: Option<AlertSuppression>,
}

impl AlertOptions {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    pub fn message(mut self, message: impl Into<String>) -> Self {
        self.message = message.into();
        self
    }

    pub fn style(mut self, style: AlertStyle) -> Self {
        self.style = style;
        self
    }

    /// Append a button.
    pub fn button(mut self, button: AlertButton) -> Self {
        self.buttons.push(button);
        self
    }

    /// What the alert blocks until it is answered
    /// ([`AlertBehavior::Block`] by default).
    pub fn behavior(mut self, behavior: AlertBehavior) -> Self {
        self.behavior = behavior;
        self
    }

    /// How the alert is drawn ([`AlertPresentation::Auto`] by default).
    pub fn presentation(mut self, presentation: AlertPresentation) -> Self {
        self.presentation = presentation;
        self
    }

    /// Give the alert a "Don't ask again" checkbox. Its state arrives in
    /// [`AlertAnswer::suppressed`]
    /// ([`show_alert_with_answer`](crate::show_alert_with_answer)); not
    /// asking again is up to the app. Needs
    /// [`Capabilities::alert_suppression`]: without it the alert shows
    /// without the checkbox and [`AlertAnswer::suppressed`] is `false`.
    /// `components::shell::Alert::suppression` offers the checkbox on every
    /// backend (its own dialog where the native alert has none).
    pub fn suppression(mut self, suppression: AlertSuppression) -> Self {
        self.suppression = Some(suppression);
        self
    }
}

/// The result of a file dialog, reported by [`Event::FileDialogFinished`].
/// Build it with [`FileDialogResult::new`] or
/// [`FileDialogResult::cancelled`].
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct FileDialogResult {
    pub id: u64,
    /// The chosen paths, empty when the user cancelled. At most one for a
    /// save panel or an open panel without `multiple`. Each crosses the
    /// wire as a [`NativePath`](crate::tree::NativePath) (version 16).
    #[cfg_attr(feature = "wire", serde(with = "crate::tree::native_path::paths"))]
    pub paths: Vec<PathBuf>,
}

impl FileDialogResult {
    pub fn new(id: u64, paths: Vec<PathBuf>) -> Self {
        Self { id, paths }
    }

    pub fn cancelled(id: u64) -> Self {
        Self::new(id, Vec::new())
    }
}

// ---- Pointer ---------------------------------------------------------------

/// Which pointer events a widget receives, carried by
/// [`Prop::PointerEvents`]. Combine flags with `|`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct PointerMask(u8);

impl PointerMask {
    /// No pointer events (the default).
    pub const NONE: PointerMask = PointerMask(0);
    /// `Down`, `Up` and `Cancel`. A `Down` captures the pointer (see
    /// "Pointer" in `docs/BACKEND_CONTRACT.md`).
    pub const PRESS: PointerMask = PointerMask(1);
    /// `Move` while the widget holds the capture (a drag).
    pub const DRAG: PointerMask = PointerMask(1 << 1);
    /// `Move` while no button is pressed and the pointer is over the widget.
    pub const HOVER: PointerMask = PointerMask(1 << 2);
    /// Every pointer event.
    pub const ALL: PointerMask = PointerMask(0b111);

    pub const fn contains(self, other: PointerMask) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The raw bits (press 1, drag 2, hover 4).
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// A mask from raw bits; unknown bits are dropped.
    pub const fn from_bits(bits: u8) -> PointerMask {
        PointerMask(bits & 0b111)
    }
}

impl std::ops::BitOr for PointerMask {
    type Output = PointerMask;
    fn bitor(self, rhs: PointerMask) -> PointerMask {
        PointerMask(self.0 | rhs.0)
    }
}

/// What assistive technology may ask of a surface, carried by
/// [`Prop::AccessibilityActions`]. Combine flags with `|`. Bits this build
/// does not know are dropped.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(
    feature = "wire",
    derive(serde::Serialize, serde::Deserialize),
    serde(from = "u8", into = "u8")
)]
pub struct AccessibilityActions(u8);

impl AccessibilityActions {
    /// Nothing (the default).
    pub const NONE: AccessibilityActions = AccessibilityActions(0);
    /// [`AccessibilityAction::Press`].
    pub const PRESS: AccessibilityActions = AccessibilityActions(1);
    /// [`AccessibilityAction::Select`].
    pub const SELECT: AccessibilityActions = AccessibilityActions(1 << 1);
    /// [`AccessibilityAction::AddToSelection`] and
    /// [`AccessibilityAction::RemoveFromSelection`]: several can be selected
    /// at a time.
    pub const EXTEND: AccessibilityActions = AccessibilityActions(1 << 2);
    const KNOWN: u8 = 0b111;

    pub const fn contains(self, other: AccessibilityActions) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The raw bits (press 1, select 2, extend 4).
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// From raw bits; unknown bits are dropped.
    pub const fn from_bits(bits: u8) -> AccessibilityActions {
        AccessibilityActions(bits & Self::KNOWN)
    }

    /// Whether `action` is among them.
    pub const fn offers(self, action: AccessibilityAction) -> bool {
        match action {
            AccessibilityAction::Press => self.contains(Self::PRESS),
            AccessibilityAction::Select => self.contains(Self::SELECT),
            AccessibilityAction::AddToSelection | AccessibilityAction::RemoveFromSelection => {
                self.contains(Self::EXTEND)
            }
            AccessibilityAction::Unknown => false,
        }
    }
}

impl From<u8> for AccessibilityActions {
    fn from(bits: u8) -> Self {
        Self::from_bits(bits)
    }
}

impl From<AccessibilityActions> for u8 {
    fn from(actions: AccessibilityActions) -> u8 {
        actions.0
    }
}

impl std::ops::BitOr for AccessibilityActions {
    type Output = AccessibilityActions;
    fn bitor(self, rhs: AccessibilityActions) -> AccessibilityActions {
        AccessibilityActions(self.0 | rhs.0)
    }
}

/// What assistive technology asks of a surface
/// ([`Event::AccessibilityAction`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum AccessibilityAction {
    /// Do what a click that opens it does.
    Press,
    /// Select it alone.
    Select,
    /// Select it as well as what is selected.
    AddToSelection,
    /// Select it no longer, and leave the others.
    RemoveFromSelection,
    /// A value from a newer peer that this build does not know: ignored,
    /// never read as another. Never sent. Stays last: new variants go
    /// before it.
    #[doc(hidden)]
    #[cfg_attr(feature = "wire", serde(other))]
    Unknown,
}

/// The stage of a pointer interaction.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum PointerPhase {
    /// A button was pressed over the widget, which now holds the capture.
    Down,
    /// The pointer moved: dragging (with the capture) or hovering.
    Move,
    /// The capturing button was released, wherever the pointer is. Ends the
    /// capture.
    Up,
    /// The capture ended without an `Up`: the window lost key status, the
    /// widget was hidden or disabled, the system took over the gesture.
    Cancel,
}

/// A pointer button.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum PointerButton {
    /// The main button (left, or the only one).
    Primary,
    /// The context-menu button (right, or Control-click on macOS is still
    /// `Primary` with [`Modifiers::CONTROL`]).
    Secondary,
    /// The middle button or wheel press.
    Middle,
}

/// A pointer event, reported by [`Event::Pointer`]. Build it with
/// [`PointerEvent::new`]; new fields (pressure, pointer kind) may be added
/// without breaking backends.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct PointerEvent {
    pub id: WidgetId,
    pub phase: PointerPhase,
    /// Position relative to the widget's frame origin, in logical points.
    /// During a capture it can be outside the frame, negative included.
    pub x: f32,
    pub y: f32,
    /// The button that went down or up; for `Move`, the capturing button,
    /// or `None` while hovering; for `Cancel`, the capturing button.
    pub button: Option<PointerButton>,
    /// Those held at the time; none for `Cancel`.
    pub modifiers: Modifiers,
    /// 1 for a single press, 2 for a double press, and so on, by the
    /// platform's double-click time and distance. The same count is
    /// repeated on the `Up` that ends the press; 0 for `Move` and `Cancel`.
    pub click_count: u32,
}

impl PointerEvent {
    pub fn new(id: WidgetId, phase: PointerPhase, x: f32, y: f32) -> Self {
        Self {
            id,
            phase,
            x,
            y,
            button: None,
            modifiers: Modifiers::NONE,
            click_count: 0,
        }
    }

    pub fn button(mut self, button: Option<PointerButton>) -> Self {
        self.button = button;
        self
    }

    pub fn modifiers(mut self, modifiers: Modifiers) -> Self {
        self.modifiers = modifiers;
        self
    }

    pub fn click_count(mut self, count: u32) -> Self {
        self.click_count = count;
        self
    }
}

/// The pointer's appearance over a widget, carried by [`Prop::Cursor`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum CursorKind {
    /// The platform's default arrow.
    #[default]
    Default,
    /// A pointing hand, for links and clickable content.
    PointingHand,
    /// An I-beam, for text.
    Text,
    Crosshair,
    /// Content can be moved in any direction.
    Move,
    /// Content can be grabbed (an open hand).
    Grab,
    /// Content is being dragged (a closed hand).
    Grabbing,
    /// A horizontal resize handle.
    ResizeHorizontal,
    /// A vertical resize handle.
    ResizeVertical,
    /// The action is not allowed here.
    NotAllowed,
}

// ---- Presentation primitives -------------------------------------------------

/// A drop shadow behind a surface, carried by [`Prop::Shadow`]. It follows
/// the surface's corner radii and is not clipped by the surface itself;
/// ancestor surfaces that clip their content clip it as usual.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct Shadow {
    pub color: ColorValue,
    /// Offset in logical points, y-down.
    pub offset_x: f32,
    pub offset_y: f32,
    /// Blur radius in logical points (a Gaussian whose extent is the
    /// radius, as CSS `box-shadow` and `CALayer.shadowRadius × 2` define it).
    pub blur: f32,
}

impl Shadow {
    pub fn new(color: impl Into<ColorValue>, offset_x: f32, offset_y: f32, blur: f32) -> Self {
        Self {
            color: color.into(),
            offset_x,
            offset_y,
            blur,
        }
    }

    /// Whether every value is finite and the blur non-negative.
    pub fn is_valid(&self) -> bool {
        self.offset_x.is_finite()
            && self.offset_y.is_finite()
            && self.blur.is_finite()
            && self.blur >= 0.0
    }
}

/// A radius per corner, in logical points, carried by
/// [`Prop::CornerRadii`].
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct CornerRadii {
    pub top_left: f32,
    pub top_right: f32,
    pub bottom_right: f32,
    pub bottom_left: f32,
}

impl CornerRadii {
    /// The same radius on every corner.
    pub const fn all(radius: f32) -> Self {
        Self {
            top_left: radius,
            top_right: radius,
            bottom_right: radius,
            bottom_left: radius,
        }
    }

    pub const fn new(top_left: f32, top_right: f32, bottom_right: f32, bottom_left: f32) -> Self {
        Self {
            top_left,
            top_right,
            bottom_right,
            bottom_left,
        }
    }

    /// Whether every radius is finite and non-negative.
    pub fn is_valid(&self) -> bool {
        [
            self.top_left,
            self.top_right,
            self.bottom_right,
            self.bottom_left,
        ]
        .iter()
        .all(|r| r.is_finite() && *r >= 0.0)
    }
}

/// One drawing command of a [`ShapePath`], in view-box coordinates.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum PathCommand {
    /// Start a new subpath.
    MoveTo {
        x: f32,
        y: f32,
    },
    LineTo {
        x: f32,
        y: f32,
    },
    /// A quadratic Bézier curve with one control point.
    QuadTo {
        cx: f32,
        cy: f32,
        x: f32,
        y: f32,
    },
    /// A cubic Bézier curve with two control points.
    CubicTo {
        c1x: f32,
        c1y: f32,
        c2x: f32,
        c2y: f32,
        x: f32,
        y: f32,
    },
    /// Close the current subpath with a line to its start.
    Close,
}

/// Which areas of a self-intersecting path are inside.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

/// A vector path for a [`WidgetKind::Shape`], carried by [`Prop::Path`].
///
/// Coordinates are in a view box of `view_box` logical points with its
/// origin at the top left, y-down. The backend maps the view box onto the
/// widget's frame, scaling each axis independently (an SVG
/// `preserveAspectRatio="none"`). Stroke widths are not scaled: they are in
/// the frame's logical points.
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct ShapePath {
    pub view_box: Size,
    pub commands: Vec<PathCommand>,
    pub fill_rule: FillRule,
}

impl ShapePath {
    pub fn new(view_box: Size, commands: Vec<PathCommand>) -> Self {
        Self {
            view_box,
            commands,
            fill_rule: FillRule::NonZero,
        }
    }

    pub fn fill_rule(mut self, rule: FillRule) -> Self {
        self.fill_rule = rule;
        self
    }

    /// Why the path is malformed, if it is: a view box that is not finite
    /// and positive, a non-finite coordinate, or a drawing command before
    /// the first `MoveTo`. An empty path is valid and draws nothing.
    pub fn validate(&self) -> Result<(), String> {
        let vb = self.view_box;
        if !(vb.width.is_finite() && vb.height.is_finite() && vb.width > 0.0 && vb.height > 0.0) {
            return Err(format!("view box {vb:?} is not finite and positive"));
        }
        let mut started = false;
        for (i, command) in self.commands.iter().enumerate() {
            let coordinates: &[f32] = match command {
                PathCommand::MoveTo { x, y } => {
                    started = true;
                    &[*x, *y]
                }
                PathCommand::LineTo { x, y } => &[*x, *y],
                PathCommand::QuadTo { cx, cy, x, y } => &[*cx, *cy, *x, *y],
                PathCommand::CubicTo {
                    c1x,
                    c1y,
                    c2x,
                    c2y,
                    x,
                    y,
                } => &[*c1x, *c1y, *c2x, *c2y, *x, *y],
                PathCommand::Close => &[],
            };
            if !started {
                return Err(format!("command {i} ({command:?}) comes before any MoveTo"));
            }
            if coordinates.iter().any(|c| !c.is_finite()) {
                return Err(format!(
                    "command {i} ({command:?}) has a non-finite coordinate"
                ));
            }
        }
        Ok(())
    }
}

/// How the ends of an open stroke are drawn.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Square,
}

/// How the corners of a stroke are drawn.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

/// The outline of a shape, carried by [`Prop::Stroke`].
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct Stroke {
    pub color: ColorValue,
    /// Width in the frame's logical points (not scaled with the view box),
    /// centred on the path.
    pub width: f32,
    pub cap: LineCap,
    pub join: LineJoin,
}

impl Stroke {
    pub fn new(color: impl Into<ColorValue>, width: f32) -> Self {
        Self {
            color: color.into(),
            width,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
        }
    }

    pub fn cap(mut self, cap: LineCap) -> Self {
        self.cap = cap;
        self
    }

    pub fn join(mut self, join: LineJoin) -> Self {
        self.join = join;
        self
    }

    /// Whether the width is finite and non-negative.
    pub fn is_valid(&self) -> bool {
        self.width.is_finite() && self.width >= 0.0
    }
}

/// The timing curve of an animation.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum AnimationCurve {
    Linear,
    EaseIn,
    EaseOut,
    /// Slow at both ends: the platform's standard curve.
    #[default]
    EaseInOut,
}

/// The platform's accessibility and display settings, reported by
/// [`Event::EnvironmentChanged`] and read with
/// [`use_environment`](crate::use_environment). Build one with
/// [`Environment::default`] and assign fields; more may be added without
/// breaking backends.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct Environment {
    /// The user asked for less motion. The core then sends no
    /// [`Mutation::Transaction`], so every change is immediate.
    pub reduce_motion: bool,
    /// The user asked for more contrast.
    pub increase_contrast: bool,
    /// The user's accent colour, when the platform has one.
    pub accent: Option<Rgba>,
    /// The user's text-size preference as a multiple of the default (1.0).
    /// Reported only: the core does not scale fonts with it yet.
    pub text_scale: f32,
}

impl Default for Environment {
    /// No preferences: full motion, normal contrast, no accent, text at 1×.
    fn default() -> Self {
        Self {
            reduce_motion: false,
            increase_contrast: false,
            accent: None,
            text_scale: 1.0,
        }
    }
}

// ---- Window chrome (WS-1 Phase D) ------------------------------------------

/// How a window's title bar and its content relate, carried by
/// `CreateWindow`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum WindowStyle {
    /// A separate title bar above the content.
    #[default]
    Plain,
    /// The toolbar shares the title bar's row (AppKit's unified toolbar,
    /// libadwaita's header bar, a Windows title bar hosting commands).
    Unified,
    /// The content runs under a transparent title bar to the window's top
    /// edge; the backend reports the covered area with
    /// `Event::WindowInsetsChanged`.
    FullSizeContent,
}

/// The part of a window's content area that its title bar, toolbar and
/// window buttons cover, in logical points from each edge. `leading` and
/// `trailing` follow the reading direction (leading is left in
/// left-to-right layouts) and cover the content area only: window buttons
/// inside the title bar band (macOS's traffic lights) are above the
/// content, so they add nothing to `leading`. Build one with [`WindowInsets::new`].
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct WindowInsets {
    pub top: f32,
    pub leading: f32,
    pub trailing: f32,
}

impl WindowInsets {
    /// Nothing covered.
    pub const ZERO: WindowInsets = WindowInsets::new(0.0, 0.0, 0.0);

    pub const fn new(top: f32, leading: f32, trailing: f32) -> Self {
        Self {
            top,
            leading,
            trailing,
        }
    }

    /// Whether every inset is finite and non-negative.
    pub fn is_valid(&self) -> bool {
        [self.top, self.leading, self.trailing]
            .iter()
            .all(|v| v.is_finite() && *v >= 0.0)
    }
}

/// Identifies one item of a toolbar the core sent with
/// [`Mutation::SetToolbar`]. Allocated by the core and never reused for
/// another item: a toolbar repeats the ids of the items that stay, and a
/// report for an id it does not have is stale and ignored.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct ToolbarItemId(pub u64);

/// Where a toolbar item goes. Each platform places the groups by its own
/// conventions (`DESIGN_SYSTEM.md` §5.2).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum ToolbarPlacement {
    /// Back, forward and sidebar toggles: the leading edge.
    Navigation,
    /// The main commands: the trailing edge (AppKit, libadwaita's end) or
    /// the command bar's start (Windows).
    #[default]
    Primary,
    /// Less frequent commands: into the overflow first.
    Secondary,
    /// The centre: a title, a segmented control.
    Principal,
    /// The search field's slot.
    Search,
}

/// What a toolbar item is.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum ToolbarItemKind {
    /// A button: reports `ToolbarAction`. With `checked: Some(_)`, a
    /// toggle.
    #[default]
    Button,
    /// A search field: reports `ToolbarSearchChanged` on every edit and
    /// `ToolbarAction` on Return.
    Search { placeholder: String },
    /// Space that grows to push the items after it to the far edge.
    FlexibleSpace,
    /// A visual separator between groups.
    Separator,
}

/// One item of a [`NativeToolbar`]. Build it with
/// [`NativeToolbarItem::new`].
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct NativeToolbarItem {
    pub id: ToolbarItemId,
    /// The label (shown under or beside the icon, in the overflow menu, and
    /// as the accessible name).
    pub title: String,
    pub icon: Option<Icon>,
    pub placement: ToolbarPlacement,
    pub kind: ToolbarItemKind,
    /// A disabled item is shown dimmed and reports nothing.
    pub enabled: bool,
    /// `Some` for a toggle button: shown pressed when `true`.
    pub checked: Option<bool>,
    /// Help text; empty for none.
    pub tooltip: String,
}

impl NativeToolbarItem {
    /// An enabled button in the primary group.
    pub fn new(id: ToolbarItemId, title: impl Into<String>) -> Self {
        Self {
            id,
            title: title.into(),
            icon: None,
            placement: ToolbarPlacement::Primary,
            kind: ToolbarItemKind::Button,
            enabled: true,
            checked: None,
            tooltip: String::new(),
        }
    }
}

/// A window's toolbar as the core sends it: plain data, every item with its
/// current state, in display order within each placement.
#[derive(Clone, PartialEq, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct NativeToolbar {
    pub items: Vec<NativeToolbarItem>,
    /// How the menu of items that do not fit is drawn, as a
    /// [`NativeMenu::presentation`]: `Native` or `Drawn`, never `Auto`.
    /// From protocol version 13.
    pub overflow: MenuPresentation,
}

impl NativeToolbar {
    pub fn new(items: Vec<NativeToolbarItem>) -> Self {
        Self {
            items,
            overflow: MenuPresentation::Auto,
        }
    }
}

// ---- Split view ----------------------------------------------------------------

/// The thickness, in logical points, the core leaves between two panes of a
/// `SplitView` for the backend's divider. A backend whose divider is
/// thicker draws it over the panes' edges; its hit area may be larger.
pub const SPLIT_DIVIDER_THICKNESS: f32 = 1.0;

/// What a pane of a `SplitView` holds, so that a backend with a native
/// sidebar or inspector layout can give the pane that treatment: AppKit
/// hosts a window-root split with a sidebar in an `NSSplitViewController`,
/// with the sidebar running the window's full height under the title bar
/// and the toolbar's sidebar toggle and tracking separator bound to it.
/// A backend without such a layout ignores the role; the pane behaves as
/// [`PaneRole::Content`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum PaneRole {
    /// An ordinary pane.
    #[default]
    Content,
    /// The leading source list or navigation pane.
    Sidebar,
    /// The trailing pane showing details of the selection.
    Inspector,
}

/// One pane of a `SplitView`, carried by [`Prop::SplitPanes`].
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct SplitPane {
    /// The pane's current width, in logical points. 0 while collapsed.
    pub size: f32,
    /// The narrowest the user may drag it (when not collapsed).
    pub min: f32,
    /// The widest the user may drag it; `f32::INFINITY` for no limit.
    pub max: f32,
    /// The user may collapse it (dragging past `min`, or the platform's
    /// collapse gesture).
    pub collapsible: bool,
    pub collapsed: bool,
    /// What the pane holds (protocol version 4); backends without a
    /// native sidebar or inspector layout ignore it.
    pub role: PaneRole,
}

impl SplitPane {
    pub fn new(size: f32) -> Self {
        Self {
            size,
            min: 0.0,
            max: f32::INFINITY,
            collapsible: false,
            collapsed: false,
            role: PaneRole::Content,
        }
    }

    pub fn role(mut self, role: PaneRole) -> Self {
        self.role = role;
        self
    }

    pub fn limits(mut self, min: f32, max: f32) -> Self {
        self.min = min;
        self.max = max;
        self
    }

    pub fn collapsible(mut self, collapsible: bool) -> Self {
        self.collapsible = collapsible;
        self
    }

    pub fn collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = collapsed;
        self
    }

    /// Whether the sizes are finite (or an infinite `max`), non-negative
    /// and ordered.
    pub fn is_valid(&self) -> bool {
        self.size.is_finite()
            && self.min.is_finite()
            && self.size >= 0.0
            && self.min >= 0.0
            && self.max >= self.min
            && !self.max.is_nan()
    }
}

/// Where each pane of a split view starts along its axis, relative to the
/// split view's frame: a collapsed pane takes no space, and every visible
/// pane but the last is followed by [`SPLIT_DIVIDER_THICKNESS`]. The last
/// visible pane fills the rest of the split view, whatever its `size`.
pub fn split_pane_offsets(panes: &[SplitPane]) -> Vec<f32> {
    let mut at = 0.0;
    panes
        .iter()
        .map(|pane| {
            let offset = at;
            if !pane.collapsed {
                at += pane.size + SPLIT_DIVIDER_THICKNESS;
            }
            offset
        })
        .collect()
}

/// The sizes a split view `extent` points long shows its panes at. Each
/// visible pane but the last shows its `size` while every pane fits; when
/// they do not (the window shrank), they shrink as flexbox shrinks them, in
/// proportion to their sizes and never below their minimums, so the last
/// pane keeps at least its minimum inside the split view. The panes' `size`
/// is the preferred size, kept for when the split view grows again: a
/// backend shows these sizes without reporting them as a change. A
/// collapsed pane shows 0; the last visible pane's entry is the rest.
pub fn split_shown_sizes(panes: &[SplitPane], extent: f32) -> Vec<f32> {
    let visible: Vec<usize> = (0..panes.len()).filter(|&i| !panes[i].collapsed).collect();
    let mut shown = vec![0.0; panes.len()];
    let Some((&last, fixed)) = visible.split_last() else {
        return shown;
    };
    for &i in fixed {
        shown[i] = panes[i].size;
    }
    let dividers = SPLIT_DIVIDER_THICKNESS * fixed.len() as f32;
    let room = extent - dividers - panes[last].min;
    let mut frozen = vec![false; panes.len()];
    // Flexbox's shrink loop: share the overflow by size, freezing a pane
    // that would go below its minimum at the minimum, until it fits.
    loop {
        let used: f32 = fixed.iter().map(|&i| shown[i]).sum();
        let over = used - room;
        let free: Vec<usize> = fixed.iter().copied().filter(|&i| !frozen[i]).collect();
        let basis: f32 = free.iter().map(|&i| panes[i].size).sum();
        if over <= 0.0 || free.is_empty() || basis <= 0.0 {
            break;
        }
        let mut froze = false;
        for &i in &free {
            let target = shown[i] - over * panes[i].size / basis;
            if target <= panes[i].min {
                shown[i] = panes[i].min;
                frozen[i] = true;
                froze = true;
            }
        }
        if !froze {
            for &i in &free {
                shown[i] -= over * panes[i].size / basis;
            }
            break;
        }
    }
    let used: f32 = fixed.iter().map(|&i| shown[i]).sum();
    shown[last] = (extent - dividers - used).max(panes[last].min);
    shown
}

/// `ScrollToVisible`'s rule, for one scroll view: the offset that shows
/// `[start, start + extent]` of the content in a viewport of `page` points
/// now at `value`, moving the least (none when it is shown already); a
/// span taller than the viewport shows its start. Clamped to
/// `[0, content - page]`. Backends and the references share it.
pub fn least_scroll(value: f32, page: f32, start: f32, extent: f32, content: f32) -> f32 {
    let end = start + extent;
    let to = if start < value {
        start
    } else if end > value + page {
        (end - page).min(start)
    } else {
        value
    };
    to.clamp(0.0, (content - page).max(0.0))
}

/// [`split_pane_offsets`] for the sizes the panes show in a split view
/// `extent` points long ([`split_shown_sizes`]).
pub fn split_pane_offsets_in(panes: &[SplitPane], extent: f32) -> Vec<f32> {
    let shown = split_shown_sizes(panes, extent);
    let mut at = 0.0;
    panes
        .iter()
        .zip(shown)
        .map(|(pane, size)| {
            let offset = at;
            if !pane.collapsed {
                at += size + SPLIT_DIVIDER_THICKNESS;
            }
            offset
        })
        .collect()
}

/// The panes of a split view `extent` points long after the user drags divider
/// `divider` (0: between panes 0 and 1) to `position`, from the split view's
/// leading edge; `None` when nothing changes, or there is no such divider.
/// The pane before it keeps its limits, and grows at most into the room that the
/// later panes leave: a fixed one at the size it shows, the last at its minimum.
/// A collapsible pane dragged below half its minimum collapses and keeps its
/// size; one that is collapsed and not collapsible stays so. Backends and the references share it.
pub fn split_dragged(
    panes: &[SplitPane],
    extent: f32,
    divider: usize,
    position: f32,
) -> Option<Vec<SplitPane>> {
    if divider + 1 >= panes.len() {
        return None;
    }
    if panes[divider].collapsed && !panes[divider].collapsible {
        return None;
    }
    let start = split_pane_offsets_in(panes, extent)[divider];
    let wanted = (position - start).max(0.0);
    let mut after = panes.to_vec();
    let pane = &mut after[divider];
    if pane.collapsible && wanted < pane.min / 2.0 {
        pane.collapsed = true;
    } else {
        pane.collapsed = false;
        let room = split_pane_room(panes, extent, divider);
        pane.size = wanted.clamp(pane.min, pane.max.min(room)).round();
    }
    (after != panes).then_some(after)
}

/// How wide the pane before divider `divider` can get beside the later panes,
/// whatever its own greatest size: never less than its minimum.
pub fn split_pane_room(panes: &[SplitPane], extent: f32, divider: usize) -> f32 {
    let start = split_pane_offsets_in(panes, extent)[divider];
    let shown = split_shown_sizes(panes, extent);
    let last = panes.len() - 1;
    let takes = |i: usize| match &panes[i] {
        pane if pane.collapsed => 0.0,
        pane if i == last => pane.min + SPLIT_DIVIDER_THICKNESS,
        _ => shown[i] + SPLIT_DIVIDER_THICKNESS,
    };
    let after: f32 = (divider + 1..panes.len()).map(takes).sum();
    (extent - start - after).max(panes[divider].min)
}

/// What the user did to a split view, reported by [`Event::SplitChanged`]:
/// every pane's new size and collapsed state, in order. Build it with
/// [`SplitChange::new`].
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct SplitChange {
    pub id: WidgetId,
    pub sizes: Vec<f32>,
    pub collapsed: Vec<bool>,
}

impl SplitChange {
    pub fn new(id: WidgetId, sizes: Vec<f32>, collapsed: Vec<bool>) -> Self {
        Self {
            id,
            sizes,
            collapsed,
        }
    }
}

// ---- Surface roles and icons -------------------------------------------------

/// What a `Surface` is, carried by [`Prop::SurfaceRole`]. Generalises
/// [`Material`]: a backend with [`Capabilities::surface_roles`] paints the
/// platform's own background for the role.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum SurfaceRole {
    /// A grouped box of related rows (a System Settings group, a boxed
    /// list, a settings card).
    Group,
    /// A sidebar's background (vibrant on macOS).
    Sidebar,
    /// A toolbar or command bar's background.
    Toolbar,
    /// A raised card.
    Card,
    /// An inline message strip.
    Banner,
    /// A popover's background.
    Popover,
}

/// A semantic icon. Backends with [`Capabilities::icons`] map each name to
/// the platform's own symbol (an SF Symbol, a Segoe Fluent Icons glyph, a
/// symbolic icon-theme name); the core carries a bundled fallback drawing
/// of every name (`view::icons`). Use `Image::symbol` for a
/// platform-specific symbol name.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum Icon {
    Add,
    Remove,
    Close,
    Check,
    /// A bin: delete.
    Delete,
    Edit,
    Search,
    Settings,
    Share,
    Refresh,
    Download,
    Upload,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
    Save,
    Print,
    Filter,
    Sort,
    /// Three dots in a row: more actions.
    More,
    /// Three dots stacked: more actions, in a vertical layout.
    MoreVertical,
    Menu,
    /// Show or hide the sidebar.
    Sidebar,
    /// Show or hide the inspector (trailing pane).
    Inspector,
    ChevronLeft,
    ChevronRight,
    ChevronUp,
    ChevronDown,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowDown,
    Home,
    Info,
    /// A warning triangle.
    Warning,
    /// A cross in a circle.
    Error,
    /// A check in a circle.
    Success,
    /// A question mark in a circle.
    Help,
    Star,
    Heart,
    Bookmark,
    Flag,
    Tag,
    Folder,
    FolderOpen,
    File,
    /// A page with lines of text.
    Document,
    Image,
    Link,
    ExternalLink,
    Mail,
    Send,
    Calendar,
    Clock,
    User,
    Users,
    Lock,
    Unlock,
    Key,
    Eye,
    EyeOff,
    Bell,
    Play,
    Pause,
    /// A filled-square stop control.
    Stop,
    SkipForward,
    SkipBack,
    Volume,
    VolumeOff,
    Microphone,
    Camera,
    /// A map pin.
    Location,
    Globe,
    Cloud,
    Sun,
    Moon,
    /// A grid of four tiles: a grid layout.
    Grid,
    List,
    ZoomIn,
    ZoomOut,
    /// Enter full screen.
    Fullscreen,
    /// Leave full screen.
    ExitFullscreen,
    Pin,
    Terminal,
    Code,
    Bug,
    Power,
    /// Sign out.
    LogOut,
    /// A paper clip.
    Attachment,
    /// A speech bubble.
    Chat,
    Phone,
    Wifi,
    /// A lightning bolt.
    Bolt,
}

impl Icon {
    /// Every icon, in declaration order.
    pub const ALL: &'static [Icon] = &[
        Icon::Add,
        Icon::Remove,
        Icon::Close,
        Icon::Check,
        Icon::Delete,
        Icon::Edit,
        Icon::Search,
        Icon::Settings,
        Icon::Share,
        Icon::Refresh,
        Icon::Download,
        Icon::Upload,
        Icon::Copy,
        Icon::Cut,
        Icon::Paste,
        Icon::Undo,
        Icon::Redo,
        Icon::Save,
        Icon::Print,
        Icon::Filter,
        Icon::Sort,
        Icon::More,
        Icon::MoreVertical,
        Icon::Menu,
        Icon::Sidebar,
        Icon::Inspector,
        Icon::ChevronLeft,
        Icon::ChevronRight,
        Icon::ChevronUp,
        Icon::ChevronDown,
        Icon::ArrowLeft,
        Icon::ArrowRight,
        Icon::ArrowUp,
        Icon::ArrowDown,
        Icon::Home,
        Icon::Info,
        Icon::Warning,
        Icon::Error,
        Icon::Success,
        Icon::Help,
        Icon::Star,
        Icon::Heart,
        Icon::Bookmark,
        Icon::Flag,
        Icon::Tag,
        Icon::Folder,
        Icon::FolderOpen,
        Icon::File,
        Icon::Document,
        Icon::Image,
        Icon::Link,
        Icon::ExternalLink,
        Icon::Mail,
        Icon::Send,
        Icon::Calendar,
        Icon::Clock,
        Icon::User,
        Icon::Users,
        Icon::Lock,
        Icon::Unlock,
        Icon::Key,
        Icon::Eye,
        Icon::EyeOff,
        Icon::Bell,
        Icon::Play,
        Icon::Pause,
        Icon::Stop,
        Icon::SkipForward,
        Icon::SkipBack,
        Icon::Volume,
        Icon::VolumeOff,
        Icon::Microphone,
        Icon::Camera,
        Icon::Location,
        Icon::Globe,
        Icon::Cloud,
        Icon::Sun,
        Icon::Moon,
        Icon::Grid,
        Icon::List,
        Icon::ZoomIn,
        Icon::ZoomOut,
        Icon::Fullscreen,
        Icon::ExitFullscreen,
        Icon::Pin,
        Icon::Terminal,
        Icon::Code,
        Icon::Bug,
        Icon::Power,
        Icon::LogOut,
        Icon::Attachment,
        Icon::Chat,
        Icon::Phone,
        Icon::Wifi,
        Icon::Bolt,
    ];

    /// A stable kebab-case name (`"chevron-left"`), for text dumps,
    /// bindings and backends' mapping tables.
    pub const fn name(self) -> &'static str {
        match self {
            Icon::Add => "add",
            Icon::Remove => "remove",
            Icon::Close => "close",
            Icon::Check => "check",
            Icon::Delete => "delete",
            Icon::Edit => "edit",
            Icon::Search => "search",
            Icon::Settings => "settings",
            Icon::Share => "share",
            Icon::Refresh => "refresh",
            Icon::Download => "download",
            Icon::Upload => "upload",
            Icon::Copy => "copy",
            Icon::Cut => "cut",
            Icon::Paste => "paste",
            Icon::Undo => "undo",
            Icon::Redo => "redo",
            Icon::Save => "save",
            Icon::Print => "print",
            Icon::Filter => "filter",
            Icon::Sort => "sort",
            Icon::More => "more",
            Icon::MoreVertical => "more-vertical",
            Icon::Menu => "menu",
            Icon::Sidebar => "sidebar",
            Icon::Inspector => "inspector",
            Icon::ChevronLeft => "chevron-left",
            Icon::ChevronRight => "chevron-right",
            Icon::ChevronUp => "chevron-up",
            Icon::ChevronDown => "chevron-down",
            Icon::ArrowLeft => "arrow-left",
            Icon::ArrowRight => "arrow-right",
            Icon::ArrowUp => "arrow-up",
            Icon::ArrowDown => "arrow-down",
            Icon::Home => "home",
            Icon::Info => "info",
            Icon::Warning => "warning",
            Icon::Error => "error",
            Icon::Success => "success",
            Icon::Help => "help",
            Icon::Star => "star",
            Icon::Heart => "heart",
            Icon::Bookmark => "bookmark",
            Icon::Flag => "flag",
            Icon::Tag => "tag",
            Icon::Folder => "folder",
            Icon::FolderOpen => "folder-open",
            Icon::File => "file",
            Icon::Document => "document",
            Icon::Image => "image",
            Icon::Link => "link",
            Icon::ExternalLink => "external-link",
            Icon::Mail => "mail",
            Icon::Send => "send",
            Icon::Calendar => "calendar",
            Icon::Clock => "clock",
            Icon::User => "user",
            Icon::Users => "users",
            Icon::Lock => "lock",
            Icon::Unlock => "unlock",
            Icon::Key => "key",
            Icon::Eye => "eye",
            Icon::EyeOff => "eye-off",
            Icon::Bell => "bell",
            Icon::Play => "play",
            Icon::Pause => "pause",
            Icon::Stop => "stop",
            Icon::SkipForward => "skip-forward",
            Icon::SkipBack => "skip-back",
            Icon::Volume => "volume",
            Icon::VolumeOff => "volume-off",
            Icon::Microphone => "microphone",
            Icon::Camera => "camera",
            Icon::Location => "location",
            Icon::Globe => "globe",
            Icon::Cloud => "cloud",
            Icon::Sun => "sun",
            Icon::Moon => "moon",
            Icon::Grid => "grid",
            Icon::List => "list",
            Icon::ZoomIn => "zoom-in",
            Icon::ZoomOut => "zoom-out",
            Icon::Fullscreen => "fullscreen",
            Icon::ExitFullscreen => "exit-fullscreen",
            Icon::Pin => "pin",
            Icon::Terminal => "terminal",
            Icon::Code => "code",
            Icon::Bug => "bug",
            Icon::Power => "power",
            Icon::LogOut => "log-out",
            Icon::Attachment => "attachment",
            Icon::Chat => "chat",
            Icon::Phone => "phone",
            Icon::Wifi => "wifi",
            Icon::Bolt => "bolt",
        }
    }

    /// The icon with this [`name`](Icon::name).
    pub fn from_name(name: &str) -> Option<Icon> {
        Icon::ALL.iter().copied().find(|icon| icon.name() == name)
    }
}

// ---- Web view --------------------------------------------------------------------

/// Why a web view wants to navigate, in a [`NavigationRequest`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum NavigationKind {
    /// The user activated a link.
    LinkActivated,
    /// A form was submitted.
    FormSubmitted,
    /// Back or forward in the history.
    BackForward,
    Reload,
    /// A server or script redirect.
    Redirect,
    /// Anything else (a script setting `location`, say).
    #[default]
    Other,
}

/// A navigation a web view holds until the core answers it with
/// [`Mutation::DecideNavigation`]. Build it with [`NavigationRequest::new`].
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct NavigationRequest {
    pub id: WidgetId,
    /// Identifies this request in the answer; allocated by the backend,
    /// unique per web view.
    pub navigation: u64,
    pub url: String,
    pub kind: NavigationKind,
    /// The page asked for a new window (`target="_blank"`,
    /// `window.open`). A web view never opens windows itself: if the app
    /// allows such a request, the page loads in the same web view.
    pub new_window: bool,
}

impl NavigationRequest {
    pub fn new(id: WidgetId, navigation: u64, url: impl Into<String>) -> Self {
        Self {
            id,
            navigation,
            url: url.into(),
            kind: NavigationKind::Other,
            new_window: false,
        }
    }

    pub fn kind(mut self, kind: NavigationKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn new_window(mut self, new_window: bool) -> Self {
        self.new_window = new_window;
        self
    }
}

/// Why a web view shows no page, in a [`WebViewFailure`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum WebViewFailureReason {
    /// The address's host has no known address: a wrong name, or no
    /// network to ask.
    HostNotFound,
    /// The host refused the connection or dropped it, or the network is
    /// down.
    Unreachable,
    /// The host did not answer in time.
    TimedOut,
    /// No secure connection could be made: a certificate that is not
    /// trusted, expired, or for another host.
    Certificate,
    /// The process showing the page ended, and the view has used the
    /// restarts it may ([`Prop::MaxRestarts`]). It stays blank until the
    /// app reloads it or sets another URL.
    ProcessEnded,
    /// The platform's web engine is missing or cannot start.
    EngineUnavailable,
    /// Anything else (a file that is not there, an address the engine
    /// cannot read): see [`WebViewFailure::detail`].
    #[default]
    Other,
}

/// A page a web view could not load, or lost
/// ([`Event::WebViewLoadFailed`]). Build it with [`WebViewFailure::new`].
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct WebViewFailure {
    pub id: WidgetId,
    /// The address that failed.
    pub url: String,
    pub reason: WebViewFailureReason,
    /// The engine's own words, for a log; not for the user, and not to
    /// match on. May be empty.
    pub detail: String,
}

impl WebViewFailure {
    pub fn new(id: WidgetId, url: impl Into<String>, reason: WebViewFailureReason) -> Self {
        Self {
            id,
            url: url.into(),
            reason,
            detail: String::new(),
        }
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }
}

// ---- Status items and app activation -------------------------------------------

/// Identifies a status (menu-bar or tray) item. Allocated by the core.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct StatusItemId(pub u64);

/// A status item as the core sends it with [`Mutation::SetStatusItem`].
#[derive(Clone, PartialEq, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct NativeStatusItem {
    /// Text shown in the menu bar beside (or instead of) the icon. Tray
    /// icons on Windows and Linux show no title; it becomes the accessible
    /// name.
    pub title: String,
    pub tooltip: String,
    pub icon: Option<Icon>,
    /// Shown when the item is clicked. Without one the item reports
    /// `StatusItemClicked`.
    pub menu: Option<NativeMenu>,
}

impl NativeStatusItem {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }
}

/// How the app presents itself to the platform, carried by
/// [`Mutation::SetActivationPolicy`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum ActivationPolicy {
    /// An ordinary app: a Dock icon or taskbar buttons, and (on macOS) the
    /// menu bar while it is active.
    #[default]
    Regular,
    /// A menu-bar or tray app: no Dock icon and no taskbar presence. Its
    /// windows still open and take focus. AppKit:
    /// `NSApplicationActivationPolicyAccessory`; Win32: tool windows
    /// (`WS_EX_TOOLWINDOW`); GTK: windows skip the taskbar where the
    /// desktop allows.
    Accessory,
    /// A background app: no Dock icon or taskbar presence, and never
    /// activated, not by opening a window nor by
    /// `Mutation::FocusWindow` (its windows are ordered front without
    /// taking the foreground from the active app). AppKit:
    /// `NSApplicationActivationPolicyProhibited`, whose windows macOS keeps
    /// off screen; Win32: as
    /// `Accessory`, without foreground requests. Appended in protocol
    /// version 10.
    Prohibited,
}

/// What the platform adds of its own to the menu bar and the keyboard: see
/// [`Mutation::SetStandardMenuBar`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum StandardMenuBar {
    /// What apps have on the platform. macOS: without a menu bar of the
    /// app's, About, Services, Hide, Quit, Edit, Window and Help with
    /// their shortcuts; with one, Services, Hide and Quit in its app menu.
    /// Windows and GTK: no bar, Ctrl+Q quits and Ctrl+W closes the window.
    #[default]
    Auto,
    /// Nothing: the menus, items and shortcuts are the app's own or none.
    /// macOS still shows the app's name in the menu bar, and the editing
    /// shortcuts (copy, paste, undo...) still work in text fields. The
    /// system's own ways to quit or close (the Dock, the taskbar, the
    /// title bar, Alt+F4) stay: give the user one in the app too.
    None,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct WebDownloadRequest {
    pub id: WidgetId,
    pub download: u64,
    pub url: String,
    pub name: String,
    pub mime: String,
    pub size: Option<u64>,
    pub origin: Option<String>,
    pub trusted: bool,
    pub user_initiated: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct WebDownloadChange {
    pub id: WidgetId,
    pub download: u64,
    pub state: WebDownloadState,
}

/// Downloads that a page asked for and that never started: what
/// [`WebView::on_downloads_missed`](crate::view::WebView::on_downloads_missed)
/// is called with.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct DownloadsMissed {
    pub reason: DownloadsMissedReason,
    /// How many. What follows is about the last of them.
    pub count: u32,
    /// The file's address, cut as
    /// [`DownloadRequest::url`](crate::DownloadRequest::url) is. It may hold a
    /// token: do not log it.
    pub url: String,
    /// Where the file would have come from.
    pub origin: Option<String>,
    /// Whether the page entitled to exchange messages with the app asked for
    /// a file of its own origin.
    pub trusted: bool,
}

/// Why downloads never started.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum DownloadsMissedReason {
    /// More at once than [`DownloadLimits`](crate::DownloadLimits) allows.
    Limit,
    /// The web engine started none, though it was allowed to. Before macOS 27
    /// WebKit starts only the last of the downloads a page begins in one turn.
    Dropped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum WebDownloadState {
    Running {
        received: u64,
        total: Option<u64>,
    },
    Finished {
        path: crate::tree::NativePath,
    },
    Failed {
        reason: WebDownloadFailure,
        detail: String,
    },
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum WebDownloadFailure {
    Exists,
    NotWritable,
    NoSpace,
    Network,
    Interrupted,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum WebDownloadAnswer {
    Save {
        path: crate::tree::NativePath,
        overwrite: bool,
    },
    Export,
    Refuse,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum DownloadAnswer {
    Save {
        path: crate::tree::NativePath,
        overwrite: bool,
    },
    Ask {
        name: Option<String>,
    },
    Refuse,
}
