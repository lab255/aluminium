//! Kinds for the semantic components: forms, groups, lists and feedback.

use super::{children, focus_ring_prop, length, pick, FOCUS_RING};
use crate::components::content::table::{
    factory_in, list_style_of, row_edit_fields, rows_props, single_of, ACTIVATION, AFTER_REORDER,
    INSERTION, LIST_STYLE, OVERSCAN, ROW_HEIGHT, SCROLL_TO, SEPARATORS, TYPE_SELECT,
    UNIFORM_ROW_HEIGHT,
};
use crate::components::content::{
    Banner, BuildRows, EmptyState, Field, Form, FormRow, Group, IconColumn, LabeledContent, List,
    ListItem, ListRow, ListRowProps, ListSizing, NavigableRow, ProgressView, Section, Severity,
};
use crate::protocol::ColumnId;
use crate::theme::{FormContext, FormStyle};
use crate::tree::composite::build::{CellFactory, HasViews};
use crate::tree::composite::{
    Composite, CompositeSpec, FieldSpec, PropDefault, PropSpec, PropType, Record, SlotChild,
    SlotSpec, Value,
};
use crate::tree::NodeEventKind;
use crate::view::Column;
use crate::view::ViewKey;
use std::rc::Rc;

// --- Forms ------------------------------------------------------------------

pub(crate) static FORM: CompositeSpec =
    CompositeSpec::new("Form", "components::content::Form", |c| form(c).into())
        .doc(
            "A form of sections of labelled fields, in the idiom's form style. Its \
             `sections` slot takes `Section`s; a `Field`, `LabeledContent` or \
             `NavigableRow` there joins the last section.",
        )
        .props(&[
            PropSpec::choice(
                "style",
                &["Automatic", "Grouped", "Columns", "Stacked"],
                "Automatic",
                "How labels and controls are laid out.",
            ),
            PropSpec::choice(
                "context",
                &["Page", "Dialog"],
                "Page",
                "Where the form is presented, for resolving `Automatic`.",
            ),
        ])
        .slots(&[SlotSpec::new("sections", "The form's sections, in order.")]);

fn form(c: &Composite) -> Form {
    let mut form = Form::new()
        .style(pick(
            c,
            "style",
            &[
                ("Automatic", FormStyle::Automatic),
                ("Grouped", FormStyle::Grouped),
                ("Columns", FormStyle::Columns),
                ("Stacked", FormStyle::Stacked),
            ],
        ))
        .context(pick(
            c,
            "context",
            &[("Page", FormContext::Page), ("Dialog", FormContext::Dialog)],
        ));
    for child in c.slot("sections") {
        match child.as_kind(&SECTION) {
            Some(section) => form = form.section(self::section(&section)),
            None => form = form.row(row(child, c)),
        }
    }
    form
}

pub(crate) static SECTION: CompositeSpec =
    CompositeSpec::new("Section", "components::content::Section", |c| {
        Form::new().section(section(c)).into()
    })
    .doc(
        "A form section: an optional title and footer around rows. Its `rows` slot \
         takes `Field`s, `LabeledContent`s and `NavigableRow`s (any other node is a \
         row without a label). Outside a `Form` it renders as a form of one section.",
    )
    // Read as data by its form, so it has no view of its own.
    .client_props(&[])
    .no_outer_layout()
    .props(&[
        PropSpec::opt_text("title", "The section's title."),
        PropSpec::opt_text("footer", "Text under the section."),
        PropSpec::choice(
            "iconColumn",
            &["Automatic", "PerRow"],
            "Automatic",
            "Where grouped rows' labels start when only some rows have an icon: all \
             after the icons, or each on its own.",
        ),
        PropSpec::flag(
            "enabled",
            true,
            "Whether the controls in the section's rows are enabled; while not, \
             their labels are drawn disabled too.",
        ),
    ])
    .slots(&[SlotSpec::new("rows", "The section's rows, in order.")]);

