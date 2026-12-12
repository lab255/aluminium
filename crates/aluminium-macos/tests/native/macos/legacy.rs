//! The fallbacks for API newer than the oldest supported macOS, taken on a
//! current system by pretending the API is missing
//! (`MacosTestDriver::pretend_legacy_macos`).

use std::cell::RefCell;
use std::time::{Duration, Instant};

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{ColorValue, Mutation, Prop, SystemColor};
use aluminium_core::{AlertButton, AlertOptions, ButtonRole, WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;

use objc2::msg_send;
use objc2::rc::Retained;
use objc2_app_kit::{NSButton, NSColorSpace, NSView, NSVisualEffectMaterial, NSVisualEffectView};

use super::common::{brightness, driver, find_text, force_appearance, only, render_layer, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "legacy::glass_falls_back_to_a_popover_visual_effect_view",
        glass_falls_back_to_a_popover_visual_effect_view,
    ),
    (
        "legacy::destructive_buttons_and_alerts_go_unstyled",
        destructive_buttons_and_alerts_go_unstyled,
    ),
    (
        "legacy::colours_resolve_through_the_current_appearance",
        colours_resolve_through_the_current_appearance,
    ),
];

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Pretends to be an older macOS while alive, even if the test panics.
struct Legacy;

impl Legacy {
    fn on() -> Self {
        MacosTestDriver::pretend_legacy_macos(true);
        Legacy
    }
}

impl Drop for Legacy {
    fn drop(&mut self) {
        MacosTestDriver::pretend_legacy_macos(false);
    }
}

/// The deepest descendants of `view`, depth first.
fn descendants(view: &NSView, out: &mut Vec<Retained<NSView>>) {
    for child in view.subviews().iter() {
        out.push(child.clone());
        descendants(&child, out);
    }
}

/// `NSGlassEffectView` is macOS 26; before it, Glass is the popover
/// visual-effect material, with the children inside it.
fn glass_falls_back_to_a_popover_visual_effect_view() {
    let _legacy = Legacy::on();
    let driver = driver(App::new().window(Window::new("Glass", || {
        Surface::new()
            .material(Some(Material::Glass))
            .child(Text::new("Behind glass"))
            .into()
    })));
    let surface = driver
        .view(only(&driver, WidgetKind::Surface))
        .expect("surface");
    let mut views = Vec::new();
    descendants(&surface, &mut views);
    let effects: Vec<_> = views
        .iter()
        .filter_map(|v| v.clone().downcast::<NSVisualEffectView>().ok())
        .collect();
    assert_eq!(effects.len(), 1, "one visual-effect view, not a glass view");
    let effect = &effects[0];
    assert_eq!(effect.material(), NSVisualEffectMaterial::Popover);
    let label = driver
        .view(find_text(&driver, "Behind glass"))
        .expect("label");
    assert!(
        label.isDescendantOf(effect),
        "the child is inside the effect"
    );
}

/// Before macOS 11 there is no `hasDestructiveAction`: a destructive
/// button or alert button is left unstyled, and works.
fn destructive_buttons_and_alerts_go_unstyled() {
    let _legacy = Legacy::on();
    LOG.with(|l| l.borrow_mut().clear());
    let mut driver = driver(App::new().window(Window::new("Delete", || {
        Button::new("Delete")
            .role(ButtonRole::Destructive)
            .on_click(|| {
                show_alert(
                    AlertOptions::new("Delete the draft?")
                        .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
                        .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
                    |choice| LOG.with(|l| l.borrow_mut().push(format!("{choice:?}"))),
                );
            })
            .into()
    })));
    let id = find_text(&driver, "Delete");
    let button = driver.view(id).unwrap().downcast::<NSButton>().unwrap();
    // SAFETY: `hasDestructiveAction` is a BOOL property, present on every
    // system the tests run on; only the backend pretends otherwise.
    let destructive: bool = unsafe { msg_send![&*button, hasDestructiveAction] };
    assert!(!destructive, "styled with the API pretended away");

    driver.respond_to_next_alert(Some(0));
    driver.perform(id, NativeAction::Click);
    let deadline = Instant::now() + Duration::from_secs(5);
    while LOG.with(|l| l.borrow().is_empty()) && Instant::now() < deadline {
        driver.pump(Duration::from_millis(20));
    }
    assert_eq!(LOG.with(|l| l.borrow().clone()), ["Some(0)"]);
    let alert = driver.last_alert().expect("an alert was shown");
    let delete = alert
        .buttons()
        .iter()
        .find(|b| b.title().to_string() == "Delete")
        .expect("the Delete button");
    assert!(!delete.hasDestructiveAction());
}

/// Before macOS 11 there is no `performAsCurrentDrawingAppearance:`; a
/// layer colour is resolved under `NSAppearance.currentAppearance` instead,
/// and still follows the surface's appearance.
fn colours_resolve_through_the_current_appearance() {
    let _legacy = Legacy::on();
    let mut driver = driver(
        App::new().window(
            Window::new("Colours", || {
                Surface::new().child(Text::new("A surface")).into()
            })
            .size(320.0, 200.0),
        ),
    );
    let window = driver.window(WindowId(1)).expect("window");
    let surface = only(&driver, WidgetKind::Surface);
    let view = driver.view(surface).expect("surface view");
    driver.apply(vec![Mutation::SetProp {
        id: surface,
        prop: Prop::Background(ColorValue::System(SystemColor::ControlBackground)),
    }]);
    for (name, light) in [
        ("NSAppearanceNameAqua", true),
        ("NSAppearanceNameDarkAqua", false),
        ("NSAppearanceNameAqua", true),
    ] {
        force_appearance(&window, name);
        driver.pump(SETTLE);
        let rep = render_layer(&view);
        let color = rep
            .colorAtX_y(rep.pixelsWide() - 4, rep.pixelsHigh() - 4)
            .expect("a pixel")
            .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
            .expect("an sRGB colour");
        let brightness = brightness(&color);
        assert!(color.alphaComponent() > 0.9, "{name}: no background");
        if light {
            assert!(brightness > 0.9, "{name}: dark ({brightness:.2})");
        } else {
            assert!(brightness < 0.3, "{name}: light ({brightness:.2})");
        }
    }
}
