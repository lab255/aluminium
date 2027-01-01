//! A grid's selection (`WAVE6.md` §6.3, §6.4): kept by line number, so it
//! stays on its text as output scrolls, and read from the published text,
//! so selecting never waits for a writer.

use super::text::{CellText, TextLine};
use crate::protocol::{CellSpan, TextPoint};

/// What a drag selects.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum SelectMode {
    /// Character by character, as text flows (a plain drag).
    #[default]
    Character,
    /// Whole words (a double click).
    Word,
    /// Whole lines (a triple click).
    Line,
    /// A rectangle of columns (Alt-drag).
    Block,
}

/// The characters, besides white space, that end a word for a double
/// click: the default of `.word_separators(..)`.
pub const WORD_SEPARATORS: &str = " \t()[]{}<>'\"`,;:|│";

/// A cell of the session: a line and a column.
pub type CellPoint = (u64, u16);

/// A selection from where the drag started to where it is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Selection {
    pub anchor: CellPoint,
    pub head: CellPoint,
    pub mode: SelectMode,
}

impl Selection {
    pub fn new(anchor: CellPoint, head: CellPoint, mode: SelectMode) -> Self {
        Selection { anchor, head, mode }
    }

    /// The selection after `changes` moved text to other line numbers: it
    /// moves with its text, or is gone when a move took part of it, cut
    /// into it, or reached it untracked.
    pub fn moved(&self, changes: &super::screen::Changes) -> Option<Selection> {
        let Some(moves) = changes.moves.as_ref() else {
            // Too many moves to follow: kept only where none reached.
            let (a, b) = (
                self.anchor.0.min(self.head.0),
                self.anchor.0.max(self.head.0),
            );
            return (!changes.jumbled_lines(a, b)).then_some(*self);
        };
        let mut out = *self;
        for m in moves {
            let (a, b) = (out.anchor.0.min(out.head.0), out.anchor.0.max(out.head.0));
            if b < m.first || a >= m.end {
                continue;
            }
            if a < m.first || b >= m.end {
                return None;
            }
            out.anchor.0 = m.apply(out.anchor.0)?;
            out.head.0 = m.apply(out.head.0)?;
        }
        Some(out)
    }

    /// The cells selected, as a character (or block) selection, read from
    /// `text`: what a word or line selection covers there, kept when
    /// later text at its line numbers differs.
    pub fn resolved(&self, text: &CellText, separators: &str, columns: u16) -> Selection {
        if self.mode == SelectMode::Block {
            return *self;
        }
        let (a, b) = self.bounds(text, separators, columns);
        let head = if b.1 > 0 {
            (b.0, b.1 - 1)
        } else if b.0 > a.0 {
            (b.0 - 1, columns.saturating_sub(1))
        } else {
            a
        };
        Selection::new(a, head, SelectMode::Character)
    }

    /// Everything from `first` to `end` (a Select All).
    pub fn all(first: u64, end: u64, columns: u16) -> Self {
        Selection::new(
            (first, 0),
            (end.saturating_sub(1), columns.saturating_sub(1)),
            SelectMode::Line,
        )
    }