fn section(c: &Composite) -> Section {
    let section = match c.opt_text("title") {
        Some(title) => Section::new(title),
        None => Section::untitled(),
    };
    let mut section = section.key(ViewKey::client(c.id()));
    if let Some(footer) = c.opt_text("footer") {
        section = section.footer(footer);
    }
    section = section.icon_column(pick(
        c,
        "iconColumn",
        &[
            ("Automatic", IconColumn::Automatic),
            ("PerRow", IconColumn::PerRow),
        ],
    ));
    // Set only while it is off, as an app that never disables a section
    // leaves it.
    if !c.flag("enabled") {
        section = section.enabled(false);
    }
    for child in c.slot("rows") {
        section = section.row(row(child, c));
    }
    section
}

/// A form row from a slot child of `holder` (a section, or the form): a
/// `Field`, `LabeledContent` or `NavigableRow` composite as itself, anything else as
/// unlabelled content in the holder's theme.
fn row(child: SlotChild, holder: &Composite) -> FormRow {
    if let Some(field) = child.as_kind(&FIELD) {
        return self::field(&field).into();
    }
    if let Some(content) = child.as_kind(&LABELED_CONTENT) {
        return labeled_content(&content).into();
    }
    if let Some(row) = child.as_kind(&NAVIGABLE_ROW) {
        return navigable_row(&row).into();
    }
    let key = ViewKey::client(child.id());
    let (child, holder) = (Rc::new(child), holder.clone());
    LabeledContent::new("", move || {
        let child = child.clone();
        holder.in_own_theme(move || child.view())
    })
    .key(key)
    .into()
}

// What every row type shows beside its label.
const ROW_ICON: PropSpec = PropSpec::opt_text(
    "icon",
    "An icon beside the label, by its semantic name. Decoration: never read aloud.",
);
const ROW_ICON_COLOR: PropSpec = PropSpec::color(
    "iconColor",
    "The icon's colour (the secondary label's when unset).",
);
const ROW_SUBTITLE: PropSpec = PropSpec::opt_text(
    "subtitle",
    "A line under the label saying what the row is or its state (none while empty); \
     read first in the control's accessible description.",
);
const ROW_SUBTITLE_LINES: PropSpec = PropSpec::new(
    "subtitleLines",
    PropType::Int,
    PropDefault::Int(2),
    "The most lines the subtitle shows, the rest cut with an ellipsis (0 for every line).",
);

/// `row` with the shared row props of `c`.
macro_rules! row_details {
    ($row:expr, $c:expr) => {{
        let (mut row, c) = ($row, $c);
        if let Some(icon) = c.opt_text("icon") {
            row = row.icon(icon);
        }
        row = row.key(ViewKey::client(c.id()));
        if let Some(color) = c.color("iconColor") {
            row = row.icon_color(color);
        }
        // As for a field's error: one that comes and goes keeps its place.
        if c.written("subtitle") {
            row = row.subtitle(c.opt_text("subtitle").unwrap_or_default());
        }
        // Not a count: the default.
        if let Value::Int(n) = c.value("subtitleLines") {
            if let Ok(lines) = u32::try_from(n) {
                row = row.subtitle_lines(lines);
            }
        }
        row
    }};
}

pub(crate) static FIELD: CompositeSpec =
    CompositeSpec::new("Field", "components::content::Field", |c| field(c).into())
        .doc(
            "A labelled control: label, control, help, error and a required mark. The \
             first control in its `control` slot is labelled by the field for \
             assistive technology.",
        )
        // Read as data by its form, so it has no view of its own.
        .client_props(&[])
        .no_outer_layout()
        .props(&[
            PropSpec::text("label", "The label, and the control's accessible name.").required(),
            PropSpec::opt_text(
                "help",
                "Help text, and the control's accessible description.",
            ),
            PropSpec::opt_text("error", "An error, shown in the danger colour while set."),
            PropSpec::flag("required", false, "Mark the label with an asterisk."),
            ROW_ICON,
            ROW_ICON_COLOR,
            ROW_SUBTITLE,
            ROW_SUBTITLE_LINES,
        ])
        .slots(&[SlotSpec::one("control", "The field's control.")]);

fn field(c: &Composite) -> Field {
    let control = c.first("control").map(Rc::new);
    let c2 = c.clone();
    let mut field = Field::new(c.text("label"), move || match &control {
        Some(child) => {
            let child = child.clone();
            c2.in_own_theme(move || child.view())
        }
        None => Column::new().into(),
    })
    .required(c.flag("required"));
    if let Some(help) = c.opt_text("help") {
        field = field.help(help);
    }
    // An error that comes and goes keeps its place in the row, so the
    // control is not mounted again (and the focus in it lost) meanwhile.
    if c.written("error") {
        let error = c.opt_text("error");
        field = field.error_with(move || error.clone());
    }
    row_details!(field, c)
}

