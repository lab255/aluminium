//! What a log view shows, without a control: its lines, the rows they take,
//! which of them are in view, and what is selected.
//!
//! **Lines** are counted as the core counts them: each ends with `\n`, and a last
//! one without it is a line too, which the next text goes on with. They have
//! numbers that are never used again, so a place in the text
//! ([`TextPoint`]) stays on its text when lines are added or cut.
//!
//! **Rows** are all of one height. The font is monospaced, so how many rows a line
//! takes is counted, in columns. Only for characters outside ASCII is the width a
//! guess at first, and measured when their line comes into view
//! ([`Lines::settle`]).
//!
//! **The place of the reader** is the text at the top of the view, not a number of
//! rows. So it stays when lines are added or cut, when the width changes, and when
//! a guess above it was wrong. At the end of a log that follows there is no such
//! place: the end is shown, whatever comes.

use std::collections::{HashMap, VecDeque};
use std::ops::Range;

use aluminium_core::cells::screen::grapheme_width;
use aluminium_core::protocol::TextPoint;
use unicode_segmentation::UnicodeSegmentation;

mod reading;
pub(crate) mod selecting;

/// The columns from one tab stop to the next.
const TAB: f32 = 8.0;

/// What is less than this is no width, or no way to scroll.
const NOTHING: f64 = 0.01;

struct Line {
    /// Without its end.
    text: String,
    /// The rows of the log from its first line ever to this one.
    end: u64,
    laid: Laid,
}

/// Where the view begins: the row with this text, whichever it is by now.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    line: u64,
    /// The byte its row began with.
    at: usize,
    /// How much of the row is above the view.
    above: f64,
}

/// A row of the view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub line: u64,
    /// Its bytes in the line.
    pub bytes: Range<usize>,
}

/// What is drawn in one piece.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Part {
    /// Where it begins.
    pub column: f32,
    pub text: String,
    /// It is selected.
    pub chosen: bool,
}

pub(crate) struct Lines {
    lines: VecDeque<Line>,
    /// The number of the first line.
    first: u64,
    /// The rows of the lines that are gone.
    gone: u64,
    /// The last line waits for its end.
    partial: bool,
    /// 0: as many as come.
    max: usize,
    /// The columns of a row; `None`: a line is one row.
    wrap: Option<u32>,
    /// The rows in view.
    page: f64,
    follow_tail: bool,
    /// The user has not scrolled away from the end.
    following: bool,
    top: Place,
    /// From where to where it was made.
    selection: Option<(TextPoint, TextPoint)>,
    selecting: selecting::Selecting,
    widths: Widths,
}

/// The widths of what is not ASCII, in columns, as far as they were measured.
#[derive(Default)]
struct Widths(HashMap<Box<str>, f32>);

impl Widths {
    /// The width of `cluster` in column `x`, and whether it is known.
    fn of(&self, cluster: &str, x: f32) -> (f32, bool) {
        match cluster.as_bytes() {
            [b'\t'] => (TAB - x % TAB, true),
            [b' '..=b'~'] => (1.0, true),
            _ if cluster.chars().all(char::is_control) => (0.0, true),
            _ => match self.0.get(cluster) {
                Some(width) => (*width, true),
                None => (grapheme_width(cluster) as f32, false),
            },
        }
    }
}

/// How a line lies in rows.
#[derive(Default)]
struct Laid {
    /// The widest row, in columns.
    columns: f32,
    /// Its rows are counted with widths that are known.
    settled: bool,
    /// None for a short line of one row, as most are.
    more: Option<Box<More>>,
}

/// What is kept of a line that is long, so that nothing has to go through all of it
/// again.
#[derive(Default)]
struct More {
    /// Where each row begins but the first.
    starts: Vec<usize>,
    /// Places in a long row, by byte and by column. None if it is wrapped.
    marks: Vec<(usize, f32)>,
    /// Where to go on if the line gets longer.
    tail: Tail,
}

/// A place in a line that more text at its end does not change.
#[derive(Clone, Copy, Default)]
struct Tail {
    next: usize,
    /// The column there.
    x: f32,
    /// Where its row begins.
    start: usize,
    /// Where the row may end, the last one seen.
    may: usize,
    columns: f32,
}

/// A line with more bytes than this is long.
const LONG: usize = 256;
/// The bytes from one of a long row's marks to the next.
const APART: usize = 512;

impl Laid {
    fn rows(&self) -> u64 {
        1 + self.more.as_ref().map_or(0, |more| more.starts.len()) as u64
    }

    /// Where row `n` begins.
    fn start(&self, n: usize) -> usize {
        let start = || Some(self.more.as_ref()?.starts[n.checked_sub(1)?]);
        start().unwrap_or(0)
    }

    /// Its bytes, in the line `text`.
    fn row(&self, n: usize, text: &str) -> Range<usize> {
        let next = (self.more.as_ref()).and_then(|more| more.starts.get(n));
        self.start(n)..next.copied().unwrap_or(text.len())
    }

    /// Which row has byte `at`.
    fn row_of(&self, at: usize) -> usize {
        let more = self.more.as_ref();
        more.map_or(0, |more| more.starts.partition_point(|start| *start <= at))
    }

    /// The last place that is known in row `n` of those that `is_before` holds for:
    /// its byte and its column.
    fn known(&self, n: usize, is_before: impl Fn(&(usize, f32)) -> bool) -> (usize, f32) {
        let mark = || {
            let marks = &self.more.as_ref()?.marks;
            marks.get(marks.partition_point(is_before).checked_sub(1)?)
        };
        // A line with marks has one row.
        mark().copied().unwrap_or((self.start(n), 0.0))
    }
}

