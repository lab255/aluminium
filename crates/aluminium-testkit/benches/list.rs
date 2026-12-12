//! Reconcile and layout of a 1,000-row list (WS-7 Phase C).
//!
//! The core runs exactly as under a backend (a `UiCore` with the
//! heuristic measurer and the headless capabilities), with the mutation
//! batches dropped: what is measured is the core's own work.
//!
//! `ALUMINIUM_BENCH_SLOWDOWN=<n>` does every iteration's work n times. CI
//! runs it at 2 to prove the regression check catches a 2× slowdown (see
//! `.github/scripts/bench-compare.sh`).

use aluminium_core::headless::headless_capabilities;
use aluminium_core::prelude::*;
use aluminium_core::{Event, HeuristicMeasurer, UiCore, WindowId};
use criterion::{criterion_group, criterion_main, BatchSize, Criterion};
use std::hint::black_box;

const ROWS: u32 = 1_000;
const WINDOW: WindowId = WindowId(1);

fn slowdown() -> u32 {
    std::env::var("ALUMINIUM_BENCH_SLOWDOWN")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(1)
}

#[derive(Clone)]
struct Item {
    id: u32,
    title: String,
}

fn items(generation: u32) -> Vec<Item> {
    (0..ROWS)
        .map(|id| Item {
            id,
            title: format!("Row {id} · revision {generation}"),
        })
        .collect()
}

fn row(item: &Item) -> View {
    Row::new()
        .gap(8.0)
        .child(Text::new(item.title.clone()))
        .child(Button::new("Remove"))
        .into()
}

/// A started core showing the list, and the signal that drives it.
fn mount() -> (UiCore, Signal<Vec<Item>>) {
    let list = signal(items(0));
    let app = App::new().window(
        Window::new("Bench", move || {
            Scroll::new(list_keyed(
                move || list.get(),
                |item| item.id,
                |_, item| row(item),
            ))
            .into()
        })
        .size(600.0, 800.0),
    );
    let core = UiCore::new(app);
    core.set_measurer(HeuristicMeasurer);
    core.set_capabilities(headless_capabilities());
    black_box(core.init());
    (core, list)
}

fn reconcile(c: &mut Criterion) {
    let reps = slowdown();
    let mut group = c.benchmark_group("reconcile");
    // Every row's text changes: the keyed reconcile walks all 1,000 rows
    // and sets one prop on each.
    group.bench_function("list_1000_update_every_row", |b| {
        let (core, list) = mount();
        let mut generation = 0;
        b.iter(|| {
            for _ in 0..reps {
                generation += 1;
                list.set(items(generation));
                black_box(core.flush());
            }
        });
    });
    // The order reverses: every row but one moves (a `Reorder` each).
    group.bench_function("list_1000_reverse", |b| {
        let (core, list) = mount();
        b.iter(|| {
            for _ in 0..reps {
                list.update(|items| items.reverse());
                black_box(core.flush());
            }
        });
    });
    // Mounting from scratch: building, creating and laying out every row.
    // The mounts are returned, so criterion drops them outside the timing
    // (at every slowdown alike).
    group.bench_function("list_1000_mount", |b| {
        b.iter_batched(
            || (),
            |()| (0..reps).map(|_| mount()).collect::<Vec<_>>(),
            BatchSize::PerIteration,
        );
    });
    group.finish();
}

fn layout(c: &mut Criterion) {
    let reps = slowdown();
    let mut group = c.benchmark_group("layout");
    // A window resize lays out every row again, with no reconcile.
    group.bench_function("list_1000_resize", |b| {
        let (core, _list) = mount();
        let mut wide = false;
        b.iter(|| {
            for _ in 0..reps {
                wide = !wide;
                black_box(core.handle_event(Event::WindowResized {
                    window: WINDOW,
                    width: if wide { 640.0 } else { 600.0 },
                    height: 800.0,
                }));
            }
        });
    });
    group.finish();
}

criterion_group!(benches, reconcile, layout);
criterion_main!(benches);
