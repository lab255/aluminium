//! The cell grid's vocabulary (`WAVE6.md` §2.4 and §6.2, protocol version
//! 16): the patch between two viewports that the core sends a backend, the
//! paints it refers to, and what the user does to a grid. Also the ordered
//! edits a client writes (`Op::UpdateCells`), which the core applies to its
//! own screen before it works out a patch.
//!
//! A patch is the difference between what the backend shows and what it
//! should show now. Applying one gives the new viewport in this order: (1)
//! with `base: None`, set the size, clear every cell to a blank in paint 0,
//! empty the paint table, hide the cursor and drop the selection; (2) take
//! over `paints`; (3) do `shift`; (4) replace the cells of each run; (5)
//! set the cursor and selection. See "Cell grids" in
//! `docs/BACKEND_CONTRACT.md`.

use super::{ColorValue, Key, Modifiers, PointerButton, Rgba};

/// The paint of default text on the default background, and of blanks.
pub const PAINT_DEFAULT: u32 = 0;
/// The cursor's paint. Block: the cell's text in its foreground on its
/// background. Bar, underline and the unfocused outline: drawn in its
/// background colour, with the cell's own text.
pub const PAINT_CURSOR: u32 = 1;
/// Selected cells while the grid has focus: its foreground and background
/// replace the cell's; bold, italic, underline and strikethrough stay.
pub const PAINT_SELECTION: u32 = 2;
/// Selected cells while the grid does not have focus.
pub const PAINT_SELECTION_UNFOCUSED: u32 = 3;
/// The first paint id that is not reserved.
pub const PAINT_FIRST_FREE: u32 = 4;

/// The size of one cell and where its text sits, from the measurer
/// (`TextMeasurer::cell_metrics`), [`Prop::CellMetrics`](super::Prop::CellMetrics).
/// Width and height are whole device pixels at the window's scale.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct CellMetrics {
    pub width: f32,
    pub height: f32,
    /// From the cell's top to its text's baseline.
    pub baseline: f32,
    pub font_size: f32,
}

impl CellMetrics {
    pub const fn new(width: f32, height: f32, baseline: f32, font_size: f32) -> Self {
        Self {
            width,
            height,
            baseline,
            font_size,
        }
    }
}

/// The lines a grid's session has kept, for the scroller: lines are
/// numbered from the start of the session and never renumbered.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct CellHistory {
    /// The oldest line kept.
    pub first_line: u64,
    /// One past the newest line.
    pub end_line: u64,
}

impl CellHistory {
    pub const fn new(first_line: u64, end_line: u64) -> Self {
        Self {
            first_line,
            end_line,
        }
    }
}

/// Rows of the viewport moved, to reuse them: the rows from `top` up to
/// but not including `bottom` move up by `by` rows (down if negative),
/// leaving blanks in paint 0 behind.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct CellShift {
    pub top: u16,
    pub bottom: u16,
    pub by: i16,
}

impl CellShift {
    pub const fn new(top: u16, bottom: u16, by: i16) -> Self {
        Self { top, bottom, by }
    }
}

/// How a run's text fills its cells.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum RunShape {
    /// One character per cell.
    #[default]
    Single,
    /// One character per two cells.
    Wide,
    /// The whole text is one grapheme, drawn in `occupied` cells (1 or 2).
    Cluster { occupied: u8 },
}

/// Exactly `columns` cells of one row, replaced. The cells the text does
/// not reach become blanks in the run's paint; empty text clears. A run
/// never splits a wide character.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct CellRun {
    pub row: u16,
    pub column: u16,
    /// The span replaced, not the width of the text.
    pub columns: u16,
    pub text: String,
    pub shape: RunShape,
    pub paint: u32,
}

impl CellRun {
    pub fn new(
        row: u16,
        column: u16,
        columns: u16,
        text: impl Into<String>,
        shape: RunShape,
        paint: u32,
    ) -> Self {
        Self {
            row,
            column,
            columns,
            text: text.into(),
            shape,
            paint,
        }
    }
}

/// The cursor's shape. Unfocused, every shape is drawn as an outline.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum CursorShape {
    #[default]
    Block,
    Bar,
    Underline,
}