/// Whether `c` is a character of its own beside another one of these, whatever comes
/// before and after the two: no mark, no part of a flag, a syllable or a picture.
fn stands(c: char) -> bool {
    matches!(c,
        '\t' | ' '..='~'
        | '\u{c0}'..='\u{24f}' | '\u{400}'..='\u{481}' | '\u{48a}'..='\u{52f}'
        | '\u{2500}'..='\u{259f}'
        | '\u{3041}'..='\u{3096}' | '\u{30a1}'..='\u{30fa}' | '\u{3400}'..='\u{4dbf}'
        | '\u{4e00}'..='\u{9fff}' | '\u{ac00}'..='\u{d7a3}' | '\u{ff01}'..='\u{ff5e}')
}

/// `text` in rows of `wrap` columns. A row ends after a blank, or beside a wide
/// character, or, where a word is longer than a row, anywhere. Blanks that have no
/// room stay at the end of their row. `was`: how the line lay when it had only the
/// first part of `text`.
fn lay(text: &str, wrap: Option<u32>, widths: &Widths, was: Option<Laid>) -> Laid {
    let room = wrap.map_or(f32::INFINITY, |w| w.max(1) as f32);
    let (mut settled, mut more) = match was {
        Some(Laid {
            settled,
            more: Some(more),
            ..
        }) => (settled, *more),
        _ => {
            // A line with no character that needs a second look, and room for all.
            if text.len() as f32 <= room && text.bytes().all(|b| matches!(b, b' '..=b'~')) {
                return plain(text, wrap);
            }
            (true, More::default())
        }
    };
    let Tail {
        mut next,
        mut x,
        mut start,
        mut may,
        mut columns,
    } = more.tail;
    (more.starts).truncate(more.starts.partition_point(|at| *at <= start));
    (more.marks).truncate(more.marks.partition_point(|(at, _)| *at <= next));
    // The character before is one that stands.
    let mut stood = false;
    // The last character that had no room. A mark after it may make it another one.
    let mut over = None;
    while let Some(cluster) = cluster_at(text, next) {
        let first = cluster.chars().next().unwrap_or_default();
        let stand = stands(first) && cluster.len() == first.len_utf8();
        // Nothing later brings a row's end before this place.
        let is_final = over.is_none_or(|over| next > over);
        if stood && stand && is_final && (wrap.is_none() || may == next || may <= start) {
            more.tail = Tail {
                next,
                x,
                start,
                may,
                columns,
            };
            let last = more.marks.last().map_or(0, |(at, _)| *at);
            if wrap.is_none() && next - last >= APART {
                more.marks.push((next, x));
            }
        }
        let (width, known) = widths.of(cluster, x);
        settled &= known;
        let blank = matches!(cluster, " " | "\t");
        let wide = !blank && width > 1.5;
        if wide {
            may = next;
        }
        if !blank && next > start && f64::from(x + width - room) > NOTHING {
            over = Some(next);
            start = if may > start { may } else { next };
            more.starts.push(start);
            (x, next, may) = (0.0, start, start);
            stood = false;
            continue;
        }
        x += width;
        columns = columns.max(x.min(room));
        next += cluster.len();
        stood = stand;
        if blank || wide {
            may = next;
        }
    }
    let long = text.len() > LONG || !more.starts.is_empty();
    Laid {
        columns,
        settled,
        more: long.then(|| more.into()),
    }
}

/// The same for a line in which each byte has a column, and all have room in one row.
fn plain(text: &str, wrap: Option<u32>) -> Laid {
    let (columns, last) = (text.len() as f32, text.len().saturating_sub(1));
    let more = || {
        let next = match wrap {
            Some(_) => text[..last].rfind(' ').map_or(0, |at| at + 1),
            None => last,
        };
        let marks = match wrap {
            Some(_) => 0,
            None => last / APART,
        };
        More {
            starts: Vec::new(),
            marks: (1..=marks)
                .map(|n| (n * APART, (n * APART) as f32))
                .collect(),
            tail: Tail {
                next,
                x: next as f32,
                start: 0,
                may: next,
                columns: next as f32,
            },
        }
    };
    Laid {
        columns,
        settled: true,
        more: (text.len() > LONG).then(|| more().into()),
    }
}

/// The same for a line that waits to be settled: as long as one width in it is a
/// guess, all are. So its rows stay what they were counted as, also when another
/// line has one of its characters measured.
fn lay_once(text: &str, wrap: Option<u32>, widths: &Widths, was: Option<Laid>) -> Laid {
    let guesses = Widths::default();
    match was.filter(|was| was.more.is_some()) {
        Some(was) if !was.settled => lay(text, wrap, &guesses, Some(was)),
        was => {
            let laid = lay(text, wrap, widths, was);
            match laid.settled {
                true => laid,
                false => Laid {
                    settled: false,
                    ..lay(text, wrap, &guesses, None)
                },
            }
        }
    }
}

/// What is one character to the eye, at byte `at`.
fn cluster_at(text: &str, at: usize) -> Option<&str> {
    let rest = &text[at..];
    match rest.as_bytes() {
        [] => None,
        // No mark can follow: the usual case, and the quick one.
        [b'\t' | b' '..=b'~', next, ..] if next.is_ascii() => Some(&rest[..1]),
        [_] => Some(rest),
        _ => rest.graphemes(true).next(),
    }
}

