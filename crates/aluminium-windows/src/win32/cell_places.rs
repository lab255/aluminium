//! Where the text of a cell grid is in its cells: assistive technology asks for
//! places and for characters.

use std::ops::Range;

use aluminium_core::cells::patch::{Cell, CellViewport};
use aluminium_core::protocol::TextPoint;

use crate::text_ranges::{RangeText, TextLines};

/// A piece of a row of the viewport.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub row: u16,
    pub columns: Range<u16>,
}

/// The text from line `first` to the end of line `last`, as far as `t` has them.
pub fn lines_between<T: TextLines>(
    t: &RangeText<T>,
    first: u64,
    last: u64,
) -> (TextPoint, TextPoint) {
    let clamp_line = |line: u64| -> usize {
        let count = t.line_count();
        if count == 0 {
            return 0;
        }
        let firsts = t.line_number(0).unwrap_or(0);
        let index = line.saturating_sub(firsts) as usize;
        index.min(count - 1)
    };
    let (a, b) = (clamp_line(first), clamp_line(last));
    let start = t.line_start(a);
    let end = t.line_start(b) + t.line_len(b);
    (t.point_at(start), t.point_at(end))
}

/// Where the text between the offsets `a` and `b` of `t` is in `v`: for each line
/// that `v` shows, from its first character's cell to past its last one's. Without
/// a character between them, one place with no columns.
pub fn places_of<T: TextLines>(
    v: &CellViewport,
    t: &RangeText<T>,
    (a, b): (usize, usize),
) -> Vec<Place> {
    let mut places = Vec::new();
    for index in t.line_for(a)..=t.line_for(b) {
        let Some(line) = t.line_number(index) else {
            break;
        };
        let row = line.checked_sub(v.top_line);
        let Some(row) = row.filter(|r| *r < u64::from(v.size.1)) else {
            continue;
        };
        let (row, start, len) = (row as u16, t.line_start(index), t.line_len(index));
        let from = a.saturating_sub(start).min(len) as u32;
        let to = b.saturating_sub(start).min(len) as u32;
        let (left, _) = column_of(v, row, from);
        let right = match to > from {
            true => {
                let (column, span) = column_of(v, row, to - 1);
                column + span
            }
            false => left,
        };
        places.push(Place {
            row,
            columns: left..right,
        });
    }
    places
}

/// The character index of column `column` in viewport row `row`: each
/// cell's characters before it (a wide character's trail has none).
pub fn character_of(v: &CellViewport, row: u16, column: u16) -> u32 {
    use Cell as C;
    let mut n = 0u32;
    for (i, cell) in v.row(row).iter().enumerate() {
        if i as u16 >= column {
            break;
        }
        n += match cell {
            C::Text { text, .. } | C::Wide { text, .. } => text.chars().count() as u32,
            C::Trail { .. } => 0,
            _ => 1,
        };
    }
    n
}

/// The column of character `character` in viewport row `row`, and whether
/// it is a wide character.
fn column_of(v: &CellViewport, row: u16, character: u32) -> (u16, u16) {
    use Cell as C;
    let mut n = 0u32;
    for (i, cell) in v.row(row).iter().enumerate() {
        let (chars, span) = match cell {
            C::Text { text, .. } => (text.chars().count() as u32, 1),
            C::Wide { text, .. } => (text.chars().count() as u32, 2),
            C::Trail { .. } => continue,
            _ => (1, 1),
        };
        if n + chars > character {
            return (i as u16, span);
        }
        n += chars;
    }
    (v.size.0, 1)
}
