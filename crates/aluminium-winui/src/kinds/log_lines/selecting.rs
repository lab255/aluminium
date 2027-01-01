//! What is selected in a log: with the pointer, by letters, words or lines, and with
//! the keyboard. Places are places in the text, so what is selected stays so while
//! lines come and go.

use std::ops::Range;

use aluminium_core::cells::selection::{class, WORD_SEPARATORS};
use aluminium_core::protocol::TextPoint;

use super::{cluster_at, Lines, Row};

/// What a press takes, and a drag after it: one click, two, or three.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Unit {
    Character,
    Word,
    Line,
}

/// Where the keyboard moves the end of a selection.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Step {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    PageUp,
    PageDown,
    RowStart,
    RowEnd,
    Start,
    End,
}

/// A place in the view.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Hit {
    /// Between two characters, the nearest.
    near: End,
    /// Before the character it is on.
    pub on: TextPoint,
}

/// An end of the selection.
#[derive(Clone, Copy, PartialEq, Debug)]
struct End {
    at: TextPoint,
    /// At the end of a row, not at the start of the next one of the same line.
    ends_row: bool,
}

/// What the lines keep for it, besides the selection.
#[derive(Default)]
pub(super) struct Selecting {
    /// The end that moves, also if nothing is selected.
    head: Option<End>,
    /// The column that Up and Down keep to.
    goal: Option<f32>,
    press: Option<Press>,
}

/// A button is down.
struct Press {
    /// What it took.
    first: (TextPoint, TextPoint),
    unit: Unit,
    /// The log showed its end then, and goes on with it after the press.
    follows: bool,
}

impl Selecting {
    /// The oldest lines are gone.
    pub fn cut(&mut self, first: TextPoint) {
        if let Some(head) = self.head.as_mut().filter(|head| head.at < first) {
            *head = End::new(first);
        }
        if let Some(press) = &mut self.press {
            press.first = (press.first.0.max(first), press.first.1.max(first));
        }
    }

    /// The user scrolled away: the end of the press does not bring the log's end.
    pub fn scrolled(&mut self) {
        if let Some(press) = &mut self.press {
            press.follows = false;
        }
    }
}

impl End {
    fn new(at: TextPoint) -> Self {
        Self {
            at,
            ends_row: false,
        }
    }
}

impl Lines {
    /// Select from `from`, where it began, to `to`, which the user moves.
    pub fn select(&mut self, from: TextPoint, to: TextPoint) {
        let (from, to) = (self.inside(from), self.inside(to));
        self.selection = (from != to).then_some((from, to));
        self.selecting.head = Some(End::new(to));
        self.selecting.goal = None;
    }

    pub fn select_all(&mut self) {
        self.select(TextPoint::new(0, 0), TextPoint::new(u64::MAX, 0));
    }

    /// Where it began, and the end that moves.
    pub fn selection(&self) -> Option<(TextPoint, TextPoint)> {
        self.selection
    }

    /// What is selected, as it goes to the clipboard: the lines as they came, however
    /// many rows each has, with the line ends of Windows.
    pub fn selected_text(&self) -> Option<String> {
        let (from, to) = ordered(self.selection?);
        let mut all = String::new();
        for line in from.line..=to.line {
            let text = self.line(line)?;
            let start = match line == from.line {
                true => byte_of(text, from.character),
                false => 0,
            };
            if line == to.line {
                all.push_str(&text[start..byte_of(text, to.character).max(start)]);
            } else {
                all.push_str(&text[start..]);
                all.push_str("\r\n");
            }
        }
        Some(all)
    }

    // --- the pointer ---------------------------------------------------------

    /// What is `down` rows below the top of the view, or above it, in `column`.
    pub fn hit(&self, down: f64, column: f32) -> Hit {
        let rows = self.rows();
        let down = self.top() + down;
        let start = TextPoint::new(self.first, 0);
        if rows == 0 || down < 0.0 {
            return Hit {
                near: End::new(start),
                on: start,
            };
        }
        if down >= rows as f64 {
            let end = self.inside(TextPoint::new(u64::MAX, 0));
            return Hit {
                near: End::new(end),
                on: end,
            };
        }
        self.hit_row(&self.row_at(down as u64), column)
    }

