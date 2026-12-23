//! The text a grid publishes for copying, selection and assistive
//! technology (`WAVE6.md` §6.8): an immutable [`CellText`], made each time
//! the UI takes the writers' changes, so a client's query never takes the
//! screen's lock.
//!
//! The history goes in shared blocks of [`BLOCK`] lines, aligned to line
//! numbers: once full, a block never changes, so publishing a frame copies
//! only the block being filled and the screen. A block holds the screen's
//! own history lines (`Arc<Line>`, never changed once there) and makes
//! their text the first time a client reads it: the history is not kept
//! twice (`WAVE6.md` §6.7's memory target), and a grid nobody reads costs
//! no text at all.
//!
//! **Offsets.** The text is the lines joined with `\n`, without trailing
//! blanks; a wide character is one character. Offsets count characters
//! (Unicode scalar values).

use super::screen::{Line, Screen, TextOf};
use crate::protocol::TextPoint;
use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};

/// Lines per shared block of history.
pub const BLOCK: u64 = 256;

/// One line's text, and where its characters are.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct TextLine {
    /// Without trailing blanks; each character once.
    pub text: String,
    /// The line continues on the next (it was wrapped).
    pub wrapped: bool,
    /// The column each character starts in, when it is not its index (a
    /// wide character or a cluster came before it); `None`: character `i`
    /// is in column `i`.
    columns: Option<Box<[u16]>>,
    /// The last cluster was drawn two cells wide. The writer's width, not
    /// one read again from its characters (a variation selector makes
    /// `❤️` wide though `❤` alone is not); the other clusters' widths are
    /// where the next one starts.
    last_wide: bool,
}

impl TextLine {
    /// From a screen or history line.
    pub fn from_line(line: &Line) -> Self {
        let mut text = String::new();
        let mut columns: Vec<u16> = Vec::new();
        let mut plain = true;
        let mut spaces: Vec<u16> = Vec::new();
        let mut last_wide = false;
        for (column, &cell) in line.cells().iter().enumerate() {
            let column = column as u16;
            match line.text_of(cell) {
                TextOf::None if cell.is_trail() => {}
                TextOf::None => spaces.push(column),
                t => {
                    for c in spaces.drain(..) {
                        text.push(' ');
                        columns.push(c);
                    }
                    last_wide = cell.is_wide();
                    match t {
                        TextOf::Char(ch) => {
                            text.push(ch);
                            columns.push(column);
                        }
                        TextOf::Str(s) => {
                            for ch in s.chars() {
                                text.push(ch);
                                columns.push(column);
                            }
                        }
                        TextOf::None => {}
                    }
                }
            }
        }
        for (i, c) in columns.iter().enumerate() {
            if *c as usize != i {
                plain = false;
                break;
            }
        }
        TextLine {
            text,
            wrapped: line.wrapped,
            columns: (!plain).then(|| columns.into_boxed_slice()),
            last_wide,
        }
    }

    /// The number of characters.
    pub fn chars(&self) -> usize {
        match &self.columns {
            Some(c) => c.len(),
            None => self.text.chars().count(),
        }
    }

    /// The column character `index` starts in (past the end: as if every
    /// cell after the last cluster were one blank).
    pub fn column_of(&self, index: usize) -> u16 {
        let chars = self.chars();
        if index >= chars {
            // After the last cluster, however wide it is.
            let end = match chars {
                0 => 0,
                n => self.column_of(n - 1).saturating_add(self.width_at(n - 1)),
            };
            let past = u16::try_from(index - chars).unwrap_or(u16::MAX);
            return end.saturating_add(past);
        }
        match &self.columns {
            Some(c) => c[index],
            None => index as u16,
        }
    }

    /// The index of the character in `column` (or of the first one after
    /// it; the length past the end).
    pub fn index_of(&self, column: u16) -> usize {
        match &self.columns {
            Some(c) => c.partition_point(|col| *col < column),
            None => (column as usize).min(self.chars()),
        }
    }

