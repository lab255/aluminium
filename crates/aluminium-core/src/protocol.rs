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
pub struct WidgetId(pub u64);

/// Identifies a window. Allocated by the core; never reused.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct WindowId(pub u32);

impl fmt::Display for WidgetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// The set of native widgets a backend must provide. Deliberately small: each
/// maps to a first-class control on every target platform.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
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
#[non_exhaustive]
pub enum Material {
    Glass,
    Sidebar,
    Popover,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub enum WindowBackground {
    #[default]
    Default,
    Solid(ColorValue),
    Glass,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub enum WindowAppearance {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub enum Appearance {
    #[default]
    Light,
    Dark,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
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
#[non_exhaustive]
pub enum FileDialogKind {
    Open,
    Save,
}

/// Options shared by native open and save panels.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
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
pub enum TextAlign {
    #[default]
    Start,
    Center,
    End,
}

/// 8-bit RGBA color.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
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

/// The size class of a control. Defined for WS-1 Phase B; nothing emits it
/// yet.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum ControlSize {
    Small,
    #[default]
    Regular,
    Large,
}

/// What a backend supports beyond the base protocol. A backend declares it
/// with [`UiCore::set_capabilities`](crate::UiCore::set_capabilities) before
/// `init`; apps and tests read it back with
/// [`UiCore::capabilities`](crate::UiCore::capabilities). Every field
/// defaults to `false`, so a backend that declares nothing claims nothing.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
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
///
/// Backends must ignore props that don't apply to a widget's kind.
#[derive(Clone, PartialEq, Debug)]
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
    /// Font size in logical points.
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
}

/// Where a native widget is attached and what its frames are relative to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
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
    /// `SetFrame` for the same id. Children are created after their scroll
    /// parents; siblings are created in document order.
    Create {
        id: WidgetId,
        kind: WidgetKind,
        parent: NativeParent,
        props: Vec<Prop>,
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
}

/// A notification from the backend to the core.
///
/// Backends deliver events one at a time from the main thread and apply the
/// returned mutation batch before delivering the next event.
#[derive(Clone, PartialEq, Debug)]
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
    /// Every user edit to a text input, after the fact.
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
}

/// Font parameters that affect text measurement.
#[derive(Clone, PartialEq, Debug)]
pub struct TextStyle {
    /// Size in logical points.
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
