//! `PlatformMetrics` measured from AppKit controls: the core sizes each
//! control the way AppKit sizes it (`fittingSize`), per control size.

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::WidgetKind;
use aluminium_macos::MacosTestDriver;

use std::cell::Cell;

use objc2::runtime::{AnyClass, Imp, Sel};
use objc2::sel;
use objc2_app_kit::{NSFont, NSFontSetChangedNotification, NSView};
use objc2_foundation::NSNotificationCenter;

use super::common::{driver, find_text, macos_major, only};

pub const TESTS: &[(&str, fn())] = &[
    (
        "metrics::a_switch_fits_on_first_display_and_when_only_the_size_changes",
        a_switch_fits_on_first_display_and_when_only_the_size_changes,
    ),
    (
        "metrics::a_select_with_a_long_item_is_as_wide_as_appkit_fits_it",
        a_select_with_a_long_item_is_as_wide_as_appkit_fits_it,
    ),
    (
        "metrics::buttons_and_toggles_get_their_fitting_size_at_each_control_size",
        buttons_and_toggles_get_their_fitting_size_at_each_control_size,
    ),
    (
        "metrics::fixed_controls_get_their_fitting_height",
        fixed_controls_get_their_fitting_height,
    ),
    (
        "metrics::a_system_font_change_forgets_the_measured_metrics",
        a_system_font_change_forgets_the_measured_metrics,
    ),
    (
        "metrics::a_measurement_after_a_font_change_uses_the_new_font",
        a_measurement_after_a_font_change_uses_the_new_font,
    ),
];

/// Metrics are measured once per kind and size, and measured again after
/// the system's fonts change.
fn a_system_font_change_forgets_the_measured_metrics() {
    let app = App::new().window(Window::new("Fonts", || {
        Column::new()
            .child(Row::new().child(Button::new("One")))
            .child(Row::new().child(Button::new("Two")))
            .into()
    }));
    let driver = driver(app);
    let cached = driver.cached_control_metrics().expect("AppKit metrics");
    assert!(cached > 0, "layout measured the controls");
    // SAFETY: posting AppKit's notification constant, as the system does.
    unsafe {
        NSNotificationCenter::defaultCenter()
            .postNotificationName_object(NSFontSetChangedNotification, None);
    }
    assert_eq!(driver.cached_control_metrics(), Some(0), "forgotten");
    assert_eq!(
        driver.cached_text_entries(),
        0,
        "the measurers' fonts and sizes too"
    );
}

type SystemFont = unsafe extern "C-unwind" fn(&AnyClass, Sel, f64, f64) -> *mut NSFont;

thread_local! {
    static ORIGINAL_SYSTEM_FONT: Cell<Option<Imp>> = const { Cell::new(None) };
}

/// `+[NSFont systemFontOfSize:weight:]`, answering with the font twice
/// the size: a system font change a test can make.
unsafe extern "C-unwind" fn doubled_system_font(
    class: &AnyClass,
    cmd: Sel,
    size: f64,
    weight: f64,
) -> *mut NSFont {
    let original = ORIGINAL_SYSTEM_FONT.get().expect("swizzled");
    // SAFETY: the original implementation, with its own signature.
    unsafe { std::mem::transmute::<Imp, SystemFont>(original)(class, cmd, size * 2.0, weight) }
}

/// After `NSFontSetChangedNotification`, text is measured again in the
/// font the system now gives, not with a font or size cached before.
fn a_measurement_after_a_font_change_uses_the_new_font() {
    let driver = driver(App::new().window(Window::new("Fonts", || Text::new("x").into())));
    let before = driver
        .measure_text("Measure me", 13.0)
        .expect("AppKit measurer");

    let method = AnyClass::get(c"NSFont")
        .expect("NSFont")
        .class_method(sel!(systemFontOfSize:weight:))
        .expect("systemFontOfSize:weight:");
    // SAFETY: the replacement has the method's signature and calls the
    // original; it is restored below.
    let original = unsafe {
        method.set_implementation(std::mem::transmute::<SystemFont, Imp>(doubled_system_font))
    };
    ORIGINAL_SYSTEM_FONT.set(Some(original));
    let cached = driver.measure_text("Measure me", 13.0).unwrap();
    // SAFETY: posting AppKit's notification constant, as the system does.
    unsafe {
        NSNotificationCenter::defaultCenter()
            .postNotificationName_object(NSFontSetChangedNotification, None);
    }
    let after = driver.measure_text("Measure me", 13.0).unwrap();
    // SAFETY: restores the implementation replaced above.
    unsafe { method.set_implementation(original) };

    assert_eq!(cached, before, "cached until the fonts change");
    assert!(
        after.0 > before.0 * 1.8 && after.1 > before.1 * 1.8,
        "measured again in the new font: {before:?} -> {after:?}"
    );
}

/// The core's frame for a widget, and its native view's fitting size.
fn frame_and_fit(
    driver: &MacosTestDriver,
    id: aluminium_core::WidgetId,
) -> ((f64, f64), (f64, f64)) {
    let frame = driver.snapshot(id).expect("snapshot").frame;
    let view: objc2::rc::Retained<NSView> = driver.view(id).expect("view");
    let fit = view.fittingSize();
    (
        (f64::from(frame.width), f64::from(frame.height)),
        (fit.width, fit.height),
    )
}

