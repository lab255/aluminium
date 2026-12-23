//! Core time of the cell grid (`WAVE6.md` §6.7): `cells/full_frame`, a
//! whole new screen from the writer's frame to the patch applied, against
//! the 3 ms target.
//!
//! The fixture is §6.7's: 200 × 60 cells of ASCII in 16 paints, a style a
//! word (about 2,000 paint changes a screen), behind a full 10,000-line
//! history. Each iteration writes every cell of the screen with one of two
//! screens, in turn, so every iteration replaces every cell and does the
//! same work; the UI then takes the frame (publishing the text, diffing,
//! sending one `UpdateCells`) and the headless reference applies the
//! patch. The applier is not core time, so the number is an upper bound;
//! `wave6`'s `cells/full_screen_patch` measures the applier alone.
//!
//! `ALUMINIUM_BENCH_SLOWDOWN=<n>` does every iteration's work n times, as
//! in the `list` bench, so CI's seeded 2× self-test covers this too.

use aluminium_core::cells::{CellGridHandle, GridFrame, GridSize, History};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::prelude::*;
use aluminium_core::protocol::*;
use criterion::{criterion_group, criterion_main, Criterion};

const COLUMNS: u16 = 200;
const ROWS: u16 = 60;
const HISTORY: usize = 10_000;

fn slowdown() -> u32 {
    std::env::var("ALUMINIUM_BENCH_SLOWDOWN")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(1)
}

/// Line `n` of screen `which` (0 or 1): words in one of 16 styles each,
/// filling every column. The two screens differ in every cell's text or
/// style.
fn words(which: usize, n: usize) -> Vec<(String, CellStyle)> {
    const WORDS: [&str; 8] = [
        "lorem", "ipsum", "dolor", "sit", "amet", "elit", "sed", "do",
    ];
    let mut out = Vec::new();
    let mut width = 0;
    let mut i = n * 5 + which * 3;
    while width < COLUMNS as usize {
        let mut word = format!("{}{} ", WORDS[i % 8], which);
        word.truncate(COLUMNS as usize - width);
        width += word.len();
        let style = CellStyle::new().foreground(Ansi::ALL[(i + which * 8) % 16]);
        out.push((word, style));
        i += 1;
    }
    out
}

fn write_line(f: &mut GridFrame<'_>, row: u16, line: &[(String, CellStyle)]) {
    let mut column = 0;
    for (word, style) in line {
        column = f.put(row, column, word, *style).end();
    }
}

struct Fixture {
    ui: HeadlessUi,
    handle: CellGridHandle,
    id: WidgetId,
    /// The two screens' lines.
    screens: [Vec<Vec<(String, CellStyle)>>; 2],
    next: usize,
}

impl Fixture {
    fn new() -> Self {
        let handle = CellGridHandle::new();
        let ui = {
            let handle = handle.clone();
            HeadlessUi::new(
                App::new().window(
                    Window::new("bench", move || {
                        CellGrid::new(&handle)
                            .label("console")
                            .size(GridSize::Fixed {
                                columns: COLUMNS,
                                rows: ROWS,
                            })
                            .history(History::Lines(HISTORY))
                            .into()
                    })
                    .size(2000.0, 1200.0),
                ),
            )
        };
        let id = ui.only(WidgetKind::CellGrid);
        let screens = [0, 1].map(|w| (0..ROWS as usize).map(|n| words(w, n)).collect());
        let mut f = Fixture {
            ui,
            handle,
            id,
            screens,
            next: 0,
        };
        // A full history.
        for chunk in 0..(HISTORY + ROWS as usize) / 500 + 1 {
            f.handle.sender().update(|frame| {
                for n in chunk * 500..(chunk + 1) * 500 {
                    write_line(frame, ROWS - 1, &words(n % 2, n));
                    frame.scroll(0..ROWS, 1);
                }
            });
            f.settle();
        }
        f
    }

    fn settle(&mut self) {
        self.ui.flush();
        self.ui.advance_timers(16);
        self.ui.advance_timers(16);
    }

    /// The writer puts a whole new screen; the UI takes it.
    fn frame(&mut self) {
        let screen = &self.screens[self.next];
        self.next = 1 - self.next;
        self.handle.sender().update(|f| {
            for (row, line) in screen.iter().enumerate() {
                write_line(f, row as u16, line);
            }
        });
        self.settle();
    }

    fn revision(&self) -> u64 {
        self.ui
            .grid(self.id)
            .state
            .viewport
            .revision
            .expect("a revision")
    }
}

fn cells(c: &mut Criterion) {
    let reps = slowdown();
    let mut group = c.benchmark_group("cells");
    let mut f = Fixture::new();
    // The fixture is what §6.7 says, and each frame is one patch that
    // replaces the screen.
    assert_eq!(f.ui.grid(f.id).state.viewport.size, (COLUMNS, ROWS + 1));
    assert_eq!(
        f.handle.text().first_line(),
        f.handle.text().screen_line() - HISTORY as u64
    );
    f.ui.log_cell_patches(f.id);
    for _ in 0..2 {
        let before = f.revision();
        f.frame();
        assert_eq!(f.revision(), before + 1, "one patch a frame");
        let patches = f.ui.take_cell_patches(f.id);
        let cells: usize = patches[0].runs.iter().map(|r| r.columns as usize).sum();
        let runs = patches[0].runs.len();
        assert_eq!(cells, COLUMNS as usize * ROWS as usize, "every cell");
        assert!((1_900..=2_400).contains(&runs), "{runs} paint changes");
        eprintln!("cells/full_frame fixture: {cells} cells, {runs} runs");
    }
    let mut f = Fixture::new();
    group.bench_function("full_frame", |b| {
        b.iter(|| {
            for _ in 0..reps {
                f.frame();
            }
        });
    });
    group.finish();
}

criterion_group!(benches, cells);
criterion_main!(benches);
