//! A cell grid's viewport as a backend holds it, and the applier of the
//! core's [`CellPatch`]es (`WAVE6.md` §2.4, appendix B).
//!
//! This is the independent applier of §6.9: it knows nothing of the core's
//! screen, history or diff. From the viewport a backend shows and a patch
//! alone it gives the viewport the backend should show next, in the order
//! §2.4 fixes:
//!
//! 1. with `base: None`, set the size, clear every cell to a blank in
//!    paint 0, empty the paint table, hide the cursor and drop the
//!    selection;
//! 2. take over `paints`;
//! 3. do `shift`;
//! 4. replace the cells of each run;
//! 5. set the cursor and the selection.
//!
//! A patch whose `base` is not the revision shown is refused with
//! [`PatchError::MissingBase`], and the viewport is left as it was.
//! [`CellGridState`] adds the rule around it: one snapshot request until a
//! snapshot comes, and every other patch ignored meanwhile. A patch that
//! breaks the contract (a run outside the viewport, a paint nobody
//! supplied, a split wide character) is a core bug,
//! [`PatchError::Invalid`]: the headless reference panics on it and a
//! native backend logs it once and ignores the patch.

use crate::protocol::{
    CellCursor, CellHistory, CellPaint, CellPatch, CellRun, CellSpan, CursorPatch, RunShape,
    PAINT_DEFAULT, PAINT_FIRST_FREE,
};
use std::collections::BTreeMap;
use std::fmt;

/// One cell of a viewport.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Cell {
    /// Nothing drawn but the paint's background.
    Blank { paint: u32 },
    /// One character (or a one-cell cluster) in one cell.
    Text { text: String, paint: u32 },
    /// The leading cell of a character two cells wide (or of a two-cell
    /// cluster); the next cell is its [`Cell::Trail`].
    Wide { text: String, paint: u32 },
    /// The trailing half of the [`Cell::Wide`] before it.
    Trail { paint: u32 },
}

impl Cell {
    /// A blank in paint 0.
    pub const BLANK: Cell = Cell::Blank {
        paint: PAINT_DEFAULT,
    };

    /// The cell's paint id.
    pub fn paint(&self) -> u32 {
        match self {
            Cell::Blank { paint }
            | Cell::Text { paint, .. }
            | Cell::Wide { paint, .. }
            | Cell::Trail { paint } => *paint,
        }
    }
}

/// Why a patch was not applied.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum PatchError {
    /// `base` is not the revision shown (`have`; `None` before the first
    /// snapshot). The viewport is unchanged; the backend asks for a
    /// snapshot (`Event::CellSnapshotRequested { have }`).
    MissingBase { have: Option<u64> },
    /// The patch breaks the contract: a core bug. The viewport is
    /// unchanged.
    Invalid(String),
}

impl fmt::Display for PatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PatchError::MissingBase { have } => {
                write!(f, "the patch's base is not the revision shown ({have:?})")
            }
            PatchError::Invalid(why) => write!(f, "invalid cell patch: {why}"),
        }
    }
}

impl std::error::Error for PatchError {}

/// A viewport: what a backend shows of a grid.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct CellViewport {
    /// The revision shown; `None` until the first snapshot.
    pub revision: Option<u64>,
    /// Columns, rows.
    pub size: (u16, u16),
    pub top_line: u64,
    pub history: CellHistory,
    /// Row-major, `size.0 * size.1` cells.
    pub cells: Vec<Cell>,
    /// The paint table.
    pub paints: BTreeMap<u32, CellPaint>,
    pub cursor: Option<CellCursor>,
    pub selection: Vec<CellSpan>,
}

impl CellViewport {
    /// An empty viewport that has shown nothing yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// The cell at (`row`, `column`).
    pub fn cell(&self, row: u16, column: u16) -> &Cell {
        &self.cells[row as usize * self.size.0 as usize + column as usize]
    }

    /// Row `row`'s cells.
    pub fn row(&self, row: u16) -> &[Cell] {
        let width = self.size.0 as usize;
        &self.cells[row as usize * width..(row as usize + 1) * width]
    }

    /// Row `row`'s text: each character once (a wide one too), blanks as
    /// spaces.
    pub fn row_text(&self, row: u16) -> String {
        let mut out = String::new();
        for cell in self.row(row) {
            match cell {
                Cell::Blank { .. } => out.push(' '),
                Cell::Text { text, .. } | Cell::Wide { text, .. } => out.push_str(text),
                Cell::Trail { .. } => {}
            }
        }
        out
    }

