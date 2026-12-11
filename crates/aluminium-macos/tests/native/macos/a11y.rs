//! The NSAccessibility tree, dumped from what AppKit reports to assistive
//! apps, against the headless reference `HeadlessUi::a11y_tree()`.

use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;

use super::common::{driver, SETTLE};

#[allow(dead_code)]
#[path = "../../../../../examples/gallery-rs/src/main.rs"]
mod gallery;

pub const TESTS: &[(&str, fn())] = &[
    (
        "a11y::the_gallerys_accessibility_tree_is_the_headless_one",
        the_gallerys_accessibility_tree_is_the_headless_one,
    ),
    (
        "a11y::the_accessibility_props_reach_the_platform_tree",
        the_accessibility_props_reach_the_platform_tree,
    ),
];

/// The gallery window, as its accessibility snapshot test builds it, in
/// the light appearance so its "Effective appearance" label reads the same
/// on any system setting.
fn gallery_app() -> App {
    App::new().window(
        Window::new("Aluminium Gallery", gallery::ui)
            .size(760.0, 560.0)
            .appearance(WindowAppearance::Light),
    )
}

/// Every widget of the gallery appears in the platform accessibility tree
/// with the role, name and state the headless reference gives it, in the
/// same order and nesting.
fn the_gallerys_accessibility_tree_is_the_headless_one() {
    let mut native = driver(gallery_app());
    native.pump(SETTLE);
    let headless = HeadlessUi::new(gallery_app());
    let expected = without_clock(&headless.a11y_tree());
    let actual = without_clock(&native.a11y_tree());
    assert_eq!(
        actual, expected,
        "\n--- native ---\n{actual}\n--- headless ---\n{expected}"
    );
}

/// The tree with the gallery's 1-second clock reading blanked: native
/// timers run in real time and headless ones only when advanced, so on a
/// slow machine the native clock may already have ticked.
fn without_clock(tree: &str) -> String {
    tree.lines()
        .map(|line| match line.find("1-second clock: ") {
            Some(at) => format!("{}1-second clock: _\"", &line[..at]),
            None => line.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The accessibility props reach the platform tree: a label (and its
/// change), help, a surface's role, a hidden label and an identifier.
fn the_accessibility_props_reach_the_platform_tree() {
    let app = || {
        App::new().window(Window::new("Accessibility", || {
            let label = signal("Volume".to_string());
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::new("Settings"))
                .child(
                    Slider::new(0.0, 1.0)
                        .a11y_label(move || label.get())
                        .a11y_help("How loud alerts are")
                        .test_id("volume"),
                )
                .child(
                    Surface::new()
                        .a11y_role(AccessibilityRole::Heading)
                        .a11y_label("Section")
                        .child(Text::new("Section")),
                )
                .child(Text::new("Decoration").a11y_hidden(true))
                .child(
                    Button::new("Rename")
                        .test_id("rename")
                        .on_click(move || label.set("Loudness".to_string())),
                )
                .into()
        }))
    };
    let mut native = driver(app());
    let mut headless = HeadlessUi::new(app());
    let (actual, expected) = (native.a11y_tree(), headless.a11y_tree());
    assert_eq!(
        actual, expected,
        "\n--- native ---\n{actual}\n--- headless ---\n{expected}"
    );

    let rename = super::common::find_text(&native, "Rename");
    native.perform(rename, NativeAction::Click);
    native.pump(SETTLE);
    headless.click("Rename");
    let (actual, expected) = (native.a11y_tree(), headless.a11y_tree());
    assert_eq!(
        actual, expected,
        "\n--- native ---\n{actual}\n--- headless ---\n{expected}"
    );
}
