//! The layout pass scales linearly with the number of children, including
//! when many of them share an edge.
//!
//! Complexity is measured in operations, not wall-clock time: the
//! frame-snapping contact search counts its steps (sort comparisons, sweep
//! visits, union-find steps), so the check is deterministic and cannot flake
//! on a busy CI runner.

//!
//! A unit test of the crate (included by `lib.rs` under `cfg(test)`), so
//! the step counter exists only in test builds and costs nothing in
//! release.

use crate::prelude::*;
use crate::runtime::__snapping_operations;
use crate::{Event, UiCore, WindowId};

/// A named content builder for `n` children.
type Case = (&'static str, fn(usize) -> View);

/// The contact-search steps one resize takes (the layout pass and the
/// frames it emits). The counter is per thread and each test runs on its
/// own thread, so other tests do not add to it.
fn resize_operations(content: impl Fn() -> View + 'static) -> u64 {
    let core = UiCore::new(App::new().window(Window::new("test", content).size(600.0, 500.0)));
    core.init();
    let before = __snapping_operations();
    let batch = core.handle_event(Event::WindowResized {
        window: WindowId(1),
        width: 604.0,
        height: 500.0,
    });
    assert!(!batch.is_empty(), "the resize relays out");
    __snapping_operations() - before
}

/// Astra: every hidden row is the same zero-size box, and the sibling scan
/// compared them pairwise. A column of 4,000 labels, 1% visible, went from
/// 0.4ms to 198ms per resize. Hidden children take no part in contacts, and
/// the contact search is O(n log n) even when every child shares an edge
/// (zero-height rows all at one position).
///
/// Linear growth from 1k to 4k children is a ratio of 4; `n log n` about
/// 4.8; quadratic 16. The pairwise scan this guards against measured a
/// ratio of about 16 in operations as it did in time.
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
        let small = resize_operations(move || build(1000));
        let large = resize_operations(move || build(4000));
        assert!(small > 0, "{name}: the contact search ran");
        let ratio = large as f64 / small as f64;
        assert!(
            ratio < 6.0,
            "{name}: 1k children took {small} steps, 4k took {large} (×{ratio:.1})"
        );
    }
}

/// Astra: a Shape's path change marked layout dirty even when its view box
/// (the only part of the path layout reads) stayed the same. Each path
/// update then relaid the whole window out.
#[test]
fn a_path_change_with_the_same_view_box_does_not_relayout() {
    let (redrawn, resized) = (crate::signal(0u32), crate::signal(false));
    let core = UiCore::new(
        App::new().window(
            Window::new("test", move || {
                Column::new()
                    .child(Shape::dynamic(move || {
                        let side = if resized.get() { 30.0 } else { 10.0 };
                        let tip = redrawn.get() as f32;
                        PathBuilder::new(side, side)
                            .move_to(0.0, 0.0)
                            .line_to(tip.min(side), side)
                            .build()
                    }))
                    .children((0..20).map(|_| Surface::new().height(10.0)))
                    .into()
            })
            .size(300.0, 400.0),
        ),
    );
    core.init();
    let before = __snapping_operations();
    redrawn.set(5);
    let batch = core.flush();
    assert!(
        batch
            .iter()
            .any(|m| matches!(m, crate::Mutation::SetProp { .. })),
        "the new path reaches the backend: {batch:?}"
    );
    assert_eq!(
        __snapping_operations(),
        before,
        "no relayout for the same view box"
    );

    resized.set(true);
    core.flush();
    assert!(
        __snapping_operations() > before,
        "a new view box relays out"
    );
}
