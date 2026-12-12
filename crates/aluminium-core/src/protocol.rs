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

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum FontFamily {
    #[default]
    System,
    Mono,
    /// System UI font with tabular numeral advances.
    MonoDigits,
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
    /// Link text.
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
                | AccessibilityRole::Slider
                | AccessibilityRole::PopUpButton
                | AccessibilityRole::TextField
                | AccessibilityRole::SecureTextField
                | AccessibilityRole::TextArea
                | AccessibilityRole::SpinButton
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
    /// four physical flags.
    pub const PRIMARY: Modifiers = if cfg!(any(target_os = "macos", target_os = "ios")) {
        Modifiers::META
    } else {
        Modifiers::CONTROL
    };

    /// Whether every flag in `other` is set in `self`.
    pub const fn contains(self, other: Modifiers) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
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
    /// Presents `DialogPresentation::Sheet` alerts and file panels as sheets
    /// on their window.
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
}

/// A settable property of a native widget.
///
/// Which props apply to which kinds (this table is the source of truth;
/// `docs/BACKEND_CONTRACT.md` and the TS `index.d.ts` mirror it):
/// * `Label`: `Text`, `FontSize`, `Bold`, `TextColor`, `Align`, `Wrap`
/// * `Button`: `Text`, `FontSize`, `Enabled`
/// * `TextInput`: `Text`, `Placeholder`, `FontSize`, `Enabled`
/// * `Checkbox`: `Text`, `Checked`, `FontSize`, `Enabled`
/// * `Slider`: `Value`, `Range`, `Enabled`
/// * `Scroll`: none
/// * `TextArea`: `Text`, `FontSize`, `Enabled`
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
/// Backends must ignore props that don't apply to a widget's kind.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum Prop {
    /// Label/button/checkbox text, or the text input/area's current value.
    /// For `TextInput` and `TextArea`, backends MUST NOT reset
    /// caret/selection when the new value equals the widget's current native
    /// value (see the contract's controlled-input rule).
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
    /// view that owned them was rebuilt).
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
        presentation: DialogPresentation,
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
    /// or `None` when it closed without one.
    AlertCompleted {
        id: u64,
        button: Option<usize>,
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
}

/// Font parameters that affect text measurement.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct TextStyle {
    /// Size in logical units, the same units as geometry.
    pub size: f32,
    pub bold: bool,
    pub family: FontFamily,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            size: crate::style::DEFAULT_FONT_SIZE,
            bold: false,
            family: FontFamily::System,
        }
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

    /// Whether the backend renders `family` (the default says yes). For a
    /// family it does not support, the backend leaves the native font as it
    /// is, so the core keeps measuring with the previous family (the system
    /// font at creation) and layout matches what is drawn. Backends that
    /// ignore families entirely can keep the default: they render and
    /// measure every family the same way.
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
        let (ascent, descent) = (style.size * 0.95, style.size * 0.25);
        let line = self.measure("", style, None).height.max(0.0);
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
}

/// Character-metrics approximation used by the headless backend and as a
/// fallback. Not pixel-accurate, but stable and monotonic, which is all the
/// layout tests need.
pub struct HeuristicMeasurer;

impl TextMeasurer for HeuristicMeasurer {
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        // The heuristic has no font faces, so MonoDigits intentionally uses
        // the same metrics as System (with stable equal-width characters).
        let char_w = style.size * if style.bold { 0.62 } else { 0.58 };
        let line_h = (style.size * 1.4).ceil();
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

    /// The standard shortcut, with the platform's primary modifier.
    pub const fn shortcut(self) -> Option<Shortcut> {
        let primary_shift = Modifiers(Modifiers::PRIMARY.0 | Modifiers::SHIFT.0);
        let apple = cfg!(any(target_os = "macos", target_os = "ios"));
        Some(match self {
            MenuRole::Settings if apple => Shortcut::primary(','),
            MenuRole::Quit if apple => Shortcut::primary('q'),
            MenuRole::Hide if apple => Shortcut::primary('h'),
            MenuRole::HideOthers if apple => Shortcut::new(
                Key::Character('h'),
                Modifiers(Modifiers::META.0 | Modifiers::ALT.0),
            ),
            MenuRole::Undo => Shortcut::primary('z'),
            MenuRole::Redo if apple => Shortcut::new(Key::Character('z'), primary_shift),
            MenuRole::Redo => Shortcut::primary('y'),
            MenuRole::Cut => Shortcut::primary('x'),
            MenuRole::Copy => Shortcut::primary('c'),
            MenuRole::Paste => Shortcut::primary('v'),
            MenuRole::SelectAll => Shortcut::primary('a'),
            MenuRole::CloseWindow => Shortcut::primary('w'),
            MenuRole::Minimize if apple => Shortcut::primary('m'),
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

/// Where a dialog appears.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub enum DialogPresentation {
    /// App-modal, centred on its window.
    #[default]
    Modal,
    /// Attached to its window and modal to that window only (an AppKit
    /// sheet). A backend without sheets presents it as `Modal` and leaves
    /// [`Capabilities::sheets`] false.
    Sheet,
}

/// Everything an alert shows, for [`crate::show_alert`]. The core turns it
/// into a [`Mutation::ShowAlert`].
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
    pub presentation: DialogPresentation,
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

    pub fn presentation(mut self, presentation: DialogPresentation) -> Self {
        self.presentation = presentation;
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
    /// save panel or an open panel without `multiple`.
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
