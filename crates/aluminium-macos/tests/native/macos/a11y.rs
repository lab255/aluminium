//! The NSAccessibility tree, dumped from what AppKit reports to assistive
//! apps, against the headless reference `HeadlessUi::a11y_tree()`.

use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::runtime::UiCore;

use aluminium_core::{WidgetId, WidgetKind};
use aluminium_macos::MacosTestDriver;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::sel;
use objc2_app_kit::{NSAccessibility, NSView};
use objc2_foundation::{NSNumber, NSString};

use super::common::{driver, SETTLE};

#[allow(dead_code)]
#[path = "../../../../../examples/gallery-rs/src/main.rs"]
mod gallery;

#[path = "../../../../../tests/native/adjustable.rs"]
mod adjustable;
#[path = "../../../../../tests/native/own_name.rs"]
mod own_name;
#[path = "../../../../../tests/native/pressable.rs"]
mod pressable;

#[path = "../../../../../tests/native/color_picker.rs"]
mod color_picker;

pub const TESTS: &[(&str, fn())] = &[
    (
        "a11y::an_assistive_client_adjusts_a_surface_and_a_dates_segments",
        an_assistive_client_adjusts_a_surface_and_a_dates_segments,
    ),
    (
        "a11y::an_assistive_client_sets_a_colour",
        an_assistive_client_sets_a_colour,
    ),
    (
        "a11y::an_ops_clients_pressable_surface_is_named_by_the_text_it_shows",
        an_ops_clients_pressable_surface_is_named_by_the_text_it_shows,
    ),
    (
        "a11y::a_control_has_its_own_name_back_when_the_app_stops_naming_it",
        a_control_has_its_own_name_back_when_the_app_stops_naming_it,
    ),
    (
        "a11y::the_gallerys_accessibility_tree_is_the_headless_one",
        the_gallerys_accessibility_tree_is_the_headless_one,
    ),
    (
        "a11y::the_accessibility_props_reach_the_platform_tree",
        the_accessibility_props_reach_the_platform_tree,
    ),
    (
        "a11y::a_clickable_surface_is_named_by_its_visible_text_only",
        a_clickable_surface_is_named_by_its_visible_text_only,
    ),
    (
        "a11y::help_equal_to_the_tooltip_and_masked_values_match_headless",
        help_equal_to_the_tooltip_and_masked_values_match_headless,
    ),
    (
        "a11y::a_list_rows_subtitle_is_read_with_its_title",
        a_list_rows_subtitle_is_read_with_its_title,
    ),
    (
        "a11y::a_form_rows_icon_is_not_read",
        a_form_rows_icon_is_not_read,
    ),
];

/// A client of NSAccessibility: it asks an element whether a selector is
/// allowed before it uses it, as AppKit does for one in another process.
struct Client(MacosTestDriver);

impl Client {
    fn element(&self, id: WidgetId) -> Retained<NSView> {
        self.0.view(id).expect("a view")
    }

    fn allows(&self, id: WidgetId, selector: Sel) -> bool {
        // SAFETY: any selector may be asked about.
        unsafe { self.element(id).isAccessibilitySelectorAllowed(selector) }
    }
}

impl Client {
    /// The element of a control with this identifier: the widget's view,
    /// or (a text area's) the text view inside.
    fn control(&self, id: WidgetId, test_id: &str) -> Option<Retained<NSView>> {
        let views = [self.0.view(id), self.0.input_view(id)];
        views.into_iter().flatten().find(|view| {
            let at = view.accessibilityIdentifier();
            at.is_some_and(|at| at.to_string() == test_id)
        })
    }
}

impl own_name::Named for Client {
    fn find(&self, test_id: &str) -> Option<WidgetId> {
        let mut ids = self.0.widget_ids().into_iter();
        ids.find(|&id| self.control(id, test_id).is_some())
    }

    /// The label, the title or a value in words: AppKit's controls say
    /// their own words in any of them, some in two.
    fn name(&self, id: WidgetId, test_id: &str) -> String {
        let element = self.control(id, test_id).expect("a control");
        let value = element.accessibilityValue();
        let words = [
            element.accessibilityLabel(),
            element.accessibilityTitle(),
            value.and_then(|value| value.downcast::<NSString>().ok()),
        ];
        let mut words: Vec<String> = words.into_iter().flatten().map(|s| s.to_string()).collect();
        words.retain(|word| !word.is_empty());
        words.dedup();
        words.join("|")
    }

    fn apply(&mut self, mutations: Vec<aluminium_core::protocol::Mutation>) {
        self.0.apply(mutations);
        self.0.pump(SETTLE);
    }
}

/// An `AccessibilityLabel` cleared in place leaves the name AppKit gives
/// the control.
fn a_control_has_its_own_name_back_when_the_app_stops_naming_it() {
    own_name::run(&mut Client(driver(own_name::app())));
}

