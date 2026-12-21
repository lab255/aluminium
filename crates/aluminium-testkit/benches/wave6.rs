//! Core time of the wave 6 shared protocol (`WAVE6.md` §1.3, §9.3): the
//! groups `rows`, `cells` and `controls`. Widget phases add their own cases
//! to these groups; W6-A2 lands what it owns:
//!
//! - `rows`: a scroll step through the headless reference with a scripted
//!   rows core, at 1,000 and 1,000,000 rows (the cost must not depend on
//!   the count, §3.8); mapping a late selection through eight edits;
//!   Select All over 100,000 rows, with and without disabled rows.
//! - `cells`: the patch applier on a full screen and on a scroll.
//! - `controls`: the date and gradient helpers the pickers use, and
//!   opening the drawn calendar (W6-K1, §4.6: 5 ms in the core).
//!
//! `ALUMINIUM_BENCH_SLOWDOWN=<n>` does every iteration's work n times, as
//! in the `list` bench, so CI's seeded 2× self-test covers these too.

use aluminium_core::cells::patch::CellViewport;
use aluminium_core::headless::HeadlessUi;
use aluminium_core::protocol::*;
use aluminium_core::rows::selection::SelectionModel;
use aluminium_core::rows::EditLog;
use aluminium_core::runtime::{OwnerReply, WidgetOwner};
use aluminium_core::{signal, App, Column, DatePicker, Window};
use criterion::{criterion_group, criterion_main, Criterion};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::hint::black_box;
use std::rc::Rc;
use std::time::{Duration, Instant};

fn slowdown() -> u32 {
    std::env::var("ALUMINIUM_BENCH_SLOWDOWN")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(1)
}

// ---------------------------------------------------------------------------
// rows

/// A scripted rows core: puts the visible rows and an overscan of 5,
/// releases the rest.
struct StandIn {
    table: WidgetId,
    count: u32,
    held: BTreeSet<u32>,
}

struct Owner(Rc<RefCell<StandIn>>);

fn row(index: u32) -> TableRow {
    TableRow::new(
        RowId(index as u64 + 1),
        index,
        24.0,
        vec![TableCell::text(format!("row {index}"))],
    )
}

impl WidgetOwner for Owner {
    fn event(&self, event: Event) -> OwnerReply {
        self.reply(event).into()
    }
}

impl Owner {
    fn reply(&self, event: Event) -> Vec<Mutation> {
        let mut m = self.0.borrow_mut();
        let Event::RowsVisible { rows, .. } = event else {
            return Vec::new();
        };
        let first = rows.first.saturating_sub(5);
        let end = (rows.first + rows.count + 5).min(m.count);
        let put: Vec<TableRow> = (first..end)
            .filter(|i| !m.held.contains(i))
            .map(row)
            .collect();
        let gone: Vec<RowId> = m
            .held
            .iter()
            .filter(|i| **i < first || **i >= end)
            .map(|i| RowId(*i as u64 + 1))
            .collect();
        m.held = (first..end).collect();
        let mut out = Vec::new();
        if !put.is_empty() {
            out.push(Mutation::PutRows {
                id: m.table,
                rows: put,
            });
        }
        if !gone.is_empty() {
            out.push(Mutation::ReleaseRows {
                id: m.table,
                rows: gone,
            });
        }
        out
    }
}