pub(crate) static LABELED_CONTENT: CompositeSpec = CompositeSpec::new(
    "LabeledContent",
    "components::content::LabeledContent",
    |c| labeled_content(c).into(),
)
.doc("A label beside or above read-only content: a form row that is not a field.")
// Read as data by its form, so it has no view of its own.
.client_props(&[])
.no_outer_layout()
.props(&[
    PropSpec::text("label", "The label.").required(),
    ROW_ICON,
    ROW_ICON_COLOR,
    ROW_SUBTITLE,
    ROW_SUBTITLE_LINES,
])
.slots(&[SlotSpec::one("content", "The labelled content.")]);

fn labeled_content(c: &Composite) -> LabeledContent {
    let content = c.first("content").map(Rc::new);
    let c2 = c.clone();
    let row = LabeledContent::new(c.text("label"), move || match &content {
        Some(child) => {
            let child = child.clone();
            c2.in_own_theme(move || child.view())
        }
        None => Column::new().into(),
    });
    row_details!(row, c)
}

pub(crate) static NAVIGABLE_ROW: CompositeSpec =
    CompositeSpec::new("NavigableRow", "components::content::NavigableRow", |c| {
        navigable_row(c).into()
    })
    .doc(
        "A form row that opens something: its label, an optional value and a \
         disclosure chevron. The whole row is one button; reports `Invoked` when it \
         is pressed.",
    )
    // Read as data by its form, so it has no view of its own.
    .client_props(&[])
    .no_outer_layout()
    .props(&[
        PropSpec::text("label", "The label, and the row's accessible name.").required(),
        PropSpec::opt_text("value", "A value shown before the chevron."),
        ROW_ICON,
        ROW_ICON_COLOR,
        ROW_SUBTITLE,
        ROW_SUBTITLE_LINES,
    ])
    .events(&["Invoked"]);

fn navigable_row(c: &Composite) -> NavigableRow {
    let mut row = NavigableRow::new(c.text("label"), c.emitter(NodeEventKind::Invoked));
    if let Some(value) = c.opt_text("value") {
        row = row.value(value);
    }
    row_details!(row, c)
}

// --- Group --------------------------------------------------------------------

pub(crate) static GROUP: CompositeSpec =
    CompositeSpec::new("Group", "components::content::Group", |c| {
        let mut group = match c.opt_text("title") {
            Some(title) => Group::new(title),
            None => Group::untitled(),
        };
        if let Some(padding) = length(c, "padding") {
            group = group.padding(padding);
        }
        if let Some(gap) = length(c, "gap") {
            group = group.gap(gap);
        }
        group.children(children(c, "children")).into()
    })
    .doc("A titled group box around content.")
    .props(&[
        PropSpec::opt_text("title", "The group's title."),
        PropSpec::length(
            "padding",
            "The padding inside the box (the theme's when unset).",
        ),
        PropSpec::length("gap", "The gap between children (the theme's when unset)."),
        PropSpec::length("spacing", "Another name for `gap`."),
    ])
    .slots(&[SlotSpec::new("children", "The group's content, in order.")]);

// --- List ---------------------------------------------------------------------

const ROW_FIELDS: &[FieldSpec] = &[
    FieldSpec::text("key"),
    FieldSpec::text("title").required(),
    FieldSpec::text("subtitle"),
    FieldSpec::text("icon"),
    FieldSpec::count("titleLines"),
    FieldSpec::count("subtitleLines"),
    FieldSpec::flag("disabled"),
    FieldSpec::text("testId"),
    FieldSpec::text("detail"),
    FieldSpec::count("accessory"),
];

const LIST_EDIT_FIELDS: &[FieldSpec] = &row_edit_fields(ROW_FIELDS);

/// The line count prop `name`: 1 when unset or not a count.
fn lines(c: &Composite, name: &str) -> u32 {
    match c.value(name) {
        Value::Int(n) => u32::try_from(n).unwrap_or(1),
        _ => 1,
    }
}

