//! A themed composite's surfaces follow its `Enabled`: insensitive
//! natively, and disabled to assistive technology (#54's gallery).

use crate::harness::{self, Case};
use aluminium_core::controls::Segmented;
use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::theme::ControlStyle;
use aluminium_core::{HeuristicMeasurer, WidgetKind};
use aluminium_gtk::GtkTestDriver;
use std::time::Duration;

const SETTLE: Duration = Duration::from_millis(400);

pub const CASES: &[Case] = &[
    (
        "a_disabled_themed_composite_is_disabled_natively",
        a_disabled_themed_composite_is_disabled_natively,
    ),
    (
        "themed_surfaces_report_selected_and_disabled",
        themed_surfaces_report_selected_and_disabled,
    ),
];

fn boot(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::with_measurer(app, HeuristicMeasurer).expect("GTK test driver");
    driver.pump(SETTLE);
    driver
}

fn segmented_app() -> App {
    App::new().window(Window::new("Segments", || {
        ThemeScope::control_style(
            ControlStyle::Themed,
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Segmented::new(["List", "Grid"])
                        .enabled(false)
                        .test_id("off"),
                )
                .child(Segmented::new(["Day", "Week", "Month"]).test_id("on")),
        )
        .into()
    }))
}

/// #54's gallery (#126.enabled): a disabled themed composite (a themed
/// `Segmented`, whose segments are surfaces) is insensitive natively, as
/// the reference has it, so it takes no input.
fn a_disabled_themed_composite_is_disabled_natively() {
    let driver = boot(segmented_app());
    let reference = HeadlessUi::with_capabilities(segmented_app(), driver.capabilities());
    let mut checked = 0;
    for (id, kind) in driver.widgets() {
        let Some(want) = reference.snapshot(id) else {
            continue;
        };
        let have = driver.snapshot(id).expect("native snapshot");
        assert_eq!(have.enabled, want.enabled, "{kind:?} {id}");
        if kind == WidgetKind::Surface && !want.enabled {
            checked += 1;
        }
    }
    assert!(checked > 0, "a disabled surface was compared");
}

/// The accessible tree of themed composites has the reference's selected
/// and disabled states (the gallery's themed controls, #54).
fn themed_surfaces_report_selected_and_disabled() {
    if !harness::accessibility_bus_available() {
        return;
    }
    let driver = boot(segmented_app());
    let ours = driver.a11y_tree().expect("AT-SPI tree");
    let reference =
        HeadlessUi::with_capabilities(segmented_app(), driver.capabilities()).a11y_tree();
    assert!(reference.contains("selected"), "{reference}");
    assert!(reference.contains("disabled"), "{reference}");
    assert_eq!(ours, reference);
}
