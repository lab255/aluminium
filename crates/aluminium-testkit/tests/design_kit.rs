//! WS-9 Phase C acceptance check on the real theme-rs example (the kit
//! playground since WS-11 Phase C4): switching between built-in kits
//! patches widgets with `SetProp`, plus `SetFrame` (and the scroll content
//! size that follows frames) where metrics differ, and never creates or
//! destroys one.
//!
//! The playground's window is the platform default; the kits apply inside
//! a `ThemeScope` with a fixed themed tier, so a kit-to-kit switch never
//! changes a control's tier. The preset picker is a native pop-up.

use aluminium_core::{Event, HeuristicMeasurer, Mutation, Prop, UiCore, WidgetKind};
use aluminium_testkit::examples::Example;

#[test]
fn switching_kits_in_theme_rs_patches_props_and_frames_only() {
    let core = UiCore::new(Example::named("theme-rs").app());
    core.set_measurer(HeuristicMeasurer);
    let init = core.init();
    // The preset picker: Aluminium, Graphite, Sorbet, Paper, Fluent, Custom.
    let picker = init
        .iter()
        .find_map(|m| match m {
            Mutation::Create {
                id,
                kind: WidgetKind::Select,
                props,
                ..
            } if props.contains(&Prop::AccessibilityIdentifier("kit.preset".into())) => Some(*id),
            _ => None,
        })
        .expect("the preset picker");
    let (mut props, mut frames, mut scroll_sizes) = (0, 0, 0);
    // From Aluminium (0): Graphite, Sorbet, Paper, Fluent, Aluminium,
    // Sorbet, Graphite.
    for index in [1, 2, 3, 4, 0, 2, 1] {
        let batch = core.handle_event(Event::SelectionChanged { id: picker, index });
        assert!(!batch.is_empty(), "kit {index} changed nothing");
        for m in &batch {
            match m {
                Mutation::SetProp { .. } => props += 1,
                Mutation::SetFrame { .. } => frames += 1,
                // The scroll view's content size, which follows the frames;
                // allowed, but it does not count as a frame change.
                Mutation::SetScrollContentSize { .. } => scroll_sizes += 1,
                other => panic!("kit {index}: unexpected {other:?}"),
            }
        }
    }
    // The kits have different type scales, densities and control heights,
    // so frames move as well as colours.
    assert!(props > 0, "no SetProp");
    assert!(
        frames > 0,
        "no SetFrame ({scroll_sizes} scroll content sizes)"
    );
}
