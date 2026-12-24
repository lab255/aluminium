//! A cell grid's accessible text (§6.8): the published text, its offsets
//! in characters.
//!
//! The text is every line the core keeps, history and screen, as on AppKit
//! and GTK: the lines `UiCore::cell_text` publishes, each followed by `\n`
//! unless the program wrapped it onto the next, as Copy gives it. Every
//! query (the text, a range's text, the caret, the selection, the line at
//! an offset, a point's offset) counts in that one text.

use std::sync::Arc;

use aluminium_core::cells::CellText;
use aluminium_core::protocol::TextPoint;

/// The published text with its offsets (see the module docs).
pub(in super::super) struct A11yText {
    text: Arc<CellText>,
    /// Each line's number and the offset it starts at.
    starts: Vec<(u64, usize)>,
    /// Whether each line is followed by `\n` (not wrapped, not the last).
    breaks: Vec<bool>,
    len: usize,
}

/// A unit a range moves or expands by.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Unit {
    Character,
    Word,
    /// A row, with its `\n`.
    Line,
    /// A line the program wrapped is one, with the rows it continues on.
    Paragraph,
    Document,
}

impl A11yText {
    pub(super) fn new(text: Arc<CellText>) -> Self {
        let mut starts = Vec::new();
        let mut breaks = Vec::new();
        let mut at = 0;
        {
            let mut lines = text.lines().peekable();
            while let Some((n, line)) = lines.next() {
                starts.push((n, at));
                at += char_len(&line.text);
                let newline = !line.wrapped && lines.peek().is_some();
                at += usize::from(newline);
                breaks.push(newline);
            }
        }
        Self {
            text,
            starts,
            breaks,
            len: at,
        }
    }

    pub(super) fn text(&self) -> &Arc<CellText> {
        &self.text
    }

    /// The number of characters.
    pub(super) fn len(&self) -> usize {
        self.len
    }

    /// The number of rows (lines the core keeps).
    pub(super) fn line_count(&self) -> usize {
        self.starts.len()
    }

    /// The index of the line holding offset `offset`.
    pub(super) fn line_for(&self, offset: usize) -> usize {
        match self
            .starts
            .binary_search_by(|(_, start)| start.cmp(&offset))
        {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
    }

    /// The line number of line index `index`.
    pub(super) fn line_number(&self, index: usize) -> Option<u64> {
        self.starts.get(index).map(|(n, _)| *n)
    }

    fn line_text(&self, index: usize) -> &str {
        self.starts
            .get(index)
            .and_then(|(n, _)| self.text.line(*n))
            .unwrap_or("")
    }

    /// The length of line `index` in characters, without its `\n`.
    pub(super) fn line_len(&self, index: usize) -> usize {
        char_len(self.line_text(index))
    }

    /// The offset line `index` starts at.
    pub(super) fn line_start(&self, index: usize) -> usize {
        self.starts.get(index).map_or(self.len, |s| s.1)
    }

    /// The text from offset `start` up to `end` (clamped).
    pub(super) fn string(&self, start: usize, end: usize) -> String {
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
    pub(super) fn offset_of(&self, point: TextPoint) -> usize {
        let index = match self.starts.binary_search_by(|(n, _)| n.cmp(&point.line)) {
            Ok(i) => i,
            Err(0) => return 0,
            Err(_) => return self.len,
        };
        let start = self.starts[index].1;
        start + (point.character as usize).min(char_len(self.line_text(index)))
    }

    /// The point at offset `offset`.
    pub(super) fn point_at(&self, offset: usize) -> TextPoint {
        let index = self.line_for(offset.min(self.len));
        let Some(&(n, start)) = self.starts.get(index) else {
            return TextPoint::new(self.text.first_line(), 0);
        };
        let len = char_len(self.line_text(index));
        TextPoint::new(n, offset.saturating_sub(start).min(len) as u32)
    }

    /// The caret's offset.
    pub(super) fn caret_offset(&self) -> usize {
        self.text.caret.map_or(0, |c| self.offset_of(c))
    }

    /// The selection's start and end offsets.
    pub(super) fn selected_range(&self) -> Option<(usize, usize)> {
        let (start, end) = self.text.selection?;
        let (a, b) = (self.offset_of(start), self.offset_of(end));
        Some((a.min(b), a.max(b)))
    }

    /// The unit `unit` around `offset`: its start and end.
    pub(super) fn unit_at(&self, offset: usize, unit: Unit) -> (usize, usize) {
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
    pub(super) fn line_range(&self, first: usize, last: usize) -> (usize, usize) {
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
    pub(super) fn next_unit(&self, offset: usize, unit: Unit) -> usize {
        let (_, end) = self.unit_at(offset, unit);
        end.max((offset + 1).min(self.len))
    }

    /// The start of the unit holding `offset`, or of the one before when
    /// `offset` already starts one.
    pub(super) fn previous_unit(&self, offset: usize, unit: Unit) -> usize {
        if offset == 0 {
            return 0;
        }
        let (start, _) = self.unit_at(offset, unit);
        if start < offset {
            return start;
        }
        self.unit_at(offset - 1, unit).0
    }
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
