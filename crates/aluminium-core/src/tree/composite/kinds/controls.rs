//! Kinds for the themed controls: each mounts the native widget or the
//! themed composition, as the theme in scope picks (`crate::controls`).

use super::{control_size, pick, CONTROL_SIZE};
use crate::controls::{SearchField, Segmented};
use crate::protocol::{ButtonRole, ButtonStyle};
use crate::theme::ControlStyle;
use crate::tree::composite::{Composite, CompositeSpec, PropDefault, PropSpec, PropType};
use crate::tree::NodeEventKind;
use crate::view::{
    Button, Checkbox, Divider, NumberInput, ProgressBar, RadioGroup, SecureInput, Select, Slider,
    Switch, TextInput, View,
};

const TIERS: &[&str] = &["Auto", "Native", "Themed"];

const TIER: PropSpec = PropSpec::choice(
    "controlStyle",
    TIERS,
    "Auto",
    "Which tier draws the control: the platform's widget, the themed composition, or the theme's pick.",
);

const ENABLED: PropSpec = PropSpec::flag("enabled", true, "Whether the control accepts input.");

const A11Y_LABEL: PropSpec = PropSpec::opt_text(
    "a11yLabel",
    "The accessible name, when the visible label is not enough.",
);

fn tier(c: &Composite) -> Option<ControlStyle> {
    match c.choice("controlStyle").as_str() {
        "Native" => Some(ControlStyle::Native),
        "Themed" => Some(ControlStyle::Themed),
        _ => None,
    }
}

/// Apply the props every control kind shares.
macro_rules! common {
    ($c:expr, $b:expr) => {{
        let c: &Composite = $c;
        let mut b = $b.enabled(c.flag("enabled")).focus_handle(c.focus());
        if let Some(size) = control_size(c) {
            b = b.control_size(size);
        }
        if let Some(label) = c.opt_text("a11yLabel") {
            b = b.a11y_label(label);
        }
        if let Some(style) = tier(c) {
            b = b.control_style(style);
        }
        b
    }};
}

fn text_changed(text: String) -> NodeEventKind {
    NodeEventKind::TextChanged {
        text,
        composing: false,
    }
}

// --- Button -----------------------------------------------------------------

pub(crate) static BUTTON: CompositeSpec = CompositeSpec::new("Button", "view::Button", |c| {
    let mut b = Button::new(c.text("label")).on_click(c.emitter(NodeEventKind::Invoked));
    // Applied only when set, so an unset prop leaves the builder's default.
    if c.choice("role") != "Normal" {
        b = b.role(pick(
            c,
            "role",
            &[
                ("Normal", ButtonRole::Normal),
                ("Default", ButtonRole::Default),
                ("Cancel", ButtonRole::Cancel),
                ("Destructive", ButtonRole::Destructive),
            ],
        ));
    }
    if c.choice("buttonStyle") != "Automatic" {
        b = b.button_style(pick(
            c,
            "buttonStyle",
            &[
                ("Bordered", ButtonStyle::Bordered),
                ("Prominent", ButtonStyle::Prominent),
                ("Plain", ButtonStyle::Plain),
                ("Link", ButtonStyle::Link),
            ],
        ));
    }
    common!(c, b).into()
})
.doc("A push button. Reports `Invoked` when pressed.")
.props(&[
    PropSpec::text("label", "The button's title."),
    PropSpec::choice(
        "role",
        &["Normal", "Default", "Cancel", "Destructive"],
        "Normal",
        "Default answers Return, Cancel answers Escape.",
    ),
    PropSpec::choice(
        "buttonStyle",
        &["Automatic", "Bordered", "Prominent", "Plain", "Link"],
        "Automatic",
        "The button's visual style (the role's and platform's when Automatic).",
    ),
    ENABLED,
    CONTROL_SIZE,
    A11Y_LABEL,
    TIER,
])
.events(&["Invoked"]);

// --- Text entry ---------------------------------------------------------------

const TEXT_PROPS: &[PropSpec] = &[
    PropSpec::text(
        "text",
        "The text; the control writes the user's edits back.",
    )
    .bound(),
    PropSpec::text("placeholder", "Shown while the text is empty."),
    ENABLED,
    CONTROL_SIZE,
    A11Y_LABEL,
    TIER,
];