    fn hit_row(&self, row: &Row, column: f32) -> Hit {
        let text = self.line(row.line).unwrap_or_default();
        let (mut at, mut x) = self.known(row, |(_, x)| *x <= column);
        let (mut near, mut on) = (row.bytes.end, None);
        while at < row.bytes.end {
            let Some(cluster) = cluster_at(text, at) else {
                break;
            };
            let (width, _) = self.widths.of(cluster, x);
            if column < x + width {
                // Left of its middle, before it.
                let after = column >= x + width / 2.0;
                near = if after { at + cluster.len() } else { at };
                on = Some(at);
                break;
            }
            x += width;
            at += cluster.len();
        }
        let point = |byte| TextPoint::new(row.line, letters(&text[..byte]));
        // Beside the text of a row that the line goes on after, it is on its last
        // character.
        let last = || match row.bytes.end < text.len() {
            true => self.before_byte(row.line, row.bytes.end),
            false => row.bytes.end,
        };
        Hit {
            near: End {
                at: point(near),
                ends_row: near == row.bytes.end && near < text.len(),
            },
            on: point(on.unwrap_or_else(last)),
        }
    }

    /// A press. `extend`: what is selected goes on to there. The view stands until
    /// [`release`](Self::release), whatever comes.
    pub fn press(&mut self, hit: Hit, unit: Unit, extend: bool) {
        let first = match (extend, self.anchor()) {
            (true, Some(anchor)) => (anchor, anchor),
            _ => self.unit_at(hit, unit),
        };
        let follows = self.follows();
        if follows {
            self.top = self.place(self.top());
            self.following = false;
        }
        self.selecting.press = Some(Press {
            first,
            unit,
            follows,
        });
        self.drag(hit);
    }

    /// The pointer is there now, with the button down.
    pub fn drag(&mut self, hit: Hit) {
        let Some(press) = &self.selecting.press else {
            return;
        };
        let (first, unit) = (press.first, press.unit);
        let to = self.unit_at(hit, unit);
        match to.0 < first.0 {
            true => self.select(first.1, to.0),
            false => self.select(first.0, to.1.max(first.1)),
        }
        if unit == Unit::Character {
            self.selecting.head = Some(hit.near);
        }
    }

    pub fn release(&mut self) {
        if self.selecting.press.take().is_some_and(|p| p.follows) {
            self.following = true;
        }
    }

    fn unit_at(&self, hit: Hit, unit: Unit) -> (TextPoint, TextPoint) {
        let text = self.line(hit.on.line).unwrap_or_default();
        let point = |byte| TextPoint::new(hit.on.line, letters(&text[..byte]));
        match unit {
            Unit::Character => (hit.near.at, hit.near.at),
            Unit::Word => {
                let word = word_at(text, byte_of(text, hit.on.character));
                (point(word.start), point(word.end))
            }
            Unit::Line => (point(0), point(text.len())),
        }
    }

    // --- the keyboard --------------------------------------------------------

    /// Where the selection began, or would.
    fn anchor(&self) -> Option<TextPoint> {
        match self.selection {
            Some((from, _)) => Some(from),
            None => self.selecting.head.map(|head| self.inside(head.at)),
        }
    }

    /// The end that moves, or from where it would.
    fn head(&self) -> End {
        (self.selecting.head).unwrap_or_else(|| {
            End::new(match self.follows() {
                true => self.inside(TextPoint::new(u64::MAX, 0)),
                false => self.hit(0.0, 0.0).on,
            })
        })
    }

    /// Its place.
    pub(super) fn head_point(&self) -> TextPoint {
        self.inside(self.head().at)
    }

    /// Move the end of the selection, and bring it into view. Without one it begins
    /// where the last press was, else with what the user sees: the end of a log that
    /// follows, the top of the view in others.
    pub fn extend(&mut self, step: Step) {
        let head = self.head();
        let anchor = self.anchor().unwrap_or(head.at);
        let goal = (self.selecting.goal).unwrap_or_else(|| self.column_of(head));
        let to = self.stepped(head, goal, step);
        self.select(anchor, to.at);
        self.selecting.head = Some(to);
        let by_rows = matches!(step, Step::Up | Step::Down | Step::PageUp | Step::PageDown);
        self.selecting.goal = by_rows.then_some(goal);
        self.bring(self.row_of_end(to));
    }

