//! WS-9 Phase C acceptance check on the real theme-rs example: switching
//! between its themes (the system preset, and the Aluminium kit with and
//! without a rose accent) patches widgets with `SetProp`, plus `SetFrame`
//! (and the scroll content size that follows frames) where metrics differ,
//! and never creates or destroys one.

use aluminium_core::{Event, HeuristicMeasurer, Mutation, UiCore, WidgetKind};
use aluminium_testkit::examples::Example;

#[test]
fn switching_kits_in_theme_rs_patches_props_and_frames_only() {
    let core = UiCore::new(Example::named("theme-rs").app());
    core.set_measurer(HeuristicMeasurer);
    let init = core.init();
    // The first Select is the theme picker: System, Aluminium, Aluminium
    // rose. The app starts on Aluminium.
    let picker = init
        .iter()
        .find_map(|m| match m {
            Mutation::Create {
                id,
                kind: WidgetKind::Select,
                ..
            } => Some(*id),
            _ => None,
        })
        .expect("the theme picker");
    let (mut props, mut frames, mut scroll_sizes) = (0, 0, 0);
    for index in [0, 2, 0, 1, 2, 1] {
        let batch = core.handle_event(Event::SelectionChanged { id: picker, index });
        assert!(!batch.is_empty(), "theme {index} changed nothing");
        for m in &batch {
            match m {
                Mutation::SetProp { .. } => props += 1,
                Mutation::SetFrame { .. } => frames += 1,
                // The scroll view's content size, which follows the frames;
                // allowed, but it does not count as a frame change.
                Mutation::SetScrollContentSize { .. } => scroll_sizes += 1,
                other => panic!("theme {index}: unexpected {other:?}"),
            }
        }
    }
    // The system preset and the kit have different type scales, so frames
    // move as well as colours.
    assert!(props > 0, "no SetProp");
    assert!(
        frames > 0,
        "no SetFrame ({scroll_sizes} scroll content sizes)"
    );
}