pub(crate) static TEXT_INPUT: CompositeSpec =
    CompositeSpec::new("TextInput", "view::TextInput", |c| {
        let b = TextInput::new()
            .bind(c.bound("text"))
            .placeholder(c.text("placeholder"))
            .on_input(c.emitter_with(text_changed))
            .on_submit(c.emitter(NodeEventKind::Submitted));
        common!(c, b).into()
    })
    .doc("A single-line text field. Reports `TextChanged` and `Submitted`.")
    .props(TEXT_PROPS)
    .events(&["TextChanged", "Submitted"]);

pub(crate) static SECURE_INPUT: CompositeSpec =
    CompositeSpec::new("SecureInput", "view::SecureInput", |c| {
        let b = SecureInput::new()
            .bind(c.bound("text"))
            .placeholder(c.text("placeholder"))
            .on_input(c.emitter_with(text_changed))
            .on_submit(c.emitter(NodeEventKind::Submitted));
        common!(c, b).into()
    })
    .doc("A password field. Reports `TextChanged` and `Submitted`.")
    .props(TEXT_PROPS)
    .events(&["TextChanged", "Submitted"]);

pub(crate) static SEARCH_FIELD: CompositeSpec =
    CompositeSpec::new("SearchField", "controls::SearchField", |c| {
        let mut b = SearchField::new()
            .bind(c.bound("text"))
            .placeholder(c.text("placeholder"))
            .on_input(c.emitter_with(text_changed))
            .on_submit(c.emitter(NodeEventKind::Submitted))
            .enabled(c.flag("enabled"))
            .focus_handle(c.focus());
        if let Some(label) = c.opt_text("a11yLabel") {
            b = b.a11y_label(label);
        }
        b.into()
    })
    .doc("A search field. Reports `TextChanged` and `Submitted`.")
    .props(&[
        PropSpec::text("text", "The query; the field writes the user's edits back.").bound(),
        PropSpec::text("placeholder", "Shown while the query is empty."),
        ENABLED,
        A11Y_LABEL,
    ])
    .events(&["TextChanged", "Submitted"]);

// --- Toggles ----------------------------------------------------------------

pub(crate) static CHECKBOX: CompositeSpec = CompositeSpec::new("Checkbox", "view::Checkbox", |c| {
    let b = Checkbox::new(c.text("label"))
        .bind(c.bound("checked"))
        .on_toggle(c.emitter_with(NodeEventKind::Toggled));
    common!(c, b).into()
})
.doc("A checkbox with a label. Reports `Toggled`.")
.props(&[
    PropSpec::text("label", "The checkbox's label."),
    PropSpec::flag(
        "checked",
        false,
        "Whether it is checked; the user's clicks write it back.",
    )
    .bound(),
    ENABLED,
    CONTROL_SIZE,
    A11Y_LABEL,
    TIER,
])
.events(&["Toggled"]);

pub(crate) static SWITCH: CompositeSpec = CompositeSpec::new("Switch", "view::Switch", |c| {
    let b = Switch::new()
        .bind(c.bound("on"))
        .on_toggle(c.emitter_with(NodeEventKind::Toggled));
    common!(c, b).into()
})
.doc("An on/off switch. Reports `Toggled`.")
.props(&[
    PropSpec::flag(
        "on",
        false,
        "Whether it is on; the user's clicks write it back.",
    )
    .bound(),
    ENABLED,
    CONTROL_SIZE,
    A11Y_LABEL,
    TIER,
])
.events(&["Toggled"]);

// --- Choices ------------------------------------------------------------------

const CHOICE_PROPS: &[PropSpec] = &[
    PropSpec::new(
        "items",
        PropType::TextList,
        PropDefault::Null,
        "The choices' titles.",
    ),
    PropSpec::new(
        "selected",
        PropType::Int,
        PropDefault::Int(0),
        "The chosen item's index; the user's choice writes it back.",
    )
    .bound(),
    ENABLED,
    CONTROL_SIZE,
    A11Y_LABEL,
    TIER,
];

pub(crate) static SELECT: CompositeSpec = CompositeSpec::new("Select", "view::Select", |c| {
    let b = Select::new(c.texts("items"))
        .bind(c.bound("selected"))
        .on_select(c.emitter_with(NodeEventKind::SelectionChanged));
    common!(c, b).into()
})
.doc("A pop-up menu of choices. Reports `SelectionChanged`.")
.props(CHOICE_PROPS)
.events(&["SelectionChanged"]);