    /// The index of the character drawn in `column`: for the trailing half
    /// of a wide character, the wide character's (the first of its
    /// cluster). As [`index_of`](Self::index_of) otherwise.
    pub fn index_at(&self, column: u16) -> usize {
        let i = self.index_of(column);
        if i > 0 && (i == self.chars() || self.column_of(i) != column) {
            let lead = self.lead(i - 1);
            if u32::from(self.column_of(lead)) + u32::from(self.width_at(lead)) > u32::from(column)
            {
                return lead;
            }
        }
        i
    }

    /// The first character of the cluster character `index` is in (a
    /// combining mark's base).
    fn lead(&self, index: usize) -> usize {
        match &self.columns {
            Some(c) => c.partition_point(|col| *col < c[index]),
            None => index,
        }
    }

    /// The cells the cluster of character `index` takes: 2 for a wide
    /// one. Read from the next cluster's column, or for the last one as
    /// it was drawn.
    fn width_at(&self, index: usize) -> u16 {
        let lead = self.lead(index);
        if let Some(c) = &self.columns {
            let col = c[lead];
            if let Some(next) = c[lead..].iter().find(|n| **n != col) {
                return (next - col).min(2);
            }
        }
        // Without a map only the last cluster can be wide.
        if self.columns.is_none() && lead + 1 < self.chars() {
            return 1;
        }
        // The last cluster: as the writer drew it.
        if self.last_wide {
            2
        } else {
            1
        }
    }

    /// The column the cluster drawn in `column` starts in (`column` past
    /// the text).
    pub fn cluster_start(&self, column: u16) -> u16 {
        let i = self.index_at(column);
        if i < self.chars() && self.column_of(i) <= column {
            self.column_of(i)
        } else {
            column
        }
    }

    /// The column after the cluster drawn in `column` (`column + 1` past
    /// the text).
    pub fn cluster_end(&self, column: u16) -> u16 {
        let i = self.index_at(column);
        if i < self.chars() && self.column_of(i) <= column {
            self.column_of(i).saturating_add(self.width_at(i))
        } else {
            column.saturating_add(1)
        }
    }

    /// The characters from `first` and before `end`, widened to whole
    /// clusters: a combining mark goes with its base.
    pub fn cluster_range(&self, first: usize, end: usize) -> (usize, usize) {
        let first = if first < self.chars() {
            self.lead(first)
        } else {
            first
        };
        let mut end = end;
        while end > 0 && end < self.chars() && self.lead(end) < end {
            end += 1;
        }
        (first, end)
    }

    /// The text drawn in a row `columns` wide: the characters that start
    /// before the edge, less a wide character the edge splits (the row
    /// draws a blank there), without trailing blanks.
    pub fn clipped(&self, columns: u16) -> &str {
        let mut end = self.index_of(columns);
        if end > 0 {
            // The last cluster that starts before the edge, by its width
            // (its first character's: a mark after it has none).
            let lead = self.lead(end - 1);
            if u32::from(self.column_of(lead)) + u32::from(self.width_at(lead)) > u32::from(columns)
            {
                end = lead;
            }
        }
        let stop = self
            .text
            .char_indices()
            .nth(end)
            .map_or(self.text.len(), |(i, _)| i);
        self.text[..stop].trim_end_matches(' ')
    }

    /// The characters of columns `first..end`.
    pub fn slice(&self, first: u16, end: u16) -> &str {
        let (a, b) = (self.index_of(first), self.index_of(end));
        let start = self
            .text
            .char_indices()
            .nth(a)
            .map_or(self.text.len(), |(i, _)| i);
        let stop = self
            .text
            .char_indices()
            .nth(b)
            .map_or(self.text.len(), |(i, _)| i);
        &self.text[start..stop.max(start)]
    }
}

/// [`BLOCK`] lines of history, from a line number that is a multiple of
/// it.
#[derive(Clone, Debug, Default)]
pub struct TextBlock {
    pub first: u64,
    /// The screen's history lines, shared.
    lines: Vec<Arc<Line>>,
    /// Their text, made on the first read.
    text: OnceLock<Vec<TextLine>>,
}

impl TextBlock {
    fn texts(&self) -> &[TextLine] {
        self.text
            .get_or_init(|| self.lines.iter().map(|l| TextLine::from_line(l)).collect())
    }

    fn len(&self) -> usize {
        self.lines.len()
    }
}