/// A 480pt table of `count` rows, mounted through the headless reference.
fn table(count: u32) -> (HeadlessUi, WidgetId) {
    let mut ui = HeadlessUi::new(App::new().window(Window::new("t", || Column::new().into())));
    let table = ui
        .core()
        .reserve_widget_id(NativeParent::Window(WindowId(1)));
    let core = Rc::new(RefCell::new(StandIn {
        table,
        count,
        held: BTreeSet::new(),
    }));
    ui.core()
        .set_widget_owner(table, Some(Rc::new(Owner(core))));
    let model = TableModel::new(vec![TableColumnSpec::new(ColumnId(1), "Name", 200.0)], 24.0);
    ui.apply_mutations(vec![
        Mutation::Create {
            id: table,
            kind: WidgetKind::Table,
            parent: NativeParent::Window(WindowId(1)),
            props: vec![Prop::TableModel(Box::new(model))],
            before: None,
        },
        Mutation::EditRows {
            id: table,
            revision: 1,
            edit: RowEdit::Reset {
                count,
                held: Vec::new(),
            },
            anchor: AnchorRule::Start,
        },
        Mutation::SetFrame {
            id: table,
            frame: Rect::new(0.0, 0.0, 300.0, 480.0),
        },
    ]);
    (ui, table)
}

fn range(first: u32, count: u32) -> RowRange {
    RowRange::new(first, count).expect("a range")
}

fn rows(c: &mut Criterion) {
    let reps = slowdown();
    let mut group = c.benchmark_group("rows");
    // One row's worth of scrolling, down and back: a new row in, one out,
    // a frame. The same at both counts.
    for count in [1_000u32, 1_000_000] {
        group.bench_function(format!("scroll_step_{count}"), |b| {
            let (mut ui, id) = table(count);
            ui.scroll_table_to(id, count / 2);
            let mut down = true;
            b.iter(|| {
                for _ in 0..reps {
                    ui.scroll_table_by(id, if down { 24.0 } else { -24.0 });
                    down = !down;
                    black_box(ui.take_presented(id));
                }
            });
        });
    }
    // A selection made eight edits ago (inserts, a move, a removal),
    // mapped to the current revision.
    group.bench_function("late_selection_8_edits", |b| {
        let mut log = EditLog::new();
        for i in 0..8u32 {
            log.record(match i % 3 {
                0 => RowEdit::Splice {
                    at: i * 10,
                    removed: 0,
                    inserted: 3,
                },
                1 => RowEdit::Move {
                    from: i * 7,
                    count: 4,
                    to: i * 20,
                },
                _ => RowEdit::Splice {
                    at: i * 5,
                    removed: 2,
                    inserted: 0,
                },
            });
        }
        let ranges: Vec<RowRange> = (0..1_000).map(|i| range(i * 4, 2)).collect();
        b.iter(|| {
            for _ in 0..reps {
                black_box(log.map_ranges(0, black_box(&ranges)));
            }
        });
    });
    // Select All on 100,000 enabled rows: one range.
    group.bench_function("select_all", |b| {
        b.iter(|| {
            for _ in 0..reps {
                let mut model = SelectionModel::new(TableSelection::Multiple);
                model.intent(SelectIntent::All, 100_000, &mut |_| true);
                black_box(model.ranges().len());
            }
        });
    });
    // Select All with every second row disabled: 50,000 ranges.
    group.bench_function("select_all_holes", |b| {
        b.iter(|| {
            for _ in 0..reps {
                let mut model = SelectionModel::new(TableSelection::Multiple);
                model.intent(SelectIntent::All, 100_000, &mut |i| i % 2 == 0);
                black_box(model.ranges().len());
            }
        });
    });
    group.finish();
}

// ---------------------------------------------------------------------------
// cells

const COLUMNS: u16 = 200;
const ROWS: u16 = 60;

fn line(n: u64) -> String {
    let text = format!("{n:>6} the quick brown fox jumps over the lazy dog ");
    text.chars().cycle().take(COLUMNS as usize).collect()
}

/// A full screen of text, as a snapshot.
fn snapshot(revision: u64, top: u64) -> CellPatch {
    let mut p = CellPatch::new(revision, None, (COLUMNS, ROWS), top);
    p.paints = (0..PAINT_FIRST_FREE)
        .map(|i| (i, CellPaint::new(Rgba::rgb(i as u8, 0, 0))))
        .collect();
    p.runs = (0..ROWS)
        .map(|r| {
            CellRun::new(
                r,
                0,
                COLUMNS,
                line(top + r as u64),
                RunShape::Single,
                PAINT_DEFAULT,
            )
        })
        .collect();
    p.cursor = CursorPatch::Hidden;
    p.selection = Some(Vec::new());
    p
}

