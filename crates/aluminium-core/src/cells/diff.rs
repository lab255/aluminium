//! The viewport diff (`WAVE6.md` §2.4): the core's copy of the viewport it
//! last delivered, and the [`CellPatch`] that turns it into what the
//! screen shows now.
//!
//! The diff knows nothing of how the app got there. It compares, row by
//! row, the delivered cells with the screen's lines from the new
//! `top_line`, after the best shift: none, the move of `top_line`, or a
//! region the frame scrolled ([`ScrollHint`]). Each row that still differs
//! gets runs for its changed cells only.
//!
//! **Paints.** A paint id stands for one style of the screen's table while
//! a delivered cell has it. An id is given to a new style only when no
//! cell of the new viewport has the style it stood for: every such cell
//! differs from what the screen shows and is rewritten by the same patch.
//! The lowest free id is taken, so ids stay small.
//!
//! **Runs never split a wide character**, not even for a moment: a run's
//! edges are at character edges of both the delivered and the new row, and
//! where a paint change inside a range would need an edge inside a
//! delivered wide character, the range is cleared by one run first.

use super::screen::{Cell, Content, Line, Screen, ScrollHint, WideText, STYLE_DEFAULT};
use crate::protocol::{
    CellCursor, CellHistory, CellPaint, CellPatch, CellRun, CellShift, CellSpan, CellStyle,
    CursorPatch, RunShape, PAINT_DEFAULT, PAINT_FIRST_FREE,
};
use std::borrow::Cow;
use std::collections::HashMap;

/// What the UI wants the viewport to show, besides the screen's cells.
#[derive(Clone, Debug)]
pub struct ViewState {
    /// The line in row 0.
    pub top_line: u64,
    /// Rows of the viewport: those that fit, plus one for scrolling by
    /// pixels.
    pub rows: u16,
    /// The cursor, in viewport rows, after the blink and visibility rules.
    pub cursor: Option<CellCursor>,
    /// The selection, in viewport rows.
    pub selection: Vec<CellSpan>,
    /// Paints 0 to 3: default text, cursor, selection with and without
    /// focus.
    pub reserved: [CellPaint; 4],
}

/// Gap (in cells) between two changed ranges of a row under which they go
/// in one range: a run's own cost is more than a few cells of text.
const MERGE_GAP: usize = 3;
// (merged when the gap is under it: B3 keeps `B` and `x` three cells apart
// as two runs)

/// The core's copy of a grid's delivered viewport.
#[derive(Clone, Debug, Default)]
pub struct Differ {
    /// The revision delivered last; `None` before the first.
    revision: Option<u64>,
    /// Columns, rows.
    size: (u16, u16),
    top_line: u64,
    history: CellHistory,
    rows: Vec<Line>,
    cursor: Option<CellCursor>,
    selection: Vec<CellSpan>,
    /// By paint id: the style it stands for (`None` for the reserved
    /// ones and free ids) and the paint sent.
    paints: Vec<(Option<u32>, Option<CellPaint>)>,
    style_paint: HashMap<u32, u32>,
}

impl Differ {
    pub fn new() -> Self {
        Self::default()
    }

    /// The revision delivered last.
    pub fn revision(&self) -> Option<u64> {
        self.revision
    }

    #[cfg(test)]
    pub(crate) fn debug_paints(&self) -> (Vec<Option<u32>>, Vec<(u32, u32)>) {
        let mut m: Vec<(u32, u32)> = self.style_paint.iter().map(|(a, b)| (*a, *b)).collect();
        m.sort();
        (self.paints.iter().map(|p| p.0).collect(), m)
    }

    /// The delivered size.
    pub fn size(&self) -> (u16, u16) {
        self.size
    }

    /// The delivered top line.
    pub fn top_line(&self) -> u64 {
        self.top_line
    }

    /// Forget what was delivered: the next patch is a snapshot.
    pub fn reset(&mut self) {
        let revision = self.revision;
        *self = Differ::default();
        self.revision = revision;
    }