/// An ops client's `Surface` that can be pressed is called by the text it
/// shows, whatever kind of text that is, and follows it.
fn an_ops_clients_pressable_surface_is_named_by_the_text_it_shows() {
    pressable::run(&mut Client(driver(pressable::app())), |client, ops| {
        client.0.core().apply_ops(&ops).expect("the ops");
        let batch = client.0.core().flush();
        own_name::Named::apply(client, batch);
    });
}

impl adjustable::Assistive for Client {
    fn find(&self, test_id: &str) -> Option<WidgetId> {
        self.0.widget_ids().into_iter().find(|&id| {
            self.0
                .view(id)
                .and_then(|view| view.accessibilityIdentifier())
                .is_some_and(|at| at.to_string() == test_id)
        })
    }

    fn read(&self, id: WidgetId) -> adjustable::Reading {
        let element = self.element(id);
        let number = |value: Option<Retained<AnyObject>>| {
            let value = value.expect("a value").downcast::<NSNumber>();
            value.expect("a number").doubleValue()
        };
        adjustable::Reading {
            value: number(element.accessibilityValue()),
            min: number(element.accessibilityMinValue()),
            max: number(element.accessibilityMaxValue()),
            words: element
                .accessibilityValueDescription()
                .map(|s| s.to_string()),
        }
    }

    fn set(&mut self, id: WidgetId, value: f64) -> bool {
        self.0.adjust_accessibility(id, value).is_ok()
    }

    fn step(&mut self, id: WidgetId, up: bool, _by: f64) -> bool {
        let selector = match up {
            true => sel!(accessibilityPerformIncrement),
            false => sel!(accessibilityPerformDecrement),
        };
        let element = self.element(id);
        self.allows(id, selector)
            && match up {
                true => element.accessibilityPerformIncrement(),
                false => element.accessibilityPerformDecrement(),
            }
    }

    fn settable(&self, id: WidgetId) -> Option<bool> {
        Some(self.allows(id, sel!(setAccessibilityValue:)))
    }

    fn shows(&mut self, text: &str) -> bool {
        self.0
            .pump_until(std::time::Duration::from_secs(5), |driver| {
                driver
                    .widget_ids()
                    .into_iter()
                    .any(|id| driver.snapshot(id).and_then(|s| s.text).as_deref() == Some(text))
            })
    }
}

/// `AccessibilityRange` through NSAccessibility: the value, its limits and
/// words, setting it, and the increment and decrement actions.
fn an_assistive_client_adjusts_a_surface_and_a_dates_segments() {
    let mut client = Client(driver(adjustable::app()));
    adjustable::run(&mut client);
    // A surface that is no slider offers clients none of this, and its
    // press as before.
    let plain = client.0.widget_ids().into_iter().find(|id| {
        let kind = client.0.snapshot(*id).map(|s| s.kind);
        kind == Some(WidgetKind::Surface)
            && client.element(*id).accessibilityMinValue().is_none()
            && client.allows(*id, sel!(accessibilityPerformPress))
    });
    let plain = plain.expect("the field's own surface");
    assert!(!client.allows(plain, sel!(accessibilityPerformIncrement)));
}

/// The drawn colour picker's numbers through NSAccessibility, and its
/// well, which is AppKit's own role.
fn an_assistive_client_sets_a_colour() {
    let mut client = Client(driver(color_picker::app()));
    color_picker::run(&mut client, |client| client.0.a11y_tree());
    assert!(client.0.a11y_tree().contains("color-well \"Tint\""));
}

/// The gallery as `main` runs it, in the light appearance so the tree
/// reads the same on any system setting.
fn gallery_app() -> App {
    let mut app = gallery::app();
    for window in &mut app.windows {
        window.appearance = WindowAppearance::Light;
    }
    app
}