    /// Every row's text, as [`CellViewport::row_text`].
    pub fn rows_text(&self) -> Vec<String> {
        (0..self.size.1).map(|r| self.row_text(r)).collect()
    }

    /// Every row's paint id per cell.
    pub fn rows_paints(&self) -> Vec<Vec<u32>> {
        (0..self.size.1)
            .map(|r| self.row(r).iter().map(Cell::paint).collect())
            .collect()
    }

    /// The paint table's entries some cell on screen uses, by id: what a
    /// readback lists (`CellsSnapshot::paint_table`).
    pub fn paints_in_use(&self) -> Vec<(u32, CellPaint)> {
        let used: std::collections::BTreeSet<u32> = self.cells.iter().map(Cell::paint).collect();
        self.paints
            .iter()
            .filter(|(id, _)| used.contains(id))
            .map(|(id, paint)| (*id, *paint))
            .collect()
    }

    /// Apply `patch`, or leave the viewport as it was and say why not.
    pub fn apply(&mut self, patch: &CellPatch) -> Result<(), PatchError> {
        match patch.base {
            Some(base) if self.revision != Some(base) => {
                return Err(PatchError::MissingBase {
                    have: self.revision,
                })
            }
            Some(_) if patch.size != self.size => {
                return Err(PatchError::Invalid(format!(
                    "a patch on revision {:?} has size {:?}, the viewport {:?}; a new size comes as a snapshot",
                    patch.base, patch.size, self.size
                )))
            }
            _ => {}
        }
        // Work on a copy, so a patch that turns out invalid changes
        // nothing.
        let mut next = self.clone();
        next.apply_unchecked(patch)?;
        *self = next;
        Ok(())
    }

    fn apply_unchecked(&mut self, patch: &CellPatch) -> Result<(), PatchError> {
        let invalid = |why: String| Err(PatchError::Invalid(why));
        let (width, height) = patch.size;
        // (1) A snapshot replaces everything.
        if patch.base.is_none() {
            if patch.shift.is_some() {
                return invalid("a snapshot has a shift".into());
            }
            if patch.cursor == CursorPatch::Unchanged {
                return invalid("a snapshot leaves the cursor unchanged".into());
            }
            if patch.selection.is_none() {
                return invalid("a snapshot leaves the selection unchanged".into());
            }
            for reserved in 0..PAINT_FIRST_FREE {
                if !patch.paints.iter().any(|(id, _)| *id == reserved) {
                    return invalid(format!(
                        "a snapshot does not supply reserved paint {reserved}"
                    ));
                }
            }
            self.size = patch.size;
            self.cells = vec![Cell::BLANK; width as usize * height as usize];
            self.paints.clear();
            self.cursor = None;
            self.selection.clear();
        }
        self.revision = Some(patch.revision);
        self.top_line = patch.top_line;
        self.history = patch.history;
        // (2) Paints.
        for (id, paint) in &patch.paints {
            self.paints.insert(*id, *paint);
        }
        // (3) Shift.
        if let Some(shift) = patch.shift {
            if shift.top >= shift.bottom || shift.bottom > height || shift.by == 0 {
                return invalid(format!("shift {shift:?} in {height} rows"));
            }
            let w = width as usize;
            let old = self.cells.clone();
            for row in shift.top..shift.bottom {
                let start = row as usize * w;
                self.cells[start..start + w].fill(Cell::BLANK);
            }
            for row in shift.top..shift.bottom {
                let to = row as i32 - shift.by as i32;
                if to < shift.top as i32 || to >= shift.bottom as i32 {
                    continue;
                }
                let (from, to) = (row as usize * w, to as usize * w);
                self.cells[to..to + w].clone_from_slice(&old[from..from + w]);
            }
        }
        // (4) Runs.
        for run in &patch.runs {
            self.apply_run(run, width, height)?;
        }
        // Every paint a cell uses is in the table.
        for cell in &self.cells {
            if !self.paints.contains_key(&cell.paint()) {
                return invalid(format!(
                    "paint {} is used but was never supplied",
                    cell.paint()
                ));
            }
        }
        // (5) Cursor and selection.
        match patch.cursor {
            CursorPatch::Unchanged => {}
            CursorPatch::Hidden => self.cursor = None,
            CursorPatch::At(cursor) => {
                let span = if cursor.wide { 2 } else { 1 };
                if cursor.row >= height || cursor.column as u32 + span > width as u32 {
                    return invalid(format!("cursor {cursor:?} outside {width} × {height}"));
                }
                self.cursor = Some(cursor);
            }
        }
        if let Some(selection) = &patch.selection {
            for span in selection {
                if span.row >= height || span.first as u32 + span.count as u32 > width as u32 {
                    return invalid(format!("selection {span:?} outside {width} × {height}"));
                }
            }
            self.selection = selection.clone();
        }
        Ok(())
    }

