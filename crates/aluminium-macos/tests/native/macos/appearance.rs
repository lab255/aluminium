//! Appearance: light/dark detection and appearance-dependent rendering.

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::{use_appearance, WidgetKind, WindowId};

use std::cell::Cell;

use block2::StackBlock;
use objc2_app_kit::{NSAppearanceCustomization, NSColor, NSColorSpace, NSWindow};

use super::common::{
    brightness, densest_pixel, driver, find_text, force_appearance, only, render_layer, SETTLE,
};

pub const TESTS: &[(&str, fn())] = &[
    (
        "appearance::every_dark_appearance_reaches_the_core_as_dark",
        every_dark_appearance_reaches_the_core_as_dark,
    ),
    (
        "appearance::an_untinted_symbol_is_redrawn_for_the_new_appearance",
        an_untinted_symbol_is_redrawn_for_the_new_appearance,
    ),
];

fn symbol_and_appearance() -> App {
    App::new().window(Window::new("Appearance", || {
        let appearance = use_appearance();
        Column::new()
            .child(Image::symbol("star.fill"))
            .child(Text::dynamic(move || {
                format!("Appearance: {:?}", appearance())
            }))
            .into()
    }))
}

/// The appearance the core sees is the one AppKit draws the window in:
/// dark exactly when the label colour resolves light. A name is not
/// enough: an appearance made from the high-contrast dark name draws as
/// Aqua, so a name match would call that window dark.
///
/// It runs from both host appearances, set with the driver (and cleared
/// when it drops), so it does not depend on the Mac's own setting.
fn every_dark_appearance_reaches_the_core_as_dark() {
    for host in [Appearance::Light, Appearance::Dark] {
        let mut driver = driver(symbol_and_appearance());
        driver
            .simulate_system_appearance(Some(host))
            .expect("host appearance");
        driver.pump(SETTLE);
        find_text(&driver, &format!("Appearance: {host:?}"));
        every_dark_appearance_is_dark_from(&mut driver);
    }
}

fn every_dark_appearance_is_dark_from(driver: &mut aluminium_macos::MacosTestDriver) {
    let window = driver.window(WindowId(1)).expect("window");
    let names = [
        "NSAppearanceNameDarkAqua",
        "NSAppearanceNameAqua",
        "NSAppearanceNameAccessibilityHighContrastDarkAqua",
        "NSAppearanceNameAccessibilityHighContrastAqua",
        "NSAppearanceNameVibrantDark",
        "NSAppearanceNameVibrantLight",
    ];
    let mut reported = Vec::new();
    for name in names {
        force_appearance(&window, name);
        driver.pump(SETTLE);
        let drawn = if label_draws_light(&window) {
            "Dark"
        } else {
            "Light"
        };
        find_text(driver, &format!("Appearance: {drawn}"));
        reported.push((name, drawn));
    }
    // The plain appearances are unambiguous.
    assert_eq!(reported[0], ("NSAppearanceNameDarkAqua", "Dark"));
    assert_eq!(reported[1], ("NSAppearanceNameAqua", "Light"));
}

/// Whether text in the window's label colour is light, i.e. AppKit is
/// drawing the window dark.
fn label_draws_light(window: &NSWindow) -> bool {
    let brightness = Cell::new(0.0);
    window
        .effectiveAppearance()
        .performAsCurrentDrawingAppearance(&StackBlock::new(|| {
            let label = NSColor::labelColor()
                .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
                .expect("an sRGB colour");
            brightness.set(super::common::brightness(&label));
        }));
    brightness.get() > 0.5
}

/// An untinted symbol draws in the secondary label colour: dark ink on a
/// light window, light ink on a dark one. Core Animation keeps the image it
/// was given, so the backend must redraw it when the appearance changes.
fn an_untinted_symbol_is_redrawn_for_the_new_appearance() {
    let mut driver = driver(symbol_and_appearance());
    let window = driver.window(WindowId(1)).expect("window");
    let image = driver
        .view(only(&driver, WidgetKind::Image))
        .expect("image view");
    for (name, light_ink) in [
        ("NSAppearanceNameAqua", false),
        ("NSAppearanceNameDarkAqua", true),
        ("NSAppearanceNameAqua", false),
    ] {
        force_appearance(&window, name);
        driver.pump(SETTLE);
        let ink = densest_pixel(&render_layer(&image));
        assert!(
            ink.alphaComponent() > 0.3,
            "{name}: the symbol drew nothing"
        );
        let brightness = brightness(&ink);
        if light_ink {
            assert!(brightness > 0.8, "{name}: ink is dark ({brightness:.2})");
        } else {
            assert!(brightness < 0.2, "{name}: ink is light ({brightness:.2})");
        }
    }
}