impl Default for Lines {
    fn default() -> Self {
        Self {
            lines: VecDeque::new(),
            first: 0,
            gone: 0,
            partial: false,
            max: 0,
            wrap: None,
            page: 0.0,
            follow_tail: true,
            following: true,
            top: Place {
                line: 0,
                at: 0,
                above: 0.0,
            },
            selection: None,
            selecting: Default::default(),
            widths: Widths::default(),
        }
    }
}

impl Lines {
    // --- what comes from the app ---------------------------------------------

    /// `text` after all that is there, and the oldest lines go that are too many.
    pub fn append(&mut self, text: &str) {
        let mut text = text;
        let lines = text.split_inclusive('\n').count();
        if self.max > 0 && lines > self.max {
            // Lines that would go at once: they are only counted.
            let before = (text.split_inclusive('\n').take(lines - self.max))
                .map(str::len)
                .sum();
            let partial = u64::from(self.partial);
            self.first += (self.lines.len() + lines - self.max) as u64 - partial;
            self.gone = self.end();
            self.lines.clear();
            self.partial = false;
            self.went();
            text = &text[before..];
        }
        for piece in text.split_inclusive('\n') {
            let (piece, ends) = match piece.strip_suffix('\n') {
                Some(piece) => (piece, true),
                None => (piece, false),
            };
            let was = match self.partial {
                true => self.lines.pop_back().map(|line| (line.text, line.laid)),
                false => None,
            };
            let (mut line, laid) = match was {
                Some((line, laid)) => (line, Some(laid)),
                None => (String::new(), None),
            };
            line.push_str(piece);
            // One end of a line, as Windows writes it.
            if ends && line.ends_with('\r') {
                line.pop();
            }
            self.push(line, laid);
            self.partial = !ends;
        }
        self.cut();
    }

    /// Nothing is left of what was there, and a log that does not follow is at its
    /// start.
    pub fn replace(&mut self, text: &str) {
        self.first += self.lines.len() as u64;
        self.gone = self.end();
        self.lines.clear();
        self.partial = false;
        self.selection = None;
        self.selecting = Default::default();
        self.top = self.start();
        self.append(text);
    }

    pub fn set_max(&mut self, max: u32) {
        self.max = max as usize;
        self.cut();
    }

    pub fn set_follow_tail(&mut self, on: bool) {
        self.top = self.place(self.top());
        self.follow_tail = on;
    }

    /// `was`: how the first part of it lay.
    fn push(&mut self, text: String, was: Option<Laid>) {
        let laid = lay_once(&text, self.wrap, &self.widths, was);
        self.lines.push_back(Line {
            text,
            end: self.end() + laid.rows(),
            laid,
        });
    }

    fn cut(&mut self) {
        let more = self.lines.len().saturating_sub(self.max);
        if self.max == 0 || more == 0 {
            return;
        }
        self.gone = self.lines[more - 1].end;
        self.lines.drain(..more);
        self.first += more as u64;
        self.went();
        self.hold();
    }

    /// The lines before the first one are gone.
    fn went(&mut self) {
        let start = self.start();
        if self.top.line < self.first {
            self.top = start;
        }
        // What is left of a selection stays selected.
        let first = TextPoint::new(self.first, 0);
        self.selection = (self.selection)
            .map(|(from, to)| (from.max(first), to.max(first)))
            .filter(|(from, to)| from != to);
        self.selecting.cut(first);
    }

    // --- what comes from the view --------------------------------------------

    /// The columns of a row, and the rows in view.
    pub fn resize(&mut self, wrap: Option<u32>, page: f64) {
        self.page = page.max(0.0);
        if wrap != self.wrap {
            self.wrap = wrap;
            self.lay_all();
        }
        self.hold();
    }

    /// Another font: nothing that was measured holds.
    pub fn forget_widths(&mut self) {
        self.widths = Widths::default();
        self.lay_all();
        self.hold();
    }

    fn lay_all(&mut self) {
        let mut end = self.gone;
        for line in &mut self.lines {
            line.laid = lay_once(&line.text, self.wrap, &self.widths, None);
            end += line.laid.rows();
            line.end = end;
        }
    }

    /// Measure what in view is not ASCII, each width once: `measure` gives it in
    /// columns. The text at the top of the view stays there.
    pub fn settle(&mut self, mut measure: impl FnMut(&str) -> f32) {
        while self.settle_next(&mut measure) {
            self.hold();
        }
    }

    /// The first line in view with a guess in it; false: there is none. Another may
    /// come into view then, so this is asked until it says so.
    fn settle_next(&mut self, measure: &mut impl FnMut(&str) -> f32) -> bool {
        let Some(at) = self.in_view().find(|at| !self.lines[*at].laid.settled) else {
            return false;
        };
        let text = std::mem::take(&mut self.lines[at].text);
        for cluster in text.graphemes(true) {
            if !self.widths.of(cluster, 0.0).1 {
                self.widths.0.insert(cluster.into(), measure(cluster));
            }
        }
        let mut laid = lay(&text, self.wrap, &self.widths, None);
        laid.settled = true;
        let (was, now) = (self.lines[at].end, self.before(at) + laid.rows());
        self.lines[at] = Line {
            text,
            end: now,
            laid,
        };
        if was != now {
            for line in self.lines.range_mut(at + 1..) {
                line.end = line.end - was + now;
            }
        }
        true
    }

