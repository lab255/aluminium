//! A grid's screen and history, as the app's emulator writes them
//! (`WAVE6.md` §6.2): the cells behind the handle's lock.
//!
//! **Lines.** Every line of the session has a number, from 0, that never
//! changes: dropping old history moves [`Screen::first_line`] and nothing
//! else. The screen's row `r` is line `screen_line() + r`; the history is
//! the lines from `first_line` up to `screen_line()`.
//!
//! **Memory.** A [`Cell`] is 8 bytes: its content and its style id. A line
//! that goes to the history keeps no trailing blanks in the default style
//! and no spare capacity, so 10,000 lines of 200 columns take under 18 MB
//! (§6.7).
//!
//! **Styles** are interned ([`StyleTable`]): a cell holds the id of its
//! [`CellStyle`], and the history keeps styles, not paints (§2.4), so a
//! line scrolled back into view is painted as it was written.

use crate::protocol::{CellColor, CellCursor, CellLine, CellStyle, Underline};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// The style id of [`CellStyle::new`]: default text on the default
/// background. Blanks a clear leaves are in it.
pub const STYLE_DEFAULT: u32 = 0;

/// What a cell holds, in its 32 bits: a character (bits 0 to 20), or a
/// cluster's index in its line, with a tag in the top bits.
const TAG_WIDE: u32 = 1 << 31;
const TAG_TRAIL: u32 = 1 << 30;
const TAG_CLUSTER: u32 = 1 << 29;
const CONTENT: u32 = (1 << 29) - 1;

/// One cell of a line: 8 bytes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Cell {
    /// 0: blank. Otherwise a character or cluster index, tagged.
    code: u32,
    pub style: u32,
}

/// A cell's content, read back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Content<'a> {
    Blank,
    /// One character in one cell.
    Char(char),
    /// A grapheme of several characters in one cell.
    Cluster(&'a str),
    /// The leading cell of a character or cluster two cells wide.
    Wide(WideText<'a>),
    /// The trailing half of the wide character before it.
    Trail,
}

/// The text of a wide cell.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WideText<'a> {
    Char(char),
    Cluster(&'a str),
}

impl Cell {
    pub const BLANK: Cell = Cell {
        code: 0,
        style: STYLE_DEFAULT,
    };

    pub const fn blank(style: u32) -> Cell {
        Cell { code: 0, style }
    }

    pub fn is_blank(self) -> bool {
        self.code == 0
    }

    pub fn is_trail(self) -> bool {
        self.code & TAG_TRAIL != 0
    }

    pub fn is_wide(self) -> bool {
        self.code & TAG_WIDE != 0
    }

    /// A blank in the default style: what a line need not store at its end.
    fn is_default_blank(self) -> bool {
        self == Cell::BLANK
    }
}

/// One line: its cells, the clusters they refer to, and whether it wraps
/// onto the next.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Line {
    /// Up to the last cell that is not a default blank, for a history
    /// line; the full width for a screen row.
    cells: Vec<Cell>,
    clusters: Vec<Box<str>>,
    pub wrapped: bool,
}

impl Line {
    fn blank(columns: u16) -> Self {
        Line {
            cells: vec![Cell::BLANK; columns as usize],
            clusters: Vec::new(),
            wrapped: false,
        }
    }

    /// The cell at `column`; past the stored end, a default blank.
    pub fn cell(&self, column: usize) -> Cell {
        self.cells.get(column).copied().unwrap_or(Cell::BLANK)
    }

    /// The cells stored (a history line stops at its last cell that is not
    /// a default blank).
    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    /// What `cell`, a cell of this line, holds.
    pub fn content(&self, cell: Cell) -> Content<'_> {
        let code = cell.code;
        if code == 0 {
            return Content::Blank;
        }
        if code & TAG_TRAIL != 0 {
            return Content::Trail;
        }
        let text = if code & TAG_CLUSTER != 0 {
            WideText::Cluster(
                self.clusters
                    .get((code & CONTENT) as usize)
                    .map(|s| &**s)
                    .unwrap_or(""),
            )
        } else {
            WideText::Char(char::from_u32(code & CONTENT).unwrap_or(' '))
        };
        match (code & TAG_WIDE != 0, text) {
            (true, text) => Content::Wide(text),
            (false, WideText::Char(c)) => Content::Char(c),
            (false, WideText::Cluster(s)) => Content::Cluster(s),
        }
    }

    /// The text of `cell`, a cell of this line ("" for a blank or a trail).
    pub fn text_of(&self, cell: Cell) -> TextOf<'_> {
        match self.content(cell) {
            Content::Blank | Content::Trail => TextOf::None,
            Content::Char(c) | Content::Wide(WideText::Char(c)) => TextOf::Char(c),
            Content::Cluster(s) | Content::Wide(WideText::Cluster(s)) => TextOf::Str(s),
        }
    }

    /// The line's text as copying and assistive technology read it: each
    /// character once (a wide one too), blanks as spaces, without
    /// trailing blanks.
    pub fn text(&self) -> String {
        let mut out = String::new();
        let mut pending_spaces = 0usize;
        for &cell in &self.cells {
            match self.text_of(cell) {
                TextOf::None if cell.is_trail() => {}
                TextOf::None => pending_spaces += 1,
                text => {
                    out.extend(std::iter::repeat_n(' ', pending_spaces));
                    pending_spaces = 0;
                    match text {
                        TextOf::Char(c) => out.push(c),
                        TextOf::Str(s) => out.push_str(s),
                        TextOf::None => {}
                    }
                }
            }
        }
        out
    }

    /// Whether two cells of two lines show the same thing: content and
    /// style (a cluster is compared by its text, not its index).
    pub fn same_cell(&self, a: Cell, other: &Line, b: Cell) -> bool {
        if a.style != b.style {
            return false;
        }
        if a.code & TAG_CLUSTER == 0 && b.code & TAG_CLUSTER == 0 {
            return a.code == b.code;
        }
        a.code & (TAG_WIDE | TAG_TRAIL | TAG_CLUSTER)
            == b.code & (TAG_WIDE | TAG_TRAIL | TAG_CLUSTER)
            && self.content(a) == other.content(b)
    }

    /// Store `text` as a cluster and return its cell code.
    fn cluster(&mut self, text: &str) -> u32 {
        if let Some(i) = self.clusters.iter().position(|c| &**c == text) {
            return TAG_CLUSTER | i as u32;
        }
        // Forget clusters no cell refers to any more, now and then.
        if self.clusters.len() >= 16 && self.clusters.len().is_power_of_two() {
            self.compact_clusters();
        }
        self.clusters.push(text.into());
        TAG_CLUSTER | (self.clusters.len() - 1) as u32
    }

    fn compact_clusters(&mut self) {
        let mut used = vec![None; self.clusters.len()];
        let mut kept: Vec<Box<str>> = Vec::new();
        for cell in &mut self.cells {
            if cell.code & TAG_CLUSTER == 0 {
                continue;
            }
            let old = (cell.code & CONTENT) as usize;
            let new = *used[old].get_or_insert_with(|| {
                kept.push(std::mem::take(&mut self.clusters[old]));
                kept.len() - 1
            });
            cell.code = (cell.code & !CONTENT) | new as u32;
        }
        self.clusters = kept;
    }

    /// Trim to what must be stored, for the history.
    fn trim(&mut self) {
        let end = self
            .cells
            .iter()
            .rposition(|c| !c.is_default_blank())
            .map_or(0, |i| i + 1);
        self.cells.truncate(end);
        if self.clusters.is_empty() {
            self.cells.shrink_to_fit();
        } else {
            self.compact_clusters();
            self.cells.shrink_to_fit();
            self.clusters.shrink_to_fit();
        }
    }

    /// Exactly `columns` cells, cut or padded with default blanks.
    pub(crate) fn set_width(&mut self, columns: usize) {
        self.narrow(columns.min(u16::MAX as usize) as u16);
        self.cells.resize(columns, Cell::BLANK);
    }

    /// Back to `columns` cells, as a screen row.
    fn widen(&mut self, columns: u16) {
        self.cells.resize(columns as usize, Cell::BLANK);
    }

    /// Cut to `columns` cells, leaving no wide character split at the edge.
    fn narrow(&mut self, columns: u16) {
        let columns = columns as usize;
        if self.cells.len() > columns {
            self.cells.truncate(columns);
            if let Some(last) = self.cells.last_mut() {
                if last.is_wide() {
                    *last = Cell::blank(last.style);
                }
            }
        }
    }

    /// Blank the cells `first..end`, in `style`, and the other half of a
    /// wide character either edge would split.
    fn blank_range(&mut self, first: usize, end: usize, style: u32) {
        let end = end.min(self.cells.len());
        if first >= end {
            return;
        }
        self.unsplit(first);
        self.unsplit(end);
        for cell in &mut self.cells[first..end] {
            *cell = Cell::blank(style);
        }
    }

    /// If `column` is the trailing half of a wide character, blank its
    /// leading half (and the trail), so writing from `column` on, or up
    /// to it, splits nothing.
    fn unsplit(&mut self, column: usize) {
        if column == 0 || column >= self.cells.len() {
            return;
        }
        if self.cells[column].is_trail() {
            let lead = self.cells[column - 1].style;
            self.cells[column - 1] = Cell::blank(lead);
            let trail = self.cells[column].style;
            self.cells[column] = Cell::blank(trail);
        }
    }
}