    /// The patch from the delivered viewport to `view` of `screen`, or
    /// `None` if nothing changed. `hints`: the region scrolls of the frame,
    /// in the screen's rows. `resolve`: a style's paint. `snapshot`: send a
    /// snapshot whatever changed (of the delivered revision, if nothing
    /// did). The delivered copy becomes the result.
    pub fn diff(
        &mut self,
        screen: &Screen,
        view: &ViewState,
        hints: &[ScrollHint],
        resolve: &mut dyn FnMut(&CellStyle) -> CellPaint,
        snapshot: bool,
    ) -> Option<CellPatch> {
        let size = (screen.size().0, view.rows);
        let history = CellHistory::new(screen.first_line(), screen.end_line());
        if self.revision.is_none() || size != self.size || self.rows.len() != size.1 as usize {
            return Some(self.snapshot(screen, view, resolve, true));
        }
        let mut patch = CellPatch::new(
            self.revision.map_or(1, |r| r + 1),
            self.revision,
            size,
            view.top_line,
        );
        patch.history = history;
        // The styles the new viewport needs, and their paints.
        let clipped = viewport_lines(screen, view.top_line, size);
        let wanted: Vec<Option<&Line>> = clipped.iter().map(|l| l.as_deref()).collect();
        let needed = needed_styles(&wanted);
        self.assign_paints(screen, &needed, resolve, &mut patch.paints);
        // Reserved paints that changed (a theme change resends them).
        for (id, paint) in view.reserved.iter().enumerate() {
            if self.paints[id].1 != Some(*paint) {
                self.paints[id].1 = Some(*paint);
                patch.paints.push((id as u32, *paint));
            }
        }
        patch.paints.sort_by_key(|(id, _)| *id);
        // The best shift.
        let shift = self.best_shift(screen, view, hints, &wanted);
        if let Some(shift) = shift {
            self.apply_shift(shift);
            patch.shift = Some(shift);
        }
        self.top_line = view.top_line;
        // Runs for each row that differs.
        let columns = size.0 as usize;
        for (r, want) in wanted.iter().enumerate() {
            let have = &self.rows[r];
            if rows_equal(have, *want, columns) {
                continue;
            }
            let blank = Line::default();
            let want_line = want.unwrap_or(&blank);
            row_runs(
                r as u16,
                have,
                want_line,
                columns,
                &self.style_paint,
                &mut patch.runs,
            );
            self.rows[r] = full_width(want_line, columns);
        }
        // Cursor and selection.
        let cursor = view.cursor.map(|c| with_width(c, &self.rows));
        if cursor != self.cursor {
            patch.cursor = match cursor {
                Some(c) => CursorPatch::At(c),
                None => CursorPatch::Hidden,
            };
            self.cursor = cursor;
        }
        if view.selection != self.selection {
            patch.selection = Some(view.selection.clone());
            self.selection = view.selection.clone();
        }
        let changed = !patch.paints.is_empty()
            || patch.shift.is_some()
            || !patch.runs.is_empty()
            || patch.cursor != CursorPatch::Unchanged
            || patch.selection.is_some()
            || history != self.history;
        self.history = history;
        if changed {
            self.revision = Some(patch.revision);
        }
        if snapshot {
            // Of the revision just made, or of the one delivered.
            return Some(self.snapshot(screen, view, resolve, false));
        }
        changed.then_some(patch)
    }

    /// A snapshot of `view`: of a new revision if `new`, otherwise of the
    /// delivered one. The delivered copy becomes it.
    fn snapshot(
        &mut self,
        screen: &Screen,
        view: &ViewState,
        resolve: &mut dyn FnMut(&CellStyle) -> CellPaint,
        new: bool,
    ) -> CellPatch {
        let size = (screen.size().0, view.rows);
        let revision = match (self.revision, new) {
            (Some(r), false) => r,
            (Some(r), true) => r + 1,
            (None, _) => 1,
        };
        *self = Differ {
            revision: Some(revision),
            size,
            top_line: view.top_line,
            history: CellHistory::new(screen.first_line(), screen.end_line()),
            ..Differ::default()
        };
        let mut patch = CellPatch::new(revision, None, size, view.top_line);
        patch.history = self.history;
        let clipped = viewport_lines(screen, view.top_line, size);
        let wanted: Vec<Option<&Line>> = clipped.iter().map(|l| l.as_deref()).collect();
        let needed = needed_styles(&wanted);
        self.paints = view
            .reserved
            .iter()
            .map(|p| (None, Some(*p)))
            .collect();
        for (id, p) in view.reserved.iter().enumerate() {
            patch.paints.push((id as u32, *p));
        }
        self.assign_paints(screen, &needed, resolve, &mut patch.paints);
        patch.paints.sort_by_key(|(id, _)| *id);
        let columns = size.0 as usize;
        let blank_row = Line::default();
        let empty = full_width(&blank_row, columns);
        for (r, want) in wanted.iter().enumerate() {
            let want_line = want.unwrap_or(&blank_row);
            row_runs(
                r as u16,
                &empty,
                want_line,
                columns,
                &self.style_paint,
                &mut patch.runs,
            );
            self.rows.push(full_width(want_line, columns));
        }
        let cursor = view.cursor.map(|c| with_width(c, &self.rows));
        patch.cursor = match cursor {
            Some(c) => CursorPatch::At(c),
            None => CursorPatch::Hidden,
        };
        self.cursor = cursor;
        patch.selection = Some(view.selection.clone());
        self.selection = view.selection.clone();
        patch
    }