/// A row of a `List` composite. A line count it does not set is the
/// list's, which can change while the row stays.
#[derive(Clone)]
struct RecordItem {
    item: ListItem<String>,
    title_lines: Option<u32>,
    subtitle_lines: Option<u32>,
    accessory: Option<CellFactory>,
}

impl HasViews for RecordItem {
    fn renew(&mut self, c: &Composite) {
        self.accessory = self.accessory.as_ref().and_then(|f| f.renewed(c));
    }

    fn take_over(&mut self, old: &Self) {
        if self.item.key == old.item.key {
            let new = self.accessory.take();
            self.accessory = new.map(|f| f.or_old(old.accessory.as_ref()));
        }
    }
}

/// A list row from a record of `ROW_FIELDS`.
fn list_item(c: &Composite, i: usize, record: &Record) -> RecordItem {
    let title = record.text("title").unwrap_or_default();
    let key = record.text("key").unwrap_or_else(|| i.to_string());
    let mut row = ListRowProps::new(title).disabled(record.flag("disabled").unwrap_or(false));
    if let Some(subtitle) = record.text("subtitle") {
        row = row.subtitle(subtitle);
    }
    if let Some(icon) = record.text("icon") {
        row = row.icon(icon);
    }
    if let Some(id) = record.text("testId") {
        row = row.test_id(id);
    }
    if let Some(detail) = record.text("detail") {
        row = row.detail(detail);
    }
    RecordItem {
        item: ListItem::new(key, row),
        title_lines: record.count("titleLines"),
        subtitle_lines: record.count("subtitleLines"),
        accessory: factory_in(c, record, "accessory"),
    }
}