/// A cell's text, borrowed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextOf<'a> {
    None,
    Char(char),
    Str(&'a str),
}

/// The styles a grid's cells use, interned. Ids are never reused while a
/// cell may hold them; [`Screen::compact_styles`] renumbers when the table
/// has grown far beyond what is in use.
#[derive(Clone, Debug)]
pub struct StyleTable {
    styles: Vec<CellStyle>,
    index: HashMap<StyleKey, u32>,
}

/// A hashable [`CellStyle`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct StyleKey(u64, u64, u16);

fn color_key(c: CellColor) -> u64 {
    match c {
        CellColor::Ansi(a) => (1 << 32) | a.index() as u64,
        CellColor::Indexed(i) => (2 << 32) | i as u64,
        CellColor::Rgba(c) => {
            (3 << 32)
                | ((c.r as u64) << 24)
                | ((c.g as u64) << 16)
                | ((c.b as u64) << 8)
                | c.a as u64
        }
        // `Default`, and whatever comes later.
        _ => 0,
    }
}

fn style_key(s: &CellStyle) -> StyleKey {
    let underline = match s.underline {
        Underline::None => 0,
        Underline::Single => 1,
        Underline::Double => 2,
        Underline::Curly => 3,
    };
    let flags = s.bold as u16
        | (s.dim as u16) << 1
        | (s.italic as u16) << 2
        | (s.strikethrough as u16) << 3
        | (s.inverse as u16) << 4
        | (s.hidden as u16) << 5
        | underline << 6;
    StyleKey(color_key(s.foreground), color_key(s.background), flags)
}

impl Default for StyleTable {
    fn default() -> Self {
        let default = CellStyle::new();
        StyleTable {
            styles: vec![default],
            index: HashMap::from([(style_key(&default), STYLE_DEFAULT)]),
        }
    }
}

impl StyleTable {
    /// The id of `style`, interned.
    pub fn id(&mut self, style: &CellStyle) -> u32 {
        let key = style_key(style);
        if let Some(id) = self.index.get(&key) {
            return *id;
        }
        let id = self.styles.len() as u32;
        self.styles.push(*style);
        self.index.insert(key, id);
        id
    }

    /// The style of id `id` (the default for an unknown one).
    pub fn get(&self, id: u32) -> CellStyle {
        self.styles.get(id as usize).copied().unwrap_or_default()
    }

    pub fn len(&self) -> usize {
        self.styles.len()
    }

    pub fn is_empty(&self) -> bool {
        false
    }
}

/// A rectangle of the screen that moved, as an edit recorded it: the
/// diff's hint for a shift that keeps rows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ScrollHint {
    pub top: u16,
    pub bottom: u16,
    pub by: i16,
}

/// Lines whose text a scroll moved to other line numbers, without changing
/// it: lines `first..end` became `line + by`. With `clip`, a line moved out
/// of `first..end` is gone (a region scroll); without, they all stay (the
/// rows below a region that scrolled into the history).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LineMove {
    pub first: u64,
    pub end: u64,
    pub by: i64,
    pub clip: bool,
}

impl LineMove {
    /// Where line `line` went: itself if the move did not take it,
    /// `None` if its text is gone.
    pub fn apply(&self, line: u64) -> Option<u64> {
        if line < self.first || line >= self.end {
            return Some(line);
        }
        let to = line as i64 + self.by;
        if to < 0 || self.clip && (to < self.first as i64 || to >= self.end as i64) {
            return None;
        }
        Some(to as u64)
    }
}

/// The most scroll hints kept per take: the differ finds a shift by
/// comparing rows, and a hint only suggests one, so later ones are
/// dropped.
const MAX_SCROLL_HINTS: usize = 64;

/// The style table's size at which a write first looks for styles no cell
/// uses any more.
const COMPACT_FIRST: usize = 1024;

/// The most line moves tracked per take; past it only the span of lines
/// they reached is kept ([`Changes::jumbled`]), and a selection in it is
/// lost.
const MAX_MOVES: usize = 256;

/// What the edits since the UI last took the screen did, beyond the cells
/// themselves.
#[derive(Clone, Debug, Default)]
pub struct Changes {
    /// Something changed at all.
    pub any: bool,
    /// The lines written, as `(line, first column, end column)`, writes
    /// that overlap or touch merged; `None` once there are too many to
    /// track (everything counts as written).
    pub written: Option<Vec<(u64, u16, u16)>>,
    /// Region scrolls of the screen, in order.
    pub scrolls: Vec<ScrollHint>,
    /// Text the scrolls moved to other line numbers, in order; `None`
    /// once there are too many to track. `written` is in the line numbers
    /// after all of them (each move is applied to it as it happens).
    pub moves: Option<Vec<LineMove>>,
    /// Once `moves` is `None`: the lines `first..end` the moves took text
    /// from or to. Lines outside it kept their text and numbers.
    pub jumbled: Option<(u64, u64)>,
    /// The size changed.
    pub resized: bool,
    /// The history was replaced or cleared.
    pub history_replaced: bool,
    /// [`GridFrame::echo`](super::GridFrame::echo) was called.
    pub echo: bool,
    /// The title changed.
    pub title: bool,
    /// The styles were renumbered ([`Screen::compact_styles`]): style
    /// ids taken before mean nothing now, so the UI sends a snapshot.
    pub restyled: bool,
}