    /// Give every style in `needed` a paint id, reusing the ids of styles
    /// no longer needed, and resolve paints for new ids. Appends what the
    /// backend must learn to `out`.
    fn assign_paints(
        &mut self,
        screen: &Screen,
        needed: &[u32],
        resolve: &mut dyn FnMut(&CellStyle) -> CellPaint,
        out: &mut Vec<(u32, CellPaint)>,
    ) {
        while self.paints.len() < PAINT_FIRST_FREE as usize {
            self.paints.push((None, None));
        }
        let mut wanted = vec![false; self.paints.len()];
        for style in needed {
            if let Some(id) = self.style_paint.get(style) {
                wanted[*id as usize] = true;
            }
        }
        // Free the ids of styles no cell will have.
        for (id, (style, _)) in self.paints.iter_mut().enumerate() {
            if id < PAINT_FIRST_FREE as usize || wanted[id] {
                continue;
            }
            if let Some(style) = style.take() {
                self.style_paint.remove(&style);
            }
        }
        let mut free = PAINT_FIRST_FREE as usize;
        for &style in needed {
            if style == STYLE_DEFAULT || self.style_paint.contains_key(&style) {
                continue;
            }
            while free < self.paints.len() && self.paints[free].0.is_some() {
                free += 1;
            }
            if free == self.paints.len() {
                self.paints.push((None, None));
            }
            self.paints[free] = (Some(style), None);
            self.style_paint.insert(style, free as u32);
        }
        self.style_paint.insert(STYLE_DEFAULT, PAINT_DEFAULT);
        // Resolve the paints of new ids and forgotten ones; send what
        // changed.
        for (id, (style, sent)) in self.paints.iter_mut().enumerate() {
            let Some(style) = style else { continue };
            if sent.is_some() {
                continue;
            }
            let paint = resolve(&screen.styles.get(*style));
            if *sent != Some(paint) {
                *sent = Some(paint);
                out.push((id as u32, paint));
            }
        }
    }

    /// Resolve every paint again (the theme or palette changed), so the
    /// next diff sends those that changed.
    pub fn forget_paints(&mut self) {
        for (_, sent) in &mut self.paints {
            *sent = None;
        }
    }

