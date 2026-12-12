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
///
/// Every kind also takes `Hidden`, `Tooltip`, `AccessibilityLabel`,
/// `AccessibilityHelp`, `AccessibilityHidden` and `AccessibilityIdentifier`.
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