/// The most written ranges tracked per take before everything counts as
/// written.
const MAX_WRITTEN: usize = 4096;

impl Changes {
    fn new() -> Self {
        Changes {
            written: Some(Vec::new()),
            moves: Some(Vec::new()),
            ..Changes::default()
        }
    }

    /// Text moved: what was written moves with it.
    fn moved(&mut self, m: LineMove) {
        self.any = true;
        if let Some(written) = &mut self.written {
            written.retain_mut(|w| match m.apply(w.0) {
                Some(to) => {
                    w.0 = to;
                    true
                }
                None => false,
            });
            written.sort_by_key(|w| w.0);
        }
        let Some(moves) = &mut self.moves else {
            self.jumble(m);
            return;
        };
        // The same region scrolling on the same way is one move.
        if let Some(last) = moves.last_mut() {
            if (last.first, last.end, last.clip) == (m.first, m.end, m.clip)
                && last.by.signum() == m.by.signum()
            {
                last.by += m.by;
                return;
            }
        }
        if moves.len() >= MAX_MOVES {
            // Too many to follow: keep only where they reached. `written`
            // stays exact, as each move was applied to it.
            for m in self.moves.take().into_iter().flatten().chain([m]) {
                self.jumble(m);
            }
            return;
        }
        moves.push(m);
    }

    /// Widen [`jumbled`](Self::jumbled) to the lines `m` takes text from
    /// or to.
    fn jumble(&mut self, m: LineMove) {
        // A region scroll (`clip`) keeps its text inside the region; only
        // the rows below a scroll into the history land elsewhere.
        let (first, end) = if m.clip {
            (m.first, m.end)
        } else {
            (
                m.first.saturating_add_signed(m.by.min(0)),
                m.end.saturating_add_signed(m.by.max(0)),
            )
        };
        self.jumbled = Some(match self.jumbled {
            Some((a, b)) => (a.min(first), b.max(end)),
            None => (first, end),
        });
    }

    /// Where line `line`'s text is after the moves; `None` if it is gone,
    /// or the moves were too many to track and reached it.
    pub fn moved_line(&self, line: u64) -> Option<u64> {
        match &self.moves {
            Some(moves) => moves.iter().try_fold(line, |line, m| m.apply(line)),
            None => (!self.jumbled_lines(line, line)).then_some(line),
        }
    }

    /// Whether untracked moves reached any of lines `a..=b`.
    pub fn jumbled_lines(&self, a: u64, b: u64) -> bool {
        self.jumbled
            .is_some_and(|(first, end)| a < end && first <= b)
    }

    fn write(&mut self, line: u64, first: u16, end: u16) {
        self.any = true;
        let Some(written) = &mut self.written else {
            return;
        };
        // Joined only to a recent write it overlaps or touches: writes on
        // either side of a selection must not count as one span over it.
        if let Some(same) = written
            .iter_mut()
            .rev()
            .take(4)
            .find(|w| w.0 == line && first <= w.2 && w.1 <= end)
        {
            same.1 = same.1.min(first);
            same.2 = same.2.max(end);
            return;
        }
        if written.len() >= MAX_WRITTEN {
            self.written = None;
            return;
        }
        written.push((line, first, end));
    }

    fn everything(&mut self) {
        self.any = true;
        self.written = None;
    }
}

/// The screen, its history and its styles: what a
/// [`CellGridHandle`](super::CellGridHandle) keeps behind its lock.
#[derive(Clone, Debug)]
pub struct Screen {
    columns: u16,
    rows: Vec<Line>,
    /// Shared with the published text ([`super::text`]), which reads the
    /// history from here instead of keeping a copy; a line never changes
    /// once in the history, but for [`Screen::compact_styles`].
    history: VecDeque<Arc<Line>>,
    /// The number of the oldest history line (of `rows[0]` with no
    /// history).
    first_line: u64,
    /// The most history lines kept.
    cap: usize,
    pub styles: StyleTable,
    cursor: Option<CellCursor>,
    /// Whether the app has shown or hidden the cursor; until then the
    /// grid's default applies (`set_default_cursor`).
    cursor_chosen: bool,
    title: String,
    changes: Changes,
    /// Bumped each time history lines change other than at its ends
    /// (cleared, replaced, restyled), so a copy of it starts again.
    history_generation: u64,
    /// Edits since the screen was made, for tests and benches.
    pub generation: u64,
    /// The style table's size at which the next write compacts it.
    compact_at: usize,
}

impl Screen {
    /// A blank screen of `columns` × `rows`, keeping `cap` lines of history.
    pub fn new(columns: u16, rows: u16, cap: usize) -> Self {
        Screen {
            columns,
            rows: (0..rows).map(|_| Line::blank(columns)).collect(),
            history: VecDeque::new(),
            history_generation: 0,
            first_line: 0,
            cap,
            styles: StyleTable::default(),
            cursor: None,
            cursor_chosen: false,
            title: String::new(),
            changes: Changes::new(),
            generation: 0,
            compact_at: COMPACT_FIRST,
        }
    }

    pub fn size(&self) -> (u16, u16) {
        (self.columns, self.rows.len() as u16)
    }

    /// The number of the oldest line kept.
    pub fn first_line(&self) -> u64 {
        self.first_line
    }

    /// The number of the screen's row 0.
    pub fn screen_line(&self) -> u64 {
        self.first_line + self.history.len() as u64
    }

    /// One past the newest line.
    pub fn end_line(&self) -> u64 {
        self.screen_line() + self.rows.len() as u64
    }

    /// The history's length.
    pub fn history_len(&self) -> usize {
        self.history.len()
    }

    /// History line `line`, shared, if it is kept.
    pub fn history_line(&self, line: u64) -> Option<&Arc<Line>> {
        let index = line.checked_sub(self.first_line)? as usize;
        self.history.get(index)
    }

    /// Changes each time the history is cleared, replaced or restyled:
    /// lines kept from it before are stale.
    pub fn history_generation(&self) -> u64 {
        self.history_generation
    }

    /// The most history lines kept.
    pub fn history_cap(&self) -> usize {
        self.cap
    }

    /// Line `line`, if it is kept.
    pub fn line(&self, line: u64) -> Option<&Line> {
        let index = line.checked_sub(self.first_line)? as usize;
        if index < self.history.len() {
            self.history.get(index).map(|l| &**l)
        } else {
            self.rows.get(index - self.history.len())
        }
    }

    /// The screen's row `row`.
    pub fn row(&self, row: u16) -> Option<&Line> {
        self.rows.get(row as usize)
    }

