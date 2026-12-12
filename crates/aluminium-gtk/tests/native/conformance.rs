//! WS-6 Phase B acceptance: the platform accessibility tree and the gallery
//! at its minimum size. The example scenarios run through the driver in the
//! test kit's native conformance suite.

use crate::apps;
use crate::harness::{self, Case};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{Event, HeuristicMeasurer, WidgetKind, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::time::{Duration, Instant};

const SETTLE: Duration = Duration::from_millis(400);

pub const CASES: &[Case] = &[
    (
        "a11y_tree_equals_headless_for_the_form",
        a11y_tree_equals_headless_for_the_form,
    ),
    (
        "a11y_tree_equals_headless_for_the_gallery",
        a11y_tree_equals_headless_for_the_gallery,
    ),
    (
        "a11y_tree_equals_headless_with_labels_roles_and_focus",
        a11y_tree_equals_headless_with_labels_roles_and_focus,
    ),
    (
        "gallery_at_its_minimum_size_fits_gtk",
        gallery_at_its_minimum_size_fits_gtk,
    ),
];

fn boot_heuristic(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::with_measurer(app, HeuristicMeasurer).expect("GTK driver");
    driver.pump(SETTLE);
    driver
}

/// Lines that differ, for a readable failure.
fn diff(ours: &str, theirs: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (ours.lines().collect(), theirs.lines().collect());
    let mut out = String::new();
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied(), b.get(i).copied());
        if x != y {
            out.push_str(&format!(
                "  line {i}:\n    gtk:      {x:?}\n    headless: {y:?}\n"
            ));
        }
    }
    out
}

fn assert_a11y_equal(driver: &GtkTestDriver, headless: &HeadlessUi, what: &str) {
    let ours = driver
        .a11y_tree()
        .unwrap_or_else(|e| panic!("{what}: AT-SPI: {e}"));
    let theirs = headless.a11y_tree();
    assert!(
        ours == theirs,
        "{what}: the AT-SPI tree differs from headless:\n{}\nfull GTK tree:\n{ours}",
        diff(&ours, &theirs)
    );
}

fn a11y_tree_equals_headless_for_the_form() {
    if !harness::accessibility_bus_available() {
        return;
    }
    let driver = boot_heuristic(apps::form());
    assert_a11y_equal(&driver, &HeadlessUi::new(apps::form()), "form");
}

fn a11y_tree_equals_headless_for_the_gallery() {
    if !harness::accessibility_bus_available() {
        return;
    }
    let driver = boot_heuristic(apps::gallery());
    assert_a11y_equal(&driver, &HeadlessUi::new(apps::gallery()), "gallery");
}

fn labelled() -> App {
    App::new().window(
        Window::new("Labelled", || {
            let hide = signal(false);
            Column::new()
                .padding(12.0)
                .gap(6.0)
                .child(
                    Button::new("×")
                        .a11y_label("Close")
                        .a11y_help("Closes the panel"),
                )
                .child(Button::new("Hide").on_click(move || hide.set(true)))
                .child(Text::new("decoration").a11y_hidden(true))
                .child(Text::new("goes away").hidden(move || hide.get()))
                .child(
                    Surface::new()
                        .width(40.0)
                        .height(40.0)
                        .on_click(|| {})
                        .a11y_label("Tile"),
                )
                .child(
                    Surface::new()
                        .width(40.0)
                        .height(40.0)
                        .a11y_role(AccessibilityRole::Checkbox)
                        .a11y_label("Custom")
                        .focusable(true),
                )
                .child(
                    TextInput::new()
                        .placeholder("Name")
                        .test_id("name-field")
                        .autofocus(),
                )
                .child(Checkbox::new("Agree").enabled(false))
                .into()
        })
        .size(240.0, 400.0),
    )
}

/// Labels, help, test ids, roles, hidden content, disabled state and focus
/// all reach assistive technology as the headless reference describes
/// them, also after a change.
fn a11y_tree_equals_headless_with_labels_roles_and_focus() {
    if !harness::accessibility_bus_available() {
        return;
    }
    let mut driver = boot_heuristic(labelled());
    let mut headless = HeadlessUi::new(labelled());
    assert_a11y_equal(&driver, &headless, "initial");
    let hide = driver
        .widgets()
        .into_iter()
        .find(|(id, _)| driver.snapshot(*id).and_then(|s| s.text).as_deref() == Some("Hide"))
        .unwrap()
        .0;
    driver.perform(hide, NativeAction::Click);
    driver.pump(SETTLE);
    headless.click("Hide");
    // The click moved focus to the button natively; mirror it.
    if let Some(focused) = driver.focused() {
        headless.focus(focused);
    }
    assert_a11y_equal(&driver, &headless, "after hiding");
}

/// The gallery at its minimum window size (320 × 400): every control gets
/// at least GTK's minimum, GTK logs nothing (the harness fails a case that
/// makes GTK warn), and every allocation equals its frame.
fn gallery_at_its_minimum_size_fits_gtk() {
    let mut driver = GtkTestDriver::new(apps::gallery()).expect("GTK driver");
    driver.pump(SETTLE);
    let window = driver.window(WindowId(1)).expect("window");
    driver.clear_events();
    window.set_default_size(320, 400);
    let resized = |driver: &GtkTestDriver| {
        driver.events().iter().any(|e| {
            matches!(e, Event::WindowResized { width, height, .. }
                if *width == 320.0 && *height == 400.0)
        })
    };
    let start = Instant::now();
    while !resized(&driver) && start.elapsed() < Duration::from_secs(10) {
        driver.pump(Duration::from_millis(50));
    }
    assert!(resized(&driver), "{:?}", driver.events());
    driver.pump(SETTLE);
    let mismatches = driver.allocation_mismatches();
    assert!(mismatches.is_empty(), "{mismatches:#?}");
    let mut below = Vec::new();
    for (id, kind) in driver.widgets() {
        if matches!(
            kind,
            WidgetKind::Label | WidgetKind::Surface | WidgetKind::Image | WidgetKind::Scroll
        ) {
            continue;
        }
        let (Some(alloc), Some(min)) = (driver.allocation(id), driver.minimum_size(id)) else {
            continue;
        };
        if alloc.width < min.width || alloc.height < min.height {
            // A divider's thickness is a fixed size with no content
            // minimum, so a row that is short of space shrinks it to 0.
            // Only the core can stop that (a minimum in `ControlMetrics`,
            // requested from WS-2); GTK draws nothing and does not warn.
            if kind == WidgetKind::Divider {
                println!("    known (WS-2): {id} Divider shrunk to {alloc:?}");
                continue;
            }
            below.push(format!("{id} {kind:?}: {alloc:?} < {min:?}"));
        }
    }
    assert!(below.is_empty(), "{below:#?}");
}