    /// The column of the end that moves.
    pub fn head_column(&self) -> Option<f32> {
        Some(self.column_of(self.selecting.head?))
    }

    fn stepped(&self, head: End, goal: f32, step: Step) -> End {
        let TextPoint {
            line, character, ..
        } = head.at;
        let text = self.line(line).unwrap_or_default();
        let at = byte_of(text, character);
        let point = |line: u64, byte: usize| End::new(self.point(line, byte));
        let end_of = |line: u64| point(line, self.line(line).unwrap_or_default().len());
        let (first, last) = (self.first, self.numbers().end.saturating_sub(1));
        let page = (self.page() - 1.0).floor().max(1.0) as i64;
        match step {
            Step::Left | Step::WordLeft if at == 0 => match line > first {
                true => end_of(line - 1),
                false => head,
            },
            Step::Right | Step::WordRight if at >= text.len() => match line < last {
                true => point(line + 1, 0),
                false => head,
            },
            Step::Left => point(line, self.before_byte(line, at)),
            Step::Right => {
                let next = cluster_at(text, at).map_or(at, |c| at + c.len());
                point(line, next)
            }
            Step::WordLeft => point(line, word_before(text, at)),
            Step::WordRight => point(line, word_after(text, at)),
            Step::Up => self.in_row(head, goal, -1),
            Step::Down => self.in_row(head, goal, 1),
            Step::PageUp => self.in_row(head, goal, -page),
            Step::PageDown => self.in_row(head, goal, page),
            Step::RowStart => point(line, self.row_at(self.row_of_end(head)).bytes.start),
            Step::RowEnd => {
                let end = self.row_at(self.row_of_end(head)).bytes.end;
                End {
                    ends_row: end < text.len(),
                    ..point(line, end)
                }
            }
            Step::Start => End::new(TextPoint::new(first, 0)),
            Step::End => end_of(last),
        }
    }

    /// The same column some rows from there; past the first or the last row, its end.
    fn in_row(&self, head: End, goal: f32, by: i64) -> End {
        let row = self.row_of_end(head).saturating_add_signed(by);
        if by < 0 && self.row_of_end(head) < by.unsigned_abs() {
            return End::new(TextPoint::new(self.first, 0));
        }
        if row >= self.rows() {
            return End::new(self.inside(TextPoint::new(u64::MAX, 0)));
        }
        self.hit_row(&self.row_at(row), goal).near
    }

    /// Scroll no further than to have row `row` in view.
    fn bring(&mut self, row: u64) {
        let (row, top) = (row as f64, self.top());
        if row < top {
            self.scroll_to(row);
        } else if row + 1.0 > top + self.page {
            self.scroll_to(row + 1.0 - self.page.max(1.0));
        }
    }

    // --- rows ----------------------------------------------------------------

    /// Row `row` of all there are.
    fn row_at(&self, row: u64) -> Row {
        let at = (self.lines).partition_point(|line| line.end - self.gone <= row);
        let Some(line) = self.lines.get(at) else {
            return Row {
                line: self.first,
                bytes: 0..0,
            };
        };
        let inside = (row + self.gone - self.before(at)) as usize;
        Row {
            line: self.first + at as u64,
            bytes: line.laid.row(inside, &line.text),
        }
    }

    /// Where what is one character to the eye begins that ends at byte `at`.
    fn before_byte(&self, line: u64, at: usize) -> usize {
        let Some(line) = self.lines.get(self.index(line)) else {
            return 0;
        };
        let row = line.laid.row_of(at.saturating_sub(1));
        let (mut next, _) = line.laid.known(row, |(mark, _)| *mark < at);
        let mut last = next;
        while let Some(cluster) = cluster_at(&line.text, next).filter(|_| next < at) {
            last = next;
            next += cluster.len();
        }
        last
    }

