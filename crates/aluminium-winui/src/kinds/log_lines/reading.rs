//! The text of a log for assistive technology: all of it, not only what is in view.
//! Its lines are those of the log, however many rows each has: so they are for a
//! triple click and for Copy.

use std::ops::Range;

use aluminium_core::protocol::TextPoint;
use aluminium_windows::text_ranges::TextLines;

use super::Lines;

impl TextLines for Lines {
    fn each(&self, line: &mut dyn FnMut(u64, &str, bool)) {
        for (number, one) in (self.first..).zip(&self.lines) {
            line(number, &one.text, false);
        }
    }

    fn line(&self, n: u64) -> Option<&str> {
        Lines::line(self, n)
    }

    fn first_line(&self) -> u64 {
        self.first
    }

    /// It draws none. This is where a selection with the keyboard would go on or begin.
    fn caret(&self) -> Option<TextPoint> {
        Some(self.head_point())
    }

    fn selection(&self) -> Option<(TextPoint, TextPoint)> {
        self.selection
    }
}

impl Lines {
    /// The first and the last place of the text in view.
    pub fn seen(&self) -> (TextPoint, TextPoint) {
        let (_, rows) = self.view();
        match (rows.first(), rows.last()) {
            (Some(first), Some(last)) => (
                self.point(first.line, first.bytes.start),
                self.point(last.line, last.bytes.end),
            ),
            _ => {
                let start = self.inside(TextPoint::new(0, 0));
                (start, start)
            }
        }
    }

    /// Where the text between `ends` is in view: how many rows below the top of the
    /// view, and its columns.
    pub fn places(&self, ends: (TextPoint, TextPoint)) -> Vec<(f64, Range<f32>)> {
        let (first, rows) = self.view();
        let top = self.top();
        let place = |(n, row)| {
            let bytes = self.bytes_between(row, ends)?;
            let text = self.line(row.line)?;
            let from = self.columns_to(text, row, bytes.start);
            let to = self.columns_to(text, row, bytes.end);
            (from < to).then(|| ((first + n as u64) as f64 - top, from..to))
        };
        rows.iter().enumerate().filter_map(place).collect()
    }

    /// Scroll to have the row with `point` at the top of the view, or at the bottom.
    /// Its column.
    pub fn show(&mut self, point: TextPoint, to_top: bool) -> f32 {
        let (row, column) = self.row_and_column(point);
        self.scroll_to(match to_top {
            true => row as f64,
            false => row as f64 + 1.0 - self.page.max(1.0),
        });
        column
    }
}

#[cfg(test)]
mod tests {
    use aluminium_windows::text_ranges::{RangeText, Unit};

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

    #[test]
    fn all_of_it_is_one_text() {
        let mut log = log(Some(4), 2.0, "one two three\n\nfour\n");
        let all = |log: &Lines| {
            let text = RangeText::new(log);
            text.string(0, text.len())
        };
        assert_eq!(all(&log), "one two three\n\nfour");
        {
            // Also if it has several rows, a line is one.
            let text = RangeText::new(&log);
            assert_eq!(text.unit_at(5, Unit::Line), (0, 14));
            assert_eq!(text.point_at(15), at(2, 0));
            assert_eq!(text.caret_offset(), text.len());
        }
        // What is kept of a range is a place in the text.
        log.set_max(2);
        log.append("five\n");
        assert_eq!(all(&log), "four\nfive");
        let text = RangeText::new(&log);
        assert_eq!(text.offset_of(at(3, 2)), 7);
        assert_eq!(text.offset_of(at(0, 2)), 0);
        let none = Lines::default();
        assert_eq!(all(&none), "");
        assert_eq!(none.seen(), (at(0, 0), at(0, 0)));
    }

    #[test]
    fn what_is_in_view_has_places() {
        let mut log = log(Some(4), 2.0, "aaaabbbbcc\nd\u{e9}f\n\nlast\n");
        log.scroll_to(1.5);
        // Rows: aaaa, bbbb, cc, d\u{e9}f, none, last.
        assert_eq!(log.seen(), (at(0, 4), at(1, 3)));
        let whole = (at(0, 0), at(3, 4));
        let rows = vec![(-0.5, 0.0..4.0), (0.5, 0.0..2.0), (1.5, 0.0..3.0)];
        assert_eq!(log.places(whole), rows);
        assert_eq!(
            log.places((at(1, 2), at(0, 9))),
            [(0.5, 1.0..2.0), (1.5, 0.0..2.0)]
        );
        assert_eq!(log.places((at(0, 5), at(0, 5))), []);
        assert_eq!(log.places((at(3, 0), at(3, 4))), []);
    }

    #[test]
    fn a_place_is_brought_into_view() {
        let text: String = (0..20).map(|n| format!("line {n}\n")).collect();
        let mut log = log(None, 5.0, &text);
        assert_eq!(log.show(at(7, 5), true), 5.0);
        assert_eq!((log.top(), log.follows()), (7.0, false));
        log.show(at(7, 5), false);
        assert_eq!(log.top(), 3.0);
        log.show(at(1, 0), false);
        assert_eq!(log.top(), 0.0);
        log.show(at(19, 0), true);
        assert_eq!((log.top(), log.follows()), (15.0, true));
    }
}