    /// The shift that leaves the fewest rows to rewrite, if it beats none.
    fn best_shift(
        &self,
        screen: &Screen,
        view: &ViewState,
        hints: &[ScrollHint],
        wanted: &[Option<&Line>],
    ) -> Option<CellShift> {
        let rows = self.rows.len() as i64;
        let columns = self.size.0 as usize;
        let mut candidates: Vec<CellShift> = Vec::new();
        let delta = view.top_line as i64 - self.top_line as i64;
        if delta != 0 && delta.abs() < rows {
            candidates.push(CellShift::new(0, rows as u16, delta as i16));
        }
        // The frame's region scrolls, in viewport rows. Repeats of one
        // region add up.
        let offset = screen.screen_line() as i64 - view.top_line as i64;
        let mut merged: Vec<ScrollHint> = Vec::new();
        for h in hints {
            match merged.last_mut() {
                Some(last) if last.top == h.top && last.bottom == h.bottom => {
                    last.by = last.by.saturating_add(h.by)
                }
                _ => merged.push(*h),
            }
        }
        for h in merged.iter().take(4) {
            let top = (h.top as i64 + offset).clamp(0, rows);
            let bottom = (h.bottom as i64 + offset).clamp(0, rows);
            if bottom - top > 1 && h.by != 0 && (h.by as i64).abs() < bottom - top {
                let shift = CellShift::new(top as u16, bottom as u16, h.by);
                if !candidates.contains(&shift) {
                    candidates.push(shift);
                }
            }
        }
        if candidates.is_empty() {
            return None;
        }
        let blank = Line::default();
        let cost = |shift: Option<CellShift>| -> usize {
            (0..rows as usize)
                .filter(|&r| {
                    let source = match shift {
                        Some(s) if (s.top as usize..s.bottom as usize).contains(&r) => {
                            let from = r as i64 + s.by as i64;
                            if from >= s.top as i64 && from < s.bottom as i64 {
                                Some(&self.rows[from as usize])
                            } else {
                                None
                            }
                        }
                        _ => Some(&self.rows[r]),
                    };
                    match source {
                        Some(have) => !rows_equal(have, wanted[r], columns),
                        None => !rows_equal(&blank, wanted[r], columns),
                    }
                })
                .count()
        };
        // In half rows: a shift costs about half a row's runs.
        let mut best = (2 * cost(None), None);
        for c in candidates {
            let cost = 2 * cost(Some(c)) + 1;
            if cost < best.0 {
                best = (cost, Some(c));
            }
        }
        best.1
    }

    fn apply_shift(&mut self, shift: CellShift) {
        let columns = self.size.0 as usize;
        let old = self.rows.clone();
        let blank = full_width(&Line::default(), columns);
        for r in shift.top as usize..shift.bottom as usize {
            let from = r as i64 + shift.by as i64;
            self.rows[r] = if from >= shift.top as i64 && from < shift.bottom as i64 {
                old[from as usize].clone()
            } else {
                blank.clone()
            };
        }
    }
}

/// The lines of the viewport from `top_line`. A line wider than the
/// viewport (history written before the grid narrowed) is cut to it, so no
/// wide character crosses its right edge.
fn viewport_lines(screen: &Screen, top_line: u64, size: (u16, u16)) -> Vec<Option<Cow<'_, Line>>> {
    (0..size.1)
        .map(|r| {
            let line = screen.line(top_line + r as u64)?;
            Some(if line.cells().len() > size.0 as usize {
                Cow::Owned(full_width(line, size.0 as usize))
            } else {
                Cow::Borrowed(line)
            })
        })
        .collect()
}

/// The styles the viewport's cells use, each once, in the order met.
fn needed_styles(wanted: &[Option<&Line>]) -> Vec<u32> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for line in wanted.iter().flatten() {
        for cell in line.cells() {
            if seen.insert(cell.style) {
                out.push(cell.style);
            }
        }
    }
    out
}

/// `line` as a delivered row of `columns` cells.
fn full_width(line: &Line, columns: usize) -> Line {
    let mut row = line.clone();
    row.set_width(columns);
    row
}

/// Whether delivered row `have` shows what `want` (or a blank line) does.
fn rows_equal(have: &Line, want: Option<&Line>, columns: usize) -> bool {
    let blank = Line::default();
    let want = want.unwrap_or(&blank);
    (0..columns).all(|c| have.same_cell(have.cell(c), want, want.cell(c)))
}

/// The cursor, marked wide over a wide character.
fn with_width(mut cursor: CellCursor, rows: &[Line]) -> CellCursor {
    let wide = rows
        .get(cursor.row as usize)
        .is_some_and(|row| row.cell(cursor.column as usize).is_wide());
    let columns = rows.first().map_or(0, |r| r.cells().len());
    cursor.wide = wide && (cursor.column as usize + 1) < columns;
    cursor
}