    /// The selected cells, as `(start, end)`: from `start` on its line to
    /// just before `end` on its own, by flow; for a block, the same
    /// columns on every line.
    pub fn bounds(
        &self,
        text: &CellText,
        separators: &str,
        columns: u16,
    ) -> (CellPoint, CellPoint) {
        let (mut a, mut b) = if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        };
        match self.mode {
            SelectMode::Character => {
                // Whole clusters: either half of a wide character takes
                // both cells.
                if let Some(line) = text.text_line(a.0) {
                    a.1 = line.cluster_start(a.1);
                }
                b.1 = match text.text_line(b.0) {
                    Some(line) => line.cluster_end(b.1),
                    None => b.1.saturating_add(1),
                };
            }
            SelectMode::Word => {
                a = word_start(text, a, separators);
                b = word_end(text, b, separators);
            }
            SelectMode::Line => {
                // The whole line, as wrapping drew it on several rows.
                while a.0 > text.first_line() && text.text_line(a.0 - 1).is_some_and(|l| l.wrapped)
                {
                    a.0 -= 1;
                }
                while text.text_line(b.0).is_some_and(|l| l.wrapped)
                    && text.text_line(b.0 + 1).is_some()
                {
                    b.0 += 1;
                }
                a.1 = 0;
                b.1 = columns;
            }
            SelectMode::Block => {
                let (l, r) = (
                    self.anchor.1.min(self.head.1),
                    self.anchor.1.max(self.head.1),
                );
                a.1 = l;
                b.1 = r.saturating_add(1);
            }
        }
        // Lines that left the history: from the first one left.
        if a.0 < text.first_line() {
            a = (text.first_line(), 0);
        }
        (a, (b.0, b.1.min(columns)))
    }

    /// The columns selected on `line`, if any: `first..end`.
    pub fn columns_on(
        &self,
        line: u64,
        text: &CellText,
        separators: &str,
        columns: u16,
    ) -> Option<(u16, u16)> {
        let (a, b) = self.bounds(text, separators, columns);
        if line < a.0 || line > b.0 {
            return None;
        }
        let range = if self.mode == SelectMode::Block {
            (a.1, b.1)
        } else {
            let first = if line == a.0 { a.1 } else { 0 };
            let end = if line == b.0 { b.1 } else { columns };
            (first, end)
        };
        (range.0 < range.1).then_some(range)
    }

    /// The spans of the viewport's rows `rows` from `top_line`.
    pub fn spans(
        &self,
        text: &CellText,
        separators: &str,
        top_line: u64,
        rows: u16,
        columns: u16,
    ) -> Vec<CellSpan> {
        (0..rows)
            .filter_map(|r| {
                let (first, end) =
                    self.columns_on(top_line + r as u64, text, separators, columns)?;
                Some(CellSpan::new(r, first, end - first))
            })
            .collect()
    }

    /// Whether writing `first..end` of `line` touches this selection, a
    /// [`resolved`](Self::resolved) one: its own cells, read without any
    /// text (what its lines hold now, or held before a move, would widen
    /// it).
    pub fn touches(&self, line: u64, first: u16, end: u16, columns: u16) -> bool {
        self.cells_on(line, columns)
            .is_some_and(|(a, b)| first < b && a < end)
    }

    /// The cells of a [`resolved`](Self::resolved) selection on `line`, if
    /// any: `first..end`, from its ends alone.
    fn cells_on(&self, line: u64, columns: u16) -> Option<(u16, u16)> {
        let (a, b) = if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        };
        if line < a.0 || line > b.0 {
            return None;
        }
        let (first, end) = match self.mode {
            SelectMode::Block => (
                self.anchor.1.min(self.head.1),
                self.anchor.1.max(self.head.1).saturating_add(1),
            ),
            _ => (
                if line == a.0 { a.1 } else { 0 },
                if line == b.0 {
                    b.1.saturating_add(1)
                } else {
                    columns
                },
            ),
        };
        let end = end.min(columns);
        (first < end).then_some((first, end))
    }

    /// The selected text as copying gives it: trailing blanks removed from
    /// each line, a wrapped line joined to the next (not for a block).
    pub fn copy_text(&self, text: &CellText, separators: &str, columns: u16) -> String {
        let (a, b) = self.bounds(text, separators, columns);
        let mut out = String::new();
        for line in a.0..=b.0 {
            let Some((first, end)) = self.columns_on(line, text, separators, columns) else {
                if line < b.0 {
                    out.push('\n');
                }
                continue;
            };
            let Some(tl) = text.text_line(line) else {
                continue;
            };
            let piece = tl.slice(first, end);
            let wrapped_on = tl.wrapped && self.mode != SelectMode::Block && line < b.0;
            if wrapped_on {
                out.push_str(piece);
            } else {
                out.push_str(piece.trim_end_matches(' '));
                if line < b.0 {
                    out.push('\n');
                }
            }
        }
        // Blank lines at the end (a Select All of a short session) are
        // not copied.
        while out.ends_with('\n') {
            out.pop();
        }
        out
    }

    /// As points of the published text (for assistive technology).
    pub fn points(
        &self,
        text: &CellText,
        separators: &str,
        columns: u16,
    ) -> (TextPoint, TextPoint) {
        let (a, b) = self.bounds(text, separators, columns);
        let point = |(line, column): CellPoint| {
            let index = text
                .text_line(line)
                .map_or(0, |l| l.index_of(column).min(l.chars()));
            TextPoint::new(line, index as u32)
        };
        (point(a), point(b))
    }

    /// From a client's points (`CellSelectRequested`).
    pub fn from_points(text: &CellText, start: TextPoint, end: TextPoint) -> Option<Self> {
        let cell = |p: TextPoint| -> CellPoint {
            let column = text
                .text_line(p.line)
                .map_or(p.character as u16, |l| l.column_of(p.character as usize));
            (p.line, column)
        };
        let (start, end) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        if start == end {
            return None;
        }
        let (a, b) = (cell(start), cell(end));
        // `end` is exclusive: the last cell is the one before it.
        let head = if b.1 > 0 {
            (b.0, b.1 - 1)
        } else if b.0 > a.0 {
            let prev = text
                .text_line(b.0 - 1)
                .map_or(0, |l| l.column_of(l.chars()));
            (b.0 - 1, prev.saturating_sub(1))
        } else {
            return None;
        };
        Some(Selection::new(a, head, SelectMode::Character))
    }
}

