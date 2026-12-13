//! System colours: AppKit's dynamic colours, re-resolved per appearance.

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{ColorValue, Mutation, Prop, SystemColor};
use aluminium_core::{WidgetId, WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;

use objc2::rc::Retained;
use objc2_app_kit::{NSColor, NSColorSpace, NSTextField, NSView};

use super::common::{brightness, driver, force_appearance, only, render_layer, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "colors::system_colours_are_appkits_dynamic_colours",
        system_colours_are_appkits_dynamic_colours,
    ),
    (
        "colors::surface_layer_colours_follow_the_appearance",
        surface_layer_colours_follow_the_appearance,
    ),
];

fn set(driver: &mut MacosTestDriver, id: WidgetId, prop: Prop) {
    driver.apply(vec![Mutation::SetProp { id, prop }]);
}

/// Each `SystemColor` becomes the `NSColor` of the same meaning, which
/// AppKit redraws for the appearance, accent colour and contrast in use.
fn system_colours_are_appkits_dynamic_colours() {
    let mut driver =
        driver(App::new().window(Window::new("Colours", || Text::new("Coloured").into())));
    let label = only(&driver, WidgetKind::Label);
    let field: Retained<NSTextField> = driver
        .view(label)
        .expect("label view")
        .downcast()
        .expect("an NSTextField");
    let cases = [
        (SystemColor::Label, NSColor::labelColor()),
        (SystemColor::SecondaryLabel, NSColor::secondaryLabelColor()),
        (SystemColor::TertiaryLabel, NSColor::tertiaryLabelColor()),
        (
            SystemColor::PlaceholderText,
            NSColor::placeholderTextColor(),
        ),
        (SystemColor::Link, NSColor::linkColor()),
        (SystemColor::Accent, NSColor::controlAccentColor()),
        (
            SystemColor::WindowBackground,
            NSColor::windowBackgroundColor(),
        ),
        (
            SystemColor::ControlBackground,
            NSColor::controlBackgroundColor(),
        ),
        (SystemColor::Separator, NSColor::separatorColor()),
        (
            SystemColor::SelectedContentBackground,
            NSColor::selectedContentBackgroundColor(),
        ),
        (
            SystemColor::TextOnAccent,
            NSColor::alternateSelectedControlTextColor(),
        ),
        (
            SystemColor::SelectedContentText,
            NSColor::alternateSelectedControlTextColor(),
        ),
    ];
    for (system, expected) in cases {
        set(
            &mut driver,
            label,
            Prop::TextColor(Some(ColorValue::System(system))),
        );
        let actual = field.textColor().expect("a text colour");
        assert!(
            actual == expected,
            "{system:?}: text colour is {actual:?}, expected {expected:?}"
        );
    }
}

/// The colour of `view`'s rendering just inside its bottom-right corner,
/// clear of the text at the top left, where only the background shows.
fn corner(view: &NSView) -> Retained<NSColor> {
    let rep = render_layer(view);
    rep.colorAtX_y(rep.pixelsWide() - 4, rep.pixelsHigh() - 4)
        .expect("a pixel")
        .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
        .expect("an sRGB colour")
}

/// A layer takes a static colour, so a system background is resolved for
/// the surface's appearance and resolved again when it changes: light in
/// Aqua, dark in Dark Aqua. With a material, the background tints the
/// material from a view above it, and follows the appearance the same way.
fn surface_layer_colours_follow_the_appearance() {
    let mut driver = driver(
        App::new().window(
            Window::new("Surfaces", || {
                Surface::new()
                    .child(Text::new("A surface with some text in it"))
                    .into()
            })
            .size(320.0, 200.0),
        ),
    );
    let window = driver.window(WindowId(1)).expect("window");
    let surface = only(&driver, WidgetKind::Surface);
    let view = driver.view(surface).expect("surface view");
    set(
        &mut driver,
        surface,
        Prop::Background(ColorValue::System(SystemColor::ControlBackground)),
    );
    for material in [None, Some(Material::Popover)] {
        set(&mut driver, surface, Prop::Material(material));
        for (name, light) in [
            ("NSAppearanceNameAqua", true),
            ("NSAppearanceNameDarkAqua", false),
            ("NSAppearanceNameAqua", true),
        ] {
            force_appearance(&window, name);
            driver.pump(SETTLE);
            let color = corner(&view);
            let brightness = brightness(&color);
            assert!(
                color.alphaComponent() > 0.9,
                "{material:?} {name}: no background drawn ({color:?})"
            );
            if light {
                assert!(
                    brightness > 0.9,
                    "{material:?} {name}: dark ({brightness:.2})"
                );
            } else {
                assert!(
                    brightness < 0.3,
                    "{material:?} {name}: light ({brightness:.2})"
                );
            }
        }
    }
}