/// Where the cursor is and how it looks.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct CellCursor {
    pub row: u16,
    pub column: u16,
    pub shape: CursorShape,
    /// Over a wide character: two cells.
    pub wide: bool,
    pub blink: bool,
}

impl CellCursor {
    /// A blinking block at (`row`, `column`), one cell wide.
    pub const fn new(row: u16, column: u16) -> Self {
        Self {
            row,
            column,
            shape: CursorShape::Block,
            wide: false,
            blink: true,
        }
    }
}

/// What a patch does to the cursor.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum CursorPatch {
    #[default]
    Unchanged,
    Hidden,
    At(CellCursor),
}

/// `count` selected cells of one row from `first`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct CellSpan {
    pub row: u16,
    pub first: u16,
    pub count: u16,
}

impl CellSpan {
    pub const fn new(row: u16, first: u16, count: u16) -> Self {
        Self { row, first, count }
    }
}

/// An underline's style.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum Underline {
    #[default]
    None,
    Single,
    Double,
    Curly,
}

/// One entry of a grid's paint table: final colours and text styles,
/// resolved by the core.
#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct CellPaint {
    pub foreground: ColorValue,
    /// `None`: the grid's background.
    pub background: Option<ColorValue>,
    pub bold: bool,
    pub italic: bool,
    pub underline: Underline,
    pub strikethrough: bool,
}

impl CellPaint {
    /// Plain text in `foreground` on the grid's background.
    pub fn new(foreground: impl Into<ColorValue>) -> Self {
        Self {
            foreground: foreground.into(),
            background: None,
            bold: false,
            italic: false,
            underline: Underline::None,
            strikethrough: false,
        }
    }
}

/// The difference between two viewports of a grid,
/// `Mutation::UpdateCells`. A snapshot (`base: None`) depends on nothing
/// the backend had: it supplies the reserved paints and every paint it
/// refers to, and states the cursor and the selection.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct CellPatch {
    /// The viewport this makes.
    pub revision: u64,
    /// The viewport it changes; `None` replaces everything.
    pub base: Option<u64>,
    /// Columns, rows of the viewport.
    pub size: (u16, u16),
    /// The line shown in row 0.
    pub top_line: u64,
    pub history: CellHistory,
    /// New or changed entries of the paint table.
    pub paints: Vec<(u32, CellPaint)>,
    /// At most one, and only on a matching base of the same size.
    pub shift: Option<CellShift>,
    pub runs: Vec<CellRun>,
    pub cursor: CursorPatch,
    /// `None`: unchanged; empty: no selection.
    pub selection: Option<Vec<CellSpan>>,
}

impl CellPatch {
    /// A patch of revision `revision` on `base` that changes nothing yet.
    pub fn new(revision: u64, base: Option<u64>, size: (u16, u16), top_line: u64) -> Self {
        Self {
            revision,
            base,
            size,
            top_line,
            history: CellHistory::default(),
            paints: Vec::new(),
            shift: None,
            runs: Vec::new(),
            cursor: CursorPatch::Unchanged,
            selection: None,
        }
    }

    /// Whether it replaces everything.
    pub fn is_snapshot(&self) -> bool {
        self.base.is_none()
    }
}

/// A place in a grid's text, as an assistive client names it: a line of
/// the session and a character (Unicode scalar value) in it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct TextPoint {
    pub line: u64,
    pub character: u32,
}

impl TextPoint {
    pub const fn new(line: u64, character: u32) -> Self {
        Self { line, character }
    }
}

/// One of the 16 ANSI colours, from the theme's terminal palette.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum Ansi {
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    BrightBlack,
    BrightRed,
    BrightGreen,
    BrightYellow,
    BrightBlue,
    BrightMagenta,
    BrightCyan,
    BrightWhite,
}

impl Ansi {
    /// The 16 colours, by index.
    pub const ALL: [Ansi; 16] = [
        Ansi::Black,
        Ansi::Red,
        Ansi::Green,
        Ansi::Yellow,
        Ansi::Blue,
        Ansi::Magenta,
        Ansi::Cyan,
        Ansi::White,
        Ansi::BrightBlack,
        Ansi::BrightRed,
        Ansi::BrightGreen,
        Ansi::BrightYellow,
        Ansi::BrightBlue,
        Ansi::BrightMagenta,
        Ansi::BrightCyan,
        Ansi::BrightWhite,
    ];

