//! A grid's behaviours, each with its default and its typed override
//! (`WAVE6.md` §6.3).

use super::keys::{CopyKey, TabKey};
use super::selection::WORD_SEPARATORS;
use crate::protocol::{Rgba, Shortcut};

/// Whether the grid takes text and keys.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum GridMode {
    /// Text, keys and pastes go to `on_input`.
    Interactive,
    /// Nothing is typed; keys the grid does not use go on to the window
    /// (its default button and menus), and the plain arrows, Page Up,
    /// Page Down, Home and End scroll the history.
    ReadOnly,
}

/// How many cells the grid has.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum GridSize {
    /// As many whole cells as fit, reported by `on_resize`; the rest is
    /// padding.
    #[default]
    Fit,
    /// Exactly this many: the widget takes that natural size and reports
    /// no size.
    Fixed { columns: u16, rows: u16 },
}

/// A grid's size in cells, as `on_resize` reports it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct GridDimensions {
    pub columns: u16,
    pub rows: u16,
}

/// How much history the handle keeps.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum History {
    /// Keep this many lines above the screen.
    Lines(usize),
    /// Keep none: lines that scroll off the top are gone.
    None,
}

impl Default for History {
    /// 10,000 lines.
    fn default() -> Self {
        History::Lines(10_000)
    }
}

impl History {
    pub fn lines(self) -> usize {
        match self {
            History::Lines(n) => n,
            History::None => 0,
        }
    }
}

/// What the view does when output arrives while it shows the history.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum Follow {
    /// Follow the output while the view is at the end; stay on what the
    /// user is reading otherwise.
    #[default]
    WhenAtEnd,
    /// Always jump to the end on new output.
    Always,
    /// Never move: the view stays on its line, at the end or not.
    Never,
}

/// Whether the cursor blinks.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum CursorBlink {
    /// At the platform's rate, steady under reduced motion; as the program
    /// asks with `CellCursor::blink`.
    #[default]
    Platform,
    /// Blinks whatever the program or reduced motion say.
    Always,
    /// Never blinks.
    Never,
}

/// What the pointer does in the grid.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum CellMouse {
    /// Dragging selects.
    #[default]
    Select,
    /// Presses, releases and moves go to the program
    /// (`CellInput::Pointer`); Shift-drag still selects. Each press the
    /// program hears of ends with one release, also when a dialog or the
    /// system takes the pointer away. Only a grid that is removed from the
    /// view during a press hears none: an app that puts another grid under the
    /// same handle ends the program's drag itself.
    Report,
}

/// What Option does on macOS.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum OptionKey {
    /// Types the layout's characters (Option-e é).
    #[default]
    Text,
    /// Is Meta: Option combinations reach the program as keys with
    /// `Modifiers::ALT`.
    Meta,
}

/// What screen readers hear of new output.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum Announce {
    /// New lines, politely, at most 5 a second, then "and N more lines".
    #[default]
    Output,
    /// Nothing.
    Off,
}

/// Whether the grid moves program colours that do not read.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub enum MinimumContrast {
    /// Colours are shown as the program sends them.
    #[default]
    AsGiven,
    /// A foreground is moved along its lightness until it has at least
    /// this contrast on its background.
    AtLeast(f64),
}

/// The 16 ANSI colours, replacing the theme's.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TerminalPalette(pub [Rgba; 16]);

/// The context menu.
#[derive(Clone, Default)]
#[non_exhaustive]
pub enum GridMenu {
    /// Copy, Paste, Select All, Clear.
    #[default]
    Standard,
    /// None at all.
    None,
    /// The app's own.
    Custom(std::rc::Rc<dyn Fn() -> crate::view::Menu>),
}

impl std::fmt::Debug for GridMenu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            GridMenu::Standard => "Standard",
            GridMenu::None => "None",
            GridMenu::Custom(_) => "Custom",
        })
    }
}

/// Every behaviour of a grid.
#[derive(Clone, Debug)]
pub struct GridOptions {
    /// `None`: interactive when there is an `on_input`.
    pub mode: Option<GridMode>,
    pub size: GridSize,
    /// `None`: the platform's body size.
    pub font_size: Option<f32>,
    pub font: crate::protocol::FontFamily,
    /// `None`: the font's natural height.
    pub line_height: Option<f32>,
    pub palette: Option<TerminalPalette>,
    pub minimum_contrast: MinimumContrast,
    pub history: History,
    pub follow: Follow,
    pub scroll_on_input: bool,
    pub cursor_blink: CursorBlink,
    pub word_separators: String,
    pub selectable: bool,
    pub copy_on_select: bool,
    pub copy_key: CopyKey,
    pub option_key: OptionKey,
    pub tab_key: TabKey,
    pub menu: GridMenu,
    pub announce: Announce,
    pub pass_through: Vec<Shortcut>,
}

impl Default for GridOptions {
    fn default() -> Self {
        GridOptions {
            mode: None,
            size: GridSize::Fit,
            font_size: None,
            font: crate::protocol::FontFamily::Mono,
            line_height: None,
            palette: None,
            minimum_contrast: MinimumContrast::AsGiven,
            history: History::default(),
            follow: Follow::WhenAtEnd,
            scroll_on_input: true,
            cursor_blink: CursorBlink::Platform,
            word_separators: WORD_SEPARATORS.into(),
            selectable: true,
            copy_on_select: false,
            copy_key: CopyKey::CtrlCWithSelection,
            option_key: OptionKey::Text,
            tab_key: TabKey::Program,
            menu: GridMenu::Standard,
            announce: Announce::Output,
            pass_through: Vec::new(),
        }
    }
}

impl crate::view::IntoReactive<CellMouse> for CellMouse {
    fn into_reactive(self) -> crate::view::Reactive<CellMouse> {
        crate::view::Reactive::Static(self)
    }
}

impl<F: Fn() -> CellMouse + 'static> crate::view::IntoReactive<CellMouse> for F {
    fn into_reactive(self) -> crate::view::Reactive<CellMouse> {
        crate::view::Reactive::Dynamic(std::rc::Rc::new(self))
    }
}
