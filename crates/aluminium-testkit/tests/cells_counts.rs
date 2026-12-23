//! The gating counts of the cell grid (`WAVE6.md` §6.7): what one typed
//! character, one line of output and one line of history scrolling send
//! to a backend, counted in the patches the headless reference receives
//! and measured in wire bytes (`Mutation::UpdateCells`, encoded).

use aluminium_core::cells::{CellGridHandle, GridSize, History};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::prelude::*;
use aluminium_core::protocol::*;
use aluminium_core::tree::wire;

const COLUMNS: u16 = 80;
const ROWS: u16 = 24;

struct Grid {
    ui: HeadlessUi,
    handle: CellGridHandle,
    id: WidgetId,
}

impl Grid {
    /// An 80×24 grid that takes input, focused, with `history` lines of
    /// output already scrolled into its history and the screen full.
    fn new(history: u64) -> Self {
        let handle = CellGridHandle::new();
        let mut ui = {
            let handle = handle.clone();
            HeadlessUi::new(
                App::new().window(
                    Window::new("counts", move || {
                        CellGrid::new(&handle)
                            .label("console")
                            .size(GridSize::Fixed {
                                columns: COLUMNS,
                                rows: ROWS,
                            })
                            .history(History::Lines(10_000))
                            .on_input(|_| {})
                            .into()
                    })
                    .size(900.0, 600.0),
                ),
            )
        };
        let id = ui.only(WidgetKind::CellGrid);
        ui.focus(id);
        let mut g = Grid { ui, handle, id };
        g.handle.sender().update(|f| {
            for n in 0..history + ROWS as u64 - 1 {
                f.put(ROWS - 1, 0, &line(n), CellStyle::default());
                f.scroll(0..ROWS, 1);
            }
            f.cursor(Some(CellCursor::new(ROWS - 1, 0)));
        });
        g.settle();
        g.ui.log_cell_patches(id);
        g
    }

    /// The line in the backend's top row.
    fn top(&self) -> u64 {
        self.ui.grid(self.id).state.viewport.top_line
    }

    fn settle(&mut self) {
        self.ui.flush();
        for _ in 0..4 {
            self.ui.advance_timers(16);
        }
        self.ui.flush();
    }

    /// The one patch sent since the last call, and its size on the wire.
    fn one_patch(&mut self) -> (CellPatch, usize) {
        let mut patches = self.ui.take_cell_patches(self.id);
        assert_eq!(patches.len(), 1, "one patch, not {patches:#?}");
        let patch = patches.remove(0);
        let bytes = wire::encode(&Mutation::UpdateCells {
            id: self.id,
            patch: Box::new(patch.clone()),
        })
        .expect("a patch encodes")
        .len();
        (patch, bytes)
    }
}

/// 80 ASCII characters, numbered.
fn line(n: u64) -> String {
    format!("{n:06} the quick brown fox jumps over the lazy dog ")
        .chars()
        .cycle()
        .take(COLUMNS as usize)
        .collect()
}

#[test]
fn one_typed_character_is_one_cell_and_the_cursor_in_under_64_bytes() {
    let mut g = Grid::new(100);
    // The program echoes the key: one cell, and the cursor moves on.
    g.ui.type_cells(g.id, "a");
    g.handle.sender().update(|f| {
        f.put(ROWS - 1, 0, "a", CellStyle::default());
        f.cursor(Some(CellCursor::new(ROWS - 1, 1)));
    });
    g.settle();
    let (patch, bytes) = g.one_patch();
    assert_eq!(patch.shift, None);
    assert_eq!(patch.runs.len(), 1, "{patch:#?}");
    assert_eq!(patch.runs[0].columns, 1);
    assert_eq!(patch.runs[0].text, "a");
    assert!(matches!(patch.cursor, CursorPatch::At(c) if c.column == 1));
    assert!(patch.paints.is_empty(), "no new paint: {patch:#?}");
    eprintln!("one typed character: {bytes} bytes (under 64)");
    assert!(bytes < 64, "{bytes} bytes");
}

#[test]
fn a_line_of_output_is_one_shift_and_one_run_in_under_160_bytes() {
    let mut g = Grid::new(100);
    let top = g.top();
    // A program prints a line of 80 characters and a newline at the
    // bottom: the screen scrolls by one line.
    g.handle.sender().update(|f| {
        f.put(ROWS - 1, 0, &line(1_000), CellStyle::default());
        f.scroll(0..ROWS, 1);
    });
    g.settle();
    let (patch, bytes) = g.one_patch();
    assert!(patch.shift.is_some(), "{patch:#?}");
    assert_eq!(patch.runs.len(), 1, "{patch:#?}");
    assert_eq!(patch.runs[0].row, ROWS - 2);
    assert_eq!(patch.runs[0].columns, COLUMNS);
    assert!(patch.paints.is_empty(), "no new paint: {patch:#?}");
    assert_eq!(patch.top_line, top + 1, "it follows the output");
    assert_eq!(g.top(), top + 1);
    eprintln!("one line of output: {bytes} bytes (under 160)");
    assert!(bytes < 160, "{bytes} bytes");
}

#[test]
fn scrolling_the_history_by_a_line_is_one_shift_and_one_row() {
    let mut g = Grid::new(100);
    let top = g.top();
    assert_eq!(top, 100 + ROWS as u64 - 1, "the screen after the history");
    // Up twice, a history line coming in at the top each time; then down
    // one, where the row that comes in at the bottom is the viewport's
    // extra row (the screen's rows and one), blank here, so it needs no
    // run at all.
    for (line, row, text) in [
        (top - 1, 0, true),
        (top - 2, 0, true),
        (top - 1, ROWS, false),
    ] {
        g.ui.scroll_cells(g.id, line as f64);
        g.settle();
        let (patch, bytes) = g.one_patch();
        assert_eq!(patch.top_line, line);
        assert!(patch.shift.is_some(), "{patch:#?}");
        assert_eq!(!patch.runs.is_empty(), text, "{patch:#?}");
        assert!(
            patch.runs.iter().all(|r| r.row == row),
            "runs for row {row} only: {patch:#?}"
        );
        eprintln!("history scrolled to line {line}: {bytes} bytes");
    }
}
