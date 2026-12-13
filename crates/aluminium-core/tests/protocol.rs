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

/// WS-1D2: text-on-accent and text-on-selection system colours, with
/// headless values that read on their fills in both appearances.
#[test]
fn text_on_accent_and_on_selection_are_system_colours_that_contrast_with_their_fills() {
    use aluminium_core::{Appearance, DefaultMetrics, PlatformMetrics, Rgba};
    fn contrast(a: Rgba, b: Rgba) -> f32 {
        let lum = |c: Rgba| {
            let ch = |v: u8| {
                let v = f32::from(v) / 255.0;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * ch(c.r) + 0.7152 * ch(c.g) + 0.0722 * ch(c.b)
        };
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }
    // 4.5:1 (WCAG AA for body text), except white on the accent: macOS's
    // dark accent gives 3.65:1, the platform's own pairing, so that one
    // native exception is held to 3:1 and no other pair is.
    for (text, fill, floor) in [
        (SystemColor::TextOnAccent, SystemColor::Accent, 3.0),
        (
            SystemColor::SelectedContentText,
            SystemColor::SelectedContentBackground,
            4.5,
        ),
    ] {
        for appearance in [Appearance::Light, Appearance::Dark] {
            let t = DefaultMetrics.system_color(text, appearance);
            let f = DefaultMetrics.system_color(fill, appearance);
            assert!(
                contrast(t, f) >= floor,
                "{text:?} on {fill:?} ({appearance:?}): {:.2}",
                contrast(t, f)
            );
        }
        assert_eq!(text.placeholder_rgba(), Rgba::rgb(255, 255, 255));
    }
    // Headless resolves them like any system colour.
    let mut ui = app(|| {
        Text::new("on accent")
            .color(ColorValue::System(SystemColor::TextOnAccent))
            .into()
    });
    ui.flush();
    let id = ui.find_by_text("on accent").unwrap();
    assert_eq!(ui.widget(id).text_color, Some(Rgba::rgb(255, 255, 255)));
}
