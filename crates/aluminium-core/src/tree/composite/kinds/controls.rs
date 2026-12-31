//! Kinds for the themed controls: each mounts the native widget or the
//! themed composition, as the theme in scope picks (`crate::controls`).

use super::{
    control_size, cursor, family, figures, pick, positive, size_named, CONTROL_SIZE, CURSOR,
    FIGURES, FONT_FAMILY, FONT_SIZE,
};
use crate::controls::color::{self, ColorPickerProps, ColorPickerStyle, FlyoutEscape};
use crate::controls::date::{self, DateCommit, DatePickerProps, DatePickerStyle, DisabledDays};
use crate::controls::{SearchField, Segmented};
use crate::metrics::Weekday;
use crate::protocol::{ButtonRole, ButtonStyle, ColorUpdate, DateParts, DateTime, Rgba};
use crate::theme::ControlStyle;
use crate::tree::composite::keys::shortcut_given;
use crate::tree::composite::{
    Composite, CompositeSpec, FieldSpec, PropDefault, PropSpec, PropType, Record, Value,
    WIDGET_PROPS,
};
use crate::tree::NodeEventKind;
use crate::view::{
    Button, Checkbox, Divider, NumberInput, ProgressBar, RadioGroup, Reactive, SecureInput, Select,
    Slider, Switch, TextInput, View,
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

/// What a client may set on a kind whose builder takes these alone.
const NAMED_PROPS: &[&str] = &["Hidden", "AccessibilityLabel", "AccessibilityIdentifier"];

/// What a client may set on a picker.
const PICKER_PROPS: &[&str] = &["Hidden", "AccessibilityLabel"];

/// Put the pointer and the client's menu on a control that has both.
macro_rules! pointed {
    ($c:expr, $b:expr) => {{
        let c: &Composite = $c;
        let mut b = $b;
        if let Some(cursor) = cursor(c) {
            b = b.cursor(cursor);
        }
        if let Some(menu) = c.client_menu() {
            b = b.context_menu(move || menu());
        }
        b
    }};
}

/// Apply what the client gave of the font of a control's text.
macro_rules! font {
    ($c:expr, $b:expr) => {{
        let c: &Composite = $c;
        let mut b = $b;
        if let Some(size) = positive(c, "fontSize") {
            b = b.font_size(size);
        }
        if let Some(family) = family(c) {
            b = b.font_family(family);
        }
        if let Some(figures) = figures(c) {
            b = b.figures(figures);
        }
        b
    }};
}

/// Apply the props every control kind shares, and mark it as the kind's.
macro_rules! common {
    ($c:expr, $b:expr) => {{
        let c: &Composite = $c;
        let mut b = pointed!(c, $b)
            .enabled(c.flag("enabled"))
            .focus_handle(c.focus())
            .on_focus(c.focus_emitter());
        if let Some(size) = control_size(c) {
            b = b.control_size(size);
        }
        if let Some(label) = c.opt_text("a11yLabel") {
            b = b.a11y_label(label);
        }
        if let Some(style) = tier(c) {
            b = b.control_style(style);
        }
        c.control(b)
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
    if let Some(text) = c.opt_text("shortcut") {
        if let Some(shortcut) = shortcut_given(&text, "a Button's shortcut") {
            b = b.shortcut(shortcut);
        }
    }
    common!(c, font!(c, b)).into()
})
.doc("A push button. Reports `Invoked` when pressed.")
.client_props(WIDGET_PROPS)
.props(&[
    PropSpec::text("label", "The button's title.").required(),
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
    PropSpec::opt_text(
        "shortcut",
        "The keys that press it while its window is active, as a command has them (`primary+s`).",
    ),
    ENABLED,
    CONTROL_SIZE,
    A11Y_LABEL,
    FONT_SIZE,
    FONT_FAMILY,
    FIGURES,
    CURSOR,
    TIER,
])
.takes_context_menu()
.events(&["Invoked", "FocusChanged"]);

// --- Text entry ---------------------------------------------------------------

const TEXT_PROPS: &[PropSpec] = &[
    PropSpec::text(
        "text",
        "The text; the control writes the user's edits back.",
    )
    .bound(),
    PropSpec::text("placeholder", "Shown while the text is empty."),
    PropSpec::flag(
        "borderless",
        false,
        "No frame and no background: the text is on what is behind it. A change makes the field anew.",
    ),
    ENABLED,
    CONTROL_SIZE,
    A11Y_LABEL,
    FONT_SIZE,
    FONT_FAMILY,
    FIGURES,
    CURSOR,
    TIER,
];

pub(crate) static TEXT_INPUT: CompositeSpec =
    CompositeSpec::new("TextInput", "view::TextInput", |c| {
        let mut b = TextInput::new()
            .bind(c.bound("text"))
            .placeholder(c.text("placeholder"))
            .on_input(c.emitter_with(text_changed))
            .on_submit(c.emitter(NodeEventKind::Submitted));
        if c.flag("borderless") {
            b = b.borderless();
        }
        common!(c, font!(c, b)).into()
    })
    .doc("A single-line text field. Reports `TextChanged` and `Submitted`.")
    .client_props(WIDGET_PROPS)
    .props(TEXT_PROPS)
    .events(&["TextChanged", "Submitted", "FocusChanged"]);

pub(crate) static SECURE_INPUT: CompositeSpec =
    CompositeSpec::new("SecureInput", "view::SecureInput", |c| {
        let mut b = SecureInput::new()
            .bind(c.bound("text"))
            .placeholder(c.text("placeholder"))
            .on_input(c.emitter_with(text_changed))
            .on_submit(c.emitter(NodeEventKind::Submitted));
        if c.flag("borderless") {
            b = b.borderless();
        }
        common!(c, font!(c, b)).into()
    })
    .doc("A password field. Reports `TextChanged` and `Submitted`.")
    .client_props(WIDGET_PROPS)
    .props(TEXT_PROPS)
    .events(&["TextChanged", "Submitted", "FocusChanged"]);

pub(crate) static SEARCH_FIELD: CompositeSpec =
    CompositeSpec::new("SearchField", "controls::SearchField", |c| {
        let mut b = SearchField::new()
            .client(c.id())
            .bind(c.bound("text"))
            .placeholder(c.text("placeholder"))
            .on_input(c.emitter_with(text_changed))
            .on_submit(c.emitter(NodeEventKind::Submitted))
            .enabled(c.flag("enabled"))
            .focus_handle(c.focus())
            .on_focus(c.focus_emitter());
        if let Some(label) = c.opt_text("a11yLabel") {
            b = b.a11y_label(label);
        }
        if let Some(cursor) = cursor(c) {
            b = b.cursor(cursor);
        }
        b.into()
    })
    .doc("A search field. Reports `TextChanged` and `Submitted`.")
    .client_props(NAMED_PROPS)
    .props(&[
        PropSpec::text("text", "The query; the field writes the user's edits back.").bound(),
        PropSpec::text("placeholder", "Shown while the query is empty."),
        ENABLED,
        A11Y_LABEL,
        CURSOR,
    ])
    .events(&["TextChanged", "Submitted", "FocusChanged"]);

// --- Toggles ----------------------------------------------------------------

pub(crate) static CHECKBOX: CompositeSpec = CompositeSpec::new("Checkbox", "view::Checkbox", |c| {
    let b = Checkbox::new(c.text("label"))
        .bind(c.bound("checked"))
        .on_toggle(c.emitter_with(NodeEventKind::Toggled));
    common!(c, font!(c, b)).into()
})
.doc("A checkbox with a label. Reports `Toggled`.")
.client_props(WIDGET_PROPS)
.props(&[
    PropSpec::text("label", "The checkbox's label.").required(),
    PropSpec::flag(
        "checked",
        false,
        "Whether it is checked; the user's clicks write it back.",
    )
    .bound(),
    ENABLED,
    CONTROL_SIZE,
    A11Y_LABEL,
    FONT_SIZE,
    FONT_FAMILY,
    FIGURES,
    CURSOR,
    TIER,
])
.takes_context_menu()
.events(&["Toggled", "FocusChanged"]);

pub(crate) static SWITCH: CompositeSpec = CompositeSpec::new("Switch", "view::Switch", |c| {
    let b = Switch::new()
        .bind(c.bound("on"))
        .on_toggle(c.emitter_with(NodeEventKind::Toggled));
    common!(c, b).into()
})
.doc("An on/off switch. Reports `Toggled`.")
.client_props(WIDGET_PROPS)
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
    CURSOR,
    TIER,
])
.takes_context_menu()
.events(&["Toggled", "FocusChanged"]);

