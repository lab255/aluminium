//! The drawn colour picker under an assistive client: one app and one
//! script for the native tests of every backend (WAVE6.md §5.5, §9.9). It
//! reads and sets each number through the platform's own interface.

use super::adjustable::{Assistive, Reading};
use aluminium_core::prelude::*;
use aluminium_core::Rgba;

pub fn app() -> App {
    let window = Window::new("Colours", || {
        let (color, locked) = (
            signal(Rgba::rgb(0x33, 0x66, 0x99)),
            signal(Rgba::rgb(0x33, 0x66, 0x99)),
        );
        let hex = |Rgba { r, g, b, a }: Rgba| format!("{r:02X}{g:02X}{b:02X}{a:02X}");
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .align(Align::Start)
            .child(
                ColorPicker::new(color)
                    .style(ColorPickerStyle::Inline)
                    .alpha(true)
                    .a11y_label("Accent")
                    .test_id("accent"),
            )
            .child(
                ColorPicker::new(color)
                    .alpha(true)
                    .a11y_label("Tint")
                    .test_id("tint"),
            )
            .child(
                ColorPicker::new(locked)
                    .style(ColorPickerStyle::Inline)
                    .enabled(false)
                    .test_id("locked"),
            )
            .child(Text::dynamic(move || format!("color {}", hex(color.get()))))
            .child(Text::dynamic(move || {
                format!("locked {}", hex(locked.get()))
            }))
            .into()
    });
    App::new().window(window.size(420.0, 640.0))
}

/// Set the saturation, the brightness, the hue and the opacity, and be
/// refused by a disabled picker. `tree` is the platform's accessibility
/// tree as text.
pub fn run<C: Assistive>(client: &mut C, tree: impl Fn(&mut C) -> String) {
    let find = |client: &C, id: &str| {
        client
            .find(id)
            .unwrap_or_else(|| panic!("nothing has the id {id}"))
    };
    let reading = |value: f64, max: f64, words: &str| Reading {
        value,
        min: 0.0,
        max,
        words: Some(words.to_owned()),
    };
    let well = |tree: String, says: &str| {
        let line = tree.lines().find(|l| l.contains("id=\"tint\""));
        let line = line.unwrap_or_else(|| panic!("no well in\n{tree}"));
        let role = line.trim_start();
        assert!(
            role.starts_with("color-well \"Tint\"") || role.starts_with("button \"Tint\""),
            "{line}"
        );
        assert!(line.contains(&format!("value={says:?}")), "{line}");
    };
    well(tree(client), "blue, #336699");

    let saturation = find(client, "accent.saturation");
    assert_eq!(client.read(saturation), reading(67.0, 100.0, "67%"));
    assert_ne!(client.settable(saturation), Some(false));
    assert!(client.set(saturation, 100.0));
    assert!(client.shows("color 004D99FF"), "the saturation set");
    assert_eq!(client.read(saturation), reading(100.0, 100.0, "100%"));

    let brightness = find(client, "accent.brightness");
    assert_eq!(client.read(brightness), reading(60.0, 100.0, "60%"));
    assert!(client.set(brightness, 100.0));
    assert!(client.shows("color 0080FFFF"), "the brightness set");
    assert!(client.step(brightness, false, 1.0));
    assert!(client.shows("color 007EFCFF"), "one step down");
    assert_eq!(client.read(brightness), reading(99.0, 100.0, "99%"));

    let hue = find(client, "accent.hue");
    assert_eq!(client.read(hue), reading(210.0, 360.0, "210°"));
    assert!(client.set(hue, 0.0));
    assert!(client.shows("color FC0000FF"), "the hue set");

    let opacity = find(client, "accent.opacity");
    assert!(client.set(opacity, 50.0));
    assert!(client.shows("color FC000080"), "the opacity set");
    assert_eq!(client.read(opacity), reading(50.0, 100.0, "50%"));
    well(tree(client), "red, #FC000080");

    for part in ["saturation", "brightness", "hue"] {
        let locked = find(client, &format!("locked.{part}"));
        assert_ne!(client.settable(locked), Some(true), "{part}");
        assert!(!client.set(locked, 5.0), "{part}");
        assert!(!client.step(locked, true, 1.0), "{part}");
    }
    assert!(client.shows("locked 336699FF"));
}
