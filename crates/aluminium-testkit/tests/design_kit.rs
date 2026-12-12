//! WS-9 Phase C acceptance check on the real theme-rs example: switching
//! between its themes (the system preset, and the Aluminium kit with and
//! without a rose accent) patches widgets with `SetProp`, plus `SetFrame`
//! (and the scroll content size that follows frames) where metrics differ,
//! and never creates or destroys one.

use aluminium_core::{
    AccessibilityRole, Event, HeuristicMeasurer, Key, Modifiers, Mutation, Prop, UiCore, WidgetKind,
};
use aluminium_testkit::examples::Example;

#[test]
fn switching_kits_in_theme_rs_patches_props_and_frames_only() {
    let core = UiCore::new(Example::named("theme-rs").app());
    core.set_measurer(HeuristicMeasurer);
    let init = core.init();
    // The theme picker: System, Aluminium, Aluminium rose. The app starts
    // on Aluminium, whose kit draws controls in the themed tier, so the
    // picker is a pop-up button surface, picked from with the keyboard.
    let picker = init
        .iter()
        .find_map(|m| match m {
            Mutation::Create {
                id,
                kind: WidgetKind::Surface,
                props,
                ..
            } if props.contains(&Prop::AccessibilityIdentifier("theme-picker".into()))
                && props.contains(&Prop::AccessibilityRole(AccessibilityRole::PopUpButton)) =>
            {
                Some(*id)
            }
            _ => None,
        })
        .expect("the theme picker");
    let (mut props, mut frames, mut scroll_sizes) = (0, 0, 0);
    // From Aluminium (1): System, rose, System, Aluminium, rose, Aluminium.
    for (index, key) in [
        (0, Key::Home),
        (2, Key::End),
        (0, Key::Home),
        (1, Key::ArrowDown),
        (2, Key::ArrowDown),
        (1, Key::ArrowUp),
    ] {
        let batch = core.handle_event(Event::KeyDown {
            id: picker,
            key,
            modifiers: Modifiers::NONE,
        });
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