// --- Choices ------------------------------------------------------------------

const ITEMS: [PropSpec; 2] = [
    PropSpec::new(
        "items",
        PropType::TextList,
        PropDefault::Null,
        "The choices' titles.",
    )
    .required(),
    PropSpec::new(
        "selected",
        PropType::Int,
        PropDefault::Int(0),
        "The chosen item's index; the user's choice writes it back.",
    )
    .bound(),
];

const SELECT_PROPS: &[PropSpec] = &[
    ITEMS[0],
    ITEMS[1],
    ENABLED,
    CONTROL_SIZE,
    A11Y_LABEL,
    CURSOR,
    TIER,
];

const RADIO_PROPS: &[PropSpec] = &[
    ITEMS[0],
    ITEMS[1],
    ENABLED,
    CONTROL_SIZE,
    A11Y_LABEL,
    FONT_SIZE,
    FONT_FAMILY,
    FIGURES,
    CURSOR,
    TIER,
];

pub(crate) static SELECT: CompositeSpec = CompositeSpec::new("Select", "view::Select", |c| {
    let b = Select::new(c.texts("items"))
        .bind(c.bound("selected"))
        .on_select(c.emitter_with(NodeEventKind::SelectionChanged));
    common!(c, b).into()
})
.doc("A pop-up menu of choices. Reports `SelectionChanged`.")
.client_props(WIDGET_PROPS)
.props(SELECT_PROPS)
.takes_context_menu()
.events(&["SelectionChanged", "FocusChanged"])
.record(&["items", "selected"]);

