//! Lines as one text for assistive technology: its offsets in characters,
//! and how the ranges of UI Automation's Text pattern move in it.
//!
//! The text is every line, each followed by `\n` unless it is wrapped onto
//! the next. Every query (the text, a range's text, the caret, the
//! selection, the line at an offset, a point's offset) counts in that one
//! text. A range is its two ends, as offsets in order; whoever keeps one
//! over time keeps points, which stay on their text when lines go.
//!
//! For the backends that draw text themselves; not for apps. Plain data, so
//! it is compiled and tested on every host.

use aluminium_core::protocol::TextPoint;

/// The lines a [`RangeText`] is made of. Their numbers go up one by one.
pub trait TextLines {
    /// Each line's number and text, and whether it is wrapped onto the next.
    fn each(&self, line: &mut dyn FnMut(u64, &str, bool));
    /// The text of line `n`.
    fn line(&self, n: u64) -> Option<&str>;
    /// The number of the first line.
    fn first_line(&self) -> u64;
    /// Where the caret is, if shown.
    fn caret(&self) -> Option<TextPoint>;
    /// The selection's two ends, if any.
    fn selection(&self) -> Option<(TextPoint, TextPoint)>;
}

impl<T: TextLines + ?Sized> TextLines for &T {
    fn each(&self, line: &mut dyn FnMut(u64, &str, bool)) {
        (**self).each(line);
    }
    fn line(&self, n: u64) -> Option<&str> {
        (**self).line(n)
    }
    fn first_line(&self) -> u64 {
        (**self).first_line()
    }
    fn caret(&self) -> Option<TextPoint> {
        (**self).caret()
    }
    fn selection(&self) -> Option<(TextPoint, TextPoint)> {
        (**self).selection()
    }
}

/// Lines with their offsets (see the module docs).
pub struct RangeText<T> {
    text: T,
    /// Each line's number and the offset it starts at.
    starts: Vec<(u64, usize)>,
    /// Whether each line is followed by `\n` (not wrapped, not the last).
    breaks: Vec<bool>,
    len: usize,
}

/// A unit a range moves or expands by.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unit {
    Character,
    Word,
    /// A row, with its `\n`.
    Line,
    /// A line the program wrapped is one, with the rows it continues on.
    Paragraph,
    Document,
}

impl<T: TextLines> RangeText<T> {
    pub fn new(text: T) -> Self {
        let mut starts = Vec::new();
        let mut breaks: Vec<bool> = Vec::new();
        let mut at = 0;
        text.each(&mut |n, line, wrapped| {
            // The line before is not the last: its `\n` counts.
            at += usize::from(breaks.last().is_some_and(|b| *b));
            starts.push((n, at));
            at += char_len(line);
            breaks.push(!wrapped);
        });
        if let Some(last) = breaks.last_mut() {
            *last = false;
        }
        Self {
            text,
            starts,
            breaks,
            len: at,
        }
    }

    pub fn text(&self) -> &T {
        &self.text
    }

    /// The number of characters.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether it has no characters at all.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The number of rows.
    pub fn line_count(&self) -> usize {
        self.starts.len()
    }