/// What ends a word: 0 blank, 1 a separator (a word of its own), 2 a
/// word character. Ours: backends that draw text take words as a grid does.
#[doc(hidden)]
pub fn class(c: char, separators: &str) -> u8 {
    if c.is_whitespace() {
        0
    } else if separators.contains(c) {
        1
    } else {
        2
    }
}

/// The columns of the word at `column` of `line`: `first..end`, and its
/// class. A separator is a word of its own; blanks are a run. A column in
/// the trailing half of a wide character is that character's.
fn word_bounds(line: Option<&TextLine>, column: u16, separators: &str) -> (u16, u16, Option<u8>) {
    let Some(line) = line else {
        return (column, column.saturating_add(1), None);
    };
    let chars: Vec<char> = line.text.chars().collect();
    let index = line.index_at(column);
    if index >= chars.len() {
        return (column, column.saturating_add(1), None);
    }
    let k = class(chars[index], separators);
    if k == 1 {
        let (first, end) = line.cluster_range(index, index + 1);
        return (line.column_of(first), line.column_of(end), Some(k));
    }
    let mut first = index;
    while first > 0 && class(chars[first - 1], separators) == k {
        first -= 1;
    }
    let mut end = index + 1;
    while end < chars.len() && class(chars[end], separators) == k {
        end += 1;
    }
    // A combining mark goes with its base, whatever its class.
    let (first, end) = line.cluster_range(first, end);
    (line.column_of(first), line.column_of(end), Some(k))
}

/// Where the word at `at` starts, back over a wrap: the previous line
/// continues on this one, so a word at its start may begin there.
fn word_start(text: &CellText, at: CellPoint, separators: &str) -> CellPoint {
    let (first, _, k) = word_bounds(text.text_line(at.0), at.1, separators);
    let mut start = (at.0, first);
    if k != Some(2) {
        return start;
    }
    while start.1 == 0 && start.0 > text.first_line() {
        let Some(prev) = text.text_line(start.0 - 1).filter(|l| l.wrapped) else {
            break;
        };
        let last = prev.chars();
        if last == 0 || prev.text.chars().last().map(|c| class(c, separators)) != Some(2) {
            break;
        }
        let first = word_bounds(Some(prev), prev.column_of(last - 1), separators).0;
        start = (start.0 - 1, first);
    }
    start
}

