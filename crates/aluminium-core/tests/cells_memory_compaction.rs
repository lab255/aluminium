//! The cell grid's memory when the style table outgrows its first
//! compaction mark but most styles are in use, so compaction is declined
//! (Astra r2 #3): the history must not be left copied beside the
//! published text's. A full 200-column, 10,000-line history holds about
//! 18 MB (see `cells_memory.rs`); a second copy would add as much again,
//! so the frame that brings the styles may add at most 1 MB. Its own test
//! binary, with one test, so nothing else allocates meanwhile.

use aluminium_core::cells::{CellGridHandle, GridSize, History};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::prelude::*;
use aluminium_core::protocol::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The system allocator, counting the bytes live.
struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
        }
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract, passed on.
        unsafe { System.dealloc(p, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
        }
        p
    }

    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        let q = unsafe { System.realloc(p, layout, size) };
        if !q.is_null() {
            LIVE.fetch_add(size, Ordering::Relaxed);
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        }
        q
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const COLUMNS: u16 = 200;
const ROWS: u16 = 60;
const HISTORY: usize = 10_000;
/// What the styled frame may add: its style table and paints, not a
/// second history.
const LIMIT: usize = 1_000_000;

/// The words of line `n`, each in one of 16 styles.
fn words(n: usize) -> Vec<(String, CellStyle)> {
    let mut out = Vec::new();
    let mut width = 0;
    let mut i = n;
    while width < COLUMNS as usize {
        let word = ["lorem", "ipsum", "dolor", "sit", "amet", "elit"][i % 6];
        let word = format!("{word}{} ", i % 97);
        width += word.len();
        let style = CellStyle::new().foreground(Ansi::ALL[i % 16]);
        out.push((word, style));
        i += 7;
    }
    out
}

#[test]
fn declined_style_compaction_leaves_one_copy_of_the_history() {
    let before = LIVE.load(Ordering::Relaxed);
    let handle = CellGridHandle::new();
    let mut ui = {
        let handle = handle.clone();
        HeadlessUi::new(
            App::new().window(
                Window::new("memory", move || {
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
    let frame = |ui: &mut HeadlessUi| {
        ui.flush();
        ui.advance_timers(16);
        ui.flush();
    };
    // A full history in 16 styles, published.
    for chunk in 0..(HISTORY + ROWS as usize) / 500 + 1 {
        handle.sender().update(|f| {
            for n in chunk * 500..(chunk + 1) * 500 {
                let mut column = 0;
                for (word, style) in words(n) {
                    if column >= COLUMNS {
                        break;
                    }
                    column = f.put(ROWS - 1, column, &word, style).end();
                }
                f.scroll(0..ROWS, 1);
            }
        });
        frame(&mut ui);
    }
    let text = handle.text();
    assert!(text.end_line() - text.first_line() >= HISTORY as u64);
    drop(text);
    let filled = LIVE.load(Ordering::Relaxed) - before;
    // Then 1,025 styles, every one on the screen: the table reaches its
    // first compaction mark with nearly all of it in use, so it is kept.
    handle.sender().update(|f| {
        for n in 0..1025u32 {
            let style = CellStyle::new().foreground(CellColor::Rgba(Rgba::rgb(
                (n % 256) as u8,
                (n / 256) as u8,
                7,
            )));
            let (row, column) = ((n / 25) as u16, (n % 25) as u16 * 8);
            f.put(row % ROWS, column, "styled ", style);
        }
    });
    frame(&mut ui);
    frame(&mut ui);
    let viewport = &ui.grid(id).state.viewport;
    assert_eq!(viewport.size, (COLUMNS, ROWS + 1));
    let text = handle.text();
    let held = LIVE.load(Ordering::Relaxed) - before;
    eprintln!(
        "after a declined compaction: {:.2} MB live ({:.2} MB before); published text {} lines",
        held as f64 / 1e6,
        filled as f64 / 1e6,
        text.end_line() - text.first_line(),
    );
    assert!(held < filled + LIMIT, "{held} bytes, {filled} before");
}