    fn apply_run(&mut self, run: &CellRun, width: u16, height: u16) -> Result<(), PatchError> {
        let invalid = |why: String| Err(PatchError::Invalid(why));
        if run.row >= height || run.column as u32 + run.columns as u32 > width as u32 {
            return invalid(format!("run {run:?} outside {width} × {height}"));
        }
        let start = run.row as usize * width as usize + run.column as usize;
        let span = run.columns as usize;
        let paint = run.paint;
        let mut cells: Vec<Cell> = Vec::with_capacity(span);
        match run.shape {
            RunShape::Single => {
                for c in run.text.chars() {
                    cells.push(if c == ' ' {
                        Cell::Blank { paint }
                    } else {
                        Cell::Text {
                            text: c.to_string(),
                            paint,
                        }
                    });
                }
            }
            RunShape::Wide => {
                for c in run.text.chars() {
                    cells.push(Cell::Wide {
                        text: c.to_string(),
                        paint,
                    });
                    cells.push(Cell::Trail { paint });
                }
            }
            RunShape::Cluster { occupied } => match occupied {
                _ if run.text.is_empty() => {}
                1 => cells.push(Cell::Text {
                    text: run.text.clone(),
                    paint,
                }),
                2 => {
                    cells.push(Cell::Wide {
                        text: run.text.clone(),
                        paint,
                    });
                    cells.push(Cell::Trail { paint });
                }
                _ => return invalid(format!("a cluster occupies {occupied} cells")),
            },
        }
        if cells.len() > span {
            return invalid(format!("run {run:?} needs {} cells", cells.len()));
        }
        // The cells the text does not reach become blanks in its paint.
        cells.resize(span, Cell::Blank { paint });
        self.cells[start..start + span].clone_from_slice(&cells);
        // A run never splits a wide character.
        let row = &self.cells[run.row as usize * width as usize..][..width as usize];
        let first = run.column as usize;
        let end = first + span;
        let orphan_trail = first < row.len()
            && matches!(row[first], Cell::Trail { .. })
            && (first == 0 || !matches!(row[first - 1], Cell::Wide { .. }));
        let split_lead = end > first
            && matches!(row[end - 1], Cell::Wide { .. })
            && !matches!(row.get(end), Some(Cell::Trail { .. }));
        let split_after = matches!(row.get(end), Some(Cell::Trail { .. }))
            && !matches!(row[end - 1], Cell::Wide { .. });
        let split_before = first > 0
            && matches!(row[first - 1], Cell::Wide { .. })
            && !matches!(row[first], Cell::Trail { .. });
        if orphan_trail || split_lead || split_after || split_before {
            return invalid(format!("run {run:?} splits a wide character"));
        }
        Ok(())
    }
}

/// What a backend does with a patch, by the rule of a missing base:
/// [`CellGridState::receive`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Received {
    /// Applied: the viewport is the patch's revision.
    Applied,
    /// The base was missing: the viewport is unchanged, and the backend
    /// owes the core one `CellSnapshotRequested { have }`, sent by the
    /// outer dispatcher.
    RequestSnapshot { have: Option<u64> },
    /// Ignored while a snapshot is awaited: no second request.
    Ignored,
}

/// A grid's viewport with the missing-base rule of §2.4: if `base` is not
/// the revision shown, keep the last valid viewport and ask for a snapshot
/// once until it is answered, ignoring every other patch meanwhile.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct CellGridState {
    pub viewport: CellViewport,
    /// A snapshot was asked for and has not come.
    pub awaiting_snapshot: bool,
}