/// The frame fits the control: at least its fitting size (nothing is cut
/// off), and no more than a point wider (the chrome is rounded up to whole
/// points) — and exactly its fitting height.
fn assert_fits(what: &str, (frame, fit): ((f64, f64), (f64, f64))) {
    assert!(
        frame.0 >= fit.0 - 0.01 && frame.0 <= fit.0 + 1.01,
        "{what}: frame width {} for fitting width {}",
        frame.0,
        fit.0
    );
    assert!(
        (frame.1 - fit.1).abs() <= 1.01,
        "{what}: frame height {} for fitting height {}",
        frame.1,
        fit.1
    );
}

/// A pop-up button whose widest item is long gets the width AppKit needs
/// to show it, so the title is never truncated.
fn a_select_with_a_long_item_is_as_wide_as_appkit_fits_it() {
    let long = "A considerably longer option than the others, with W and M glyphs";
    let app = App::new().window(
        Window::new("Select", move || {
            Row::new()
                .child(Select::new(["Short", long]).selected(|| 1))
                .into()
        })
        .size(900.0, 200.0),
    );
    let driver = driver(app);
    let select = only(&driver, WidgetKind::Select);
    assert_fits("select", frame_and_fit(&driver, select));
}

/// Buttons, checkboxes and radio rows are as big as AppKit fits them, at
/// every control size.
fn buttons_and_toggles_get_their_fitting_size_at_each_control_size() {
    let app = App::new().window(
        Window::new("Sizes", || {
            let mut column = Column::new();
            for (name, size) in [
                ("Small", ControlSize::Small),
                ("Regular", ControlSize::Regular),
                ("Large", ControlSize::Large),
            ] {
                // Each alone in a row: a column stretches its children's
                // widths, a row their heights to the tallest.
                column = column
                    .child(
                        Row::new().child(Button::new(format!("{name} button")).control_size(size)),
                    )
                    .child(
                        Row::new().child(Checkbox::new(format!("{name} box")).control_size(size)),
                    );
            }
            column.into()
        })
        .size(600.0, 400.0),
    );
    let driver = driver(app);
    for name in ["Small", "Regular", "Large"] {
        for suffix in ["button", "box"] {
            let text = format!("{name} {suffix}");
            assert_fits(&text, frame_and_fit(&driver, find_text(&driver, &text)));
        }
    }
}

/// The first measurement and a later control-size prop without a
/// SetFrame both need the switch's new fitting size.
fn a_switch_fits_on_first_display_and_when_only_the_size_changes() {
    use super::common::SETTLE;
    use aluminium_core::protocol::{Mutation, Prop};
    use aluminium_core::{DefaultMetrics, PlatformMetrics};

    let mut driver = driver(App::new().window(Window::new("Switch", || {
        Column::new()
            .padding(16.0)
            .child(
                Switch::new()
                    .control_size(ControlSize::Small)
                    .width(91.0)
                    .height(37.0),
            )
            .into()
    })));
    let id = only(&driver, WidgetKind::Switch);
    let switch = driver.view(id).unwrap();
    let check = |driver: &MacosTestDriver, size| {
        let frame = switch.frame();
        let fit = switch.fittingSize();
        assert_eq!(frame.size, fit, "{size:?}");
        assert_eq!(frame.origin.x, 16.0 + ((91.0 - fit.width) / 2.0).round());
        assert_eq!(frame.origin.y, 16.0 + ((37.0 - fit.height) / 2.0).round());
        let metrics = driver.control_metrics(WidgetKind::Switch, size);
        assert_eq!(metrics.default_width, Some(fit.width.ceil() as f32));
        assert_eq!(metrics.default_height, Some(fit.height.ceil() as f32));
        // The headless reference has macOS 26's sizes; before it a switch is
        // smaller.
        let reference = DefaultMetrics.control_metrics(WidgetKind::Switch, size);
        let (w, h) = (metrics.default_width, metrics.default_height);
        if macos_major() >= 26 {
            assert_eq!((w, h), (reference.default_width, reference.default_height));
        } else {
            assert!(w < reference.default_width, "{size:?}: {w:?}");
        }
    };
    check(&driver, ControlSize::Small);
    for size in [ControlSize::Large, ControlSize::Regular, ControlSize::Small] {
        driver.apply(vec![Mutation::SetProp {
            id,
            prop: Prop::ControlSize(size),
        }]);
        driver.pump(SETTLE);
        check(&driver, size);
    }
}

/// Text fields and sliders keep their default widths but take
/// AppKit's height for the control.
fn fixed_controls_get_their_fitting_height() {
    let app = App::new().window(Window::new("Fixed", || {
        Column::new()
            .child(TextInput::new())
            .child(Slider::new(0.0, 1.0))
            .into()
    }));
    let driver = driver(app);
    for kind in [WidgetKind::TextInput, WidgetKind::Slider] {
        let ((_, height), (_, fit)) = frame_and_fit(&driver, only(&driver, kind));
        assert!(
            (height - fit).abs() <= 1.01,
            "{kind:?}: frame height {height} for fitting height {fit}"
        );
    }
}