    /// The user scrolled by `rows`, up if it is less than 0: from the text that they
    /// see, also if what comes into view takes more rows than was guessed.
    pub fn scroll_by(&mut self, rows: f64, mut measure: impl FnMut(&str) -> f32) {
        let from = self.place(self.top());
        loop {
            self.scroll_to(self.rows_to(from) + rows);
            if !self.settle_next(&mut measure) {
                return;
            }
        }
    }

    /// The user went to another place, by the bar or a key: `top` rows are above the
    /// view.
    pub fn scroll_to(&mut self, top: f64) {
        let top = top.clamp(0.0, self.most());
        self.selecting.scrolled();
        self.following = self.most() - top < NOTHING;
        self.top = self.place(top);
    }

    /// The rows that there is room for.
    pub fn page(&self) -> f64 {
        self.page
    }

    // --- rows ----------------------------------------------------------------

    /// The rows of all lines.
    pub fn rows(&self) -> u64 {
        self.end() - self.gone
    }

    /// The columns of the widest row.
    pub fn columns(&self) -> f32 {
        self.lines
            .iter()
            .map(|line| line.laid.columns)
            .fold(0.0, f32::max)
    }

    /// The rows above the view.
    pub fn top(&self) -> f64 {
        match self.follows() {
            true => self.most(),
            false => self.rows_to(self.top).min(self.most()),
        }
    }

    /// The first row of the view, and the rows in it, with those of which a part is
    /// in view.
    pub fn view(&self) -> (u64, Vec<Row>) {
        let top = self.top();
        let (from, to) = (top.floor() as u64, (top + self.page).ceil() as u64);
        let mut rows = Vec::new();
        for at in self.in_view() {
            let line = &self.lines[at];
            let first = self.before(at) - self.gone;
            let seen = from.max(first)..to.min(first + line.laid.rows());
            rows.extend(seen.map(|n| Row {
                line: self.first + at as u64,
                bytes: line.laid.row((n - first) as usize, &line.text),
            }));
        }
        (from, rows)
    }

    /// The end of the log is shown, whatever comes.
    pub fn follows(&self) -> bool {
        self.follow_tail && self.following
    }

    fn start(&self) -> Place {
        Place {
            line: self.first,
            at: 0,
            above: 0.0,
        }
    }

    /// The most rows that can be above the view.
    pub fn most(&self) -> f64 {
        (self.rows() as f64 - self.page).max(0.0)
    }

    /// No place past the end.
    fn hold(&mut self) {
        if self.rows_to(self.top) > self.most() {
            self.top = self.place(self.most());
        }
    }

    /// The rows from the first line ever to the last one.
    fn end(&self) -> u64 {
        self.lines.back().map_or(self.gone, |line| line.end)
    }

    /// The same to the line at index `at`, without it.
    fn before(&self, at: usize) -> u64 {
        match at.checked_sub(1).and_then(|last| self.lines.get(last)) {
            Some(line) => line.end,
            None => self.gone,
        }
    }

    fn index(&self, line: u64) -> usize {
        line.saturating_sub(self.first) as usize
    }

    fn in_view(&self) -> Range<usize> {
        let top = self.top();
        let (from, to) = (top.floor() as u64, (top + self.page).ceil() as u64);
        let first = (self.lines).partition_point(|line| line.end - self.gone <= from);
        let end = (self.lines).partition_point(|line| line.end - self.gone < to);
        first..(end + 1).min(self.lines.len()).max(first)
    }

    /// The place with `top` rows above it.
    fn place(&self, top: f64) -> Place {
        let row = top.floor() as u64;
        let at = (self.lines).partition_point(|line| line.end - self.gone <= row);
        let Some(line) = self.lines.get(at) else {
            return self.start();
        };
        let inside = (row + self.gone - self.before(at)) as usize;
        Place {
            line: self.first + at as u64,
            at: line.laid.start(inside),
            above: top.fract(),
        }
    }

    fn rows_to(&self, place: Place) -> f64 {
        let at = self.index(place.line);
        let inside = self.row_of(at, place.at);
        (self.before(at) - self.gone) as f64 + inside as f64 + place.above
    }

    /// Which row of its line has byte `byte`.
    fn row_of(&self, at: usize, byte: usize) -> usize {
        let line = self.lines.get(at);
        line.map_or(0, |line| line.laid.row_of(byte))
    }
}

/// The text.
impl Lines {
    /// The text of a line, without its end.
    pub fn line(&self, line: u64) -> Option<&str> {
        let at = line.checked_sub(self.first)?;
        Some(&self.lines.get(at as usize)?.text)
    }

    /// All of it, as it came.
    pub fn text(&self) -> String {
        let mut all = String::new();
        for (i, line) in self.lines.iter().enumerate() {
            all.push_str(&line.text);
            if i + 1 < self.lines.len() || !self.partial {
                all.push('\n');
            }
        }
        all
    }

    /// The last place in `row` that is known without going through it, of those that
    /// `is_before` holds for: its byte in the line, and its column.
    fn known(&self, row: &Row, is_before: impl Fn(&(usize, f32)) -> bool) -> (usize, f32) {
        match self.lines.get(self.index(row.line)) {
            Some(line) => (line.laid).known(line.laid.row_of(row.bytes.start), is_before),
            None => (row.bytes.start, 0.0),
        }
    }