    pub fn cursor(&self) -> Option<CellCursor> {
        self.cursor
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    /// What changed since the last [`take_changes`](Self::take_changes).
    pub fn changes(&self) -> &Changes {
        &self.changes
    }

    /// Hand over what changed, and start counting again.
    pub fn take_changes(&mut self) -> Changes {
        std::mem::replace(&mut self.changes, Changes::new())
    }

    fn touched(&mut self) {
        self.generation += 1;
        self.changes.any = true;
    }

    // ---- edits -----------------------------------------------------------

    /// Write `text` from (`row`, `column`) in `style`: one cell per
    /// character, two per wide one, by the width table of `unicode-width`.
    /// A grapheme of several characters goes in one cell (two if wide).
    /// What does not fit is clipped; a wide character that would cross
    /// the right edge leaves a blank. Controls and lone zero-width
    /// characters are skipped. Returns the column after the text.
    pub fn put(&mut self, row: u16, column: u16, text: &str, style: &CellStyle) -> u16 {
        self.compact_if_grown();
        let style = self.styles.id(style);
        self.put_id(row, column, text, style)
    }

    /// Write `text` at (`row`, `column`) in `style` as one cluster of
    /// `width` cells, whatever its characters' widths: the width a
    /// program gave it (an emulator's `wcwidth`) over [`Screen::put`]'s.
    /// Clipped and blanked at the right edge as `put` is. An empty `text`,
    /// or one with a control character, writes nothing. Returns the column
    /// after it.
    pub fn put_cluster(
        &mut self,
        row: u16,
        column: u16,
        text: &str,
        width: CellWidth,
        style: &CellStyle,
    ) -> u16 {
        if text.is_empty() || text.chars().any(char::is_control) {
            return column;
        }
        self.compact_if_grown();
        let style = self.styles.id(style);
        self.put_graphemes(row, column, std::iter::once((text, width.cells())), style)
    }

    pub(crate) fn put_id(&mut self, row: u16, column: u16, text: &str, style: u32) -> u16 {
        self.put_graphemes(
            row,
            column,
            text.graphemes(true).map(|g| (g, grapheme_width(g))),
            style,
        )
    }

    /// Write each grapheme with its width in cells (0 skips it).
    fn put_graphemes<'t>(
        &mut self,
        row: u16,
        column: u16,
        graphemes: impl Iterator<Item = (&'t str, usize)>,
        style: u32,
    ) -> u16 {
        let columns = self.columns as usize;
        let Some(line) = self.rows.get_mut(row as usize) else {
            return column;
        };
        let mut at = column as usize;
        if at >= columns {
            return column;
        }
        let first = at;
        // The columns this write changed, including the other halves of
        // wide characters it split. Nothing is touched until a grapheme
        // is written: an empty or zero-width write changes nothing.
        let (mut lo, mut hi) = (at, at);
        for (grapheme, width) in graphemes {
            if at >= columns {
                break;
            }
            if width == 0 {
                continue;
            }
            // Writing over half of a wide character blanks its other half.
            if line.cells[at].is_trail() {
                line.unsplit(at);
                lo = lo.min(at - 1);
            }
            if width == 2 && at + 1 >= columns {
                line.cells[at] = Cell::blank(style);
                at += 1;
                break;
            }
            let mut chars = grapheme.chars();
            let (c, rest) = (chars.next(), chars.next());
            let code = match (c, rest) {
                (Some(' '), None) if width == 1 => 0,
                (Some(c), None) => c as u32,
                _ => line.cluster(grapheme),
            };
            if width == 2 {
                if at + 2 < line.cells.len() && line.cells[at + 2].is_trail() {
                    line.unsplit(at + 2);
                    hi = hi.max(at + 3);
                }
                line.cells[at] = Cell {
                    code: code | TAG_WIDE,
                    style,
                };
                line.cells[at + 1] = Cell {
                    code: TAG_TRAIL,
                    style,
                };
                at += 2;
            } else {
                if at + 1 < line.cells.len() && line.cells[at + 1].is_trail() {
                    line.unsplit(at + 1);
                    hi = hi.max(at + 2);
                }
                line.cells[at] = Cell { code, style };
                at += 1;
            }
        }
        if at > first {
            let number = self.screen_line() + row as u64;
            self.changes.write(number, lo as u16, hi.max(at) as u16);
            self.touched();
        }
        at as u16
    }

    /// Blank the cells `first..end` of `row` in the default style.
    pub fn clear(&mut self, row: u16, first: u16, end: u16) {
        self.clear_styled(row, first, end, STYLE_DEFAULT);
    }

    /// Blank the cells `first..end` of `row` in style id `style` (an
    /// emulator's erase in the current background).
    pub fn clear_styled(&mut self, row: u16, first: u16, end: u16, style: u32) {
        let end = end.min(self.columns);
        let number = self.screen_line() + row as u64;
        let Some(line) = self.rows.get_mut(row as usize) else {
            return;
        };
        if first >= end {
            return;
        }
        // A wide character cut at either end is blanked whole: count its
        // other half as written too.
        let cut = |column: u16| {
            line.cells
                .get(column as usize)
                .is_some_and(|c| c.is_trail())
        };
        let lo = if cut(first) { first - 1 } else { first };
        let hi = if cut(end) { end + 1 } else { end };
        line.blank_range(first as usize, end as usize, style);
        if first == 0 && end == self.columns {
            line.wrapped = false;
            line.clusters.clear();
        }
        self.changes.write(number, lo, hi);
        self.touched();
    }

    /// Blank the whole screen, keeping the history.
    pub fn clear_all(&mut self) {
        let columns = self.columns;
        for line in &mut self.rows {
            *line = Line::blank(columns);
        }
        self.changes.everything();
        self.touched();
    }

    /// Mark `row` as continuing on the next (a wrapped line), for copying.
    pub fn set_wrapped(&mut self, row: u16, wrapped: bool) {
        if let Some(line) = self.rows.get_mut(row as usize) {
            if line.wrapped != wrapped {
                line.wrapped = wrapped;
                self.touched();
            }
        }
    }

    /// Move the rows `top..bottom` up by `by` (down if negative), leaving
    /// blank rows behind. Rows that leave the top of the whole screen go
    /// to the history; others are dropped.
    pub fn scroll(&mut self, top: u16, bottom: u16, by: i32) {
        let rows = self.rows.len() as u16;
        let bottom = bottom.min(rows);
        if top >= bottom || by == 0 {
            return;
        }
        let span = (bottom - top) as i32;
        let by = by.clamp(-span, span);
        let columns = self.columns;
        let before = self.screen_line();
        // Where the text went: moved text is not written (an announcement
        // does not read it again, a selection moves with it). The rows the
        // scroll blanks are.
        let blanked = if by > 0 {
            let removed: Vec<Line> = self
                .rows
                .splice(top as usize..(top as i32 + by) as usize, std::iter::empty())
                .collect();
            let at = (bottom as i32 - by) as usize;
            self.rows
                .splice(at..at, (0..by).map(|_| Line::blank(columns)));
            if top == 0 {
                // Lines numbered from the screen's top move into the
                // history and keep their numbers; the rows below the
                // region are renumbered.
                for line in removed {
                    self.push_history(line);
                }
                if bottom < rows {
                    self.changes.moved(LineMove {
                        first: before + bottom as u64,
                        end: before + rows as u64,
                        by: by as i64,
                        clip: false,
                    });
                }
            } else {
                self.changes.moved(LineMove {
                    first: before + top as u64,
                    end: before + bottom as u64,
                    by: -(by as i64),
                    clip: true,
                });
            }
            bottom - by as u16..bottom
        } else {
            let by = -by;
            let at = (bottom as i32 - by) as usize;
            self.rows.drain(at..bottom as usize);
            self.rows.splice(
                top as usize..top as usize,
                (0..by).map(|_| Line::blank(columns)),
            );
            self.changes.moved(LineMove {
                first: before + top as u64,
                end: before + bottom as u64,
                by: by as i64,
                clip: true,
            });
            top..top + by as u16
        };
        let hints = &mut self.changes.scrolls;
        let full = hints.len() >= MAX_SCROLL_HINTS;
        match hints.last_mut() {
            // Repeats of one region add up.
            Some(last) if (last.top, last.bottom) == (top, bottom) => {
                last.by = last.by.saturating_add(by as i16)
            }
            _ if !full => hints.push(ScrollHint {
                top,
                bottom,
                by: by as i16,
            }),
            _ => {}
        }
        let screen = self.screen_line();
        for row in blanked {
            self.changes.write(screen + row as u64, 0, columns);
        }
        self.touched();
    }

    fn push_history(&mut self, mut line: Line) {
        if self.cap == 0 {
            self.first_line += 1;
            return;
        }
        line.trim();
        self.history.push_back(Arc::new(line));
        while self.history.len() > self.cap {
            self.history.pop_front();
            self.first_line += 1;
        }
    }

    /// Change the size. Rows lost are first the blank ones at the bottom,
    /// below the cursor, then rows from the top, which go into the history;
    /// rows gained are blank, at the bottom. Columns are cut or padded on
    /// the right. The cursor moves with its row and stays inside.
    pub fn resize(&mut self, columns: u16, rows: u16) {
        if (columns, rows) == self.size() {
            return;
        }
        let have = self.rows.len() as u16;
        let mut dropped = 0u16;
        if rows < have {
            // Blank rows below the cursor go first, as a terminal does: a
            // shell's empty screen loses nothing to the history.
            let keep = self.cursor.map_or(0, |c| c.row + 1);
            let mut excess = have - rows;
            while excess > 0
                && self.rows.len() as u16 > keep
                && self.rows.last().is_some_and(|l| {
                    l.cells().iter().all(|c| c.code == 0 && c.style == 0) && !l.wrapped
                })
            {
                self.rows.pop();
                excess -= 1;
            }
            dropped = excess;
            let removed: Vec<Line> = self.rows.drain(..dropped as usize).collect();
            for line in removed {
                self.push_history(line);
            }
        }
        for line in &mut self.rows {
            line.narrow(columns);
            line.widen(columns);
        }
        while (self.rows.len() as u16) < rows {
            self.rows.push(Line::blank(columns));
        }
        self.columns = columns;
        if let Some(cursor) = &mut self.cursor {
            cursor.row = cursor
                .row
                .saturating_sub(dropped)
                .min(rows.saturating_sub(1));
            cursor.column = cursor.column.min(columns.saturating_sub(1));
            if cursor.wide && cursor.column + 1 >= columns {
                cursor.wide = false;
            }
        }
        self.changes.resized = true;
        self.changes.everything();
        self.touched();
    }

    /// Show the cursor there, or hide it. A cursor outside the screen is
    /// moved inside.
    pub fn set_cursor(&mut self, cursor: Option<CellCursor>) {
        self.cursor_chosen = true;
        self.place_cursor(cursor);
    }

    /// The grid's default cursor, until the app shows or hides one: a
    /// no-op once it has.
    pub fn set_default_cursor(&mut self, cursor: Option<CellCursor>) {
        if !self.cursor_chosen {
            self.place_cursor(cursor);
        }
    }

    fn place_cursor(&mut self, cursor: Option<CellCursor>) {
        let (columns, rows) = self.size();
        let cursor = cursor.and_then(|mut c| {
            if columns == 0 || rows == 0 {
                return None;
            }
            c.row = c.row.min(rows - 1);
            c.column = c.column.min(columns - 1);
            Some(c)
        });
        if self.cursor != cursor {
            self.cursor = cursor;
            self.touched();
        }
    }

    /// Drop the history.
    pub fn clear_history(&mut self) {
        self.first_line += self.history.len() as u64;
        self.history.clear();
        self.history_generation += 1;
        self.changes.history_replaced = true;
        self.touched();
    }

    /// Replace the history with `lines`, oldest first, for an emulator that
    /// reflows. Every line is kept, up to the history's capacity (the
    /// newest ones). The screen keeps its line numbers when the new
    /// history fits below them; when it does not, line numbers move up
    /// (they never go below 0, and never down).
    pub fn replace_history(&mut self, lines: Vec<CellLine>) {
        let screen = self.screen_line();
        self.history.clear();
        let keep = lines.len().min(self.cap);
        let skip = lines.len() - keep;
        for cell_line in lines.into_iter().skip(skip) {
            // As the lines come: the old history's styles are unused now.
            self.compact_if_grown();
            let mut line = Line::blank(self.columns);
            let mut column = 0u16;
            for (text, style) in &cell_line.runs {
                // What is cut takes no style.
                if column >= self.columns {
                    break;
                }
                // Nor a run that draws no cell (nothing visible, or a
                // first character too wide for what is left).
                if !draws(text, column, self.columns) {
                    continue;
                }
                let id = self.styles.id(style);
                column = write_line(&mut line, self.columns, column, text, id);
            }
            line.wrapped = cell_line.wrapped;
            line.trim();
            self.history.push_back(Arc::new(line));
        }
        self.first_line = screen.saturating_sub(self.history.len() as u64);
        self.history_generation += 1;
        self.changes.history_replaced = true;
        self.changes.everything();
        self.touched();
    }

    pub fn set_title(&mut self, title: String) {
        if self.title != title {
            self.title = title;
            self.changes.title = true;
            self.touched();
        }
    }

    /// This frame's new text echoes what the user typed.
    pub fn echo(&mut self) {
        self.changes.echo = true;
    }

    /// Keep at most `cap` history lines.
    pub fn set_history_cap(&mut self, cap: usize) {
        self.cap = cap;
        while self.history.len() > cap {
            self.history.pop_front();
            self.first_line += 1;
            self.changes.any = true;
        }
    }

    /// Renumber the styles to those in use, when the table holds more
    /// than `limit` and at least twice what is used. Returns whether it
    /// did. The UI side's own ids are style ids of the screen's table, so
    /// it must forget them (the caller sends a snapshot).
    pub fn compact_styles(&mut self, limit: usize) -> bool {
        let done = self.compact_styles_now(limit);
        // The next try when the table has doubled again.
        self.compact_at = (self.styles.len() * 2).max(COMPACT_FIRST);
        done
    }

    /// Before interning a style: when the table has grown to twice what it
    /// was at the last try, drop the styles no cell uses. A true-colour
    /// program's table so stays within twice what its screen and history
    /// use, and each try is paid for by the styles added since the last.
    fn compact_if_grown(&mut self) {
        if self.styles.len() >= self.compact_at {
            self.compact_styles(0);
        }
    }

    fn compact_styles_now(&mut self, limit: usize) -> bool {
        if self.styles.len() <= limit {
            return false;
        }
        // Decide from a read of the cells first: renumbering writes them,
        // and a history line the published text still shares is copied
        // on write, so a declined compaction must not have touched one.
        let mut used = vec![u32::MAX; self.styles.len()];
        used[0] = 0;
        let mut kept = vec![self.styles.get(0)];
        let cells = self
            .history
            .iter()
            .map(|l| &**l)
            .chain(self.rows.iter())
            .flat_map(|l| l.cells.iter());
        for cell in cells {
            let old = cell.style as usize;
            if used[old] == u32::MAX {
                used[old] = kept.len() as u32;
                kept.push(self.styles.styles[old]);
            }
        }
        if kept.len() * 2 > self.styles.len() {
            return false;
        }
        // The copies are made here; the next publish lets go of the old
        // lines.
        for line in self
            .history
            .iter_mut()
            .map(Arc::make_mut)
            .chain(self.rows.iter_mut())
        {
            for cell in &mut line.cells {
                cell.style = used[cell.style as usize];
            }
        }
        let mut table = StyleTable {
            styles: Vec::new(),
            index: HashMap::new(),
        };
        for style in kept {
            let id = table.styles.len() as u32;
            table.index.insert(style_key(&style), id);
            table.styles.push(style);
        }
        self.styles = table;
        self.history_generation += 1;
        // No text changed: what was written, moved and selected stands.
        self.changes.restyled = true;
        self.touched();
        true
    }

    /// Bytes the lines' cells and clusters take on the heap (for the
    /// memory target).
    pub fn heap_bytes(&self) -> usize {
        let line = |l: &Line| {
            l.cells.capacity() * std::mem::size_of::<Cell>()
                + l.clusters.capacity() * std::mem::size_of::<Box<str>>()
                + l.clusters.iter().map(|c| c.len()).sum::<usize>()
        };
        // Each history line is in its own `Arc`: the line and two counts.
        let shared = std::mem::size_of::<Line>() + 2 * std::mem::size_of::<usize>();
        self.history.iter().map(|l| line(l) + shared).sum::<usize>()
            + self.history.capacity() * std::mem::size_of::<Arc<Line>>()
            + self.rows.iter().map(line).sum::<usize>()
            + self.rows.capacity() * std::mem::size_of::<Line>()
    }
}

/// Whether [`write_line`] draws any cell of `text` from `column`: it
/// stops at the first character that does not fit.
fn draws(text: &str, column: u16, columns: u16) -> bool {
    text.graphemes(true)
        .map(|g| grapheme_width(g) as u16)
        .find(|w| *w > 0)
        // The room left, not `column + w`: at 65,535 columns that sum
        // overflows.
        .is_some_and(|w| w <= columns.saturating_sub(column))
}

/// Write `text` into a line being built (no change tracking), from
/// `column`. Returns the column after it.
fn write_line(line: &mut Line, columns: u16, mut column: u16, text: &str, style: u32) -> u16 {
    for grapheme in text.graphemes(true) {
        let width = grapheme_width(grapheme) as u16;
        if width == 0 {
            continue;
        }
        if width > columns.saturating_sub(column) {
            break;
        }
        let mut chars = grapheme.chars();
        let code = match (chars.next(), chars.next()) {
            (Some(' '), None) if width == 1 => 0,
            (Some(c), None) => c as u32,
            _ => line.cluster(grapheme),
        };
        let at = column as usize;
        if width == 2 {
            line.cells[at] = Cell {
                code: code | TAG_WIDE,
                style,
            };
            line.cells[at + 1] = Cell {
                code: TAG_TRAIL,
                style,
            };
        } else {
            line.cells[at] = Cell { code, style };
        }
        column += width;
    }
    column
}

/// How many cells a grapheme takes: 0 (skipped), 1 or 2, by
/// `unicode-width`, as emulators count.
/// How many cells a cluster takes, given by the program
/// ([`Screen::put_cluster`], `GridFrame::put_cluster`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum CellWidth {
    /// One cell.
    One,
    /// Two cells: a wide character.
    Two,
}

