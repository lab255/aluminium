//! Reconcile and layout of a 1,000-row list (WS-7 Phase C).
//!
//! The core runs exactly as under a backend (a `UiCore` with the
//! heuristic measurer and the headless capabilities), with the mutation
//! batches dropped: what is measured is the core's own work.
//!
//! `ALUMINIUM_BENCH_SLOWDOWN=<n>` does every iteration's work n times. CI
//! runs it at 2 to prove the regression check catches a 2× slowdown (see
//! `.github/scripts/bench-compare.sh`).

#[path = "support/list_app.rs"]
mod list_app;

use aluminium_core::{Event, WindowId};
use criterion::{criterion_group, criterion_main, BatchSize, Criterion};
use list_app::{items, mount, Mount};
use std::hint::black_box;

const WINDOW: WindowId = WindowId(1);

fn slowdown() -> u32 {
    std::env::var("ALUMINIUM_BENCH_SLOWDOWN")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(1)
}

fn reconcile(c: &mut Criterion) {
    let reps = slowdown();
    let mut group = c.benchmark_group("reconcile");
    // Every row's text changes: the keyed reconcile walks all 1,000 rows
    // and sets one prop on each.
    group.bench_function("list_1000_update_every_row", |b| {
        let Mount { ref core, list, .. } = mount();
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
        let Mount { ref core, list, .. } = mount();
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
        let Mount { ref core, .. } = mount();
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