/// What one cell of a new row is, for building runs.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Glyph<'a> {
    Blank,
    Char(char),
    /// A cluster in one cell.
    Cluster(&'a str),
    /// A character two cells wide.
    WideChar(char),
    /// A cluster two cells wide.
    WideCluster(&'a str),
    Trail,
}

fn glyph(line: &Line, cell: Cell) -> Glyph<'_> {
    match line.content(cell) {
        Content::Blank => Glyph::Blank,
        Content::Char(c) => Glyph::Char(c),
        Content::Cluster(s) => Glyph::Cluster(s),
        Content::Wide(WideText::Char(c)) => Glyph::WideChar(c),
        Content::Wide(WideText::Cluster(s)) => Glyph::WideCluster(s),
        Content::Trail => Glyph::Trail,
    }
}

/// Append the runs that turn delivered row `have` into `want`, for row
/// `row` of `columns` cells.
fn row_runs(
    row: u16,
    have: &Line,
    want: &Line,
    columns: usize,
    paints: &HashMap<u32, u32>,
    out: &mut Vec<CellRun>,
) {
    // The changed cells, as ranges, merged across small gaps.
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for c in 0..columns {
        if have.same_cell(have.cell(c), want, want.cell(c)) {
            continue;
        }
        match ranges.last_mut() {
            Some((_, end)) if c < *end + MERGE_GAP => *end = c + 1,
            _ => ranges.push((c, c + 1)),
        }
    }
    // Out to whole characters of both rows, merging what then touches.
    let trail = |c: usize| c < columns && (have.cell(c).is_trail() || want.cell(c).is_trail());
    let mut whole: Vec<(usize, usize)> = Vec::new();
    for (mut a, mut b) in ranges {
        if a > 0 && trail(a) {
            a -= 1;
        }
        if trail(b) {
            b += 1;
        }
        match whole.last_mut() {
            Some((_, end)) if a <= *end => *end = (*end).max(b),
            _ => whole.push((a, b)),
        }
    }
    let paint = |cell: Cell| paints.get(&cell.style).copied().unwrap_or(PAINT_DEFAULT);
    for (a, b) in whole {
        let start = out.len();
        let mut c = a;
        while c < b {
            let cell = want.cell(c);
            let p = paint(cell);
            let mut run = CellRun::new(row, c as u16, 0, String::new(), RunShape::Single, p);
            match glyph(want, cell) {
                Glyph::WideChar(_) => {
                    run.shape = RunShape::Wide;
                    while c + 1 < b {
                        let cell = want.cell(c);
                        match glyph(want, cell) {
                            Glyph::WideChar(ch) if paint(cell) == p => {
                                run.text.push(ch);
                                c += 2;
                            }
                            _ => break,
                        }
                    }
                }
                Glyph::WideCluster(s) => {
                    run.shape = RunShape::Cluster { occupied: 2 };
                    run.text.push_str(s);
                    c += 2;
                }
                Glyph::Cluster(s) => {
                    run.shape = RunShape::Cluster { occupied: 1 };
                    run.text.push_str(s);
                    c += 1;
                }
                Glyph::Blank | Glyph::Char(_) => {
                    let mut text_end = 0;
                    while c < b {
                        let cell = want.cell(c);
                        if paint(cell) != p {
                            break;
                        }
                        match glyph(want, cell) {
                            Glyph::Blank => run.text.push(' '),
                            Glyph::Char(ch) => {
                                run.text.push(ch);
                                text_end = run.text.len();
                            }
                            _ => break,
                        }
                        c += 1;
                    }
                    run.text.truncate(text_end);
                }
                // Never the first cell of a range or of a run.
                Glyph::Trail => c += 1,
            }
            // Blanks of the same paint after it go in it.
            if run.shape != RunShape::Single {
                while c < b && want.cell(c).is_blank() && paint(want.cell(c)) == p {
                    c += 1;
                }
            }
            run.columns = c as u16 - run.column;
            if run.columns > 0 {
                out.push(run);
            } else {
                // Cannot happen with whole characters; never loop on it.
                debug_assert!(false, "an empty run at {row}:{c}");
                c += 1;
            }
        }
        // An edge inside a delivered wide character would split it while
        // the runs are applied in order: clear the range first.
        let splits = out[start..]
            .iter()
            .skip(1)
            .any(|r| have.cell(r.column as usize).is_trail());
        if splits {
            out.insert(
                start,
                CellRun::new(
                    row,
                    a as u16,
                    (b - a) as u16,
                    String::new(),
                    RunShape::Single,
                    PAINT_DEFAULT,
                ),
            );
        }
    }
}