pub(crate) static LIST: CompositeSpec = CompositeSpec::new(
    "List",
    "components::content::List",
    |c| {
        let (title_lines, subtitle_lines) = (lines(c, "titleLines"), lines(c, "subtitleLines"));
        let store = c.row_store::<RecordItem>();
        let rows = rows_props(c);
        let unavailable = c.is_unavailable();
        // Each accessory slot child is the trailing view of the row whose
        // key is at its index in `accessoryKeys`.
        let accessories: Rc<Vec<(String, Rc<SlotChild>)>> = Rc::new(
            c.texts("accessoryKeys")
                .into_iter()
                .zip(c.slot("accessory").into_iter().map(Rc::new))
                .collect(),
        );
        let mut list = List::from_store(
            &store,
            |row: &RecordItem| row.item.key.clone(),
            move |data: &RecordItem| {
                let mut row = ListRow::new("");
                row.props = data.item.row.clone();
                row.props.disabled |= unavailable;
                row.props.title_lines = data.title_lines.unwrap_or(title_lines);
                row.props.subtitle_lines = data.subtitle_lines.unwrap_or(subtitle_lines);
                row.accessory = accessories
                    .iter()
                    .find(|(k, _)| *k == data.item.key)
                    .map(|(_, child)| child.view())
                    .or_else(|| Some(data.accessory.as_ref()?.view(ColumnId(0))));
                row
            },
        )
        .style(list_style_of(c))
        .focus_ring(pick(c, "focusRing", FOCUS_RING))
        .sizing(match (c.value("maxVisibleRows"), c.choice("sizing").as_str()) {
            (Value::Int(rows), _) if rows > 0 => {
                ListSizing::MaxVisibleRows(rows.min(u16::MAX.into()) as u16)
            }
            (_, "FitContent") => ListSizing::FitContent,
            _ => ListSizing::Fill,
        })
        .row_height(rows.row_height)
        .activation(rows.activation)
        .separators(rows.separators)
        .type_select(rows.type_select)
        .handle(&rows.handle)
        .on_activate(c.emitter_with(NodeEventKind::Activated))
        .activates_while(c.hears_activation());
        // These say something only of a list that builds the visible rows,
        // which the list tells an app that sets them on another.
        if let Some(overscan) = rows.overscan {
            list = list.overscan(overscan);
        }
        if let Some(after) = rows.after_reorder {
            list = list.after_reorder(after);
        }
        if let Some(insertion) = rows.insertion {
            list = list.insertion(insertion);
        }
        if let Some(menu) = c.row_menu() {
            list = list.context_menu(menu);
        }
        if c.choice("buildRows") == "Visible" {
            list = list.build_rows(BuildRows::Visible);
        } else if c.written("buildRows") {
            // Said, not left out: a long list has nothing to warn of.
            list = list.build_rows(BuildRows::All);
        }
        if let Some(label) = c.opt_text("label") {
            list = list.label(label);
        }
        if let Some(gap) = length(c, "gap") {
            list = list.gap(gap);
        }
        let selected = |one| {
            c.row_selection::<RecordItem>(one, |r| &r.item.key, |r| r.item.row.disabled)
        };
        match c.choice("selection").as_str() {
            "Multiple" => list = list.multi_selection(selected(false)),
            "Single" => list = list.selection(single_of(selected(true))),
            _ => {}
        }
        if let Some(empty) = c.first("empty").map(Rc::new) {
            list = list.empty(move || empty.view());
        }
        list.into()
    },
)
.doc(
    "A list of rows from data. Reports `Selected` with the selected keys when \
         the user changes the selection, and `Activated` on a double click or \
         Return. A row's `accessory` is a callback id: the core asks for its view \
         with `CellsWanted` when the row is built.",
)
.props(&[
    PropSpec::new(
        "items",
        PropType::Records(ROW_FIELDS),
        PropDefault::Null,
        "The rows: records with a `key` (its index when unset), `title`, `subtitle` and `icon`, `disabled`, a `testId` for UI tests, a `detail` at the trailing edge, an `accessory` (the callback that builds a trailing view), and `titleLines` and `subtitleLines` (numbers) where a row differs from the list's.",
    ),
    PropSpec::new(
        "rows",
        PropType::Records(LIST_EDIT_FIELDS),
        PropDefault::Null,
        "Each write edits the rows in order: `{ at, remove, insert }`, `{ from, count, to }`, `{ at, set }` or `{ order }` (old indexes in their new order). Rows keep their keys, so the selection survives. A write with an edit that names a row that is not there, or gives a number that is no index, is refused whole.",
    )
    .stream_editing("items"),
    PropSpec::choice(
        "buildRows",
        &["All", "Visible"],
        "All",
        "Which rows exist as widgets: all of them, or only those on screen (and a few beyond) for a long list.",
    ),
    PropSpec::opt_text("label", "The list's accessible name."),
    focus_ring_prop(
        "Whether the list has a focus ring while it has the keyboard focus: as the platform has it, also where the platform would have none (`Shown`: still not after a press of the pointer), or none at all (`Hidden`: then show in another way where the focus is). Nothing on iPad, nor with `buildRows: 'Visible'`, where the list is the platform's own table.",
    ),
    PropSpec::choice(
        "selection",
        &["None", "Single", "Multiple"],
        "None",
        "How many rows can be selected.",
    ),
    PropSpec::new(
        "selected",
        PropType::TextList,
        PropDefault::Null,
        "The selected rows' keys; the user's selection writes it back.",
    )
    .bound(),
    PropSpec::new(
        "accessoryKeys",
        PropType::TextList,
        PropDefault::Null,
        "The row key of each `accessory` slot child, in order.",
    ),
    PropSpec::length("gap", "The gap between rows (the theme's when unset)."),
    PropSpec::length("spacing", "Another name for `gap`."),
    PropSpec::new(
        "titleLines",
        PropType::Int,
        PropDefault::Int(1),
        "The most lines a row's title shows, the rest cut with an ellipsis (0 for every line).",
    ),
    PropSpec::new(
        "subtitleLines",
        PropType::Int,
        PropDefault::Int(1),
        "The most lines a row's subtitle shows, the rest cut with an ellipsis (0 for every line).",
    ),
    PropSpec::choice(
        "sizing",
        &["Fill", "FitContent"],
        "Fill",
        "How tall it is: as its container gives it, scrolling its rows, or as its rows are.",
    ),
    PropSpec::new(
        "maxVisibleRows",
        PropType::Int,
        PropDefault::Null,
        "As tall as this many rows at most, then it scrolls; instead of `sizing`.",
    ),
    LIST_STYLE,
    OVERSCAN,
    ROW_HEIGHT,
    UNIFORM_ROW_HEIGHT,
    ACTIVATION,
    SEPARATORS,
    AFTER_REORDER,
    INSERTION,
    TYPE_SELECT,
    SCROLL_TO,
])
.slots(&[
    SlotSpec::one("empty", "Shown instead of the rows while there are none."),
    SlotSpec::new(
        "accessory",
        "Trailing views for data rows, matched to rows by `accessoryKeys`.",
    ),
])
.events(&["Selected", "Activated"])
.rows(|c, write| c.write_rows(write, list_item))
.record(&["items", "selected", "accessoryKeys"])
.takes_context_menu();