    /// The index of the line holding offset `offset`.
    pub fn line_for(&self, offset: usize) -> usize {
        match self
            .starts
            .binary_search_by(|(_, start)| start.cmp(&offset))
        {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
    }

    /// The line number of line index `index`.
    pub fn line_number(&self, index: usize) -> Option<u64> {
        self.starts.get(index).map(|(n, _)| *n)
    }

    fn line_text(&self, index: usize) -> &str {
        self.starts
            .get(index)
            .and_then(|(n, _)| self.text.line(*n))
            .unwrap_or("")
    }

    /// The length of line `index` in characters, without its `\n`.
    pub fn line_len(&self, index: usize) -> usize {
        char_len(self.line_text(index))
    }

    /// The offset line `index` starts at.
    pub fn line_start(&self, index: usize) -> usize {
        self.starts.get(index).map_or(self.len, |s| s.1)
    }

    /// The text from offset `start` up to `end` (clamped).
    pub fn string(&self, start: usize, end: usize) -> String {
        let end = end.min(self.len);
        let start = start.min(end);
        let mut out = String::new();
        if start == end {
            return out;
        }
        out.reserve(end - start);
        let first = self.line_for(start);
        for i in first..self.starts.len() {
            let line_start = self.starts[i].1;
            if line_start >= end {
                break;
            }
            let text = self.line_text(i);
            let next = self.starts.get(i + 1).map_or(self.len, |(_, at)| *at);
            let len = next - line_start - usize::from(self.breaks[i]);
            let from = start.saturating_sub(line_start).min(len);
            let to = (end - line_start).min(len);
            if from == 0 && to == len {
                out.push_str(text);
            } else if from < to {
                out.push_str(char_slice(text, from, to));
            }
            if self.breaks[i] {
                let at = line_start + len;
                if at >= start && at < end {
                    out.push('\n');
                }
            }
        }
        out
    }

    /// The offset of `point`.
    pub fn offset_of(&self, point: TextPoint) -> usize {
        let index = match self.starts.binary_search_by(|(n, _)| n.cmp(&point.line)) {
            Ok(i) => i,
            Err(0) => return 0,
            Err(_) => return self.len,
        };
        let start = self.starts[index].1;
        start + (point.character as usize).min(char_len(self.line_text(index)))
    }

    /// The point at offset `offset`.
    pub fn point_at(&self, offset: usize) -> TextPoint {
        let index = self.line_for(offset.min(self.len));
        let Some(&(n, start)) = self.starts.get(index) else {
            return TextPoint::new(self.text.first_line(), 0);
        };
        let len = char_len(self.line_text(index));
        TextPoint::new(n, offset.saturating_sub(start).min(len) as u32)
    }

    /// The caret's offset.
    pub fn caret_offset(&self) -> usize {
        self.text.caret().map_or(0, |c| self.offset_of(c))
    }

    /// The selection's start and end offsets.
    pub fn selected_range(&self) -> Option<(usize, usize)> {
        let (start, end) = self.text.selection()?;
        let (a, b) = (self.offset_of(start), self.offset_of(end));
        Some((a.min(b), a.max(b)))
    }

    /// The unit `unit` around `offset`: its start and end.
    pub fn unit_at(&self, offset: usize, unit: Unit) -> (usize, usize) {
        let offset = offset.min(self.len);
        match unit {
            Unit::Character => (offset, (offset + 1).min(self.len)),
            Unit::Document => (0, self.len),
            Unit::Line => {
                let i = self.line_for(offset);
                self.line_range(i, i)
            }
            Unit::Paragraph => {
                let i = self.line_for(offset);
                let mut first = i;
                while first > 0 && !self.breaks[first - 1] {
                    first -= 1;
                }
                let mut last = i;
                while last + 1 < self.starts.len() && !self.breaks[last] {
                    last += 1;
                }
                self.line_range(first, last)
            }
            Unit::Word => {
                // The run of blank or non-blank characters around the
                // offset, within its row.
                let i = self.line_for(offset);
                let Some(&(_, start)) = self.starts.get(i) else {
                    return (offset, offset);
                };
                let chars: Vec<char> = self.line_text(i).chars().collect();
                let at = (offset - start).min(chars.len());
                if at == chars.len() {
                    // The `\n` (or the end): a unit of its own.
                    return (offset, (offset + 1).min(self.len));
                }
                let blank = chars[at].is_whitespace();
                let mut a = at;
                while a > 0 && chars[a - 1].is_whitespace() == blank {
                    a -= 1;
                }
                let mut b = at;
                while b < chars.len() && chars[b].is_whitespace() == blank {
                    b += 1;
                }
                (start + a, start + b)
            }
        }
    }

    /// From the start of line `first` to past the end of line `last`, its
    /// `\n` included.
    pub fn line_range(&self, first: usize, last: usize) -> (usize, usize) {
        let Some(&(_, start)) = self.starts.get(first) else {
            return (self.len, self.len);
        };
        let end = self.starts.get(last).map_or(self.len, |&(_, s)| {
            s + char_len(self.line_text(last)) + usize::from(self.breaks[last])
        });
        (start, end.min(self.len))
    }

    /// The start of the unit after the one holding `offset` (the text's
    /// end after the last).
    pub fn next_unit(&self, offset: usize, unit: Unit) -> usize {
        let (_, end) = self.unit_at(offset, unit);
        end.max((offset + 1).min(self.len))
    }

    /// The start of the unit holding `offset`, or of the one before when
    /// `offset` already starts one.
    pub fn previous_unit(&self, offset: usize, unit: Unit) -> usize {
        if offset == 0 {
            return 0;
        }
        let (start, _) = self.unit_at(offset, unit);
        if start < offset {
            return start;
        }
        self.unit_at(offset - 1, unit).0
    }

    /// The offsets of a range's two ends, in order.
    pub fn ordered(&self, (a, b): (TextPoint, TextPoint)) -> (usize, usize) {
        let (a, b) = (self.offset_of(a), self.offset_of(b));
        (a.min(b), a.max(b))
    }

    /// Move offset `at` by `count` units: where to, and the units it moved
    /// by.
    pub fn move_by(&self, mut at: usize, unit: Unit, count: i32) -> (usize, i32) {
        let mut moved = 0;
        if unit == Unit::Character {
            let to = (at as i64 + i64::from(count)).clamp(0, self.len() as i64) as usize;
            return (to, (to as i64 - at as i64) as i32);
        }
        if count > 0 {
            for _ in 0..count {
                if at >= self.len() {
                    break;
                }
                at = self.next_unit(at, unit);
                moved += 1;
            }
        } else {
            for _ in 0..count.unsigned_abs() {
                if at == 0 {
                    break;
                }
                at = self.previous_unit(at, unit);
                moved -= 1;
            }
        }
        (at, moved)
    }

    /// Range `(a, b)` moved by `count` units (`Move`): the unit that many
    /// from the one its start is in, or the place alone for an empty range.
    pub fn move_range(
        &self,
        (a, b): (usize, usize),
        unit: Unit,
        count: i32,
    ) -> ((usize, usize), i32) {
        if a == b {
            let (to, moved) = self.move_by(a, unit, count);
            return ((to, to), moved);
        }
        let (from, _) = self.unit_at(a, unit);
        let (to, moved) = self.move_by(from, unit, count);
        (self.unit_at(to, unit), moved)
    }

    /// Range `(a, b)` with its start (or its end) at `to`; the other end
    /// goes along when it is passed.
    pub fn with_end((a, b): (usize, usize), start: bool, to: usize) -> (usize, usize) {
        if start {
            (to, b.max(to))
        } else {
            (a.min(to), to)
        }
    }

    /// The first place of `needle` in range `(a, b)`, or the last one
    /// (`backward`).
    pub fn find(
        &self,
        (a, b): (usize, usize),
        needle: &str,
        backward: bool,
        ignore_case: bool,
    ) -> Option<(usize, usize)> {
        let hay = self.string(a, b);
        if needle.is_empty() {
            return None;
        }
        let place = |hay: &str, needle: &str| match backward {
            true => hay.rfind(needle),
            false => hay.find(needle),
        };
        if !ignore_case {
            let byte = place(&hay, needle)?;
            let start = a + char_len(&hay[..byte]);
            return Some((start, start + char_len(needle)));
        }
        let (small, needle): (String, String) = (
            hay.chars().flat_map(lower).collect(),
            needle.chars().flat_map(lower).collect(),
        );
        let from = place(&small, &needle)?;
        let to = from + needle.len();
        // Counted in the text itself: a letter can be two in lower case.
        let (mut start, mut end, mut at) = (a, a, 0);
        for c in hay.chars() {
            if at >= to {
                break;
            }
            at += lower(c).map(char::len_utf8).sum::<usize>();
            end += 1;
            if at <= from {
                start = end;
            }
        }
        Some((start, end))
    }
}

/// `c` as it is compared without regard to case. Sigma has two small letters.
fn lower(c: char) -> impl Iterator<Item = char> {
    c.to_lowercase()
        .map(|c| if c == '\u{3c2}' { '\u{3c3}' } else { c })
}

/// The characters in `text`, counting ASCII bytes without decoding.
fn char_len(text: &str) -> usize {
    if text.is_ascii() {
        text.len()
    } else {
        text.chars().count()
    }
}

/// Characters `from` up to `to` of `text`.
fn char_slice(text: &str, from: usize, to: usize) -> &str {
    if text.is_ascii() {
        return &text[from..to];
    }
    let mut indices = text.char_indices().map(|(i, _)| i).chain([text.len()]);
    let start = indices.nth(from).unwrap_or(text.len());
    let end = if to > from {
        indices.nth(to - from - 1).unwrap_or(text.len())
    } else {
        start
    };
    &text[start..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines from number 7 on; a `>` at the end wraps one onto the next.
    struct Plain(Vec<&'static str>);

    impl TextLines for Plain {
        fn each(&self, line: &mut dyn FnMut(u64, &str, bool)) {
            for (i, l) in self.0.iter().enumerate() {
                line(7 + i as u64, l.trim_end_matches('>'), l.ends_with('>'));
            }
        }
        fn line(&self, n: u64) -> Option<&str> {
            let l = self.0.get(n.checked_sub(7)? as usize)?;
            Some(l.trim_end_matches('>'))
        }
        fn first_line(&self) -> u64 {
            7
        }
        fn caret(&self) -> Option<TextPoint> {
            None
        }
        fn selection(&self) -> Option<(TextPoint, TextPoint)> {
            Some((TextPoint::new(8, 1), TextPoint::new(7, 2)))
        }
    }

    fn text(lines: &[&'static str]) -> RangeText<Plain> {
        RangeText::new(Plain(lines.to_vec()))
    }

    #[test]
    fn lines_are_one_text_and_a_wrapped_one_has_no_break() {
        let t = text(&["one two", "b\u{e9}>", "ta", ""]);
        assert_eq!(t.string(0, t.len()), "one two\nb\u{e9}ta\n");
        assert_eq!(t.len(), 13);
        assert_eq!(t.point_at(9), TextPoint::new(8, 1));
        assert_eq!(t.selected_range(), Some((2, 9)));
        assert_eq!(t.unit_at(9, Unit::Line), (8, 10));
        assert_eq!(t.unit_at(9, Unit::Paragraph), (8, 13));
        let none = text(&[]);
        assert_eq!((none.len(), none.string(0, 9)), (0, String::new()));
        assert_eq!(none.point_at(3), TextPoint::new(7, 0));
        assert_eq!(none.move_by(0, Unit::Line, 2), (0, 0));
    }

    #[test]
    fn ranges_move_by_units_and_stop_at_the_ends() {
        let t = text(&["one two", "three", "four"]);
        assert_eq!(t.move_range((0, 3), Unit::Line, 1), ((8, 14), 1));
        assert_eq!(t.move_range((9, 10), Unit::Line, -5), ((0, 8), -1));
        assert_eq!(t.move_range((0, 0), Unit::Word, 2), ((4, 4), 2));
        assert_eq!(t.move_by(2, Unit::Character, 99), (18, 16));
        assert_eq!(RangeText::<Plain>::with_end((3, 5), true, 9), (9, 9));
        assert_eq!(RangeText::<Plain>::with_end((3, 5), false, 1), (1, 1));
        assert_eq!(RangeText::<Plain>::with_end((3, 5), false, 9), (3, 9));
    }

    #[test]
    fn a_range_finds_the_first_or_the_last_place() {
        let t = text(&["one two", "ONE \u{e9}one"]);
        let all = (0, t.len());
        assert_eq!(t.find(all, "one", false, false), Some((0, 3)));
        assert_eq!(t.find(all, "one", true, false), Some((13, 16)));
        assert_eq!(t.find((1, 12), "one", false, true), Some((8, 11)));
        assert_eq!(t.find((1, 12), "one", false, false), None);
        assert_eq!(t.find(all, "", false, false), None);

        // A capital I with a dot is two characters in lower case.
        let t = text(&["\u{130}x \u{130} one", "\u{39f}\u{394}\u{39f}\u{3a3}"]);
        let all = (0, t.len());
        assert_eq!(t.find(all, "ONE", false, true), Some((5, 8)));
        assert_eq!(t.find(all, "one", true, true), Some((5, 8)));
        assert_eq!(t.find(all, "\u{130}", true, true), Some((3, 4)));
        assert_eq!(t.find((1, 8), "x", false, true), Some((1, 2)));
        let small = "\u{3bf}\u{3b4}\u{3bf}\u{3c2}";
        assert_eq!(t.find(all, small, false, true), Some((9, 13)));
    }
}