/// Where the word at `at` ends (exclusive), on over a wrap.
fn word_end(text: &CellText, at: CellPoint, separators: &str) -> CellPoint {
    let line = text.text_line(at.0);
    let (_, end, k) = word_bounds(line, at.1, separators);
    let mut stop = (at.0, end);
    if k != Some(2) {
        return stop;
    }
    let mut current = line;
    while let Some(l) = current.filter(|l| l.wrapped) {
        // The word must run to the line's end to go on.
        if stop.1 < l.column_of(l.chars()) {
            break;
        }
        let Some(next) = text.text_line(stop.0 + 1) else {
            break;
        };
        if next.text.chars().next().map(|c| class(c, separators)) != Some(2) {
            break;
        }
        stop = (stop.0 + 1, word_bounds(Some(next), 0, separators).1);
        current = Some(next);
    }
    stop
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cells::screen::Screen;
    use crate::cells::text::TextCache;
    use crate::protocol::CellStyle;

    fn text(lines: &[&str], wrapped: &[u16]) -> CellText {
        let mut s = Screen::new(12, lines.len() as u16, 10);
        for (r, l) in lines.iter().enumerate() {
            s.put(r as u16, 0, l, &CellStyle::new());
        }
        for r in wrapped {
            s.set_wrapped(*r, true);
        }
        TextCache::default().publish(&s)
    }

    #[test]
    fn every_selection_mode() {
        let t = text(&["one two  ", "three(four)", "x世y"], &[]);
        let sel = |a, h, m| Selection::new(a, h, m).copy_text(&t, WORD_SEPARATORS, 12);
        assert_eq!(sel((0, 2), (1, 2), SelectMode::Character), "e two\nthr");
        assert_eq!(sel((0, 5), (0, 5), SelectMode::Word), "two");
        assert_eq!(sel((1, 6), (1, 6), SelectMode::Word), "four");
        assert_eq!(sel((1, 5), (1, 5), SelectMode::Word), "(");
        assert_eq!(
            sel((0, 1), (1, 1), SelectMode::Line),
            "one two\nthree(four)"
        );
        assert_eq!(sel((0, 1), (2, 2), SelectMode::Block), "ne\nhr\n世");
        // Backwards is the same.
        assert_eq!(sel((1, 2), (0, 2), SelectMode::Character), "e two\nthr");
        // The spans of a block are the same columns on every row.
        let spans =
            Selection::new((0, 1), (2, 2), SelectMode::Block).spans(&t, WORD_SEPARATORS, 0, 4, 12);
        assert_eq!(
            spans,
            [
                CellSpan::new(0, 1, 2),
                CellSpan::new(1, 1, 2),
                CellSpan::new(2, 1, 2)
            ]
        );
    }

    #[test]
    fn copying_joins_wrapped_lines_and_drops_trailing_blanks() {
        let t = text(&["abcdefghijkl", "mn   ", "op"], &[0]);
        let s = Selection::all(0, 3, 12);
        assert_eq!(s.copy_text(&t, WORD_SEPARATORS, 12), "abcdefghijklmn\nop");
    }

    #[test]
    fn a_word_is_hit_by_either_half_of_a_wide_character() {
        let t = text(&["界 abc", "a界b c"], &[]);
        let w = |line, column| {
            Selection::new((line, column), (line, column), SelectMode::Word).copy_text(
                &t,
                WORD_SEPARATORS,
                12,
            )
        };
        assert_eq!(w(0, 0), "界");
        assert_eq!(w(0, 1), "界");
        assert_eq!(w(1, 2), "a界b");
        assert_eq!(w(1, 3), "a界b");
    }

    /// A line that is only a wide character, or ends in one after plain
    /// text, has every character in the column of its index, so its text
    /// keeps no column map: the right half still hits it (Astra r2 #5).
    #[test]
    fn the_right_half_of_a_wide_character_ending_a_line_hits_it() {
        let t = text(&["界", "ab 界"], &[]);
        let w = |line, column| {
            Selection::new((line, column), (line, column), SelectMode::Word).copy_text(
                &t,
                WORD_SEPARATORS,
                12,
            )
        };
        assert_eq!(w(0, 0), "界");
        assert_eq!(w(0, 1), "界");
        assert_eq!(w(1, 3), "界");
        assert_eq!(w(1, 4), "界");
        // Past it, nothing.
        assert_eq!(w(0, 2), "");
    }

    /// A wide character, with or without a combining mark after it, is
    /// one cluster two cells wide wherever it is on the line: either half
    /// selects it, a character selection that reaches either half takes
    /// it whole, and the span the backend draws covers both cells (Astra
    /// r3 #4).
    #[test]
    fn a_wide_cluster_is_selected_and_drawn_whole() {
        let t = text(&["界", "界\u{301}", "ab 界\u{301}", "界\u{301} x"], &[]);
        let word = |line, column| Selection::new((line, column), (line, column), SelectMode::Word);
        let chars = |line, a, b| Selection::new((line, a), (line, b), SelectMode::Character);
        // (line, column clicked, the cluster, its first column)
        for (line, at, cluster, first) in [
            (0, 0, "界", 0),
            (0, 1, "界", 0),
            (1, 0, "界\u{301}", 0),
            (1, 1, "界\u{301}", 0),
            (2, 3, "界\u{301}", 3),
            (2, 4, "界\u{301}", 3),
            (3, 1, "界\u{301}", 0),
        ] {
            let case = format!("line {line}, column {at}");
            let w = word(line, at);
            assert_eq!(
                w.copy_text(&t, WORD_SEPARATORS, 12),
                cluster,
                "word, {case}"
            );
            assert_eq!(
                w.columns_on(line, &t, WORD_SEPARATORS, 12),
                Some((first, first + 2)),
                "word, {case}"
            );
            // A character selection of either half alone.
            let c = chars(line, at, at);
            assert_eq!(
                c.copy_text(&t, WORD_SEPARATORS, 12),
                cluster,
                "chars, {case}"
            );
            assert_eq!(
                c.spans(&t, WORD_SEPARATORS, line, 1, 12),
                [CellSpan::new(0, first, 2)],
                "chars, {case}"
            );
        }
    }

    #[test]
    fn words_and_lines_follow_wrapped_rows() {
        let t = text(&["xx abcdefghi", "jkl mno", "end"], &[0]);
        let w = |line, column, mode| {
            Selection::new((line, column), (line, column), mode).copy_text(&t, WORD_SEPARATORS, 12)
        };
        // From either row of the wrapped word.
        assert_eq!(w(0, 4, SelectMode::Word), "abcdefghijkl");
        assert_eq!(w(1, 1, SelectMode::Word), "abcdefghijkl");
        // A word that does not reach the wrap stays on its row.
        assert_eq!(w(0, 0, SelectMode::Word), "xx");
        assert_eq!(w(1, 5, SelectMode::Word), "mno");
        // A line is the whole wrapped line.
        assert_eq!(w(1, 5, SelectMode::Line), "xx abcdefghijkl mno");
        assert_eq!(w(0, 0, SelectMode::Line), "xx abcdefghijkl mno");
        assert_eq!(w(2, 0, SelectMode::Line), "end");
    }

    #[test]
    fn custom_word_separators() {
        let t = text(&["a/b/c d"], &[]);
        let w = |seps| Selection::new((0, 2), (0, 2), SelectMode::Word).copy_text(&t, seps, 12);
        assert_eq!(w(WORD_SEPARATORS), "a/b/c");
        assert_eq!(w(" /"), "b");
    }

    #[test]
    fn points_and_back() {
        let t = text(&["x世y", "abc"], &[]);
        let s = Selection::new((0, 3), (1, 1), SelectMode::Character);
        let (a, b) = s.points(&t, WORD_SEPARATORS, 12);
        assert_eq!((a, b), (TextPoint::new(0, 2), TextPoint::new(1, 2)));
        let back = Selection::from_points(&t, a, b).unwrap();
        assert_eq!(back.copy_text(&t, WORD_SEPARATORS, 12), "y\nab");
    }
}