pub(crate) static RADIO_GROUP: CompositeSpec =
    CompositeSpec::new("RadioGroup", "view::RadioGroup", |c| {
        let b = RadioGroup::new(c.texts("items"))
            .bind(c.bound("selected"))
            .on_select(c.emitter_with(NodeEventKind::SelectionChanged));
        common!(c, b).into()
    })
    .doc("A column of radio buttons. Reports `SelectionChanged`.")
    .props(CHOICE_PROPS)
    .events(&["SelectionChanged"]);

pub(crate) static SEGMENTED: CompositeSpec =
    CompositeSpec::new("Segmented", "controls::Segmented", |c| {
        let mut b = Segmented::new(c.texts("items"))
            .bind(c.bound("selected"))
            .on_select(c.emitter_with(NodeEventKind::SelectionChanged))
            .enabled(c.flag("enabled"));
        if let Some(size) = control_size(c) {
            b = b.control_size(size);
        }
        if let Some(label) = c.opt_text("a11yLabel") {
            b = b.a11y_label(label);
        }
        b.into()
    })
    .doc("A segmented control. Reports `SelectionChanged`.")
    .props(&[
        PropSpec::new(
            "items",
            PropType::TextList,
            PropDefault::Null,
            "The segments' titles.",
        ),
        PropSpec::new(
            "selected",
            PropType::Int,
            PropDefault::Int(0),
            "The chosen segment's index; the user's choice writes it back.",
        )
        .bound(),
        ENABLED,
        CONTROL_SIZE,
        A11Y_LABEL,
    ])
    .events(&["SelectionChanged"]);

// --- Values -----------------------------------------------------------------

const RANGE: [PropSpec; 2] = [
    PropSpec::number("min", 0.0, "The smallest value."),
    PropSpec::number("max", 1.0, "The largest value."),
];

pub(crate) static SLIDER: CompositeSpec = CompositeSpec::new("Slider", "view::Slider", |c| {
    let b = Slider::new(c.number("min"), c.number("max"))
        .bind(c.bound("value"))
        .on_change(c.emitter_with(NodeEventKind::ValueChanged));
    common!(c, b).into()
})
.doc("A slider over a range. Reports `ValueChanged`.")
.props(&[
    RANGE[0],
    RANGE[1],
    PropSpec::number("value", 0.0, "The value; the user's drags write it back.").bound(),
    ENABLED,
    CONTROL_SIZE,
    A11Y_LABEL,
    TIER,
])
.events(&["ValueChanged"]);

pub(crate) static NUMBER_INPUT: CompositeSpec =
    CompositeSpec::new("NumberInput", "view::NumberInput", |c| {
        let mut b = NumberInput::new(c.number("min"), c.number("max"))
            .bind(c.bound("value"))
            .on_change(c.emitter_with(NodeEventKind::ValueChanged));
        if c.number("step") > 0.0 {
            b = b.step(c.number("step"));
        }
        common!(c, b).into()
    })
    .doc("A numeric field with a stepper. Reports `ValueChanged`.")
    .props(&[
        PropSpec::number("min", 0.0, "The smallest value."),
        PropSpec::number("max", 100.0, "The largest value."),
        PropSpec::number("step", 1.0, "The stepper's increment."),
        PropSpec::number("value", 0.0, "The value; the user's edits write it back.").bound(),
        ENABLED,
        CONTROL_SIZE,
        A11Y_LABEL,
        TIER,
    ])
    .events(&["ValueChanged"]);

pub(crate) static PROGRESS_BAR: CompositeSpec =
    CompositeSpec::new("ProgressBar", "view::ProgressBar", |c| {
        let value = c.bound::<f64>("value");
        let indeterminate = c.flag("indeterminate");
        let mut b = ProgressBar::new()
            .range(c.number("min"), c.number("max"))
            .value(move || value.get());
        if indeterminate {
            b = b.indeterminate(|| true);
        }
        if let Some(style) = tier(c) {
            b = b.control_style(style);
        }
        b.into()
    })
    .doc("A progress bar.")
    .props(&[
        RANGE[0],
        RANGE[1],
        PropSpec::number("value", 0.0, "The progress, between min and max.").bound(),
        PropSpec::flag(
            "indeterminate",
            false,
            "Show activity without a known amount.",
        ),
        TIER,
    ]);

pub(crate) static DIVIDER: CompositeSpec = CompositeSpec::new("Divider", "view::Divider", |c| {
    let mut b = Divider::new();
    if let Some(style) = tier(c) {
        b = b.control_style(style);
    }
    View::from(b)
})
.doc("A separator line.")
.props(&[TIER]);
