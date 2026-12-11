//! `PlatformMetrics` measured from AppKit controls: the core sizes each
//! control the way AppKit sizes it (`fittingSize`), per control size.

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::WidgetKind;
use aluminium_macos::MacosTestDriver;

use objc2_app_kit::{NSFontSetChangedNotification, NSView};
use objc2_foundation::NSNotificationCenter;

use super::common::{driver, find_text, only};

pub const TESTS: &[(&str, fn())] = &[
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

/// Text fields, sliders and switches keep their default widths but take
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