/// Every widget of the gallery appears in the platform accessibility tree
/// with the role, name and state the headless reference gives it, in the
/// same order and nesting. The reference declares the backend's
/// capabilities, so the core composes the same toolbar and split view for
/// both.
fn the_gallerys_accessibility_tree_is_the_headless_one() {
    let mut native = driver(gallery_app());
    native.pump(SETTLE);
    let capabilities = native.core().capabilities();
    let mut headless = HeadlessUi::from_core(UiCore::new(gallery_app()), capabilities);
    let batch = headless.core().init();
    headless.apply_mutations(batch);
    let expected = headless.a11y_tree();
    let actual = native.a11y_tree();
    assert_eq!(
        actual, expected,
        "\n--- native ---\n{actual}\n--- headless ---\n{expected}"
    );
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

/// A clickable surface without a label is named after the text inside it,
/// leaving out text that is hidden or accessibility-hidden.
fn a_clickable_surface_is_named_by_its_visible_text_only() {
    let app = || {
        App::new().window(Window::new("Name", || {
            Surface::new()
                .on_click(|| {})
                .child(
                    Column::new()
                        .child(Text::new("Visible"))
                        .child(Text::new("Omitted").a11y_hidden(true))
                        .child(Text::new("Gone").hidden(true)),
                )
                .into()
        }))
    };
    let native = driver(app());
    let surface = super::common::only(&native, aluminium_core::WidgetKind::Surface);
    let view = native.view(surface).expect("surface");
    // SAFETY: `accessibilityLabel` returns an NSString or nil.
    let label: Option<objc2::rc::Retained<objc2_foundation::NSString>> =
        unsafe { objc2::msg_send![&*view, accessibilityLabel] };
    assert_eq!(label.map(|l| l.to_string()).as_deref(), Some("Visible"));
    let headless = HeadlessUi::new(app());
    let (actual, expected) = (native.a11y_tree(), headless.a11y_tree());
    assert_eq!(
        actual, expected,
        "\n--- native ---\n{actual}\n--- headless ---\n{expected}"
    );
}

/// An explicit help that reads like the tooltip is still help (only the
/// help AppKit derives from a tooltip is left out), and a secure field's
/// mask has one bullet per character, an emoji included.
fn help_equal_to_the_tooltip_and_masked_values_match_headless() {
    let app = || {
        App::new().window(Window::new("Help", || {
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Button::new("Save")
                        .tooltip("Saves the file")
                        .a11y_help("Saves the file"),
                )
                .child(Button::new("Open").tooltip("Opens a file"))
                .child(SecureInput::new().text(|| "a🦊".to_string()))
                .into()
        }))
    };
    let native = driver(app());
    let headless = HeadlessUi::new(app());
    let (actual, expected) = (native.a11y_tree(), headless.a11y_tree());
    assert!(expected.contains("help=\"Saves the file\""), "{expected}");
    assert!(expected.contains("value=\"••\""), "{expected}");
    assert_eq!(
        actual, expected,
        "\n--- native ---\n{actual}\n--- headless ---\n{expected}"
    );
}

/// A list row's subtitle is in the row's name, which VoiceOver reads at
/// once (phase 5b-7), not its help, which it reads after a pause; the app
/// can still make it the help.
fn a_list_rows_subtitle_is_read_with_its_title() {
    use aluminium_core::components::SubtitleAccessibility;
    let app = || {
        App::new().window(Window::new("Rows", || {
            List::new(
                || vec![1u32, 2, 3],
                |id| *id,
                |id| match id {
                    1 => ListRow::new("vm 1").subtitle("Running"),
                    2 => ListRow::new("vm 2")
                        .subtitle("Stopped")
                        .subtitle_accessibility(SubtitleAccessibility::Description),
                    _ => ListRow::new("vm 3"),
                },
            )
            .label("Machines")
            .into()
        }))
    };
    let mut native = driver(app());
    native.pump(SETTLE);
    // What AppKit reports for each row's view.
    let ax = |name: &str| -> (Option<String>, Option<String>) {
        for id in native.widget_ids() {
            let Some(view) = native.view(id) else {
                continue;
            };
            // SAFETY: `accessibilityLabel` and `accessibilityHelp` return
            // an NSString or nil.
            let label: Option<objc2::rc::Retained<objc2_foundation::NSString>> =
                unsafe { objc2::msg_send![&*view, accessibilityLabel] };
            let label = label.map(|l| l.to_string());
            if label.as_deref().is_some_and(|l| l.starts_with(name)) {
                let help: Option<objc2::rc::Retained<objc2_foundation::NSString>> =
                    unsafe { objc2::msg_send![&*view, accessibilityHelp] };
                return (label, help.map(|h| h.to_string()));
            }
        }
        panic!("no row named {name:?}");
    };
    assert_eq!(ax("vm 1"), (Some("vm 1, Running".into()), None));
    assert_eq!(
        ax("vm 2"),
        (Some("vm 2".into()), Some("Stopped".into())),
        "the app's override"
    );
    assert_eq!(ax("vm 3"), (Some("vm 3".into()), None));
    let headless = HeadlessUi::new(app());
    let (actual, expected) = (native.a11y_tree(), headless.a11y_tree());
    assert!(actual.contains(r#"list-item "vm 1, Running""#), "{actual}");
    assert_eq!(
        actual, expected,
        "\n--- native ---\n{actual}\n--- headless ---\n{expected}"
    );
}

/// A form row's icon is decoration: AppKit reports the row's label and
/// subtitle, and no image.
fn a_form_rows_icon_is_not_read() {
    let app = App::new().window(Window::new("Form", || {
        Form::new()
            .field(
                Field::new("Name", TextInput::new)
                    .icon(Icon::User)
                    .subtitle("Public name"),
            )
            .into()
    }));
    let mut native = driver(app);
    native.pump(SETTLE);
    let tree = native.a11y_tree();
    assert!(
        tree.contains("Name") && tree.contains("Public name"),
        "{tree}"
    );
    assert!(!tree.contains("image"), "{tree}");
}