    /// Its index, 0 to 15.
    pub fn index(self) -> u8 {
        Ansi::ALL.iter().position(|a| *a == self).unwrap_or(0) as u8
    }
}

/// A colour as an emulator writes it: resolved by the core into a
/// [`CellPaint`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum CellColor {
    /// The theme's default text or background.
    #[default]
    Default,
    Ansi(Ansi),
    /// 0 to 15 are the ANSI colours; 16 to 255 the 6 × 6 × 6 cube and the
    /// grey ramp.
    Indexed(u8),
    Rgba(Rgba),
}

/// How an emulator styles the cells it writes. The core resolves inverse,
/// dim, hidden and colour indexes, so backends see only final colours.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct CellStyle {
    pub foreground: CellColor,
    pub background: CellColor,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: Underline,
    pub strikethrough: bool,
    pub inverse: bool,
    pub hidden: bool,
}

impl CellStyle {
    /// Default text on the default background.
    pub const fn new() -> Self {
        Self {
            foreground: CellColor::Default,
            background: CellColor::Default,
            bold: false,
            dim: false,
            italic: false,
            underline: Underline::None,
            strikethrough: false,
            inverse: false,
            hidden: false,
        }
    }

    pub fn foreground(mut self, color: impl Into<CellColor>) -> Self {
        self.foreground = color.into();
        self
    }

    pub fn background(mut self, color: impl Into<CellColor>) -> Self {
        self.background = color.into();
        self
    }

    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    /// Fainter text: the foreground halfway to the background (W6-D).
    pub fn dim(mut self) -> Self {
        self.dim = true;
        self
    }

    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    pub fn underline(mut self, underline: Underline) -> Self {
        self.underline = underline;
        self
    }

    pub fn strikethrough(mut self) -> Self {
        self.strikethrough = true;
        self
    }

    /// Foreground and background swapped.
    pub fn inverse(mut self) -> Self {
        self.inverse = true;
        self
    }

    /// Text drawn in its background colour: there, but not shown.
    pub fn hidden(mut self) -> Self {
        self.hidden = true;
        self
    }
}

impl From<Ansi> for CellColor {
    fn from(a: Ansi) -> Self {
        CellColor::Ansi(a)
    }
}

impl From<Rgba> for CellColor {
    fn from(c: Rgba) -> Self {
        CellColor::Rgba(c)
    }
}

/// One line of styled text, for [`CellEdit::ReplaceHistory`].
#[derive(Clone, PartialEq, Eq, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct CellLine {
    pub runs: Vec<(String, CellStyle)>,
    /// The line continues on the next one (it was wrapped, not ended).
    pub wrapped: bool,
}

impl CellLine {
    pub fn new(runs: Vec<(String, CellStyle)>, wrapped: bool) -> Self {
        Self { runs, wrapped }
    }
}

/// One edit of a grid's screen, as an emulator writes it. Rows and columns
/// count from 0 at the screen's top left; writes outside the screen are
/// clipped.
#[derive(Clone, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum CellEdit {
    /// Write `text` from (`row`, `column`), one cell per character and two
    /// per wide character.
    Put {
        row: u16,
        column: u16,
        text: String,
        style: CellStyle,
    },
    /// Blank the cells `first..end` of `row`.
    Clear { row: u16, first: u16, end: u16 },
    /// Move the rows `top..bottom` up by `by` (down if negative). Rows
    /// that leave the top of the whole screen go to the history.
    Scroll { top: u16, bottom: u16, by: i16 },
    /// Mark `row` as continuing on the next one, for copying.
    Wrapped { row: u16, wrapped: bool },
    /// Change the screen's size; rows lost go from the top into the
    /// history.
    Resize { columns: u16, rows: u16 },
    /// Show the cursor there, or hide it.
    Cursor(Option<CellCursor>),
    /// Blank the whole screen.
    ClearAll,
    /// Drop the history.
    ClearHistory,
    /// Replace the history, for an emulator that reflows.
    ReplaceHistory(Vec<CellLine>),
    /// The session's title.
    Title(String),
    /// This frame's new text echoes what the user typed: do not announce
    /// it.
    Echo,
}

