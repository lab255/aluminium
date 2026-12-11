//! The layout pass scales linearly with the number of children, including
//! when many of them share an edge.

mod common;
use common::*;
use std::time::{Duration, Instant};

/// A named content builder for `n` children.
type Case = (&'static str, fn(usize) -> View);

/// The fastest of several resizes (the layout pass and the frames it
/// emits), so scheduling noise does not count.
fn resize_time(content: impl Fn() -> View + 'static) -> Duration {
    let core = UiCore::new(App::new().window(Window::new("test", content).size(600.0, 500.0)));
    core.init();
    (0..7)
        .map(|i| {
            let width = 603.0 + if i % 2 == 0 { 1.0 } else { 0.0 };
            let start = Instant::now();
            std::hint::black_box(core.handle_event(Event::WindowResized {
                window: WindowId(1),
                width,
                height: 500.0,
            }));
            start.elapsed()
        })
        .min()
        .expect("samples")
}

/// Astra: every hidden row is the same zero-size box, and the sibling scan
/// compared them pairwise. A column of 4,000 labels, 1% visible, went from
/// 0.4ms to 198ms per resize. Hidden children take no part in contacts, and
/// the contact search is O(n log n) even when every child shares an edge
/// (zero-height rows all at one position).
#[test]
fn relayout_scales_linearly_with_many_children() {
    let cases: [Case; 3] = [
        ("hidden labels", |n| {
            Column::new()
                .children((0..n).map(|i| Text::new("row").height(18.0).hidden(i % 100 != 0)))
                .into()
        }),
        ("zero-height surfaces", |n| {
            Column::new()
                .children((0..n).map(|_| Surface::new().height(0.0)))
                .into()
        }),
        ("labels", |n| {
            Column::new()
                .children((0..n).map(|_| Text::new("row").height(18.0)))
                .into()
        }),
    ];
    for (name, build) in cases {
        let small = resize_time(move || build(1000));
        let large = resize_time(move || build(4000));
        // Linear is a ratio of 4, quadratic 16. Below the floor the timings
        // are too small to compare.
        let ratio = large.as_secs_f64() / small.as_secs_f64().max(1e-9);
        assert!(
            large < Duration::from_millis(5) || ratio < 9.0,
            "{name}: 1k children {small:?}, 4k children {large:?} (×{ratio:.1})"
        );
    }
}
