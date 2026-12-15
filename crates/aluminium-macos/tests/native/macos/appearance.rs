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
        "appearance::a_shadowless_surface_is_not_reshaped_for_a_new_appearance",
        a_shadowless_surface_is_not_reshaped_for_a_new_appearance,
    ),
    (
        "appearance::every_dark_appearance_reaches_the_core_as_dark",
        every_dark_appearance_reaches_the_core_as_dark,
    ),
    (
        "appearance::an_untinted_symbol_is_redrawn_for_the_new_appearance",
        an_untinted_symbol_is_redrawn_for_the_new_appearance,
    ),
    (
        "appearance::a_themed_shadow_is_the_same_switched_live_or_from_the_start",
        a_themed_shadow_is_the_same_switched_live_or_from_the_start,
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

/// The alpha of the themed button's shadow (what its layer holds and what
/// is on screen) and the pixels of the window around it.
fn themed_shadow(driver: &aluminium_macos::MacosTestDriver) -> (f64, f64, Vec<[i32; 4]>) {
    let button = driver
        .widget_ids()
        .into_iter()
        .filter(|&id| {
            driver
                .snapshot(id)
                .is_some_and(|s| s.kind == WidgetKind::Surface)
        })
        .filter_map(|id| driver.view(id))
        .find(|view| view.layer().is_some_and(|l| l.shadowOpacity() > 0.0))
        .expect("a surface with a shadow");
    let layer = button.layer().unwrap();
    let alpha = |layer: &objc2_quartz_core::CALayer| {
        layer
            .shadowColor()
            .map_or(0.0, |c| objc2_core_graphics::CGColor::alpha(Some(&c)))
    };
    // SAFETY: a copy of the layer as shown, on the main thread.
    let shown = unsafe { layer.presentationLayer() }.map_or(-1.0, |l| alpha(&l));
    let content = driver.window(WindowId(1)).unwrap().contentView().unwrap();
    let rep = content
        .bitmapImageRepForCachingDisplayInRect(content.bounds())
        .unwrap();
    content.cacheDisplayInRect_toBitmapImageRep(content.bounds(), &rep);
    let mut pixels = Vec::new();
    for y in 0..rep.pixelsHigh() {
        for x in 0..rep.pixelsWide() {
            let c = rep.colorAtX_y(x, y).unwrap();
            pixels.push(
                [
                    c.redComponent(),
                    c.greenComponent(),
                    c.blueComponent(),
                    c.alphaComponent(),
                ]
                .map(|v| (v * 255.0).round() as i32),
            );
        }
    }
    (alpha(&layer), shown, pixels)
}

/// A design kit's shadow is stronger in the dark. A window the user's
/// switch to dark finds open draws the same picture as one opened in the
/// dark, and back in the light as one opened there.
fn a_themed_shadow_is_the_same_switched_live_or_from_the_start() {
    let app = || {
        App::new().window(
            Window::new("Shadow", || {
                ThemeScope::new(
                    signal(Theme::aluminium()),
                    Column::new().padding(24.0).child(Button::new("Save")),
                )
                .into()
            })
            .size(200.0, 120.0),
        )
    };
    let from = |first: Appearance, then: Appearance| {
        let name = match first {
            Appearance::Dark => "NSAppearanceNameDarkAqua",
            _ => "NSAppearanceNameAqua",
        };
        let mtm = objc2::MainThreadMarker::new().unwrap();
        let named = objc2_app_kit::NSAppearance::appearanceNamed(
            &objc2_foundation::NSString::from_str(name),
        );
        objc2_app_kit::NSApplication::sharedApplication(mtm).setAppearance(named.as_deref());
        let mut driver = driver(app());
        driver.simulate_system_appearance(Some(then)).unwrap();
        driver.run_for(std::time::Duration::from_millis(600));
        themed_shadow(&driver)
    };
    let worst = |a: &[[i32; 4]], b: &[[i32; 4]]| {
        assert_eq!(a.len(), b.len());
        a.iter()
            .zip(b)
            .flat_map(|(a, b)| (0..4).map(move |i| (a[i] - b[i]).abs()))
            .max()
            .unwrap()
    };
    let mut strength = Vec::new();
    for (now, before) in [
        (Appearance::Dark, Appearance::Light),
        (Appearance::Light, Appearance::Dark),
    ] {
        let start = from(now, now);
        let live = from(before, now);
        strength.push((start, live));
    }
    for (start, live) in &strength {
        assert_eq!(start.0, live.0, "the layer's shadow");
        assert_eq!(start.1, live.1, "the shadow on screen");
        assert!(worst(&start.2, &live.2) <= 1, "the picture");
    }
    assert!(
        strength[0].0 .0 > strength[1].0 .0,
        "the kit's shadow is stronger in the dark"
    );
}

/// The shape of a surface does not depend on the appearance: with no
/// shadow for AppKit to have taken away, a switch leaves it alone. (The
/// layer is given another radius here, which laying out the shape would
/// undo.)
fn a_shadowless_surface_is_not_reshaped_for_a_new_appearance() {
    let mut driver = driver(App::new().window(Window::new("Plain", || {
        Surface::new().corner_radius(8.0).height(40.0).into()
    })));
    let window = driver.window(WindowId(1)).expect("window");
    let surface = driver.view(only(&driver, WidgetKind::Surface)).unwrap();
    let layer = surface.layer().unwrap();
    assert_eq!(layer.cornerRadius(), 8.0);
    layer.setCornerRadius(3.0);
    for name in ["NSAppearanceNameDarkAqua", "NSAppearanceNameAqua"] {
        force_appearance(&window, name);
        driver.pump(SETTLE);
        assert_eq!(layer.cornerRadius(), 3.0, "{name}");
    }
}