    /// What there is to draw of a row in these columns: each piece with the column it
    /// begins in. A tab is the blanks up to its stop, and where that is between two
    /// columns another piece begins, and another where the selection begins or ends.
    /// Characters that have no picture are left out.
    pub fn drawn(&self, row: &Row, columns: Range<f32>) -> Vec<Part> {
        let marked = self.marked_bytes(row).unwrap_or_default();
        let text = self.line(row.line).and_then(|t| t.get(..row.bytes.end));
        let (mut next, mut x) = self.known(row, |(_, x)| *x <= columns.start);
        let mut pieces = Vec::<Part>::new();
        let mut goes_on = false;
        while let Some(cluster) = text.and_then(|text| cluster_at(text, next)) {
            let (width, _) = self.widths.of(cluster, x);
            let (from, to) = (x, x + width);
            let chosen = marked.contains(&next);
            (x, next) = (to, next + cluster.len());
            if to <= columns.start || width == 0.0 {
                continue;
            }
            if from >= columns.end {
                break;
            }
            if !goes_on || pieces.last().is_some_and(|piece| piece.chosen != chosen) {
                pieces.push(Part {
                    column: from,
                    text: String::new(),
                    chosen,
                });
            }
            goes_on = cluster != "\t" || from.fract() == 0.0;
            if let Some(Part { text: piece, .. }) = pieces.last_mut() {
                match cluster {
                    "\t" if !goes_on => {}
                    "\t" => piece.extend(std::iter::repeat_n(' ', width as usize)),
                    _ => piece.push_str(cluster),
                }
            }
        }
        pieces.retain(|piece| !piece.text.trim_end().is_empty());
        pieces
    }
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

    fn texts(log: &Lines) -> Vec<&str> {
        log.numbers().map(|n| log.line(n).unwrap()).collect()
    }

    /// The rows in view, as text.
    fn seen(log: &Lines) -> Vec<&str> {
        let rows = log.view().1.into_iter();
        rows.map(|row| &log.line(row.line).unwrap()[row.bytes])
            .collect()
    }

    fn numbered(lines: Range<usize>) -> String {
        lines.map(|n| format!("line {n}\n")).collect()
    }

