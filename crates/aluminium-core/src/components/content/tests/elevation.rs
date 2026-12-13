//! Containers draw the theme's elevations (WS-2C2): a container style that
//! names a level, and the theme's fallback look for a raised surface role,
//! take the level's shadow and fill, and follow a change to them.

use super::super::style::paint_component;
use crate::headless::HeadlessUi;
use crate::protocol::{Rgba, Shadow, SurfaceRole};
use crate::reactive::signal;
use crate::theme::{Color, ElevationLevel, Theme, ThemeScope};
use crate::view::{Column, Surface};
use crate::{App, Window};

const INK: Rgba = Rgba::rgb(10, 20, 30);
const TINT: Rgba = Rgba::rgb(200, 210, 220);

/// A level with a recognisable shadow (blur `blur`) and fill.
fn level(blur: f32, fill: Option<Rgba>) -> ElevationLevel {
    ElevationLevel::new(
        Some(crate::theme::Shadow::new(Color::Rgba(INK), 0.0, 2.0, blur)),
        fill.map(Color::Rgba),
    )
}

fn shadow(blur: f32) -> Option<Shadow> {
    Some(Shadow::new(
        crate::protocol::ColorValue::Rgba(INK),
        0.0,
        2.0,
        blur,
    ))
}

/// The theme with its raised, overlay and dialog levels replaced.
fn elevated(raised: f32, overlay: f32, dialog: f32, fill: Option<Rgba>) -> Theme {
    let mut theme = Theme::macos();
    theme.elevation.raised = level(raised, fill);
    theme.elevation.overlay = level(overlay, fill);
    theme.elevation.dialog = level(dialog, fill);
    theme
}

struct Look {
    shadow: Option<Shadow>,
    background: Option<Rgba>,
}

fn ui(theme: crate::reactive::Signal<Theme>) -> HeadlessUi {
    HeadlessUi::new(App::new().window(Window::new("t", move || {
        ThemeScope::new(
            theme,
            Column::new()
                .child(paint_component(Surface::new().test_id("toast"), |c| {
                    c.toast
                }))
                .child(paint_component(Surface::new().test_id("dialog"), |c| {
                    c.dialog
                }))
                .child(Surface::new().role(SurfaceRole::Card).test_id("card"))
                .child(Surface::new().role(SurfaceRole::Popover).test_id("popover"))
                .child(Surface::new().role(SurfaceRole::Group).test_id("group")),
        )
        .into()
    })))
}

#[test]
fn containers_draw_the_themes_elevations_and_follow_them() {
    let theme = signal(elevated(3.0, 5.0, 7.0, None));
    let mut ui = ui(theme);
    let w = |ui: &HeadlessUi, t: &str| -> Look {
        let w = ui.widget(ui.find_by_test_id(t).unwrap());
        Look {
            shadow: w.shadow.clone(),
            background: w.background,
        }
    };
    assert_eq!(
        w(&ui, "toast").shadow,
        shadow(5.0),
        "a toast floats at Overlay"
    );
    assert_eq!(w(&ui, "dialog").shadow, shadow(7.0), "a dialog at Dialog");
    assert_eq!(w(&ui, "card").shadow, shadow(3.0), "a card at Raised");
    assert_eq!(
        w(&ui, "popover").shadow,
        shadow(5.0),
        "a popover at Overlay"
    );
    assert_eq!(w(&ui, "group").shadow, None, "a group box is not raised");

    // A kit that tints instead of shadowing: the level's fill, no shadow.
    let mut flat = elevated(0.0, 0.0, 0.0, Some(TINT));
    flat.elevation.raised.shadow = None;
    flat.elevation.overlay.shadow = None;
    flat.elevation.dialog.shadow = None;
    theme.set(flat);
    ui.flush();
    for t in ["toast", "dialog", "card", "popover"] {
        assert_eq!(w(&ui, t).shadow, None, "{t}");
        assert_eq!(
            w(&ui, t).background,
            Some(TINT),
            "{t} takes the level's fill"
        );
    }
    assert_ne!(
        w(&ui, "group").background,
        Some(TINT),
        "a group box keeps its own fill"
    );
}