impl CellGridState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Take a patch from the core.
    ///
    /// # Errors
    ///
    /// [`PatchError::Invalid`] for a patch that breaks the contract; the
    /// viewport is unchanged.
    pub fn receive(&mut self, patch: &CellPatch) -> Result<Received, PatchError> {
        if self.awaiting_snapshot && !patch.is_snapshot() {
            return Ok(Received::Ignored);
        }
        match self.viewport.apply(patch) {
            Ok(()) => {
                self.awaiting_snapshot = false;
                Ok(Received::Applied)
            }
            Err(PatchError::MissingBase { have }) => {
                self.awaiting_snapshot = true;
                Ok(Received::RequestSnapshot { have })
            }
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    //! Appendix B of `WAVE6.md`, through the independent applier.
    use super::*;
    use crate::protocol::{CellShift, Rgba};

    fn paint(r: u8, g: u8, b: u8) -> CellPaint {
        CellPaint::new(Rgba::rgb(r, g, b))
    }

    /// Paints 0 to 3; their colours do not matter here.
    fn reserved() -> Vec<(u32, CellPaint)> {
        (0..PAINT_FIRST_FREE)
            .map(|i| (i, paint(i as u8, 0, 0)))
            .collect()
    }

    fn run(row: u16, column: u16, columns: u16, text: &str) -> CellRun {
        CellRun::new(row, column, columns, text, RunShape::Single, PAINT_DEFAULT)
    }

    fn snapshot(revision: u64, size: (u16, u16), top_line: u64, runs: Vec<CellRun>) -> CellPatch {
        let mut p = CellPatch::new(revision, None, size, top_line);
        p.paints = reserved();
        p.runs = runs;
        p.cursor = CursorPatch::Hidden;
        p.selection = Some(Vec::new());
        p
    }

    /// `·` stands for a blank.
    fn rows(v: &CellViewport) -> Vec<String> {
        v.rows_text()
            .into_iter()
            .map(|r| r.replace(' ', "·"))
            .collect()
    }

    fn viewport(revision: u64, size: (u16, u16), top_line: u64, lines: &[&str]) -> CellViewport {
        let runs = lines
            .iter()
            .enumerate()
            .map(|(r, l)| run(r as u16, 0, size.0, &l.replace('·', " ")))
            .collect();
        let mut v = CellViewport::new();
        v.apply(&snapshot(revision, size, top_line, runs)).unwrap();
        v
    }

    #[test]
    fn b1_write_scroll_write() {
        let mut v = viewport(7, (4, 3), 10, &["a···", "b···", "c···"]);
        let mut p = CellPatch::new(8, Some(7), (4, 3), 11);
        p.shift = Some(CellShift::new(0, 3, 1));
        p.runs = vec![run(1, 0, 1, "A"), run(2, 0, 1, "B")];
        v.apply(&p).unwrap();
        assert_eq!(rows(&v), ["b···", "A···", "B···"]);
        assert_eq!((v.revision, v.top_line), (Some(8), 11));
    }

    fn after_b1() -> CellViewport {
        let mut v = viewport(7, (4, 3), 10, &["a···", "b···", "c···"]);
        let mut p = CellPatch::new(8, Some(7), (4, 3), 11);
        p.shift = Some(CellShift::new(0, 3, 1));
        p.runs = vec![run(1, 0, 1, "A"), run(2, 0, 1, "B")];
        v.apply(&p).unwrap();
        v
    }

    #[test]
    fn b2_a_jump_into_history() {
        let mut v = after_b1();
        let mut p = CellPatch::new(9, Some(8), (4, 3), 3);
        p.runs = vec![run(0, 0, 2, "h3"), run(1, 0, 2, "h4"), run(2, 0, 2, "h5")];
        p.cursor = CursorPatch::Hidden;
        v.apply(&p).unwrap();
        assert_eq!(rows(&v), ["h3··", "h4··", "h5··"]);
        assert_eq!(v.cursor, None);
        // The program writes below the viewport: only the history changes.
        let mut then = CellPatch::new(10, Some(9), (4, 3), 3);
        then.history = CellHistory::new(0, 14);
        v.apply(&then).unwrap();
        assert_eq!(rows(&v), ["h3··", "h4··", "h5··"]);
        assert_eq!((v.revision, v.history), (Some(10), CellHistory::new(0, 14)));
    }

    #[test]
    fn b3_resize() {
        let mut v = after_b1();
        let mut p = snapshot(
            9,
            (5, 2),
            12,
            vec![run(0, 0, 1, "A"), run(1, 0, 1, "B"), run(1, 4, 1, "x")],
        );
        p.cursor = CursorPatch::At(CellCursor::new(1, 4));
        v.apply(&p).unwrap();
        assert_eq!(rows(&v), ["A····", "B···x"]);
        assert_eq!(v.cursor, Some(CellCursor::new(1, 4)));
        assert_eq!(v.size, (5, 2));
    }

    /// `世x·` in one row of 4 cells.
    fn wide_row() -> CellViewport {
        let mut v = CellViewport::new();
        let mut s = snapshot(1, (4, 1), 0, Vec::new());
        s.runs = vec![
            CellRun::new(0, 0, 2, "世", RunShape::Wide, 0),
            run(0, 2, 1, "x"),
        ];
        v.apply(&s).unwrap();
        assert_eq!(rows(&v), ["世x·"]);
        v
    }

    #[test]
    fn b4_narrow_over_wide() {
        let edit = |r: CellRun| {
            let mut v = wide_row();
            let mut p = CellPatch::new(2, Some(1), (4, 1), 0);
            p.runs = vec![r];
            v.apply(&p).unwrap();
            rows(&v)
        };
        assert_eq!(edit(run(0, 0, 2, "n")), ["n·x·"]);
        assert_eq!(edit(run(0, 0, 2, " m")), ["·mx·"]);
        let accent = edit(CellRun::new(
            0,
            0,
            2,
            "e\u{301}",
            RunShape::Cluster { occupied: 1 },
            0,
        ));
        assert_eq!(accent, ["e\u{301}·x·"]);
        assert_eq!(
            edit(CellRun::new(0, 2, 2, "界", RunShape::Wide, 0)),
            ["世界"]
        );
    }

    #[test]
    fn b4_a_run_that_would_split_a_wide_character_is_a_core_bug() {
        let mut v = wide_row();
        let before = v.clone();
        let mut p = CellPatch::new(2, Some(1), (4, 1), 0);
        p.runs = vec![run(0, 0, 1, "n")];
        assert!(matches!(v.apply(&p), Err(PatchError::Invalid(_))));
        assert_eq!(v, before, "an invalid patch changes nothing");
        let mut p = CellPatch::new(2, Some(1), (4, 1), 0);
        p.runs = vec![run(0, 1, 1, "m")];
        assert!(matches!(v.apply(&p), Err(PatchError::Invalid(_))));
    }

    #[test]
    fn b5_theme_change_and_a_reused_paint_id() {
        let (green, red) = (paint(0, 200, 0), paint(200, 0, 0));
        let mut v = CellViewport::new();
        let mut s = snapshot(20, (4, 1), 50, Vec::new());
        s.paints.push((4, green));
        s.runs = vec![CellRun::new(0, 0, 2, "ok", RunShape::Single, 4)];
        v.apply(&s).unwrap();
        // The theme changes: new colours, no runs.
        let darker = paint(0, 120, 0);
        let mut p = CellPatch::new(21, Some(20), (4, 1), 50);
        p.paints = reserved()
            .into_iter()
            .map(|(i, _)| (i, paint(9, 9, 9)))
            .chain([(4, darker)])
            .collect();
        v.apply(&p).unwrap();
        assert_eq!(rows(&v), ["ok··"]);
        assert_eq!(v.paints[&4], darker);
        assert_eq!(v.rows_paints(), [[4, 4, 0, 0]]);
        // The row scrolls into history and `no` in red replaces it.
        let mut p = CellPatch::new(22, Some(21), (4, 1), 51);
        p.paints = vec![(4, red)];
        p.runs = vec![CellRun::new(0, 0, 2, "no", RunShape::Single, 4)];
        v.apply(&p).unwrap();
        assert_eq!(rows(&v), ["no··"]);
        assert_eq!(v.paints[&4], red);
        // Back to line 50: the history kept the style, not the id.
        let mut p = CellPatch::new(23, Some(22), (4, 1), 50);
        p.paints = vec![(4, green)];
        p.runs = vec![CellRun::new(0, 0, 2, "ok", RunShape::Single, 4)];
        v.apply(&p).unwrap();
        assert_eq!((rows(&v), v.paints[&4]), (vec!["ok··".to_string()], green));
        // Two rows: a snapshot.
        let mut s = snapshot(24, (4, 2), 50, Vec::new());
        s.paints.extend([(4, green), (5, red)]);
        s.runs = vec![
            CellRun::new(0, 0, 2, "ok", RunShape::Single, 4),
            CellRun::new(1, 0, 2, "no", RunShape::Single, 5),
        ];
        v.apply(&s).unwrap();
        assert_eq!(rows(&v), ["ok··", "no··"]);
        assert_eq!(v.rows_paints(), [[4, 4, 0, 0], [5, 5, 0, 0]]);
        assert_eq!((v.paints[&4], v.paints[&5]), (green, red));
    }

    #[test]
    fn b6_a_missing_base() {
        let mut g = CellGridState::new();
        let first = snapshot(7, (4, 1), 0, vec![run(0, 0, 1, "a")]);
        assert_eq!(g.receive(&first), Ok(Received::Applied));
        // Revision 8 is lost on its way; 9 is on 8.
        let mut nine = CellPatch::new(9, Some(8), (4, 1), 0);
        nine.runs = vec![run(0, 2, 1, "c")];
        assert_eq!(
            g.receive(&nine),
            Ok(Received::RequestSnapshot { have: Some(7) })
        );
        assert_eq!(rows(&g.viewport), ["a···"]);
        // The snapshot of 9.
        let snap = snapshot(9, (4, 1), 0, vec![run(0, 0, 3, "abc")]);
        assert_eq!(g.receive(&snap), Ok(Received::Applied));
        assert_eq!(rows(&g.viewport), ["abc·"]);
        let mut ten = CellPatch::new(10, Some(9), (4, 1), 0);
        ten.runs = vec![run(0, 3, 1, "d")];
        assert_eq!(g.receive(&ten), Ok(Received::Applied));
        assert_eq!(rows(&g.viewport), ["abcd"]);
    }

    #[test]
    fn b6_a_patch_before_the_snapshot_is_ignored_with_no_second_request() {
        let mut g = CellGridState::new();
        g.receive(&snapshot(7, (4, 1), 0, vec![run(0, 0, 1, "a")]))
            .unwrap();
        let mut nine = CellPatch::new(9, Some(8), (4, 1), 0);
        nine.runs = vec![run(0, 2, 1, "c")];
        assert!(matches!(
            g.receive(&nine),
            Ok(Received::RequestSnapshot { .. })
        ));
        let mut ten = CellPatch::new(10, Some(9), (4, 1), 0);
        ten.runs = vec![run(0, 3, 1, "d")];
        assert_eq!(g.receive(&ten), Ok(Received::Ignored));
        assert_eq!(rows(&g.viewport), ["a···"]);
        // The snapshot is then of revision 10, and the next patch is on it.
        let snap = snapshot(10, (4, 1), 0, vec![run(0, 0, 4, "abcd")]);
        assert_eq!(g.receive(&snap), Ok(Received::Applied));
        let mut eleven = CellPatch::new(11, Some(10), (4, 1), 0);
        eleven.runs = vec![run(0, 0, 1, "z")];
        assert_eq!(g.receive(&eleven), Ok(Received::Applied));
        assert_eq!(rows(&g.viewport), ["zbcd"]);
    }

    #[test]
    fn a_snapshot_must_state_everything() {
        let mut v = CellViewport::new();
        let mut s = snapshot(1, (2, 1), 0, Vec::new());
        s.paints.retain(|(i, _)| *i != 2);
        assert!(matches!(v.apply(&s), Err(PatchError::Invalid(_))));
        let mut s = snapshot(1, (2, 1), 0, Vec::new());
        s.cursor = CursorPatch::Unchanged;
        assert!(matches!(v.apply(&s), Err(PatchError::Invalid(_))));
        let mut s = snapshot(1, (2, 1), 0, Vec::new());
        s.runs = vec![CellRun::new(0, 0, 1, "q", RunShape::Single, 9)];
        assert!(matches!(v.apply(&s), Err(PatchError::Invalid(_))));
        assert_eq!(v.revision, None);
    }

    #[test]
    fn a_shift_down_leaves_blanks_at_the_top() {
        let mut v = viewport(1, (2, 3), 0, &["a·", "b·", "c·"]);
        let mut p = CellPatch::new(2, Some(1), (2, 3), 0);
        p.shift = Some(CellShift::new(0, 3, -1));
        v.apply(&p).unwrap();
        assert_eq!(rows(&v), ["··", "a·", "b·"]);
    }
}