impl CellWidth {
    /// The cells it takes.
    pub fn cells(self) -> usize {
        match self {
            CellWidth::One => 1,
            CellWidth::Two => 2,
        }
    }
}

pub fn grapheme_width(grapheme: &str) -> usize {
    if grapheme.chars().any(|c| c.is_control()) {
        return 0;
    }
    grapheme.width().min(2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Ansi;

    fn text(screen: &Screen) -> Vec<String> {
        (0..screen.size().1)
            .map(|r| screen.row(r).unwrap().text())
            .collect()
    }

    /// The columns `changes` counts as written on line `line`.
    fn written(changes: &Changes, line: u64) -> Vec<(u16, u16)> {
        changes
            .written
            .as_ref()
            .unwrap()
            .iter()
            .filter(|w| w.0 == line)
            .map(|w| (w.1, w.2))
            .collect()
    }

    #[test]
    fn a_write_of_nothing_keeps_a_wide_character() {
        let style = CellStyle::new();
        for nothing in ["", "\u{301}", "\u{200b}"] {
            let mut s = Screen::new(6, 1, 10);
            s.put(0, 0, "漢", &style);
            s.take_changes();
            assert_eq!(s.put(0, 1, nothing, &style), 1, "{nothing:?}");
            assert_eq!(s.row(0).unwrap().text(), "漢", "{nothing:?}");
            assert!(!s.changes().any, "{nothing:?} changed nothing");
        }
    }

    #[test]
    fn splitting_a_wide_character_counts_both_halves_as_written() {
        let style = CellStyle::new();
        // Over its trailing half.
        let mut s = Screen::new(6, 1, 10);
        s.put(0, 0, "漢", &style);
        s.take_changes();
        s.put(0, 1, "x", &style);
        assert_eq!(s.row(0).unwrap().text(), " x");
        assert_eq!(written(&s.take_changes(), 0), vec![(0, 2)]);
        // Over its leading half.
        s.put(0, 2, "漢", &style);
        s.take_changes();
        s.put(0, 2, "y", &style);
        assert_eq!(written(&s.take_changes(), 0), vec![(2, 4)]);
        // Cut by a clear at either end.
        s.put(0, 0, "漢漢", &style);
        s.take_changes();
        s.clear(0, 1, 3);
        assert_eq!(s.row(0).unwrap().text(), "");
        assert_eq!(written(&s.take_changes(), 0), vec![(0, 4)]);
    }

    /// A writer's bookkeeping is bounded by the screen, not by how much
    /// was written: styles no cell uses are dropped, scroll hints capped.
    #[test]
    fn styles_and_scroll_hints_stay_bounded() {
        let mut s = Screen::new(1, 1, 0);
        for i in 0..65_536u32 {
            let style = CellStyle::new().foreground(crate::protocol::Rgba::rgb(
                (i >> 16) as u8,
                (i >> 8) as u8,
                i as u8,
            ));
            s.put(0, 0, "x", &style);
            s.scroll(0, 1, 1);
        }
        assert!(
            s.styles.len() <= 2 * COMPACT_FIRST,
            "{} styles",
            s.styles.len()
        );
        let changes = s.take_changes();
        assert!(changes.restyled);
        assert!(changes.scrolls.len() <= MAX_SCROLL_HINTS);
        // Region scrolls that alternate are capped too.
        let mut s = Screen::new(4, 4, 0);
        for i in 0..1_000 {
            s.scroll(i % 3, 4, 1);
        }
        assert_eq!(s.take_changes().scrolls.len(), MAX_SCROLL_HINTS);
    }

    #[test]
    fn a_cell_is_eight_bytes() {
        assert_eq!(std::mem::size_of::<Cell>(), 8);
    }

    #[test]
    fn put_writes_wide_and_combining_characters() {
        let mut s = Screen::new(6, 1, 10);
        let style = CellStyle::new();
        assert_eq!(s.put(0, 0, "a世e\u{301}", &style), 4);
        let line = s.row(0).unwrap();
        assert_eq!(line.content(line.cell(0)), Content::Char('a'));
        assert_eq!(
            line.content(line.cell(1)),
            Content::Wide(WideText::Char('世'))
        );
        assert_eq!(line.content(line.cell(2)), Content::Trail);
        assert_eq!(line.content(line.cell(3)), Content::Cluster("e\u{301}"));
        assert_eq!(line.text(), "a世e\u{301}");
    }

    #[test]
    fn put_cluster_takes_the_width_it_is_given() {
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        let style = CellStyle::new();
        // `put` decides: one wide cluster.
        let mut s = Screen::new(8, 1, 10);
        assert_eq!(s.put(0, 0, family, &style), 2);
        // A program that counts the family as one cell, then a heart
        // (U+2764, narrow by `put`'s table) with VS16 as two.
        let mut s = Screen::new(8, 1, 10);
        assert_eq!(s.put_cluster(0, 0, family, CellWidth::One, &style), 1);
        assert_eq!(s.put(0, 1, "a", &style), 2);
        assert_eq!(
            s.put_cluster(0, 2, "\u{2764}\u{FE0F}", CellWidth::Two, &style),
            4
        );
        assert_eq!(s.put(0, 4, "b", &style), 5);
        let line = s.row(0).unwrap();
        assert_eq!(line.content(line.cell(0)), Content::Cluster(family));
        assert_eq!(line.content(line.cell(1)), Content::Char('a'));
        assert!(line.cell(2).is_wide());
        assert_eq!(line.content(line.cell(3)), Content::Trail);
        assert_eq!(line.content(line.cell(4)), Content::Char('b'));
        assert_eq!(line.text(), format!("{family}a\u{2764}\u{FE0F}b"));
        // A single character too, and the right edge blanks a wide one.
        assert_eq!(s.put_cluster(0, 5, "x", CellWidth::Two, &style), 7);
        assert!(s.row(0).unwrap().cell(5).is_wide());
        assert_eq!(s.put_cluster(0, 7, "y", CellWidth::Two, &style), 8);
        assert!(s.row(0).unwrap().cell(7).is_blank());
        // Nothing, or a control, writes nothing.
        assert_eq!(s.put_cluster(0, 0, "", CellWidth::One, &style), 0);
        assert_eq!(s.put_cluster(0, 0, "\u{7}", CellWidth::One, &style), 0);
        assert_eq!(
            s.row(0).unwrap().content(s.row(0).unwrap().cell(0)),
            Content::Cluster(family)
        );
    }

    #[test]
    fn a_wide_character_at_the_right_edge_leaves_a_blank() {
        let mut s = Screen::new(3, 1, 10);
        s.put(0, 0, "ab世", &CellStyle::new());
        assert_eq!(text(&s), ["ab"]);
        assert!(s.row(0).unwrap().cell(2).is_blank());
        // And a combining mark at the edge stays with its letter.
        s.put(0, 2, "e\u{301}x", &CellStyle::new());
        assert_eq!(text(&s), ["abe\u{301}"]);
    }

    #[test]
    fn writing_over_half_a_wide_character_blanks_the_other_half() {
        let mut s = Screen::new(4, 1, 10);
        s.put(0, 0, "世x", &CellStyle::new());
        s.put(0, 1, "m", &CellStyle::new());
        assert_eq!(text(&s), [" mx"]);
        let mut s = Screen::new(4, 1, 10);
        s.put(0, 0, "世x", &CellStyle::new());
        s.put(0, 0, "n", &CellStyle::new());
        assert_eq!(text(&s), ["n x"]);
        assert!(!s.row(0).unwrap().cell(1).is_trail());
    }

    #[test]
    fn scrolling_the_whole_screen_moves_lines_to_the_history() {
        let mut s = Screen::new(4, 3, 10);
        for (r, t) in ["a", "b", "c"].iter().enumerate() {
            s.put(r as u16, 0, t, &CellStyle::new());
        }
        s.scroll(0, 3, 1);
        assert_eq!(text(&s), ["b", "c", ""]);
        assert_eq!((s.first_line(), s.screen_line()), (0, 1));
        assert_eq!(s.line(0).unwrap().text(), "a");
        // A history line keeps no trailing default blanks.
        assert_eq!(s.line(0).unwrap().cells().len(), 1);
        // A region that does not start at the top drops its lines.
        s.scroll(1, 3, 1);
        assert_eq!(s.screen_line(), 1);
        assert_eq!(text(&s), ["b", "", ""]);
    }

    #[test]
    fn the_history_keeps_its_cap_and_numbers_stay() {
        let mut s = Screen::new(2, 1, 3);
        for i in 0..10 {
            s.put(0, 0, &i.to_string(), &CellStyle::new());
            s.scroll(0, 1, 1);
        }
        assert_eq!(s.history_len(), 3);
        assert_eq!(s.first_line(), 7);
        assert_eq!(s.line(7).unwrap().text(), "7");
        assert_eq!(s.line(9).unwrap().text(), "9");
        assert!(s.line(6).is_none());
    }

    #[test]
    fn resize_loses_rows_from_the_top() {
        let mut s = Screen::new(4, 3, 10);
        for (r, t) in ["b", "A", "B"].iter().enumerate() {
            s.put(r as u16, 0, t, &CellStyle::new());
        }
        s.set_cursor(Some(CellCursor::new(2, 1)));
        s.resize(5, 2);
        assert_eq!(text(&s), ["A", "B"]);
        assert_eq!(s.line(0).unwrap().text(), "b");
        assert_eq!(s.cursor().map(|c| (c.row, c.column)), Some((1, 1)));
    }

    /// A grid fitted to its frame shrinks its first screen: blank rows
    /// below the cursor go, and nothing goes to the history (found by the
    /// grid tests: each session started two lines into its history).
    #[test]
    fn resize_drops_blank_rows_below_the_cursor_first() {
        let mut s = Screen::new(4, 6, 10);
        s.put(0, 0, "$", &CellStyle::new());
        s.set_cursor(Some(CellCursor::new(1, 0)));
        s.resize(4, 3);
        assert_eq!(s.history_len(), 0);
        assert_eq!(text(&s), ["$", "", ""]);
        assert_eq!(s.cursor().map(|c| c.row), Some(1));
        // A blank row with a background is not blank: it stops them.
        let mut s = Screen::new(4, 6, 10);
        s.put(0, 0, "$", &CellStyle::new());
        s.set_cursor(Some(CellCursor::new(1, 0)));
        s.clear_styled(4, 0, 4, 1);
        s.resize(4, 3);
        assert_eq!(s.history_len(), 2, "row 5 went, then two from the top");
        assert_eq!(s.line(0).unwrap().text(), "$");
        // Then rows from the top, as before.
        let mut s = Screen::new(4, 6, 10);
        s.put(0, 0, "$", &CellStyle::new());
        s.set_cursor(Some(CellCursor::new(4, 0)));
        s.resize(4, 3);
        assert_eq!(s.history_len(), 2);
        assert_eq!(s.cursor().map(|c| c.row), Some(2));
    }

    #[test]
    fn styles_are_interned_and_the_history_keeps_them() {
        let mut s = Screen::new(4, 1, 10);
        let green = CellStyle::new().foreground(Ansi::Green);
        s.put(0, 0, "ok", &green);
        s.scroll(0, 1, 1);
        s.put(0, 0, "ok", &green);
        let id = s.row(0).unwrap().cell(0).style;
        assert_eq!(s.line(0).unwrap().cell(0).style, id);
        assert_eq!(s.styles.get(id), green);
        assert_eq!(s.styles.len(), 2);
    }

    #[test]
    fn compacting_styles_renumbers_cells() {
        let mut s = Screen::new(4, 1, 0);
        for i in 0..100u8 {
            s.put(
                0,
                0,
                "x",
                &CellStyle::new().foreground(CellColor::Indexed(i)),
            );
        }
        assert!(s.compact_styles(50));
        assert_eq!(s.styles.len(), 2);
        let cell = s.row(0).unwrap().cell(0);
        assert_eq!(s.styles.get(cell.style).foreground, CellColor::Indexed(99));
    }

    #[test]
    fn replace_history_keeps_the_screens_line_numbers() {
        let mut s = Screen::new(4, 1, 10);
        s.put(0, 0, "a", &CellStyle::new());
        s.scroll(0, 1, 1);
        s.scroll(0, 1, 1);
        assert_eq!(s.screen_line(), 2);
        s.replace_history(vec![
            CellLine::new(vec![("x".into(), CellStyle::new())], true),
            CellLine::new(vec![("y".into(), CellStyle::new())], false),
            CellLine::new(vec![("z".into(), CellStyle::new())], false),
        ]);
        // Three lines do not fit below line 2: all are kept, and the
        // screen's row 0 moves up to line 3.
        assert_eq!((s.first_line(), s.screen_line()), (0, 3));
        assert_eq!(s.line(0).unwrap().text(), "x");
        assert!(s.line(0).unwrap().wrapped);
        assert_eq!(s.line(1).unwrap().text(), "y");
        assert!(!s.line(1).unwrap().wrapped);
        assert_eq!(s.line(2).unwrap().text(), "z");
        // Two fit below line 3: the screen keeps its number.
        s.replace_history(vec![
            CellLine::new(vec![("p".into(), CellStyle::new())], false),
            CellLine::new(vec![("q".into(), CellStyle::new())], false),
        ]);
        assert_eq!((s.first_line(), s.screen_line()), (1, 3));
        assert_eq!(s.line(1).unwrap().text(), "p");
        assert_eq!(s.line(2).unwrap().text(), "q");
    }

    #[test]
    fn replace_history_keeps_lines_up_to_the_capacity() {
        let line = |t: &str| CellLine::new(vec![(t.into(), CellStyle::new())], false);
        // A fresh grid: nothing above the screen yet.
        let mut s = Screen::new(8, 1, 3);
        s.replace_history(vec![line("restored")]);
        assert_eq!(s.history_len(), 1);
        assert_eq!(s.line(s.first_line()).unwrap().text(), "restored");
        // More than the capacity: the newest three.
        s.replace_history(vec![line("a"), line("b"), line("c"), line("d")]);
        assert_eq!(s.history_len(), 3);
        assert_eq!(s.line(s.first_line()).unwrap().text(), "b");
        assert_eq!(s.line(s.screen_line() - 1).unwrap().text(), "d");
    }

    /// Runs past the grid's width are cut, so their styles must not stay
    /// in the table (Astra r2 #8); styles the kept text uses compact as
    /// the lines come, not only before them.
    #[test]
    fn replace_history_keeps_no_styles_for_what_it_cuts() {
        let style = |n: u32| {
            CellStyle::new().foreground(CellColor::Rgba(crate::protocol::Rgba::rgb(
                (n % 256) as u8,
                (n / 256 % 256) as u8,
                (n / 65536) as u8,
            )))
        };
        let mut n = 0;
        let mut next = || {
            n += 1;
            style(n)
        };
        let mut s = Screen::new(8, 1, 10_000);
        // 768 lines of 96 runs: the first fills the 8 columns.
        let lines: Vec<CellLine> = (0..768)
            .map(|_| {
                let mut runs = vec![("abcdefgh".to_string(), CellStyle::new())];
                runs.extend((0..95).map(|_| ("x".to_string(), next())));
                CellLine::new(runs, false)
            })
            .collect();
        s.replace_history(lines);
        assert_eq!(s.history_len(), 768);
        assert!(s.styles.len() <= 2, "{} styles", s.styles.len());
        // A history of 1,000 lines in their own styles, replaced by
        // another: the first's styles are unused once it is gone, and
        // the table does not keep both.
        let mut s = Screen::new(8, 1, 10_000);
        let mut history = |s: &mut Screen| {
            let lines: Vec<CellLine> = (0..1000)
                .map(|_| CellLine::new(vec![("a".to_string(), next())], false))
                .collect();
            s.replace_history(lines);
        };
        history(&mut s);
        assert!(s.styles.len() > 1000);
        history(&mut s);
        assert!(s.styles.len() < 1500, "{} styles", s.styles.len());
    }

    /// At the widest grid there is (65,535 columns), a wide run with one
    /// cell left draws nothing and nothing overflows (Astra r4 #4): in
    /// `replace_history`, in a write to the screen, and in the published
    /// text and a selection at the last columns.
    #[test]
    fn the_widest_grid_takes_a_wide_character_in_its_last_cell() {
        let columns = u16::MAX;
        let mut s = Screen::new(columns, 1, 10);
        let line = CellLine::new(
            vec![
                ("a".repeat(columns as usize - 1), CellStyle::new()),
                ("界".to_string(), CellStyle::new().bold()),
            ],
            false,
        );
        s.replace_history(vec![line]);
        let kept = s.line(s.first_line()).unwrap().text();
        assert_eq!(kept.chars().count(), columns as usize - 1);
        assert!(s.styles.len() <= 1, "{} styles", s.styles.len());
        // The screen: the same, then a wide character in the last two.
        s.put(0, 0, &"a".repeat(columns as usize - 1), &CellStyle::new());
        s.put(0, columns - 1, "界", &CellStyle::new());
        s.put(0, columns - 3, "界", &CellStyle::new());
        let text = super::super::text::TextCache::default().publish(&s);
        let row = text.text_line(text.screen_line()).unwrap();
        assert_eq!(row.cluster_end(columns - 2), columns - 1);
        assert_eq!(row.cluster_start(columns - 2), columns - 3);
        assert_eq!(row.cluster_end(columns - 1), columns);
        let word = super::super::selection::Selection::new(
            (text.screen_line(), columns - 2),
            (text.screen_line(), columns - 1),
            super::super::selection::SelectMode::Word,
        );
        let _ = word.copy_text(&text, super::super::selection::WORD_SEPARATORS, columns);
        let _ = text.visible_text();
    }

    /// A run that draws no cell takes no style, though the line is not
    /// full: wide characters on a one-column grid never fit (Astra r3 #7).
    #[test]
    fn replace_history_keeps_no_styles_for_runs_that_draw_nothing() {
        let mut n = 0u32;
        let mut s = Screen::new(1, 1, 10);
        let runs: Vec<(String, CellStyle)> = (0..2000)
            .map(|_| {
                n += 1;
                let rgb = crate::protocol::Rgba::rgb((n % 256) as u8, (n / 256) as u8, 3);
                (
                    "界".to_string(),
                    CellStyle::new().foreground(CellColor::Rgba(rgb)),
                )
            })
            .chain([("".to_string(), CellStyle::new().bold())])
            .collect();
        s.replace_history(vec![CellLine::new(runs, false)]);
        assert_eq!(s.history_len(), 1);
        assert_eq!(s.line(s.first_line()).unwrap().text(), "");
        assert!(s.styles.len() <= 1, "{} styles", s.styles.len());
    }
}