    /// Byte `byte` of line `line` as a place.
    pub(super) fn point(&self, line: u64, byte: usize) -> TextPoint {
        let text = self.line(line).unwrap_or_default();
        TextPoint::new(line, letters(&text[..byte]))
    }

    pub(super) fn row_and_column(&self, point: TextPoint) -> (u64, f32) {
        let end = End::new(self.inside(point));
        (self.row_of_end(end), self.column_of(end))
    }

    fn row_of_end(&self, end: End) -> u64 {
        let at = self.index(end.at.line);
        let text = self.line(end.at.line).unwrap_or_default();
        let inside = self.row_of(at, byte_of(text, end.at.character));
        let back = u64::from(end.ends_row && inside > 0);
        self.before(at) - self.gone + inside as u64 - back
    }

    fn column_of(&self, end: End) -> f32 {
        let text = self.line(end.at.line).unwrap_or_default();
        let row = self.row_at(self.row_of_end(end));
        self.columns_to(text, &row, byte_of(text, end.at.character))
    }

    /// The columns of a row before byte `to` of its line.
    pub(super) fn columns_to(&self, text: &str, row: &Row, to: usize) -> f32 {
        let (mut at, mut x) = self.known(row, |(at, _)| *at <= to);
        while at < to.min(row.bytes.end) {
            let Some(cluster) = cluster_at(text, at) else {
                break;
            };
            x += self.widths.of(cluster, x).0;
            at += cluster.len();
        }
        x
    }

    /// The bytes of its line that are selected in `row`.
    pub(super) fn marked_bytes(&self, row: &Row) -> Option<Range<usize>> {
        self.bytes_between(row, self.selection?)
    }

    /// The bytes of its line that `row` has of the text between `ends`.
    pub(super) fn bytes_between(
        &self,
        row: &Row,
        ends: (TextPoint, TextPoint),
    ) -> Option<Range<usize>> {
        let (from, to) = ordered(ends);
        if row.line < from.line || row.line > to.line {
            return None;
        }
        let text = self.line(row.line)?;
        let start = match row.line == from.line {
            true => byte_of(text, from.character),
            false => 0,
        };
        let end = match row.line == to.line {
            true => byte_of(text, to.character),
            false => text.len(),
        };
        let (start, end) = (start.max(row.bytes.start), end.min(row.bytes.end));
        (start <= end).then_some(start..end)
    }

    /// The columns to mark in `row`. The end of a line has one too, where it is
    /// selected.
    pub fn marked(&self, row: &Row) -> Option<Range<f32>> {
        let bytes = self.marked_bytes(row)?;
        let text = self.line(row.line)?;
        let to = ordered(self.selection?).1;
        let ends = row.line < to.line && row.bytes.end == text.len();
        let from = self.columns_to(text, row, bytes.start);
        let end = self.columns_to(text, row, bytes.end) + if ends { 1.0 } else { 0.0 };
        (from < end).then_some(from..end)
    }

    /// The nearest place there is.
    pub(super) fn inside(&self, point: TextPoint) -> TextPoint {
        let first = TextPoint::new(self.first, 0);
        if point < first {
            return first;
        }
        let Some(last) = self.lines.len().checked_sub(1) else {
            return first;
        };
        let at = self.index(point.line);
        let letters = |at: usize| letters(&self.lines[at].text);
        match at > last {
            true => TextPoint::new(self.first + last as u64, letters(last)),
            false => TextPoint::new(point.line, point.character.min(letters(at))),
        }
    }

    /// The numbers of the lines there are.
    pub fn numbers(&self) -> Range<u64> {
        self.first..self.first + self.lines.len() as u64
    }
}

fn ordered((a, b): (TextPoint, TextPoint)) -> (TextPoint, TextPoint) {
    (a.min(b), a.max(b))
}

fn letters(text: &str) -> u32 {
    text.chars().count() as u32
}

/// Where the character `character` of `text` begins.
fn byte_of(text: &str, character: u32) -> usize {
    if text.is_ascii() {
        return text.len().min(character as usize);
    }
    let mut all = text.char_indices();
    all.nth(character as usize).map_or(text.len(), |(at, _)| at)
}

