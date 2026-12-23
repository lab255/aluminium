//! The cell grid's memory (`WAVE6.md` §6.7): 8 bytes a cell, blank line
//! ends not stored, so a mounted 200-column grid with a full 10,000-line
//! history holds under 18 MB, counted by the allocator. Its own test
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
const LIMIT: usize = 18_000_000;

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
fn a_full_history_of_200_columns_holds_under_18_mb() {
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
    let mounted = LIVE.load(Ordering::Relaxed);
    // Twice the history, a frame at a time, so the cap has dropped lines.
    for chunk in 0..(2 * HISTORY + ROWS as usize) / 500 {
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
        ui.flush();
        ui.advance_timers(16);
        ui.flush();
    }
    let viewport = &ui.grid(id).state.viewport;
    assert_eq!(viewport.size, (COLUMNS, ROWS + 1));
    let text = handle.text();
    let held = LIVE.load(Ordering::Relaxed) - before;
    eprintln!(
        "a {COLUMNS}-column grid with {HISTORY} lines of history: {:.2} MB live \
         ({:.2} MB before any output), {:.2} bytes a cell; published text {} lines",
        held as f64 / 1e6,
        (mounted - before) as f64 / 1e6,
        held as f64 / (HISTORY as f64 * COLUMNS as f64),
        text.end_line() - text.first_line(),
    );
    assert!(held < LIMIT, "{held} bytes");
    // A client that reads the whole history makes its text once; reported,
    // not gated (§6.8: the text is made from the shared lines on demand).
    let whole = text.text();
    let read = LIVE.load(Ordering::Relaxed) - before - whole.len();
    eprintln!(
        "after a client reads all {} characters: {:.2} MB live",
        whole.len(),
        read as f64 / 1e6
    );
}
