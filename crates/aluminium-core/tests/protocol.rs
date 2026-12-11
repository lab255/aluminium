//! Protocol-level types: colours, control sizes and backend capabilities.

mod common;
use aluminium_core::{Capabilities, ColorValue, ControlSize, Prop, SystemColor};
use common::*;

#[test]
fn rgba_converts_into_color_value_unchanged() {
    let rgba = Rgba::new(1, 2, 3, 4);
    assert_eq!(ColorValue::from(rgba), ColorValue::Rgba(rgba));
    assert_eq!(ColorValue::from(rgba).placeholder_rgba(), rgba);
    assert_eq!(
        ColorValue::from(SystemColor::Accent),
        ColorValue::System(SystemColor::Accent)
    );
}

#[test]
fn builder_colours_reach_the_protocol_as_color_values() {
    let core = UiCore::new(App::new().window(Window::new("t", || {
        Column::new()
            .child(Text::new("t").color(Rgba::rgb(9, 8, 7)))
            .child(Image::symbol("star").tint(Rgba::rgb(6, 5, 4)))
            .child(
                Surface::new()
                    .background(Rgba::rgb(3, 2, 1))
                    .border_color(Rgba::rgb(1, 1, 1)),
            )
            .into()
    })));
    let props: Vec<Prop> = core
        .init()
        .into_iter()
        .filter_map(|m| match m {
            Mutation::Create { props, .. } => Some(props),
            _ => None,
        })
        .flatten()
        .collect();
    for expected in [
        Prop::TextColor(Some(ColorValue::Rgba(Rgba::rgb(9, 8, 7)))),
        Prop::ImageTint(ColorValue::Rgba(Rgba::rgb(6, 5, 4))),
        Prop::Background(ColorValue::Rgba(Rgba::rgb(3, 2, 1))),
        Prop::BorderColor(ColorValue::Rgba(Rgba::rgb(1, 1, 1))),
    ] {
        assert!(props.contains(&expected), "missing {expected:?}");
    }
}

#[test]
fn control_size_defaults_to_regular() {
    assert_eq!(ControlSize::default(), ControlSize::Regular);
}

#[test]
fn capabilities_default_to_unsupported_and_round_trip() {
    let core = UiCore::new(App::new().window(Window::new("t", || Column::new().into())));
    assert_eq!(core.capabilities(), Capabilities::default());
    assert!(!core.capabilities().window_appearance_reports);
    assert!(!core.capabilities().window_appearance_override);
    assert!(!core.capabilities().timers);

    let mut declared = Capabilities::default();
    declared.timers = true;
    declared.file_dialogs = true;
    // Reporting and overriding appearance are declared separately.
    declared.window_appearance_reports = true;
    core.set_capabilities(declared);
    assert_eq!(core.capabilities(), declared);
    assert!(core.capabilities().timers && !core.capabilities().materials);
    assert!(core.capabilities().window_appearance_reports);
    assert!(!core.capabilities().window_appearance_override);
}