/// The word with byte `at`, blanks that are together, or a single other character:
/// as in a cell grid.
fn word_at(text: &str, at: usize) -> Range<usize> {
    let Some(kind) = text[at..].chars().next().map(kind) else {
        return at..at;
    };
    if kind == 1 {
        return at..at + cluster_at(text, at).map_or(0, str::len);
    }
    let is_other = |c: char| self::kind(c) != kind;
    let start = text[..at]
        .char_indices()
        .rfind(|(_, c)| is_other(*c))
        .map_or(0, |(at, c)| at + c.len_utf8());
    let end = text[at..].find(is_other).map_or(text.len(), |n| at + n);
    start..end
}

fn kind(c: char) -> u8 {
    class(c, WORD_SEPARATORS)
}

/// The start of the next word.
fn word_after(text: &str, at: usize) -> usize {
    let end = match text[at..].chars().next().map(kind) {
        Some(0) => at,
        _ => word_at(text, at).end,
    };
    let blanks = text[end..].find(|c| kind(c) != 0);
    blanks.map_or(text.len(), |n| end + n)
}

/// The start of this word, or of the one before it.
fn word_before(text: &str, at: usize) -> usize {
    let text = text[..at].trim_end_matches(|c| kind(c) == 0);
    let last = text.char_indices().next_back();
    last.map_or(0, |(at, _)| word_at(text, at).start)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(wrap: Option<u32>, page: f64, text: &str) -> Lines {
        let mut log = Lines::default();
        log.resize(wrap, page);
        log.append(text);
        log
    }

    fn at(line: u64, character: u32) -> TextPoint {
        TextPoint::new(line, character)
    }

    fn numbered(lines: Range<usize>) -> String {
        lines.map(|n| format!("line {n}\n")).collect()
    }

    /// The selected text after a press there, and after a drag from there.
    fn taken(log: &mut Lines, from: (f64, f32), to: (f64, f32), unit: Unit) -> Option<String> {
        log.press(log.hit(from.0, from.1), unit, false);
        log.drag(log.hit(to.0, to.1));
        log.release();
        log.selected_text()
    }

    #[test]
    fn a_drag_selects_by_letters() {
        let mut log = log(None, 4.0, "one two\nthree\n\nfour");
        let mut take = |from, to| taken(&mut log, from, to, Unit::Character).unwrap_or_default();
        // From the middle of a letter on, the place after it.
        assert_eq!(take((0.0, 0.4), (0.0, 2.6)), "one");
        assert_eq!(take((0.9, 2.6), (0.1, 0.4)), "one");
        assert_eq!(take((0.5, 4.0), (1.5, 2.0)), "two\r\nth");
        assert_eq!(take((1.5, 2.0), (0.5, 4.0)), "two\r\nth");
        // Right of a line's end, and in one that is empty.
        assert_eq!(take((1.0, 50.0), (3.0, 1.0)), "\r\n\r\nf");
        assert_eq!(
            take((-5.0, 3.0), (99.0, 0.0)),
            "one two\r\nthree\r\n\r\nfour"
        );
        assert_eq!(take((1.0, 2.0), (1.0, 2.0)), "");
    }

    #[test]
    fn a_drag_selects_by_words_and_lines() {
        let mut log = log(None, 4.0, "ab  cd(ef)\n\u{fc}ber mut\n\nend");
        let mut take = |from, to, unit| taken(&mut log, from, to, unit).unwrap_or_default();
        use Unit::*;
        for (column, word) in [
            (0.9, "ab"),
            (1.9, "ab"),
            (3.0, "  "),
            (6.0, "("),
            (7.0, "ef"),
        ] {
            assert_eq!(take((0.0, column), (0.0, column), Word), word);
        }
        assert_eq!(take((1.0, 0.0), (1.0, 0.0), Word), "\u{fc}ber");
        // Beside a line there is no word.
        assert_eq!(take((1.0, 20.0), (1.0, 20.0), Word), "");
        // What the press took stays, whichever way it goes.
        assert_eq!(take((0.0, 4.0), (1.0, 1.0), Word), "cd(ef)\r\n\u{fc}ber");
        assert_eq!(take((1.0, 1.0), (0.0, 5.0), Word), "cd(ef)\r\n\u{fc}ber");
        assert_eq!(take((1.0, 1.0), (1.0, 1.0), Line), "\u{fc}ber mut");
        assert_eq!(
            take((1.0, 1.0), (0.0, 1.0), Line),
            "ab  cd(ef)\r\n\u{fc}ber mut"
        );
        assert_eq!(
            take((1.0, 1.0), (3.0, 1.0), Line),
            "\u{fc}ber mut\r\n\r\nend"
        );
    }

    /// Of a line in several rows, one line is copied.
    #[test]
    fn a_wrapped_line_is_one() {
        let mut log = log(Some(4), 5.0, "one two six\nend\n");
        assert_eq!(log.rows(), 4);
        let mut take = |from, to, unit| taken(&mut log, from, to, unit).unwrap_or_default();
        assert_eq!(take((0.0, 0.0), (2.0, 3.0), Unit::Character), "one two six");
        assert_eq!(take((1.0, 0.0), (1.0, 0.0), Unit::Line), "one two six");
        assert_eq!(
            take((1.0, 0.0), (3.0, 1.0), Unit::Character),
            "two six\r\ne"
        );
        // Right of a row, its last letter.
        assert_eq!(take((1.0, 1.0), (1.0, 9.0), Unit::Character), "wo ");
        // The marks of each row: the end of the line has one, those of the rows none.
        log.select_all();
        let rows = log.view().1;
        let marks: Vec<_> = rows.iter().map(|row| log.marked(row)).collect();
        assert_eq!(
            marks,
            [
                Some(0.0..4.0),
                Some(0.0..4.0),
                Some(0.0..4.0),
                Some(0.0..3.0)
            ]
        );
        log.select(at(0, 5), at(0, 6));
        let marks: Vec<_> = rows.iter().map(|row| log.marked(row)).collect();
        assert_eq!(marks, [None, Some(1.0..2.0), None, None]);
    }

    #[test]
    fn characters_are_whole() {
        // A wide one, a letter of two scalars, and a tab.
        let mut log = log(None, 2.0, "a\u{65e5}e\u{301}\tb\n");
        let mut take =
            |from, to| taken(&mut log, (0.0, from), (0.0, to), Unit::Character).unwrap_or_default();
        assert_eq!(take(1.0, 1.9), "");
        assert_eq!(take(1.0, 2.1), "\u{65e5}");
        assert_eq!(take(3.0, 4.0), "e\u{301}");
        assert_eq!(take(4.0, 5.0), "");
        assert_eq!(take(4.0, 7.0), "\t");
        log.select(at(0, 0), at(0, 0));
        for (step, want) in [
            (Step::Right, "a"),
            (Step::Right, "a\u{65e5}"),
            (Step::Right, "a\u{65e5}e\u{301}"),
            (Step::Left, "a\u{65e5}"),
        ] {
            log.extend(step);
            assert_eq!(log.selected_text().as_deref(), Some(want), "{step:?}");
        }
    }

    #[test]
    fn the_view_stands_while_a_button_is_down() {
        let mut log = log(None, 3.0, &numbered(0..10));
        log.press(log.hit(0.0, 0.0), Unit::Character, false);
        log.append(&numbered(10..20));
        assert_eq!(log.top(), 7.0);
        log.drag(log.hit(0.0, 4.0));
        assert_eq!(log.selected_text().as_deref(), Some("line"));
        log.release();
        // And follows again, with its text still selected.
        assert_eq!(log.top(), 17.0);
        assert_eq!(log.selection(), Some((at(7, 0), at(7, 4))));
        // Not if they scrolled meanwhile.
        log.press(log.hit(0.0, 0.0), Unit::Character, false);
        log.scroll_by(-1.0, |_| 1.0);
        log.release();
        log.append("more\n");
        assert_eq!(log.top(), 16.0);
    }

    #[test]
    fn a_press_goes_on_when_its_line_goes() {
        let mut log = log(None, 3.0, &numbered(0..3));
        log.press(log.hit(0.0, 2.0), Unit::Character, false);
        log.set_max(2);
        log.drag(log.hit(0.0, 4.0));
        assert_eq!(log.selected_text().as_deref(), Some("line"));
        log.append(&numbered(3..9));
        log.drag(log.hit(1.0, 0.0));
        assert_eq!(log.selected_text().as_deref(), Some("line 7\r\n"));
        // Everything new: the press has nothing to go on with.
        log.replace("other\ntext");
        log.drag(log.hit(0.0, 4.0));
        assert_eq!(log.selected_text(), None);
    }

    #[test]
    fn the_keyboard_moves_the_end() {
        let text = "one two six\nend\n\nlong_word, b";
        let mut log = log(Some(4), 3.0, text);
        log.scroll_to(0.0);
        // Rows: "one ", "two ", "six", "end", "", "long", "_wor", "d, b".
        assert_eq!(log.rows(), 8);
        log.press(log.hit(0.0, 1.0), Unit::Character, false);
        log.release();
        assert_eq!(log.selected_text(), None);
        for (step, want) in [
            (Step::Right, "n"),
            (Step::Down, "ne tw"),
            (Step::RowEnd, "ne two "),
            (Step::RowEnd, "ne two "),
            (Step::RowStart, "ne "),
            (Step::WordRight, "ne two "),
            (Step::WordRight, "ne two six"),
            (Step::WordRight, "ne two six\r\n"),
            (Step::WordLeft, "ne two six"),
            (Step::WordLeft, "ne two "),
            (Step::Up, "ne "),
            (Step::Up, "o"),
            (Step::RowStart, "o"),
            (Step::Up, "o"),
            (Step::Left, "o"),
            (Step::End, "ne two six\r\nend\r\n\r\nlong_word, b"),
            (Step::WordLeft, "ne two six\r\nend\r\n\r\nlong_word, "),
            (Step::WordLeft, "ne two six\r\nend\r\n\r\nlong_word"),
            (Step::WordLeft, "ne two six\r\nend\r\n\r\n"),
            (Step::Start, "o"),
        ] {
            log.extend(step);
            let now = log.selected_text().unwrap_or_default();
            assert_eq!(now, want, "{step:?}");
        }
    }

    /// Up and Down go back to the column they came from.
    #[test]
    fn a_column_is_kept_over_short_rows() {
        let mut log = log(None, 9.0, "0123456\nab\n\n0123456\n");
        log.press(log.hit(0.0, 5.0), Unit::Character, false);
        log.release();
        let mut heads = Vec::new();
        for step in [Step::Down, Step::Down, Step::Down, Step::Up, Step::PageUp] {
            log.extend(step);
            heads.push(log.selection().map_or(at(0, 5), |(_, to)| to));
        }
        assert_eq!(heads, [at(1, 2), at(2, 0), at(3, 5), at(2, 0), at(0, 0)]);
    }

    #[test]
    fn the_end_that_moves_comes_into_view() {
        let mut log = log(None, 3.0, &numbered(0..20));
        // The end of a log that follows.
        log.extend(Step::Up);
        assert_eq!(log.top(), 17.0);
        for _ in 0..4 {
            log.extend(Step::Up);
        }
        assert_eq!(log.top(), 14.0);
        log.extend(Step::Start);
        assert_eq!(log.top(), 0.0);
        log.extend(Step::PageDown);
        assert_eq!(log.top(), 0.0);
        log.extend(Step::PageDown);
        assert_eq!(log.top(), 2.0);
        log.extend(Step::End);
        assert!(log.follows());
    }

    #[test]
    fn shift_and_a_press_go_on_from_where_it_began() {
        let mut log = log(None, 3.0, "one two\nthree");
        log.press(log.hit(0.0, 4.0), Unit::Character, false);
        log.release();
        log.press(log.hit(1.0, 2.0), Unit::Character, true);
        log.release();
        assert_eq!(log.selected_text().as_deref(), Some("two\r\nth"));
        log.press(log.hit(0.0, 0.0), Unit::Character, true);
        log.release();
        assert_eq!(log.selected_text().as_deref(), Some("one "));
    }
}