    #[test]
    fn a_row_is_drawn_in_pieces() {
        let text = "ab\tc\u{1b}d\n\u{65e5}\tx\n\n\t \t\n0123456789\n";
        let mut log = log(None, 9.0, text);
        let drawn = |log: &Lines, n: usize, from: f32, to: f32| {
            let rows = log.view().1;
            let pieces = log.drawn(&rows[n], from..to);
            pieces
                .into_iter()
                .map(|part| {
                    let (x, t) = (part.column, part.text);
                    format!("{x}{t}{}", if part.chosen { "*" } else { "" })
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(drawn(&log, 0, 0.0, 99.0), ["0ab      cd"]);
        // After a width between two columns the stop is a place of its own.
        log.settle(|_| 1.7);
        assert_eq!(drawn(&log, 1, 0.0, 99.0), ["0\u{65e5}", "8x"]);
        assert!(drawn(&log, 2, 0.0, 99.0).is_empty());
        assert!(drawn(&log, 3, 0.0, 99.0).is_empty());
        // Only what shows of a long row.
        assert_eq!(drawn(&log, 4, 2.0, 5.0), ["2234"]);
        // What is selected, apart.
        log.select(at(0, 1), at(4, 4));
        assert_eq!(drawn(&log, 0, 0.0, 99.0), ["0a", "1b      cd*"]);
        assert_eq!(drawn(&log, 4, 0.0, 99.0), ["00123*", "4456789"]);
        log.select(at(0, 1), at(0, 1));
        assert_eq!(log.text(), text);
        log.append("x");
        assert_eq!(log.text(), format!("{text}x"));
    }

    fn at(line: u64, character: u32) -> TextPoint {
        TextPoint::new(line, character)
    }

    #[test]
    fn lines_are_counted_as_the_core_counts_them() {
        for (pieces, want) in [
            (&["a\nb\n"][..], &["a", "b"][..]),
            (&["a\nb"], &["a", "b"]),
            (&["a", "b\n", "c"], &["ab", "c"]),
            (&["a", "\n", "\n"], &["a", ""]),
            (&["a\r\nb\r", "\nc"], &["a", "b", "c"]),
            (&["", "a", ""], &["a"]),
        ] {
            let mut log = Lines::default();
            pieces.iter().for_each(|piece| log.append(piece));
            assert_eq!(texts(&log), want, "{pieces:?}");
        }
    }

    #[test]
    fn the_oldest_lines_go() {
        let mut log = log(None, 2.0, "");
        log.set_max(3);
        log.append(&numbered(0..5));
        assert_eq!(texts(&log), ["line 2", "line 3", "line 4"]);
        assert_eq!((log.numbers(), log.rows()), (2..5, 3));
        // The line without an end is one of them, and goes on.
        log.append("li");
        log.append("ne 5");
        assert_eq!(texts(&log), ["line 3", "line 4", "line 5"]);
        log.set_max(1);
        assert_eq!(texts(&log), ["line 5"]);
        log.append("!\n");
        assert_eq!(texts(&log), ["line 5!"]);
        // Its number is not used again.
        log.replace("new\n");
        assert_eq!((texts(&log), log.numbers()), (vec!["new"], 6..7));
    }

    #[test]
    fn a_line_lies_in_rows() {
        for (text, want) in [
            ("", &[""][..]),
            ("one two", &["one two"]),
            ("one two three", &["one two ", "three"]),
            // The blanks past the edge are in no row of their own.
            ("one two8   three", &["one two8   ", "three"]),
            ("abcdefghijklmnopqr", &["abcdefgh", "ijklmnop", "qr"]),
            ("ab cdefghijklm", &["ab ", "cdefghij", "klm"]),
            // To the next stop, and a letter has no room after it.
            ("a\tb", &["a\t", "b"]),
            // Two columns each, and a row may end beside them.
            ("ab漢字漢字", &["ab漢字漢", "字"]),
            ("a漢字漢字", &["a漢字漢", "字"]),
            // A mark goes with its letter, a control character has no width.
            ("abcdefge\u{301}x", &["abcdefge\u{301}", "x"]),
            ("\u{1b}abcdefgh", &["\u{1b}abcdefgh"]),
        ] {
            let log = log(Some(8), 10.0, text);
            let want: &[&str] = if text.is_empty() { &[] } else { want };
            assert_eq!(seen(&log), want, "{text:?}");
            assert_eq!(log.rows(), want.len() as u64, "{text:?}");
            let whole = super::tests::log(None, 10.0, text);
            assert_eq!(whole.rows(), want.len().min(1) as u64, "{text:?}");
        }
    }

    #[test]
    fn a_character_wider_than_a_row_has_one() {
        assert_eq!(seen(&log(Some(1), 9.0, "漢a字")), ["漢", "a", "字"]);
        assert_eq!(seen(&log(Some(0), 9.0, "ab")), ["a", "b"]);
    }

    #[test]
    fn the_widest_row() {
        let mut log = log(None, 2.0, "abc\n\tde\n漢\n");
        assert_eq!(log.columns(), 10.0);
        log.set_max(1);
        assert_eq!(log.columns(), 2.0);
    }

    #[test]
    fn the_end_is_shown_until_the_user_scrolls_away() {
        let mut log = log(None, 2.5, &numbered(0..10));
        assert_eq!(log.top(), 7.5);
        assert_eq!(seen(&log), ["line 7", "line 8", "line 9"]);
        log.append(&numbered(10..11));
        assert_eq!(log.top(), 8.5);
        log.scroll_to(4.25);
        log.append(&numbered(11..12));
        assert_eq!(log.top(), 4.25);
        assert_eq!(seen(&log), ["line 4", "line 5", "line 6"]);
        // Back at the end it follows again.
        log.scroll_to(99.0);
        log.append(&numbered(12..13));
        assert_eq!(log.top(), 10.5);
        // A narrower view is still at the end.
        log.resize(Some(3), 2.0);
        assert_eq!(seen(&log), ["e ", "12"]);
    }

    #[test]
    fn one_that_does_not_follow_stays_where_it_is() {
        let mut log = Lines::default();
        log.set_follow_tail(false);
        log.resize(None, 2.0);
        log.append(&numbered(0..10));
        assert_eq!(log.top(), 0.0);
        // The user has not scrolled away, so the end is shown from now on.
        log.set_follow_tail(true);
        assert_eq!(log.top(), 8.0);
        log.set_follow_tail(false);
        log.append(&numbered(10..12));
        assert_eq!(log.top(), 8.0);
        log.replace(&numbered(0..10));
        assert_eq!(log.top(), 0.0);
    }

    #[test]
    fn the_reader_stays_where_they_are() {
        let mut log = log(Some(20), 3.0, &numbered(0..10));
        log.set_max(10);
        log.scroll_to(5.5);
        // Two go above, two come below.
        log.append(&numbered(10..12));
        assert_eq!((log.top(), seen(&log)[0]), (3.5, "line 5"));
        // Every line has two rows now: the same text is at the top.
        log.resize(Some(5), 3.0);
        assert_eq!((log.top(), seen(&log)[0]), (6.5, "line "));
        log.resize(Some(20), 3.0);
        assert_eq!(log.top(), 3.5);
        // Their line goes: the first that is left.
        log.append(&numbered(12..20));
        assert_eq!((log.top(), seen(&log)[0]), (0.0, "line 10"));
    }

    /// And in the middle of a long line, back and forth.
    #[test]
    fn the_reader_stays_in_a_long_line() {
        let long: String = (0..40).map(|n| format!("word{n:02} ")).collect();
        let mut log = log(Some(14), 4.0, &format!("first\n{long}\nlast\n"));
        log.scroll_to(11.0);
        assert_eq!(seen(&log)[0], "word20 word21 ");
        for (wrap, top) in [
            (21, "word18 word19 word20 "),
            (7, "word20 "),
            (14, "word20 word21 "),
        ] {
            log.resize(Some(wrap), 4.0);
            assert_eq!(seen(&log)[0], top);
        }
        log.resize(None, 1.0);
        assert_eq!((log.top(), log.rows()), (1.0, 3));
    }

    /// There is no place past the end, where a view that got taller is.
    #[test]
    fn a_taller_view_shows_no_more_than_there_is() {
        let mut log = log(None, 2.0, &numbered(0..10));
        log.scroll_to(7.0);
        log.resize(None, 6.0);
        assert_eq!(log.top(), 4.0);
        // The user did not scroll there, so it does not follow.
        log.append(&numbered(10..12));
        assert_eq!(log.top(), 4.0);
        log.resize(None, 40.0);
        assert_eq!((log.top(), seen(&log).len()), (0.0, 12));
    }

    #[test]
    fn a_wrong_guess_does_not_move_the_reader() {
        // Guessed at two columns each, and they have three.
        let text: String = (0..30).map(|n| format!("漢漢漢漢 {n}\n")).collect();
        let mut log = log(Some(12), 3.0, &text);
        assert_eq!(log.rows(), 30);
        log.scroll_to(20.5);
        let asked = std::cell::RefCell::new(Vec::new());
        let mut measure = |cluster: &str| {
            asked.borrow_mut().push(cluster.to_owned());
            3.0
        };
        log.settle(&mut measure);
        // Only what is in view has its rows by what was measured.
        assert_eq!((log.top(), log.rows()), (20.5, 32));
        assert_eq!(seen(&log), ["漢漢漢漢 ", "20", "漢漢漢漢 ", "21"]);
        // Up, a row at a time: the row that was the first is the second.
        for _ in 0..25 {
            let before = seen(&log)[0].to_owned();
            let was = log.top();
            log.scroll_by(-1.0, &mut measure);
            let now = seen(&log);
            assert!(now[1] == before || was < 1.0, "{before} {now:?}");
        }
        assert_eq!(*asked.borrow(), ["漢"]);
        // What comes now needs no guess.
        log.append("漢漢漢漢漢\n");
        let rows = log.rows();
        log.scroll_to(f64::MAX);
        log.settle(&mut measure);
        assert!(log.rows() >= rows);
        assert_eq!(*asked.borrow(), ["漢"]);
        log.forget_widths();
        log.settle(|_| 2.0);
        assert_eq!(log.rows(), 31);
    }

    #[test]
    fn a_guess_at_the_end_keeps_the_end_in_view() {
        let text: String = (0..9).map(|_| "漢漢漢漢\n").collect();
        let mut log = log(Some(8), 2.0, &text);
        log.settle(|_| 4.0);
        assert_eq!(log.top(), log.rows() as f64 - 2.0);
        assert_eq!(seen(&log), ["漢漢", "漢漢"]);
        let all: Vec<bool> = log.lines.iter().map(|line| line.laid.settled).collect();
        assert_eq!(all.iter().filter(|settled| **settled).count(), 2);
    }

    #[test]
    fn a_selection_stays_on_its_text() {
        let mut log = log(Some(4), 2.0, &numbered(0..10));
        log.set_max(10);
        // Made upwards.
        log.select(at(6, 2), at(4, 1));
        log.append(&numbered(10..13));
        assert_eq!(log.selection(), Some((at(6, 2), at(4, 1))));
        log.resize(None, 5.0);
        assert_eq!(log.selection(), Some((at(6, 2), at(4, 1))));
        // What is left of it, and then nothing.
        log.append(&numbered(13..15));
        assert_eq!(log.selection(), Some((at(6, 2), at(5, 0))));
        log.append(&numbered(15..17));
        assert_eq!(log.selection(), None);

        log.select_all();
        assert_eq!(log.selection(), Some((at(7, 0), at(16, 7))));
        // More text is not selected with it.
        log.append("more");
        assert_eq!(log.selection(), Some((at(8, 0), at(16, 7))));
        log.select(at(9, 99), at(9, 3));
        assert_eq!(log.selection(), Some((at(9, 6), at(9, 3))));
        log.select(at(9, 3), at(9, 3));
        assert_eq!(log.selection(), None);
        log.select_all();
        log.replace("");
        log.select_all();
        assert_eq!(log.selection(), None);
    }

    /// Whatever happened, the rows are those of a log made anew, and the text at the
    /// top is the one the user scrolled to.
    /// The first line in view tells the width of a character that the others have too.
    #[test]
    fn what_one_line_learns_leaves_the_rows_of_another() {
        let text = "\u{2714}\u{2714}\u{2714}\u{2714}\n".repeat(50);
        let mut log = log(Some(4), 3.0, &text);
        log.scroll_to(0.0);
        // Two in a row, not four as guessed.
        log.settle(|_| 2.0);
        assert!(log.rows() < 100);
        for row in 0..log.rows() {
            log.scroll_to(row as f64);
            assert_eq!(log.view().1.len(), 3);
        }
        for _ in 0..60 {
            log.scroll_by(-2.0, |_| 2.0);
        }
        assert_eq!(log.top(), 0.0);
    }

    /// Every place that is kept of `line` is where going through it from its start
    /// comes to.
    fn is_as_laid_at_once(log: &Lines, line: &Line, what: &str) {
        // As long as it waits, all its widths are guesses.
        let guesses = Widths::default();
        let widths = match line.laid.settled {
            true => &log.widths,
            false => &guesses,
        };
        let anew = lay(&line.text, log.wrap, widths, None);
        assert_eq!(line.laid.columns, anew.columns, "{what}");
        assert_eq!(line.laid.rows(), anew.rows(), "{what}");
        for n in 0..anew.rows() as usize {
            assert_eq!(line.laid.start(n), anew.start(n), "{what}");
        }
        let marks = line.laid.more.iter().flat_map(|more| &more.marks);
        let (mut at, mut x) = (0, 0f32);
        for mark in marks {
            while at < mark.0 {
                let cluster = cluster_at(&line.text, at).unwrap();
                x += widths.of(cluster, x).0;
                at += cluster.len();
            }
            assert_eq!(*mark, (at, x), "{what}");
        }
    }

    /// A line that comes in pieces, cut at any place: inside a word, between a letter
    /// and its mark, in the middle of a flag or of a picture made of several.
    #[test]
    fn a_line_that_grows_lies_as_one_that_came_whole() {
        let mut seed = 3u64;
        let mut below = move |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) % n
        };
        let parts = [
            "a",
            "word",
            " ",
            "  ",
            "\t",
            "e",
            "\u{301}",
            "\u{fe0f}",
            "\u{200d}",
            "\u{1f468}",
            "\u{1f680}",
            "\u{1f1e9}",
            "\u{1f1ea}",
            "\u{6f22}",
            "\u{304b}",
            "\u{3099}",
            "\u{1100}",
            "\u{1161}",
            "\u{ac00}",
            "\u{11a8}",
            "\u{2588}",
            "{\"key\":1},",
            "\u{1b}[0m",
            "\r",
            "longer-than-a-row-of-the-log",
        ];
        let width = |cluster: &str| 1.0 + cluster.len() as f32 / 4.0;
        for wrap in [None, Some(7), Some(20)] {
            for learn in [false, true] {
                let mut log = log(wrap, 3.0, "");
                for turn in 0..3000 {
                    log.append(parts[below(parts.len() as u64) as usize]);
                    let what = format!("{wrap:?} {learn} {turn}");
                    if learn && below(40) == 0 {
                        log.settle(width);
                    }
                    if turn % 50 < 3 {
                        is_as_laid_at_once(&log, &log.lines[0], &what);
                    }
                }
                assert!(log.lines[0].text.len() > 5000);
                log.append("\n");
                is_as_laid_at_once(&log, &log.lines[0], "its end");
            }
        }
    }

    /// From any place the same is drawn, and found, as when all of the row is gone
    /// through.
    #[test]
    fn a_long_row_is_the_same_from_its_marks() {
        let text = "12345 \u{6f22}\tword{\"k\":[\u{1f680}]}, ".repeat(400);
        let mut log = log(None, 2.0, &text);
        log.settle(|_| 1.7);
        let row = log.view().1[0].clone();
        assert!(log.lines[0].laid.more.as_ref().unwrap().marks.len() > 20);
        let all = log.drawn(&row, 0.0..f32::INFINITY);
        // As if it had none.
        let bare = |log: &mut Lines| {
            let more = log.lines[0].laid.more.as_mut().unwrap();
            std::mem::take(&mut more.marks)
        };
        let places: Vec<f32> = (0..90).map(|n| n as f32 * 131.3).collect();
        let look = |log: &Lines| -> Vec<_> {
            (places.iter())
                .map(|at| (log.drawn(&row, *at..at + 40.0), log.hit(0.0, *at)))
                .collect()
        };
        let with = look(&log);
        bare(&mut log);
        assert_eq!(with, look(&log));
        assert_eq!(all, log.drawn(&row, 0.0..f32::INFINITY));
    }

    /// Lines that would go at once are not laid, and all is as if they had been.
    #[test]
    fn more_lines_than_there_is_room_for() {
        for (before, text) in [
            ("", numbered(0..50)),
            ("one\ntwo", numbered(0..50)),
            ("one\ntwo\n", numbered(0..50) + "rest"),
            ("one", numbered(0..3) + "rest"),
            ("one", "\n\n\n\n".into()),
        ] {
            let mut whole = Lines::default();
            whole.resize(Some(4), 2.0);
            whole.set_max(3);
            whole.append(before);
            whole.select_all();
            whole.append(&text);
            // One at a time.
            let mut slow = Lines::default();
            slow.resize(Some(4), 2.0);
            slow.set_max(3);
            slow.append(before);
            slow.select_all();
            for piece in text.split_inclusive('\n') {
                slow.append(piece);
            }
            assert_eq!(whole.text(), slow.text(), "{before:?}");
            assert_eq!(whole.numbers(), slow.numbers(), "{before:?}");
            assert_eq!(whole.selection(), slow.selection(), "{before:?}");
            assert_eq!(whole.view(), slow.view(), "{before:?}");
            assert_eq!(whole.rows(), slow.rows(), "{before:?}");
        }
    }

    #[test]
    fn many_changes_agree_with_a_log_made_anew() {
        let mut seed = 7u64;
        let mut below = move |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) % n
        };
        let words = ["a", "漢字", "longer-word", "\t", "x y", "e\u{301}", "🎉"];
        let width = |cluster: &str| 1.0 + cluster.len() as f32 / 4.0;
        let mut log = Lines::default();
        let (mut reading, mut checked) = (None, 0);
        for turn in 0..3000 {
            match below(8) {
                0 => log.resize([None, Some(5), Some(13), Some(40)][below(4) as usize], 4.5),
                1 => {
                    log.scroll_to(below(log.rows() + 1) as f64);
                    reading = log.view().1.first().cloned();
                }
                2 => log.set_max(1 + below(60) as u32),
                3 => log.settle(width),
                4 => {
                    log.scroll_by(below(9) as f64 - 4.0, width);
                    reading = log.view().1.first().cloned();
                }
                _ => {
                    let text = (0..below(12)).map(|_| words[below(7) as usize]);
                    let mut text = text.collect::<Vec<_>>().join(" ");
                    if below(4) > 0 {
                        text.push('\n');
                    }
                    log.append(&text);
                }
            }
            let mut end = log.gone;
            for line in &log.lines {
                end += line.laid.rows();
                assert_eq!(line.end, end, "turn {turn}");
                is_as_laid_at_once(&log, line, &format!("turn {turn}"));
            }
            assert!(log.top() <= log.most() + NOTHING, "turn {turn}");
            // At the end of the log the reader's text may not be the first.
            if log.most() - log.top() < NOTHING {
                reading = None;
            }
            let there = |row: &Row| log.numbers().contains(&row.line);
            if let Some(row) = reading.clone().filter(there) {
                let first = log.view().1[0].clone();
                assert_eq!(first.line, row.line, "turn {turn}");
                let inside = first.bytes.contains(&row.bytes.start);
                let whole = log.line(row.line) == Some("");
                assert!(inside || whole, "turn {turn}: {first:?} {row:?}");
                checked += 1;
            }
        }
        assert!(checked > 300, "{checked}");
    }
}
