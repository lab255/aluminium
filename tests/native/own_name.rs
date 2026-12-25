//! What assistive technology calls a control when the app stops naming it:
//! one app and one script for the native tests of every backend. A
//! control's own name (its title, or whatever else the platform reads for
//! it) is back once the app's `AccessibilityLabel` is cleared in place, and
//! follows the control again.

use aluminium_core::prelude::*;
use aluminium_core::protocol::{AccessibilityRole, Mutation, Prop};
use aluminium_core::theme::ControlStyle;
use aluminium_core::{
    Checkbox, NumberInput, ProgressBar, RadioGroup, SecureInput, Select, Slider, Switch, TextArea,
    TextInput, WidgetId,
};

/// An assistive client of one platform.
pub trait Named {
    /// The widget with this test identifier.
    fn find(&self, test_id: &str) -> Option<WidgetId>;
    /// Everything the platform calls the widget's control, as it is read.
    fn name(&self, id: WidgetId, test_id: &str) -> String;
    /// Apply these changes, as the core sends them, and let them settle.
    fn apply(&mut self, mutations: Vec<Mutation>);
}

/// The controls that have words of their own to be called by.
const TITLED: [&str; 4] = ["button", "checkbox", "text", "surface"];
const OTHERS: [&str; 13] = [
    "select",
    "radio",
    "switch",
    "slider",
    "number",
    "progress",
    "input",
    "secure",
    "area",
    "drawn-select",
    "drawn-radio",
    "drawn-switch",
    "drawn-slider",
];

pub fn app() -> App {
    let window = Window::new("Names", || {
        let drawn = Column::new()
            .gap(4.0)
            .child(
                Select::new(["Red", "Blue"])
                    .selected(|| 0)
                    .test_id("drawn-select"),
            )
            .child(
                RadioGroup::new(["Red", "Blue"])
                    .selected(|| 0)
                    .test_id("drawn-radio"),
            )
            .child(Switch::new().test_id("drawn-switch"))
            .child(Slider::new(0.0, 1.0).test_id("drawn-slider"));
        let native = Column::new()
            .gap(4.0)
            .child(Button::new("Save").test_id("button"))
            .child(Checkbox::new("Agree").test_id("checkbox"))
            .child(Text::new("Words").test_id("text"))
            .child(
                Surface::new()
                    .a11y_role(AccessibilityRole::Button)
                    .on_click(|| {})
                    .test_id("surface")
                    .child(Text::new("Inside")),
            )
            .child(
                Select::new(["Red", "Blue"])
                    .selected(|| 0)
                    .test_id("select"),
            )
            .child(
                RadioGroup::new(["Red", "Blue"])
                    .selected(|| 0)
                    .test_id("radio"),
            )
            .child(Switch::new().test_id("switch"))
            .child(Slider::new(0.0, 1.0).test_id("slider"))
            .child(NumberInput::new(0.0, 9.0).test_id("number"))
            .child(ProgressBar::new().test_id("progress"))
            .child(TextInput::new().placeholder("Ada").test_id("input"))
            .child(SecureInput::new().test_id("secure"))
            .child(TextArea::new().height(40.0).test_id("area"));
        Row::new()
            .padding(12.0)
            .gap(12.0)
            .child(ThemeScope::control_style(ControlStyle::Native, native))
            .child(ThemeScope::control_style(ControlStyle::Themed, drawn))
            .into()
    });
    App::new().window(window.size(520.0, 520.0))
}

/// Read the controls' own names, name them all, change what is chosen
/// meanwhile, and take the name away again. Then the same with new text.
pub fn run(client: &mut impl Named) {
    let ids: Vec<(&str, WidgetId)> = TITLED
        .into_iter()
        .chain(OTHERS)
        .map(|id| {
            let found = client.find(id);
            (
                id,
                found.unwrap_or_else(|| panic!("nothing has the id {id}")),
            )
        })
        .collect();
    let mut read = |label: Option<&str>, chosen: usize| {
        let mut changes = Vec::new();
        for &(at, id) in &ids {
            if at.ends_with("select") || at.ends_with("radio") {
                let prop = Prop::Selected(chosen);
                changes.push(Mutation::SetProp { id, prop });
            }
            if let Some(label) = label {
                let prop = Prop::AccessibilityLabel(label.into());
                changes.push(Mutation::SetProp { id, prop });
            }
        }
        client.apply(changes);
        let names: Vec<String> = ids.iter().map(|(at, id)| client.name(*id, at)).collect();
        names
    };
    let red = read(None, 0);
    let blue = read(None, 1);
    let named = read(Some("Override"), 0);
    let blue_again = read(Some(""), 1);
    let red_again = read(None, 0);

    let all = |names: &[String]| -> Vec<String> {
        let each = ids.iter().zip(names);
        each.map(|((id, _), name)| format!("{id}: {name}"))
            .collect()
    };
    for (at, (id, _)) in ids.iter().enumerate() {
        let own = !TITLED.contains(id) || !red[at].is_empty();
        assert!(own, "{id} has no name of its own: {:#?}", all(&red));
        let given = named[at].contains("Override");
        assert!(given, "{id} is not named by the app: {:#?}", all(&named));
    }
    assert_eq!(all(&blue_again), all(&blue), "the names are not back");
    assert_eq!(all(&red_again), all(&red), "the names do not follow");

    // New words under the app's name leave it, and are the name after it.
    let titled: Vec<(&str, WidgetId)> = ["button", "checkbox", "text"]
        .map(|at| (at, client.find(at).expect(at)))
        .into();
    let mut say = |prop: Prop| {
        let set = |&(_, id): &(&str, WidgetId)| Mutation::SetProp {
            id,
            prop: prop.clone(),
        };
        client.apply(titled.iter().map(set).collect());
        let names = titled.iter().map(|(at, id)| client.name(*id, at));
        names.collect::<Vec<String>>()
    };
    say(Prop::AccessibilityLabel("Override".into()));
    for name in say(Prop::Text("Changed".into())) {
        assert!(
            name.contains("Override"),
            "the app's name is lost: {name:?}"
        );
    }
    let changed = say(Prop::AccessibilityLabel(String::new()));
    assert_eq!(changed, ["Changed"; 3], "the names are not the new text");
}