pub(crate) static RADIO_GROUP: CompositeSpec =
    CompositeSpec::new("RadioGroup", "view::RadioGroup", |c| {
        let b = RadioGroup::new(c.texts("items"))
            .bind(c.bound("selected"))
            .on_select(c.emitter_with(NodeEventKind::SelectionChanged));
        common!(c, font!(c, b)).into()
    })
    .doc("A column of radio buttons. Reports `SelectionChanged`.")
    .client_props(WIDGET_PROPS)
    .props(RADIO_PROPS)
    .takes_context_menu()
    .events(&["SelectionChanged", "FocusChanged"]);

pub(crate) static SEGMENTED: CompositeSpec =
    CompositeSpec::new("Segmented", "controls::Segmented", |c| {
        let mut b = Segmented::new(c.texts("items"))
            .client(c.id())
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
    .client_props(NAMED_PROPS)
    .props(&[
        PropSpec::new(
            "items",
            PropType::TextList,
            PropDefault::Null,
            "The segments' titles.",
        )
        .required(),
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
        .step(c.number("step"))
        .bind(c.bound("value"))
        .on_change(c.emitter_with(NodeEventKind::ValueChanged));
    common!(c, b).into()
})
.doc("A slider over a range. Reports `ValueChanged`.")
.client_props(WIDGET_PROPS)
.props(&[
    RANGE[0],
    RANGE[1],
    PropSpec::number(
        "step",
        0.0,
        "The steps the user moves in, from `min` (0: every value can be chosen).",
    ),
    PropSpec::number("value", 0.0, "The value; the user's drags write it back.").bound(),
    ENABLED,
    CONTROL_SIZE,
    A11Y_LABEL,
    CURSOR,
    TIER,
])
.takes_context_menu()
.events(&["ValueChanged", "FocusChanged"]);

pub(crate) static NUMBER_INPUT: CompositeSpec =
    CompositeSpec::new("NumberInput", "view::NumberInput", |c| {
        let mut b = NumberInput::new(c.number("min"), c.number("max"))
            .bind(c.bound("value"))
            .on_change(c.emitter_with(NodeEventKind::ValueChanged));
        if c.number("step") > 0.0 {
            b = b.step(c.number("step"));
        }
        common!(c, font!(c, b)).into()
    })
    .doc("A numeric field with a stepper. Reports `ValueChanged`.")
    .client_props(WIDGET_PROPS)
    .props(&[
        PropSpec::number("min", 0.0, "The smallest value."),
        PropSpec::number("max", 100.0, "The largest value."),
        PropSpec::number("step", 1.0, "The stepper's increment."),
        PropSpec::number("value", 0.0, "The value; the user's edits write it back.").bound(),
        ENABLED,
        CONTROL_SIZE,
        A11Y_LABEL,
        FONT_SIZE,
        FONT_FAMILY,
        FIGURES,
        CURSOR,
        TIER,
    ])
    .events(&["ValueChanged", "FocusChanged"]);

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
        c.control(pointed!(c, b)).into()
    })
    .doc("A progress bar.")
    .client_props(WIDGET_PROPS)
    .props(&[
        RANGE[0],
        RANGE[1],
        PropSpec::number("value", 0.0, "The progress, between min and max.").bound(),
        PropSpec::flag(
            "indeterminate",
            false,
            "Show activity without a known amount.",
        ),
        CURSOR,
        TIER,
    ])
    .takes_context_menu();