/// A grid's text, published by the UI each time it takes the writers'
/// changes ([`UiCore::cell_text`](crate::UiCore::cell_text)).
#[derive(Clone, Debug, Default)]
pub struct CellText {
    first_line: u64,
    /// Full blocks of history, shared between snapshots.
    blocks: Vec<Arc<TextBlock>>,
    /// The block being filled.
    tail: Arc<TextBlock>,
    /// The screen's rows, from `screen_line`.
    screen_line: u64,
    screen: Arc<Vec<TextLine>>,
    /// Where the cursor is, if shown.
    pub caret: Option<TextPoint>,
    /// The selection, start to end, if any.
    pub selection: Option<(TextPoint, TextPoint)>,
    /// The session's title.
    pub title: String,
    /// The first line shown, while the user reads the history; `None`
    /// at the end, where the screen is shown.
    view_line: Option<u64>,
    /// The screen's width, which history rows are drawn cut to.
    columns: u16,
}

impl CellText {
    /// The lines shown: from `top`, as many as the screen has rows. At the
    /// screen's own line, the screen.
    pub fn set_view(&mut self, top: u64) {
        self.view_line = (top != self.screen_line).then_some(top);
    }

    /// The first line shown.
    pub fn view_line(&self) -> u64 {
        self.view_line.unwrap_or(self.screen_line)
    }

    /// The oldest line.
    pub fn first_line(&self) -> u64 {
        self.first_line
    }

    /// One past the newest line.
    pub fn end_line(&self) -> u64 {
        self.screen_line + self.screen.len() as u64
    }

    /// The screen's first line.
    pub fn screen_line(&self) -> u64 {
        self.screen_line
    }

    /// Line `line`'s text and where its characters are.
    pub fn text_line(&self, line: u64) -> Option<&TextLine> {
        if line < self.first_line || line >= self.end_line() {
            return None;
        }
        if line >= self.screen_line {
            return self.screen.get((line - self.screen_line) as usize);
        }
        if line >= self.tail.first {
            return self.tail.texts().get((line - self.tail.first) as usize);
        }
        let first_block = self.blocks.first()?.first;
        // Blocks end at multiples of BLOCK; only the first may start
        // later than one.
        let block = self
            .blocks
            .get((line / BLOCK - first_block / BLOCK) as usize)?;
        block.texts().get((line - block.first) as usize)
    }

    /// Whether line `line` shows anything but blanks, without making the
    /// text of its block of history.
    pub fn has_text(&self, line: u64) -> bool {
        if line < self.first_line || line >= self.end_line() {
            return false;
        }
        if line >= self.screen_line {
            return self
                .screen
                .get((line - self.screen_line) as usize)
                .is_some_and(|l| !l.text.trim().is_empty());
        }
        let block = if line >= self.tail.first {
            Some(&*self.tail)
        } else {
            self.blocks.first().and_then(|first| {
                self.blocks
                    .get((line / BLOCK - first.first / BLOCK) as usize)
                    .map(|b| &**b)
            })
        };
        block
            .and_then(|b| b.lines.get((line - b.first) as usize))
            .is_some_and(|l| {
                // Not white space alone (an ideographic space included).
                l.cells().iter().any(|&c| match l.text_of(c) {
                    TextOf::None => false,
                    TextOf::Char(ch) => !ch.is_whitespace(),
                    TextOf::Str(s) => !s.trim().is_empty(),
                })
            })
    }