// --- Feedback -----------------------------------------------------------------

pub(crate) static EMPTY_STATE: CompositeSpec =
    CompositeSpec::new("EmptyState", "components::content::EmptyState", |c| {
        let mut empty = EmptyState::new(c.text("title"));
        if let Some(message) = c.opt_text("message") {
            empty = empty.message(message);
        }
        if let Some(icon) = c.opt_text("icon") {
            empty = empty.icon(icon);
        }
        if let Some(action) = c.opt_text("action") {
            empty = empty.action(action, c.emitter(NodeEventKind::Invoked));
        }
        empty.into()
    })
    .doc("A placeholder for empty content. Reports `Invoked` when its action is pressed.")
    .props(&[
        PropSpec::text("title", "The headline.").required(),
        PropSpec::opt_text("message", "Explanatory text."),
        PropSpec::opt_text("icon", "A symbol name."),
        PropSpec::opt_text(
            "action",
            "The action button's title (no button when unset).",
        ),
    ])
    .events(&["Invoked"]);

pub(crate) static BANNER: CompositeSpec =
    CompositeSpec::new("Banner", "components::content::Banner", |c| {
        let severity = pick(
            c,
            "severity",
            &[
                ("Info", Severity::Info),
                ("Success", Severity::Success),
                ("Warning", Severity::Warning),
                ("Error", Severity::Error),
            ],
        );
        let mut banner = Banner::new(severity, c.text("title"));
        if let Some(message) = c.opt_text("message") {
            banner = banner.message(message);
        }
        if let Some(icon) = c.opt_text("icon") {
            banner = banner.icon(icon);
        }
        if let Some(action) = c.opt_text("action") {
            banner = banner.action(action, c.emitter(NodeEventKind::Invoked));
        }
        if c.flag("dismissible") {
            banner = banner.on_dismiss(c.emitter(NodeEventKind::Dismissed));
        }
        if let Some(title) = c.opt_text("dismissTitle") {
            banner = banner.dismiss_title(title);
        }
        banner.into()
    })
    .doc(
        "An inline message with a severity. Reports `Invoked` for its action and \
         `Dismissed` for its close button.",
    )
    .props(&[
        PropSpec::choice(
            "severity",
            &["Info", "Success", "Warning", "Error"],
            "Info",
            "How serious the message is.",
        ),
        PropSpec::text("title", "The headline.").required(),
        PropSpec::opt_text("message", "Explanatory text."),
        PropSpec::opt_text("icon", "A symbol name (the severity's when unset)."),
        PropSpec::opt_text(
            "action",
            "The action button's title (no button when unset).",
        ),
        PropSpec::flag("dismissible", false, "Show a close button."),
        PropSpec::opt_text("dismissTitle", "The close button's accessible name."),
    ])
    .events(&["Invoked", "Dismissed"]);

pub(crate) static PROGRESS_VIEW: CompositeSpec =
    CompositeSpec::new("ProgressView", "components::content::ProgressView", |c| {
        let mut view = if c.flag("indeterminate") {
            ProgressView::indeterminate()
        } else {
            ProgressView::new(c.bound::<f64>("value"))
        };
        view = view.range(c.number("min"), c.number("max"));
        if let Some(label) = c.opt_text("label") {
            view = view.label(label);
        }
        if let Some(text) = c.opt_text("valueLabel") {
            view = view.value_label(text);
        }
        view.into()
    })
    .doc("A labelled progress bar.")
    .props(&[
        PropSpec::number("value", 0.0, "The progress, between min and max.").bound(),
        PropSpec::number("min", 0.0, "The smallest value."),
        PropSpec::number("max", 1.0, "The largest value."),
        PropSpec::flag(
            "indeterminate",
            false,
            "Show activity without a known amount.",
        ),
        PropSpec::opt_text("label", "The label above the bar."),
        PropSpec::opt_text(
            "valueLabel",
            "Text describing the value (a percentage when unset).",
        ),
    ]);