/// One frame of edits a client writes to a grid, in order
/// (`Op::UpdateCells`). The core applies them to its own screen and sends
/// the backend only the difference to the viewport it last delivered.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct CellFrame {
    pub edits: Vec<CellEdit>,
}

impl CellFrame {
    pub fn new(edits: Vec<CellEdit>) -> Self {
        Self { edits }
    }
}

/// What the pointer did over a grid, reported with `CellMouse::Report`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum CellPointerAction {
    Press(PointerButton),
    Release(PointerButton),
    /// The pointer moved into another cell, with this button held.
    Move {
        held: Option<PointerButton>,
    },
    // No wheel action yet: W6-D defines where it comes from (the backend's
    // pointer events carry no wheel, and `CellScrolled` no position or
    // modifiers). Appending it later is wire-compatible.
}

/// A pointer action in a cell.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct CellPointer {
    pub action: CellPointerAction,
    pub row: u16,
    pub column: u16,
    pub modifiers: Modifiers,
}

impl CellPointer {
    pub const fn new(
        action: CellPointerAction,
        row: u16,
        column: u16,
        modifiers: Modifiers,
    ) -> Self {
        Self {
            action,
            row,
            column,
            modifiers,
        }
    }
}

/// What the user did to a grid, for its program.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum CellInput {
    /// Typed or composed text.
    Text(String),
    /// Arrows, Return, Tab, function keys, Ctrl with a letter, ...
    Key {
        key: Key,
        modifiers: Modifiers,
    },
    Paste(String),
    Pointer(CellPointer),
    /// The grid gained or lost the focus.
    Focus(bool),
}

#[cfg(test)]
mod tests {
    use super::super::{HeuristicMeasurer, Size, TextMeasurer, TextStyle, CELL_ADVANCE_SLACK};
    use super::*;

    /// The default `cell_metrics` puts a cell on whole device pixels at
    /// every scale, with the baseline inside the cell.
    #[test]
    fn cell_metrics_round_up_to_device_pixels() {
        let style = TextStyle::new(13.0);
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let m = HeuristicMeasurer.cell_metrics(&style, scale);
            for v in [m.width, m.height, m.baseline] {
                let px = v * scale;
                assert!((px - px.round()).abs() < 1e-3, "{v} at {scale}x");
            }
            let advance = HeuristicMeasurer.measure("0", &style, None).width;
            assert!(
                m.width >= advance - CELL_ADVANCE_SLACK / scale,
                "{m:?} at {scale}x"
            );
            assert!(m.baseline > 0.0 && m.baseline <= m.height);
            assert_eq!(m.font_size, 13.0);
        }
        // A scale that is not a positive number counts as 1.
        assert_eq!(
            HeuristicMeasurer.cell_metrics(&style, 0.0),
            HeuristicMeasurer.cell_metrics(&style, 1.0)
        );
    }

    /// A measurer like AppKit's: each box rounded up to whole points, for
    /// a font whose `0` advances 8.036 points (the 13-point system
    /// monospaced face).
    struct WholePoints;

    impl TextMeasurer for WholePoints {
        fn measure(&self, text: &str, _: &TextStyle, _: Option<f32>) -> Size {
            Size::new((8.036_133 * text.chars().count() as f32).ceil(), 16.0)
        }
    }

    #[test]
    fn a_fractional_advance_is_rounded_once_to_device_pixels() {
        let style = TextStyle::new(13.0);
        let width = |scale| WholePoints.cell_metrics(&style, scale).width;
        // Not 9 at 2×: the measured box's whole point is not the advance.
        assert_eq!(width(2.0), 8.5);
        assert_eq!(width(1.0), 9.0);
        assert!((width(3.0) - 25.0 / 3.0).abs() < 1e-4, "{}", width(3.0));
        assert_eq!(width(4.0), 8.25);
    }

    #[test]
    fn ansi_indexes_follow_declaration_order() {
        for (i, a) in Ansi::ALL.iter().enumerate() {
            assert_eq!(a.index() as usize, i);
        }
    }
}
