//! WS-6 Phase B acceptance: the platform accessibility tree, the gallery at
//! its minimum size, and every example scenario through the driver.

use crate::apps;
use crate::harness::{self, Case};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::prelude::*;
use aluminium_core::{Event, HeuristicMeasurer, WidgetId, WidgetKind, WindowId};
use aluminium_gtk::GtkTestDriver;
use aluminium_testkit::examples::{scenario, ALL};
use aluminium_testkit::{
    run, DriverTarget, HeadlessTarget, TestDriverExt, WindowAction, WindowReadback,
};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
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
    (
        "example_scenarios_equal_headless",
        example_scenarios_equal_headless,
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

/// [`GtkTestDriver`] with the window side of the test kit's driver API.
struct Conformance {
    driver: GtkTestDriver,
    /// The last readback of each window, so a closed window still reports
    /// its title.
    seen: RefCell<HashMap<WindowId, (String, f32, f32)>>,
}

impl BackendTestDriver for Conformance {
    fn pump(&mut self, max: Duration) {
        self.driver.pump(max);
    }
    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        let mut snapshot = self.driver.snapshot(id)?;
        if snapshot.kind == WidgetKind::NumberInput {
            // The GTK driver also reports a number input's displayed text
            // (its own tests check it); the headless reference reports only
            // the value.
            snapshot.text = None;
        }
        Some(snapshot)
    }
    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        self.driver.perform(id, action);
    }
}

impl TestDriverExt for Conformance {
    fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
        match action {
            WindowAction::Resize { width, height } => {
                let Some(native) = self.driver.window(window) else {
                    return;
                };
                self.driver.clear_events();
                native.set_default_size(width.round() as i32, height.round() as i32);
                let start = Instant::now();
                let done = |driver: &GtkTestDriver| {
                    driver.events().iter().any(|e| {
                        matches!(e, Event::WindowResized { window: w, width: ww, height: hh }
                            if *w == window && ww == width && hh == height)
                    })
                };
                while !done(&self.driver) && start.elapsed() < Duration::from_secs(10) {
                    self.driver.pump(Duration::from_millis(50));
                }
                self.driver.pump(SETTLE);
            }
            WindowAction::RequestClose => {
                self.driver.request_close(window);
                self.driver.pump(SETTLE);
            }
            other => panic!("unsupported window action {other:?}"),
        }
    }

    fn window(&self, window: WindowId) -> WindowReadback {
        let mut seen = self.seen.borrow_mut();
        match self.driver.window(window) {
            Some(native) if native.is_visible() => {
                let content = native.child().expect("the window has content");
                let entry = (
                    native.title().map(|t| t.to_string()).unwrap_or_default(),
                    content.width() as f32,
                    content.height() as f32,
                );
                seen.insert(window, entry.clone());
                WindowReadback::Native {
                    title: entry.0,
                    width: entry.1,
                    height: entry.2,
                    open: true,
                }
            }
            _ => match seen.get(&window) {
                Some((title, width, height)) => WindowReadback::Native {
                    title: title.clone(),
                    width: *width,
                    height: *height,
                    open: false,
                },
                None => WindowReadback::Unverifiable,
            },
        }
    }
}

/// The conformance suite: every example's scenario, run through the GTK
/// driver (with the heuristic measurer, so frames are comparable) and its
/// headless shadow, gives exactly the headless reference's report.
fn example_scenarios_equal_headless() {
    let mut failures = Vec::new();
    for example in ALL {
        let scenario = scenario(*example);
        let driver =
            GtkTestDriver::with_measurer(scenario.app(), HeuristicMeasurer).expect("GTK driver");
        let mut target = DriverTarget::new(
            Conformance {
                driver,
                seen: RefCell::new(HashMap::new()),
            },
            scenario.app(),
        );
        target.driver.driver.pump(SETTLE);
        let ours = run(&scenario, &mut target);
        drop(target);
        let reference = run(&scenario, &mut HeadlessTarget::new(scenario.app()));
        match (ours, reference) {
            (Ok(ours), Ok(reference)) if masked(&ours) == masked(&reference) => {
                println!("    conformance: {} ok", example.name);
            }
            (Ok(ours), Ok(reference)) => {
                let mut why = String::new();
                for ((name, a), (_, b)) in masked(&ours).iter().zip(&masked(&reference)) {
                    if a != b {
                        why.push_str(&format!("snapshot {name}:\n{}", diff(a, b)));
                    }
                }
                failures.push(format!("{}: reports differ\n{why}", example.name));
            }
            (Err(e), _) => failures.push(format!("{}: {e}", example.name)),
            (_, Err(e)) => failures.push(format!("{}: headless: {e}", example.name)),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The report's snapshots with wall-clock text masked: the gallery example
/// sets its "1-second clock" label from `SystemTime` when its interval
/// fires, which real time does during a native run and the headless
/// virtual clock does not.
fn masked(report: &aluminium_testkit::Report) -> Vec<(String, String)> {
    report
        .snapshots
        .iter()
        .map(|(name, tree)| {
            let tree = tree
                .lines()
                .map(|line| match line.find("1-second clock: ") {
                    Some(at) => {
                        let start = at + "1-second clock: ".len();
                        let digits = line[start..]
                            .chars()
                            .take_while(char::is_ascii_digit)
                            .count();
                        format!("{}N{}", &line[..start], &line[start + digits..])
                    }
                    None => line.to_owned(),
                })
                .collect::<Vec<_>>()
                .join("\n");
            (name.clone(), tree)
        })
        .collect()
}
