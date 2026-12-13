//! WS-9 Phase C acceptance check on the real gallery example, under a theme
//! the test switches: between design kits (the Aluminium kit with and
//! without a rose accent) widgets are patched with `SetProp`, plus
//! `SetFrame` (and the scroll content size that follows frames) where
//! metrics differ, and none is created or destroyed. Switching to a system
//! preset changes the control style (themed to native), so there the
//! controls swap tier (WS-2C), keeping their selection.
//!
//! It ran on theme-rs's own theme picker until the theme playground was
//! rebuilt (#53); the gallery has every control and no theme of its own,
//! so the test gives it one.

use aluminium_core::theme::kit::DesignKit;
use aluminium_core::{
    AccessibilityRole, Event, HeuristicMeasurer, Key, Modifiers, Mutation, Prop, Rgba, Theme,
    UiCore, WidgetId, WidgetKind,
};
use aluminium_testkit::examples::Example;

fn rose() -> Theme {
    DesignKit::aluminium()
        .accent(Rgba::rgb(225, 29, 72))
        .build()
}

#[test]
fn switching_kits_in_the_gallery_patches_props_and_frames_and_a_preset_swaps_the_tier() {
    let theme = aluminium_core::reactive::signal(DesignKit::aluminium().build());
    let core = UiCore::new(Example::named("gallery-rs").app().theme(theme));
    core.set_measurer(HeuristicMeasurer);
    let init = core.init();
    // The gallery's fruit picker (the Controls page's Select in its Rest
    // state). Under the kit, controls are drawn in the themed tier, so it is
    // a pop-up button surface, picked from with the keyboard.
    let fruit = |m: &Mutation, kind: WidgetKind| -> Option<WidgetId> {
        match m {
            Mutation::Create {
                id, kind: k, props, ..
            } if *k == kind && props.contains(&Prop::AccessibilityLabel("Select, Rest".into())) => {
                Some(*id)
            }
            _ => None,
        }
    };
    let picker = init
        .iter()
        .find(|m| {
            fruit(m, WidgetKind::Surface).is_some()
                && matches!(m, Mutation::Create { props, .. }
                    if props.contains(&Prop::AccessibilityRole(AccessibilityRole::PopUpButton)))
        })
        .and_then(|m| fruit(m, WidgetKind::Surface))
        .expect("the themed fruit picker");
    // Pick the second fruit, so the swap below has a selection to keep.
    let batch = core.handle_event(Event::KeyDown {
        id: picker,
        key: Key::ArrowDown,
        modifiers: Modifiers::NONE,
    });
    assert!(!batch.is_empty(), "the picker did not pick");

    let (mut props, mut frames, mut scroll_sizes) = (0, 0, 0);
    // Within the kit's themed tier: rose, Aluminium, rose, Aluminium.
    for (name, next) in [
        ("rose", rose as fn() -> Theme),
        ("aluminium", || DesignKit::aluminium().build()),
        ("rose", rose),
        ("aluminium", || DesignKit::aluminium().build()),
    ] {
        theme.set(next());
        let batch = core.flush();
        assert!(!batch.is_empty(), "{name} changed nothing");
        for m in &batch {
            match m {
                Mutation::SetProp { .. } => props += 1,
                Mutation::SetFrame { .. } => frames += 1,
                // The scroll view's content size, which follows the frames;
                // allowed, but it does not count as a frame change.
                Mutation::SetScrollContentSize { .. } => scroll_sizes += 1,
                other => panic!("{name}: unexpected {other:?}"),
            }
        }
    }
    assert!(props > 0, "no SetProp");

    // To the macOS system preset, whose controls are native: the controls
    // swap tier, and the picker comes back as a native pop-up button that
    // keeps the pick.
    theme.set(Theme::macos());
    let batch = core.flush();
    assert!(
        batch
            .iter()
            .any(|m| matches!(m, Mutation::Destroy { id } if *id == picker)),
        "the themed picker was not swapped"
    );
    assert!(
        batch.iter().any(|m| fruit(m, WidgetKind::Select).is_some()
            && matches!(m, Mutation::Create { props, .. } if props.contains(&Prop::Selected(1)))),
        "no native fruit picker keeping the pick on the preset"
    );
    frames += batch
        .iter()
        .filter(|m| matches!(m, Mutation::SetFrame { .. }))
        .count();
    // The preset and the kit have different type scales, so frames move as
    // well as colours.
    assert!(
        frames > 0,
        "no SetFrame ({scroll_sizes} scroll content sizes)"
    );
}