fn cells(c: &mut Criterion) {
    let reps = slowdown();
    let mut group = c.benchmark_group("cells");
    // Every cell of a 200×60 screen replaced.
    group.bench_function("full_screen_patch", |b| {
        let patch = snapshot(1, 0);
        let mut viewport = CellViewport::new();
        b.iter(|| {
            for _ in 0..reps {
                viewport.apply(black_box(&patch)).expect("a valid patch");
            }
        });
    });
    // One line of output: the screen shifts up a row and one line is
    // written at the bottom.
    group.bench_function("scroll_one_line", |b| {
        let mut viewport = CellViewport::new();
        viewport.apply(&snapshot(1, 0)).expect("a valid patch");
        let mut revision = 1;
        b.iter(|| {
            for _ in 0..reps {
                let top = revision;
                let mut p = CellPatch::new(revision + 1, Some(revision), (COLUMNS, ROWS), top);
                p.shift = Some(CellShift::new(0, ROWS, 1));
                p.runs = vec![CellRun::new(
                    ROWS - 1,
                    0,
                    COLUMNS,
                    line(top + ROWS as u64 - 1),
                    RunShape::Single,
                    PAINT_DEFAULT,
                )];
                viewport.apply(&p).expect("a valid patch");
                revision += 1;
            }
        });
    });
    group.finish();
}

// ---------------------------------------------------------------------------
// controls

fn controls(c: &mut Criterion) {
    let reps = slowdown();
    let mut group = c.benchmark_group("controls");
    // A month of calendar cells' dates, a day apart.
    group.bench_function("date_from_unix_1000", |b| {
        b.iter(|| {
            for _ in 0..reps {
                for day in 0..1_000i64 {
                    black_box(DateTime::from_unix_seconds(black_box(
                        1_767_225_600 + day * 86_400,
                    )));
                }
            }
        });
    });
    // The drawn calendar opened and closed again: a press of the field's
    // button through the core, its batch applied to the headless reference.
    // The widgets it makes are counted in the core's own tests (at most
    // 110).
    group.bench_function("calendar_open", |b| {
        let mut ui = HeadlessUi::new(App::new().window(Window::new("t", || {
            let due = signal(Date::new(2026, 12, 15).expect("a date"));
            Column::new()
                .child(DatePicker::new(due).test_id("due"))
                .into()
        })));
        let button = ui.find_by_test_id("due.open").expect("the field's button");
        let window = WindowId(1);
        b.iter_custom(|iterations| {
            let mut spent = Duration::ZERO;
            for _ in 0..iterations {
                // Only the opening is timed.
                for _ in 0..reps {
                    let start = Instant::now();
                    ui.click_id(button);
                    spent += start.elapsed();
                    assert!(ui.find_by_test_id("due.2026-12-15").is_some(), "open");
                    ui.press_key(window, Key::Escape, Modifiers::NONE);
                    ui.run_until_idle(Duration::from_secs(1)).expect("idle");
                    assert!(ui.find_by_test_id("due.2026-12-15").is_none(), "closed");
                }
            }
            spent
        });
    });
    // The check a backend makes before drawing a gradient, at 16 stops.
    group.bench_function("gradient_is_valid_16", |b| {
        let stops = (0..16)
            .map(|i| GradientStop::new(i as f32 / 15.0, Rgba::rgb(i * 16, 0, 255 - i * 16)))
            .collect();
        let gradient = LinearGradient::new((0.0, 0.0), (1.0, 1.0), stops);
        b.iter(|| {
            for _ in 0..reps {
                for _ in 0..1_000 {
                    black_box(black_box(&gradient).is_valid());
                }
            }
        });
    });
    group.finish();
}

criterion_group!(benches, rows, cells, controls);
criterion_main!(benches);
