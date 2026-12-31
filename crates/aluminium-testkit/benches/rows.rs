//! Core time of the rows core (`WAVE6.md` §3.8), on the headless
//! reference with the real `Table`: the fixture is four text columns of 12
//! ASCII characters, `u64` keys, all rows enabled, a 600pt viewport.
//!
//! Group `rows`, beside W6-A2's cases in `benches/wave6.rs` (which drive a
//! scripted stand-in): `mount_100k`, `core_scroll_step_1000` and
//! `core_scroll_step_1000000` (must differ by less than 20%),
//! `page_jump_1m`, `closure_update_100k`, `store_update_100k`,
//! `core_select_all` and `core_select_all_holes`; and
//! `core_hosted_step_measured_100` and `core_hosted_step_measured_10000`, a
//! step of a table with a view in every row after so many of its rows were
//! measured (must differ by less than 20%); and
//! `end_after_first_row_measured_<n>` and `end_after_last_row_measured_<n>`,
//! where the end of the table is after that row got another height, with n
//! rows measured: the first grows with n (a step for every 128 rows), the
//! last must not.
//!
//! `ALUMINIUM_BENCH_SLOWDOWN=<n>` does every iteration's work n times, as
//! in the `list` bench.

use aluminium_core::components::content::{Cell, RowInfo, RowStore, Table, TableColumn};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::protocol::{
    AnchorRule, ColumnId, RowEdit, RowId, SelectIntent, TableCell, TableColumnSpec, TableModel,
    TableRow, WidgetId, WidgetKind,
};
use aluminium_core::rows::{TablePolicy, TableState};
use aluminium_core::{signal, App, Button, Signal, Window};
use criterion::{criterion_group, criterion_main, Criterion};
use std::hint::black_box;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Counts the bytes live, for the memory a row costs (§3.8: 64 bytes a
/// row beyond the app's items).
struct Counting;

static LIVE: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

unsafe impl std::alloc::GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size() as isize, std::sync::atomic::Ordering::Relaxed);
        unsafe { std::alloc::System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        LIVE.fetch_sub(layout.size() as isize, std::sync::atomic::Ordering::Relaxed);
        unsafe { std::alloc::System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn live() -> isize {
    LIVE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Bytes a row of a mounted table of 1,000,000 rows costs beyond the
/// app's items (one `Vec<u64>` the app holds, and the copy the closure
/// returns, which the core keeps in place of the app's), after a scroll
/// and a Select All, which build the key index and the selection.
fn memory_per_row() -> f64 {
    let count = 1_000_000u64;
    let items: Rc<Vec<u64>> = Rc::new((0..count).collect());
    let item_bytes = (count as usize * std::mem::size_of::<u64>()) as isize;
    let before = live();
    let mut ui = closure_table(signal(items.clone()), false);
    let table = the_table(&ui);
    ui.scroll_table_to(table, 500_000);
    ui.click_row(table, 500_001);
    ui.select_intent(table, SelectIntent::All);
    let used = live() - before - item_bytes;
    drop(ui);
    used as f64 / count as f64
}

fn slowdown() -> u32 {
    std::env::var("ALUMINIUM_BENCH_SLOWDOWN")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(1)
}

/// The fixture's columns on `table`.
fn columns(mut t: Table<u64, u64>) -> Table<u64, u64> {
    for c in 0..4 {
        t = t.column(TableColumn::new(
            format!("c{c}"),
            format!("Column {c}"),
            move |k: &u64| Cell::text(format!("{c}-{k:010}")),
        ));
    }
    t
}

fn window(view: impl Fn() -> aluminium_core::View + 'static) -> App {
    App::new().window(Window::new("Rows", view).size(640.0, 600.0))
}

fn the_table(ui: &HeadlessUi) -> WidgetId {
    *ui.widgets
        .iter()
        .find(|(_, w)| w.kind == WidgetKind::Table)
        .expect("a table")
        .0
}

/// A table over a closure of `items`.
fn closure_table(items: Signal<Rc<Vec<u64>>>, holes: bool) -> HeadlessUi {
    HeadlessUi::new(window(move || {
        let selection = signal(Vec::new());
        columns(Table::new(move || (*items.get()).clone(), |k: &u64| *k))
            .multi_selection(selection)
            .row_info(move |k: &u64| RowInfo::new("").enabled(!holes || k.is_multiple_of(2)))
            .into()
    }))
}

/// A table with a view in every row, whose first `measured` rows were on
/// the screen: scrolled through, a page at a time.
fn hosted_table(measured: u32) -> (HeadlessUi, WidgetId) {
    let mut ui = HeadlessUi::new(window(|| {
        let items = || (0..200_000u64).collect();
        Table::new(items, |k: &u64| *k)
            .column(TableColumn::new("key", "Key", |k: &u64| {
                Cell::text(k.to_string())
            }))
            .column(TableColumn::new("view", "View", |k: &u64| {
                let title = format!("Open {k}");
                Cell::view(move || Button::new(title.clone()))
            }))
            .into()
    }));
    let table = the_table(&ui);
    let page = ui.table(table).visible().map_or(10, |v| v.count);
    for top in (0..measured).step_by(page as usize) {
        ui.scroll_table_to(table, top);
    }
    (ui, table)
}

const TABLE: WidgetId = WidgetId(1);

fn bare_row(index: u32, height: f32) -> TableRow {
    let cells = vec![TableCell::text("")];
    TableRow::new(RowId(u64::from(index) + 1), index, height, cells)
}

/// What a backend holds of a table whose rows were all measured, and
/// released again.
fn measured_table(rows: u32) -> TableState {
    let mut table = TableState::new(TablePolicy::GTK);
    let columns = vec![TableColumnSpec::new(ColumnId(1), "Key", 80.0)];
    table.set_model(TABLE, TableModel::new(columns, 24.0));
    let all = RowEdit::Splice {
        at: 0,
        removed: 0,
        inserted: rows,
    };
    table.edit(TABLE, 1, all, AnchorRule::KeepTop);
    for first in (0..rows).step_by(1_000) {
        let page = first..rows.min(first + 1_000);
        table.put(TABLE, page.clone().map(|i| bare_row(i, 18.0)).collect());
        let ids: Vec<RowId> = page.map(|i| RowId(u64::from(i) + 1)).collect();
        table.release(&ids);
    }
    table
}

fn rows(c: &mut Criterion) {
    let n = slowdown();
    eprintln!(
        "rows/memory_per_row: {:.1} bytes beyond the app's items (target 64)",
        memory_per_row()
    );
    let mut group = c.benchmark_group("rows");

    let hundred_k: Rc<Vec<u64>> = Rc::new((0..100_000).collect());
    group.bench_function("mount_100k", |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                for _ in 0..n {
                    let items = signal(hundred_k.clone());
                    let start = Instant::now();
                    let ui = closure_table(items, false);
                    total += start.elapsed();
                    black_box(&ui);
                    drop(ui);
                }
            }
            total
        })
    });

    // A step of 3 rows, the same cost at 1,000 and 1,000,000 rows: the
    // same step each iteration, from a viewport reset (untimed) to the
    // middle of the rows.
    for count in [1_000u64, 1_000_000] {
        let mut ui = closure_table(signal(Rc::new((0..count).collect())), false);
        let table = the_table(&ui);
        let base = count as u32 / 2;
        group.bench_function(format!("core_scroll_step_{count}"), |b| {
            b.iter_custom(|iters| {
                let mut total = Duration::ZERO;
                for _ in 0..iters {
                    for _ in 0..n {
                        ui.scroll_table_to(table, base);
                        let start = Instant::now();
                        ui.scroll_table_to(table, base + 3);
                        total += start.elapsed();
                    }
                }
                total
            })
        });
    }

    // The same step, at the end of the rows measured: every view of the
    // rows on the screen is placed by the heights of all rows before it.
    for measured in [100u32, 10_000] {
        let (mut ui, table) = hosted_table(measured);
        group.bench_function(format!("core_hosted_step_measured_{measured}"), |b| {
            b.iter_custom(|iters| {
                let mut total = Duration::ZERO;
                for _ in 0..iters {
                    for _ in 0..n {
                        ui.scroll_table_to(table, measured - 40);
                        let start = Instant::now();
                        ui.scroll_table_to(table, measured - 37);
                        total += start.elapsed();
                    }
                }
                total
            })
        });
    }

    // The sums of the heights alone: what follows the row that changed is
    // added up again.
    for measured in [10_000u32, 1_000_000] {
        let mut table = measured_table(measured);
        for (which, index) in [("first", 0), ("last", measured - 1)] {
            let mut tall = false;
            group.bench_function(format!("end_after_{which}_row_measured_{measured}"), |b| {
                b.iter_custom(|iters| {
                    let mut total = Duration::ZERO;
                    for _ in 0..iters {
                        for _ in 0..n {
                            tall = !tall;
                            let row = bare_row(index, if tall { 19.0 } else { 18.0 });
                            let start = Instant::now();
                            table.put(TABLE, vec![row]);
                            black_box(table.top_of(measured));
                            total += start.elapsed();
                        }
                    }
                    total
                })
            });
        }
    }

    {
        let mut ui = closure_table(signal(Rc::new((0..1_000_000).collect())), false);
        let table = the_table(&ui);
        let page = ui.table(table).visible().map_or(25, |v| v.count);
        let mut top = 0u32;
        group.bench_function("page_jump_1m", |b| {
            b.iter(|| {
                for _ in 0..n {
                    top = (top + page) % 999_000;
                    ui.scroll_table_to(table, top);
                }
            })
        });
    }

    {
        let items = signal(hundred_k.clone());
        let mut ui = closure_table(items, false);
        let mut k = 0u64;
        group.bench_function("closure_update_100k", |b| {
            b.iter(|| {
                for _ in 0..n {
                    // One item changes: a new key at 50,000.
                    k += 1;
                    let mut next = (*items.get()).clone();
                    next[50_000] = 1_000_000 + k;
                    items.set(Rc::new(next));
                    ui.flush();
                }
            })
        });
    }

    {
        // Rows of a key and a value: an update changes the value and keeps
        // the key, as `RowStore::update` requires.
        let store = RowStore::new((0..100_000u64).map(|k| (k, 0u64)).collect());
        let s = store.clone();
        let mut ui = HeadlessUi::new(window(move || {
            let mut t = Table::from_store(&s, |r: &(u64, u64)| r.0);
            for c in 0..4 {
                t = t.column(TableColumn::new(
                    format!("c{c}"),
                    format!("Column {c}"),
                    move |r: &(u64, u64)| Cell::text(format!("{c}-{:05}-{:04}", r.0, r.1)),
                ));
            }
            t.into()
        }));
        let mut k = 0u64;
        group.bench_function("store_update_100k", |b| {
            b.iter(|| {
                for _ in 0..n {
                    // A built row and one far away, in turn.
                    k += 1;
                    let at = if k.is_multiple_of(2) { 5 } else { 90_000 };
                    store.update(at, |r| r.1 = k % 10_000);
                    ui.flush();
                }
            })
        });
    }

    // Select All with the rows' metadata cold: the selection cut to one
    // row first, so pruning it reads nothing of the rows not built, then
    // the items read again (untimed) forget what was known of them.
    for (name, holes) in [("core_select_all", false), ("core_select_all_holes", true)] {
        let items = signal(hundred_k.clone());
        let mut ui = closure_table(items, holes);
        let table = the_table(&ui);
        group.bench_function(name, |b| {
            b.iter_custom(|iters| {
                let mut total = Duration::ZERO;
                for _ in 0..iters {
                    for _ in 0..n {
                        ui.click_row(table, 0);
                        items.set(hundred_k.clone());
                        ui.flush();
                        let start = Instant::now();
                        ui.select_intent(table, SelectIntent::All);
                        total += start.elapsed();
                        black_box(ui.table(table).selection.len());
                    }
                }
                total
            })
        });
    }
    group.finish();
}

criterion_group!(benches, rows);
criterion_main!(benches);
