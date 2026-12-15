//! A themed composite's surfaces follow its `Enabled`: insensitive
//! natively, and disabled to assistive technology (#54's gallery).

use crate::harness::{self, Case};
use aluminium_core::controls::Segmented;
use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::theme::ControlStyle;
use aluminium_core::{AccessibilityRole, HeuristicMeasurer, WidgetId, WidgetKind};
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
    (
        "every_disabled_control_says_so",
        every_disabled_control_says_so,
    ),
    (
        "a_labelled_themed_choice_says_what_is_chosen",
        a_labelled_themed_choice_says_what_is_chosen,
    ),
    (
        "only_a_silent_group_is_read_in_place",
        only_a_silent_group_is_read_in_place,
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

fn tree(driver: &GtkTestDriver) -> String {
    driver.a11y_tree().expect("AT-SPI tree")
}

/// A control that is insensitive through the widget around it (a switch or
/// slider in its wrapper, a radio group's rows) says it is disabled, as
/// every other native control does, and no longer once it is enabled.
fn every_disabled_control_says_so() {
    if !harness::accessibility_bus_available() {
        return;
    }
    fn app() -> App {
        App::new().window(
            Window::new("Disabled", || {
                let on = signal(false);
                let enabled = move || on.get();
                Column::new()
                    .padding(12.0)
                    .gap(6.0)
                    .child(Button::new("Enable").on_click(move || on.set(true)))
                    .child(Button::new("Button").enabled(enabled))
                    .child(Checkbox::new("Checkbox").enabled(enabled))
                    .child(Switch::new().enabled(enabled))
                    .child(Slider::new(0.0, 1.0).enabled(enabled))
                    .child(TextInput::new().enabled(enabled))
                    .child(SecureInput::new().enabled(enabled))
                    .child(NumberInput::new(0.0, 9.0).enabled(enabled))
                    .child(Select::new(vec!["One".to_string()]).enabled(enabled))
                    .child(RadioGroup::new(vec!["A".to_string(), "B".to_string()]).enabled(enabled))
                    .child(TextArea::new().enabled(enabled))
                    .into()
            })
            .size(360.0, 640.0),
        )
    }
    let mut driver = boot(app());
    let mut reference = HeadlessUi::with_capabilities(app(), driver.capabilities());
    let ours = tree(&driver);
    assert_eq!(ours.matches(" disabled").count(), 10, "{ours}");
    assert_eq!(ours, reference.a11y_tree());
    let enable = driver
        .widgets()
        .into_iter()
        .find(|(_, kind)| *kind == WidgetKind::Button)
        .expect("the button")
        .0;
    driver.perform(enable, NativeAction::Click);
    driver.pump(SETTLE);
    reference.click("Enable");
    let ours = tree(&driver);
    assert!(!ours.contains("disabled"), "{ours}");
    assert_eq!(ours, reference.a11y_tree());
}

/// A labelled themed choice (a segmented control, a select) says what is
/// chosen in its description, before the app's help when there is some,
/// and follows the choice and the help: the tree is the reference's at
/// every step. Titles and help may hold the separator themselves.
fn a_labelled_themed_choice_says_what_is_chosen() {
    if !harness::accessibility_bus_available() {
        return;
    }
    const TITLES: [&str; 3] = ["Day", "Week, all of it", "Month"];
    fn app() -> App {
        App::new().window(Window::new("Choices", || {
            let choice = signal(0);
            let help = signal("Which span, in full".to_string());
            let choose = move |to: usize| move || choice.set(to);
            let titles = || TITLES.map(String::from).to_vec();
            let choices = ThemeScope::control_style(
                ControlStyle::Themed,
                Column::new()
                    .gap(8.0)
                    .child(Segmented::new(titles()).bind(choice).a11y_label("Plain"))
                    .child(
                        Select::new(titles())
                            .selected(move || choice.get())
                            .a11y_label("Helped")
                            .a11y_help(move || help.get()),
                    )
                    // Nothing to choose from, so nothing chosen.
                    .child(
                        Select::new(Vec::<String>::new())
                            .a11y_label("Empty")
                            .a11y_help(move || help.get()),
                    ),
            );
            Column::new()
                .padding(12.0)
                .gap(8.0)
                .child(Button::new("Second").on_click(choose(1)))
                .child(Button::new("Third").on_click(choose(2)))
                .child(Button::new("Help").on_click(move || help.set("How long".into())))
                .child(Button::new("No help").on_click(move || help.set(String::new())))
                .child(choices)
                .into()
        }))
    }
    let mut driver = boot(app());
    let mut reference = HeadlessUi::with_capabilities(app(), driver.capabilities());
    let full = "Which span, in full";
    for (button, chosen, help) in [
        ("", "Day", full),
        ("Second", "Week, all of it", full),
        ("Third", "Month", full),
        ("Help", "Month", "How long"),
        ("Second", "Week, all of it", "How long"),
        ("No help", "Week, all of it", ""),
        ("Third", "Month", ""),
    ] {
        if !button.is_empty() {
            let is = |id: &WidgetId| {
                let snapshot = driver.snapshot(*id);
                snapshot.is_some_and(|s| s.text.as_deref() == Some(button))
            };
            let mut ids = driver.widgets().into_iter().map(|(id, _)| id);
            let id = ids.find(is).expect("a button");
            driver.perform(id, NativeAction::Click);
            driver.pump(SETTLE);
            reference.click(button);
        }
        let ours = tree(&driver);
        assert_eq!(ours, reference.a11y_tree(), "after {button:?}");
        let mut helped = format!("\"Helped\" selected={chosen:?}");
        if !help.is_empty() {
            helped += &format!(" help={help:?}");
        }
        assert!(ours.contains(&helped), "after {button:?}: {ours}");
        let empty = helped
            .replace("Helped", "Empty")
            .replace(&format!("{chosen:?}"), "\"\"");
        assert!(ours.contains(&empty), "after {button:?}: {ours}");
    }
}

/// Which surfaces are elements: themed chrome with nothing to say is not
/// (its content is listed in its place), and a group with a name, help, a
/// test identifier or a behaviour is. The backend's rule is the headless
/// reference's, case by case.
fn only_a_silent_group_is_read_in_place() {
    if !harness::accessibility_bus_available() {
        return;
    }
    type Change = fn(Surface) -> Surface;
    let cases: [(&str, bool, Change); 9] = [
        ("plain", false, |s| s),
        ("background", false, |s| {
            s.background(Rgba::rgb(200, 200, 200))
        }),
        ("label", true, |s| s.a11y_label("Named")),
        ("help", true, |s| s.a11y_help("Helped")),
        ("test id", true, |s| s.test_id("chrome")),
        ("click", true, |s| s.on_click(|| {})),
        ("focusable", true, |s| s.focusable(true)),
        ("pointer", true, |s| s.on_pointer(|_| {})),
        ("another role", true, |s| {
            s.a11y_role(AccessibilityRole::Text)
        }),
    ];
    for (what, element, change) in cases {
        let app = || {
            App::new().window(Window::new("Chrome", move || {
                let chrome = Surface::new()
                    .a11y_role(AccessibilityRole::Group)
                    .child(TextInput::new().a11y_label("Inside"));
                Column::new().padding(12.0).child(change(chrome)).into()
            }))
        };
        let driver = boot(app());
        let ours = tree(&driver);
        let reference = HeadlessUi::with_capabilities(app(), driver.capabilities()).a11y_tree();
        assert_eq!(ours, reference, "{what}");
        assert_eq!(
            ours.contains("\n    text-field \"Inside\""),
            element,
            "{what}: {ours}"
        );
    }
}
