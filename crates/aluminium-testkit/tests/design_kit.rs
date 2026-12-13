//! WS-9 Phase C acceptance check on the real theme-rs example: switching
//! between its themes (the system preset, and the Aluminium kit with and
//! without a rose accent) patches widgets with `SetProp`, plus `SetFrame`
//! (and the scroll content size that follows frames) where metrics differ,
//! and never creates or destroys one. Switching to the system preset
//! changes the control style (themed to native), so there the controls
//! swap tier (WS-2C), keeping their selection and focus.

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
    // From Aluminium (1), within the kit's themed tier: rose, Aluminium,
    // rose, Aluminium.
    for (index, key) in [
        (2, Key::ArrowDown),
        (1, Key::ArrowUp),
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
    assert!(props > 0, "no SetProp");
    // To the system preset (0), whose controls are native: the controls
    // swap tier, and the picker comes back as a native pop-up button that
    // keeps the choice. Nothing but controls is created.
    let batch = core.handle_event(Event::KeyDown {
        id: picker,
        key: Key::Home,
        modifiers: Modifiers::NONE,
    });
    assert!(
        batch
            .iter()
            .any(|m| matches!(m, Mutation::Destroy { id } if *id == picker)),
        "the themed picker was not swapped"
    );
    assert!(
        batch.iter().any(|m| matches!(
            m,
            Mutation::Create { kind: WidgetKind::Select, props, .. }
                if props.contains(&Prop::AccessibilityIdentifier("theme-picker".into()))
                    && props.contains(&Prop::Selected(0))
        )),
        "no native theme picker on System"
    );
    frames += batch
        .iter()
        .filter(|m| matches!(m, Mutation::SetFrame { .. }))
        .count();
    // The system preset and the kit have different type scales, so frames
    // move as well as colours.
    assert!(
        frames > 0,
        "no SetFrame ({scroll_sizes} scroll content sizes)"
    );
}