    /// Line `line`'s text without making its block's: the block's text
    /// if a read already made it, else the line's alone. For a reader of
    /// a few lines (announcements), whose reads would otherwise keep
    /// whole blocks of text alive.
    pub(crate) fn line_once(&self, line: u64) -> Option<std::borrow::Cow<'_, str>> {
        use std::borrow::Cow;
        if line < self.first_line || line >= self.end_line() {
            return None;
        }
        if line >= self.screen_line {
            return self.line(line).map(Cow::Borrowed);
        }
        let block = if line >= self.tail.first {
            &*self.tail
        } else {
            let first = self.blocks.first()?.first;
            &**self.blocks.get((line / BLOCK - first / BLOCK) as usize)?
        };
        let at = (line - block.first) as usize;
        match block.text.get() {
            Some(texts) => texts.get(at).map(|t| Cow::Borrowed(t.text.as_str())),
            None => block.lines.get(at).map(|l| Cow::Owned(l.text())),
        }
    }

    /// How many blocks of history (the tail too) have made their text.
    #[cfg(test)]
    pub(crate) fn made_blocks(&self) -> usize {
        self.blocks
            .iter()
            .map(|b| &**b)
            .chain([&*self.tail])
            .filter(|b| b.text.get().is_some())
            .count()
    }

    /// Line `line`'s text.
    pub fn line(&self, line: u64) -> Option<&str> {
        self.text_line(line).map(|l| l.text.as_str())
    }

    /// Every line, oldest first, with its number.
    pub fn lines(&self) -> impl Iterator<Item = (u64, &TextLine)> + '_ {
        (self.first_line..self.end_line()).filter_map(move |n| Some((n, self.text_line(n)?)))
    }

    /// The whole text: the lines joined with `\n`.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for (n, line) in self.lines() {
            if n > self.first_line {
                out.push('\n');
            }
            out.push_str(&line.text);
        }
        out
    }

    /// The lines shown joined with `\n`: a grid's accessible value. The
    /// screen's, unless the user is reading the history, then the lines
    /// in view ([`set_view`](Self::set_view)).
    pub fn visible_text(&self) -> String {
        let top = self.view_line();
        // History from a wider grid is drawn cut to the screen's width.
        (top..top + self.screen.len() as u64)
            .map(|n| match self.text_line(n) {
                Some(line) if n < self.screen_line => line.clipped(self.columns),
                Some(line) => line.text.as_str(),
                None => "",
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The character offset of `point` in [`text`](Self::text). A point
    /// before the first line is 0; past a line's end, its end.
    pub fn offset(&self, point: TextPoint) -> usize {
        let mut offset = 0;
        for (n, line) in self.lines() {
            if n == point.line {
                return offset + (point.character as usize).min(line.chars());
            }
            if n > point.line {
                return offset;
            }
            offset += line.chars() + 1;
        }
        offset.saturating_sub(1)
    }

    /// The point at character offset `offset` of [`text`](Self::text).
    pub fn point(&self, offset: usize) -> TextPoint {
        let mut left = offset;
        let mut last = TextPoint::new(self.first_line, 0);
        for (n, line) in self.lines() {
            let len = line.chars();
            if left <= len {
                return TextPoint::new(n, left as u32);
            }
            left -= len + 1;
            last = TextPoint::new(n, len as u32);
        }
        last
    }
}

/// The UI side of the published text: the history's blocks, kept between
/// frames.
#[derive(Clone, Debug, Default)]
pub struct TextCache {
    blocks: VecDeque<Arc<TextBlock>>,
    tail: TextBlock,
    /// One past the last history line in the cache.
    end: u64,
    /// The screen's [`Screen::history_generation`] the cache was made
    /// from.
    generation: u64,
}

impl TextCache {
    /// Forget everything (the history was replaced).
    pub fn reset(&mut self) {
        *self = TextCache::default();
    }

    /// Bring the cache up to `screen`'s history and publish it with the
    /// screen's rows.
    pub fn publish(&mut self, screen: &Screen) -> CellText {
        let first = screen.first_line();
        let history_end = screen.screen_line();
        if self.end > history_end
            || self.end < first
            || self.generation != screen.history_generation()
        {
            self.reset();
            self.generation = screen.history_generation();
        }
        if self.end < first {
            self.end = first;
        }
        if self.blocks.is_empty() && self.tail.lines.is_empty() {
            self.end = first;
            self.tail.first = first;
        }
        while self.end < history_end {
            let line = screen.history_line(self.end).cloned().unwrap_or_default();
            if self.tail.lines.is_empty() {
                self.tail.first = self.end;
            }
            self.tail.lines.push(line);
            self.end += 1;
            if self.end.is_multiple_of(BLOCK) {
                let full = std::mem::take(&mut self.tail);
                self.blocks.push_back(Arc::new(full));
            }
        }
        // Drop blocks wholly before the first line kept.
        while self
            .blocks
            .front()
            .is_some_and(|b| b.first + b.len() as u64 <= first)
        {
            self.blocks.pop_front();
        }
        let tail = if self.tail.lines.is_empty() {
            TextBlock {
                first: self.end,
                ..TextBlock::default()
            }
        } else {
            self.tail.clone()
        };
        let blocks: Vec<Arc<TextBlock>> = self.blocks.iter().cloned().collect();
        let screen_lines: Vec<TextLine> = (0..screen.size().1)
            .map(|r| screen.row(r).map(TextLine::from_line).unwrap_or_default())
            .collect();
        CellText {
            first_line: first,
            blocks,
            tail: Arc::new(tail),
            screen_line: history_end,
            screen: Arc::new(screen_lines),
            caret: None,
            selection: None,
            title: screen.title().to_string(),
            view_line: None,
            columns: screen.size().0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::CellStyle;

    #[test]
    fn the_text_is_the_lines_joined_without_trailing_blanks() {
        let mut s = Screen::new(6, 2, 100);
        s.put(0, 0, "a世 b  ", &CellStyle::new());
        s.put(1, 1, "x", &CellStyle::new());
        let text = TextCache::default().publish(&s);
        assert_eq!(text.text(), "a世 b\n x");
        assert_eq!(text.visible_text(), "a世 b\n x");
        // `b` is the fourth character and in column 4.
        let line = text.text_line(0).unwrap();
        assert_eq!(line.column_of(3), 4);
        assert_eq!(line.index_of(4), 3);
        assert_eq!(line.slice(1, 4), "世 ");
        assert_eq!(text.offset(TextPoint::new(1, 1)), 6);
        assert_eq!(text.point(6), TextPoint::new(1, 1));
    }

    /// History kept from a wider grid is drawn clipped to the viewport's
    /// width, and its accessible value reads what is drawn (Astra r2 #6).
    #[test]
    fn the_visible_text_clips_history_to_the_current_width() {
        let mut s = Screen::new(8, 2, 100);
        s.put(0, 0, "abcdefgh", &CellStyle::new());
        s.scroll(0, 2, 1);
        s.put(0, 0, "abc世de", &CellStyle::new());
        s.scroll(0, 2, 1);
        s.resize(4, 2);
        let mut text = TextCache::default().publish(&s);
        text.set_view(text.screen_line() - 2);
        // A wide character the edge cuts is not drawn.
        assert_eq!(text.visible_text(), "abcd\nabc");
        // The whole text is unclipped: only the view is.
        assert!(text.text().contains("abcdefgh"));
    }

    /// The edge cuts a cluster by its width, not its last character's: a
    /// wide character with a combining mark is two cells (Astra r3 #5).
    #[test]
    fn the_visible_text_clips_a_wide_cluster_the_edge_splits() {
        let mut s = Screen::new(8, 2, 100);
        s.put(0, 0, "abc界\u{301}x", &CellStyle::new());
        s.scroll(0, 2, 1);
        s.put(0, 0, "ab界\u{301}x", &CellStyle::new());
        s.scroll(0, 2, 1);
        s.resize(4, 2);
        let mut text = TextCache::default().publish(&s);
        text.set_view(text.screen_line() - 2);
        // Split at the edge: left out. Whole before it: kept, mark and all.
        assert_eq!(text.visible_text(), "abc\nab界\u{301}");
    }

    /// A cluster made wide by a variation selector (`❤️`) is cut by the
    /// width it was drawn at (Astra r4 #2).
    #[test]
    fn the_visible_text_clips_a_cluster_by_its_drawn_width() {
        let mut s = Screen::new(8, 2, 100);
        s.put(0, 0, "abc❤\u{fe0f}", &CellStyle::new());
        s.scroll(0, 2, 1);
        s.put(0, 0, "ab❤\u{fe0f}", &CellStyle::new());
        s.scroll(0, 2, 1);
        s.resize(4, 2);
        let mut text = TextCache::default().publish(&s);
        text.set_view(text.screen_line() - 2);
        assert_eq!(text.visible_text(), "abc\nab❤\u{fe0f}");
    }

    #[test]
    fn history_blocks_are_shared_between_snapshots() {
        let mut s = Screen::new(8, 1, 10_000);
        let mut cache = TextCache::default();
        for i in 0..600 {
            s.put(0, 0, &format!("l{i}"), &CellStyle::new());
            s.scroll(0, 1, 1);
        }
        let a = cache.publish(&s);
        s.put(0, 0, "more", &CellStyle::new());
        s.scroll(0, 1, 1);
        let b = cache.publish(&s);
        assert!(Arc::ptr_eq(&a.blocks[0], &b.blocks[0]));
        assert_eq!(b.line(0), Some("l0"));
        assert_eq!(b.line(599), Some("l599"));
        assert_eq!(b.line(600), Some("more"));
        assert_eq!(b.line(601), Some(""));
        assert_eq!((b.first_line(), b.end_line()), (0, 602));
    }

    #[test]
    fn dropped_history_moves_the_first_line() {
        let mut s = Screen::new(8, 1, 300);
        let mut cache = TextCache::default();
        for i in 0..1000 {
            s.put(0, 0, &format!("l{i}"), &CellStyle::new());
            s.scroll(0, 1, 1);
            if i % 97 == 0 {
                cache.publish(&s);
            }
        }
        let t = cache.publish(&s);
        assert_eq!(t.first_line(), 700);
        for n in 700..1000 {
            assert_eq!(t.line(n), Some(format!("l{n}").as_str()), "line {n}");
        }
        assert_eq!(t.line(699), None);
        // Replacing the history starts again.
        s.clear_history();
        let t = cache.publish(&s);
        assert_eq!((t.first_line(), t.end_line()), (1000, 1001));
    }

    /// An emulator that reflows replaces the history with as many lines as
    /// it had: the line numbers stay, the text must not.
    #[test]
    fn a_replaced_history_is_read_again() {
        let mut s = Screen::new(8, 1, 100);
        let mut cache = TextCache::default();
        for i in 0..3 {
            s.put(0, 0, &format!("old{i}"), &CellStyle::new());
            s.scroll(0, 1, 1);
        }
        assert_eq!(cache.publish(&s).line(1), Some("old1"));
        let new =
            |t: &str| crate::protocol::CellLine::new(vec![(t.into(), CellStyle::new())], false);
        s.replace_history(vec![new("new0"), new("new1"), new("new2")]);
        let t = cache.publish(&s);
        assert_eq!((t.first_line(), t.end_line()), (0, 4));
        assert_eq!(t.line(1), Some("new1"));
        // A longer history moves the screen's line numbers up: the text
        // follows, screen and all.
        s.put(0, 0, "screen", &CellStyle::new());
        cache.publish(&s);
        s.replace_history((0..5).map(|i| new(&format!("re{i}"))).collect());
        let t = cache.publish(&s);
        assert_eq!((t.first_line(), t.end_line()), (0, 6));
        assert_eq!(t.line(4), Some("re4"));
        assert_eq!(t.line(5), Some("screen"));
    }

    /// The text shares the screen's history lines, and makes a block's
    /// text only when it is read.
    #[test]
    fn the_history_is_shared_and_its_text_made_when_read() {
        let mut s = Screen::new(8, 1, 1_000);
        let mut cache = TextCache::default();
        for i in 0..300 {
            s.put(0, 0, &format!("l{i}"), &CellStyle::new());
            s.scroll(0, 1, 1);
        }
        let t = cache.publish(&s);
        assert!(Arc::ptr_eq(
            &t.blocks[0].lines[7],
            s.history_line(7).unwrap()
        ));
        assert!(t.blocks[0].text.get().is_none(), "not read yet");
        assert_eq!(t.line(7), Some("l7"));
        assert!(t.blocks[0].text.get().is_some());
        // Restyling copies a shared line, and the next text lets go of the
        // old one.
        for i in 0..60 {
            let style = CellStyle::new().foreground(crate::protocol::Rgba::rgb(i, 0, 0));
            s.put(0, 0, "x", &style);
        }
        s.put(0, 0, "x", &CellStyle::new());
        assert!(s.compact_styles(4));
        let u = cache.publish(&s);
        assert!(!Arc::ptr_eq(
            &t.blocks[0].lines[7],
            s.history_line(7).unwrap()
        ));
        assert!(Arc::ptr_eq(
            &u.blocks[0].lines[7],
            s.history_line(7).unwrap()
        ));
        assert_eq!(u.line(7), Some("l7"));
    }
}