pub(crate) static DIVIDER: CompositeSpec = CompositeSpec::new("Divider", "view::Divider", |c| {
    let mut b = Divider::new();
    if let Some(style) = tier(c) {
        b = b.control_style(style);
    }
    View::from(c.control(pointed!(c, b)))
})
.doc("A separator line.")
.client_props(WIDGET_PROPS)
.props(&[CURSOR, TIER])
.takes_context_menu();

// --- Pickers ------------------------------------------------------------------

const WEEKDAYS: &[&str] = &[
    "Automatic",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

/// The day of the week `name` names; none for `Automatic`.
fn weekday(name: &str) -> Option<Weekday> {
    let at = WEEKDAYS.iter().position(|n| *n == name)?;
    Weekday::ALL.get(at.checked_sub(1)?).copied()
}

/// An ISO 8601 text of `parts` as a date and time; `last` is the end of a
/// day whose time it leaves out.
fn parse_date(parts: DateParts, text: &str, last: bool) -> Option<DateTime> {
    let at = |date, time| DateTime::new(date, time);
    let day = |text: &str| {
        let time = if last { "23:59:59" } else { "00:00:00" };
        Some(at(text.parse().ok()?, time.parse().ok()?))
    };
    match parts {
        DateParts::Date => day(text),
        DateParts::Time => Some(at(DateTime::UNIX_EPOCH.date, text.parse().ok()?)),
        _ => text.parse().ok().or_else(|| day(text)),
    }
}

/// `at`'s parts as ISO 8601 text.
fn write_date(parts: DateParts, at: DateTime) -> String {
    match parts {
        DateParts::Date => at.date.to_string(),
        DateParts::Time => at.time.to_string(),
        _ => at.to_string(),
    }
}

fn picker(c: &Composite, parts: DateParts) -> View {
    // Unset, and as the user clears it: the empty text.
    let value = c.bound::<Option<String>>("value");
    let mut p = DatePickerProps::new(parts, move || {
        value.with(|v| parse_date(parts, v.as_deref()?, false))
    });
    let limit = |name, last| {
        let text = c.opt_text(name);
        Reactive::Static(text.and_then(|t| parse_date(parts, &t, last)))
    };
    p.min = limit("min", false);
    p.max = limit("max", true);
    p.commit = pick(
        c,
        "commit",
        &[
            ("OnChange", DateCommit::OnChange),
            ("OnEnd", DateCommit::OnEnd),
        ],
    );
    if !matches!(parts, DateParts::Date) {
        p.seconds = c.flag("seconds");
    }
    if !matches!(parts, DateParts::Time) {
        p.style = pick(
            c,
            "pickerStyle",
            &[
                ("Automatic", DatePickerStyle::Automatic),
                ("Field", DatePickerStyle::Field),
                ("Calendar", DatePickerStyle::Calendar),
            ],
        );
        let days = c.texts("disabledWeekdays");
        let dates = c.texts("disabledDates");
        p.disabled_days = Reactive::Static(DisabledDays::AnyOf(vec![
            DisabledDays::Weekdays(days.iter().filter_map(|d| weekday(d)).collect()),
            DisabledDays::Dates(dates.iter().filter_map(|d| d.parse().ok()).collect()),
        ]));
        p.first_weekday = weekday(&c.choice("firstWeekday"));
        p.closes_on_choice = match c.choice("closesOnChoice").as_str() {
            "Yes" => Some(true),
            "No" => Some(false),
            _ => None,
        };
        p.week_numbers = c.flag("weekNumbers");
    }
    if matches!(parts, DateParts::Date) {
        p.optional = c.flag("optional");
        p.empty_label = c.opt_text("emptyLabel").map(Reactive::Static);
    }
    p.enabled = Reactive::Static(c.flag("enabled"));
    p.size = control_size(c).unwrap_or_default();
    p.control_style = tier(c);
    let changed = c.emitter_with(NodeEventKind::DateChanged);
    let cleared = c.emitter_with(text_changed);
    date::from_props(p, c.id(), c.opt_text("a11yLabel"), c.focus(), move |at| {
        value.set(at.map(|at| write_date(parts, at)));
        match at {
            Some(at) => changed(at),
            None => cleared(String::new()),
        }
    })
}

const MIN_DATE: PropSpec = PropSpec::opt_text(
    "min",
    "The first value the user may choose, as `value` is written.",
);
const MAX_DATE: PropSpec = PropSpec::opt_text(
    "max",
    "The last value the user may choose, as `value` is written.",
);
const PICKER_STYLE: PropSpec = PropSpec::choice(
    "pickerStyle",
    &["Automatic", "Field", "Calendar"],
    "Automatic",
    "A field with a pop-up calendar, or a month in the page.",
);
const DISABLED_WEEKDAYS: PropSpec = PropSpec::new(
    "disabledWeekdays",
    PropType::TextList,
    PropDefault::Null,
    "Days of every week that cannot be chosen, by their English names (`Saturday`).",
);
const DISABLED_DATES: PropSpec = PropSpec::new(
    "disabledDates",
    PropType::TextList,
    PropDefault::Null,
    "Days that cannot be chosen, as `YYYY-MM-DD`.",
);
const FIRST_WEEKDAY: PropSpec = PropSpec::choice(
    "firstWeekday",
    WEEKDAYS,
    "Automatic",
    "The first day of the week; the user's own when Automatic.",
);
const COMMIT: PropSpec = PropSpec::choice(
    "commit",
    &["OnChange", "OnEnd"],
    "OnChange",
    "Report each valid change, or only when the user leaves the picker, presses Return or closes the calendar.",
);
const CLOSES_ON_CHOICE: PropSpec = PropSpec::choice(
    "closesOnChoice",
    &["Automatic", "Yes", "No"],
    "Automatic",
    "Whether choosing a day closes the pop-up calendar; Automatic closes it unless there is a time to set.",
);
const WEEK_NUMBERS: PropSpec = PropSpec::flag(
    "weekNumbers",
    false,
    "Show each week's ISO 8601 number in the calendar.",
);
const SECONDS: PropSpec = PropSpec::flag("seconds", false, "Show and edit the seconds.");

pub(crate) static DATE_PICKER: CompositeSpec =
    CompositeSpec::new("DatePicker", "controls::date::DatePicker", |c| {
        picker(c, DateParts::Date)
    })
    .doc("A date picker. Reports `DateChanged`, and `TextChanged` with an empty text when the user clears an optional one.")
    .client_props(PICKER_PROPS)
    .props(&[
        PropSpec::opt_text(
            "value",
            "The date, as `YYYY-MM-DD`; the user's changes write it back. Unset, an optional picker is empty and any other shows today.",
        )
        .bound(),
        PropSpec::flag("optional", false, "Whether the user can clear it."),
        PropSpec::opt_text(
            "emptyLabel",
            "The title of an empty optional picker (\"No date\", translated, when unset).",
        ),
        MIN_DATE,
        MAX_DATE,
        DISABLED_WEEKDAYS,
        DISABLED_DATES,
        PICKER_STYLE,
        FIRST_WEEKDAY,
        COMMIT,
        CLOSES_ON_CHOICE,
        WEEK_NUMBERS,
        ENABLED,
        CONTROL_SIZE,
        A11Y_LABEL,
        TIER,
    ])
    .events(&["DateChanged", "TextChanged"])
    .record(&["value"]);

pub(crate) static TIME_PICKER: CompositeSpec =
    CompositeSpec::new("TimePicker", "controls::date::TimePicker", |c| {
        picker(c, DateParts::Time)
    })
    .doc("A time picker. Reports `DateChanged`, whose date means nothing.")
    .client_props(PICKER_PROPS)
    .props(&[
        PropSpec::opt_text(
            "value",
            "The time, as `HH:MM` or `HH:MM:SS`; the user's changes write it back. Unset, it shows the time now.",
        )
        .bound(),
        MIN_DATE,
        MAX_DATE,
        SECONDS,
        COMMIT,
        ENABLED,
        CONTROL_SIZE,
        A11Y_LABEL,
        TIER,
    ])
    .events(&["DateChanged"])
    .record(&["value"]);

pub(crate) static DATE_TIME_PICKER: CompositeSpec =
    CompositeSpec::new("DateTimePicker", "controls::date::DateTimePicker", |c| {
        picker(c, DateParts::DateAndTime)
    })
    .doc("A date and time picker, without a time zone. Reports `DateChanged`.")
    .client_props(PICKER_PROPS)
    .props(&[
        PropSpec::opt_text(
            "value",
            "The date and time, as `YYYY-MM-DDTHH:MM`; the user's changes write it back. Unset, it shows the time now.",
        )
        .bound(),
        MIN_DATE,
        MAX_DATE,
        SECONDS,
        DISABLED_WEEKDAYS,
        DISABLED_DATES,
        PICKER_STYLE,
        FIRST_WEEKDAY,
        COMMIT,
        CLOSES_ON_CHOICE,
        WEEK_NUMBERS,
        ENABLED,
        CONTROL_SIZE,
        A11Y_LABEL,
        TIER,
    ])
    .events(&["DateChanged"])
    .record(&["value"]);

const SWATCH_FIELDS: &[FieldSpec] = &[FieldSpec::text("color"), FieldSpec::text("name")];

pub(crate) static COLOR_PICKER: CompositeSpec =
    CompositeSpec::new("ColorPicker", "controls::color::ColorPicker", |c| {
        let value = c.bound::<String>("value");
        let mut p = ColorPickerProps::new(move || {
            // What names no colour is shown as black.
            value.with(|v| color::parse(v)).unwrap_or(Rgba::rgb(0, 0, 0))
        });
        p.style = pick(
            c,
            "pickerStyle",
            &[
                ("Automatic", ColorPickerStyle::Automatic),
                ("Well", ColorPickerStyle::Well),
                ("Inline", ColorPickerStyle::Inline),
                ("Swatches", ColorPickerStyle::Swatches),
            ],
        );
        // What a client changes while the panel is open, or in the middle of
        // a drag, changes the panel there is.
        let is = |v: &Value, name: &str| matches!(v, Value::Text(t) if t == name);
        let yes = |v: Value| matches!(v, Value::Bool(true));
        p.alpha = Reactive::Dynamic(c.live("alpha", yes));
        p.enabled = Reactive::Dynamic(c.live("enabled", yes));
        p.update = Reactive::Dynamic(c.live("update", move |v| match is(&v, "OnCommit") {
            true => ColorUpdate::OnCommit,
            false => ColorUpdate::Live,
        }));
        p.escape = Reactive::Dynamic(c.live("escape", move |v| match v {
            v if is(&v, "Revert") => Some(FlyoutEscape::Revert),
            v if is(&v, "Keep") => Some(FlyoutEscape::Keep),
            _ => None,
        }));
        p.hex_field = Reactive::Dynamic(c.live("hexField", move |v| match v {
            v if is(&v, "Yes") => Some(true),
            v if is(&v, "No") => Some(false),
            _ => None,
        }));
        p.size = Reactive::Dynamic(c.live("controlSize", |v| match v {
            Value::Text(name) => size_named(&name).unwrap_or_default(),
            _ => Default::default(),
        }));
        p.control_style = tier(c);
        let palette = c.live("palette", |v| {
            let swatches = Record::list(v)?.into_iter();
            let named = swatches
                .filter_map(|s| Some((color::parse(&s.text("color")?)?, s.text("name"))));
            Some(named.collect())
        });
        let changed = c.emitter_with(|(color, committed)| NodeEventKind::ColorChanged {
            color,
            committed,
        });
        color::from_props(
            p,
            move || palette(),
            c.id(),
            c.focus(),
            move |to| value.set(color::write(to)),
            move |color, committed| changed((color, committed)),
        )
    })
    .doc("A colour picker. Reports `ColorChanged`, and whether the colour is final.")
    .client_props(PICKER_PROPS)
    .props(&[
        PropSpec::text(
            "value",
            "The colour, as `#RRGGBB` or `#RRGGBBAA` (black when unset); the user's changes write it back.",
        )
        .bound(),
        PropSpec::choice(
            "pickerStyle",
            &["Automatic", "Well", "Inline", "Swatches"],
            "Automatic",
            "A well that opens the panel, the panel in the page, or swatches alone.",
        ),
        PropSpec::flag("alpha", false, "Whether the user can choose an alpha; a chosen colour is opaque otherwise.").live(),
        PropSpec::new(
            "palette",
            PropType::Records(SWATCH_FIELDS),
            PropDefault::Null,
            "Colours to choose from: records with a `color`, written as `value` is, and a `name` for assistive technology.",
        )
        .live(),
        PropSpec::choice(
            "update",
            &["Live", "OnCommit"],
            "Live",
            "Report each step while the user drags, or only the colour they end on.",
        )
        .live(),
        PropSpec::choice(
            "escape",
            &["Automatic", "Revert", "Keep"],
            "Automatic",
            "What Escape does in the pop-up panel: takes the change back, or keeps it. Automatic leaves it to the platform's panel; the drawn one takes it back.",
        )
        .live(),
        PropSpec::choice(
            "hexField",
            &["Automatic", "Yes", "No"],
            "Automatic",
            "Whether the panel has a field for the hex code. Automatic leaves it to the platform's panel; the drawn one has it.",
        )
        .live(),
        ENABLED.live(),
        CONTROL_SIZE.live(),
        TIER,
    ])
    .events(&["ColorChanged"])
    .record(&["value"]);
