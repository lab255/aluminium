//! `Form`, `Section`, `Field` and `LabeledContent`.
//!
//! A form is presented by the idiom in scope (`DESIGN_SYSTEM.md` §5.2 and
//! §6.4), chosen from [`FormStyle`] (owner's decision D5 for
//! `Automatic`):
//!
//! | Presenter | Used for | Structure |
//! |---|---|---|
//! | Grouped rows | `Grouped`, and `Automatic` on every page | Each section's rows on one group surface, separated by inset dividers. A row has the label (and help) at the leading row inset and the control at the trailing one. |
//! | Label column | `Columns` (`Automatic` in macOS dialogs) | One label column through the whole form, as wide as its widest label up to [`LABEL_COLUMN_SHARE`] of the form (longer labels wrap; a label word wider than that stacks the form, `GridCollapse::Stack`, rather than being clipped), labels at the idiom's [`LabelAlignment`] edge; every control starts at one edge, label and control on one first baseline; help and errors under the control. |
//! | Stacked labels | `Stacked`, and `Columns` in a window too narrow for a label column beside a [`MIN_CONTROL_WIDTH`] control | Each label above its control, [`Space::Related`] apart; help and errors under the control. |
//!
//! A form is one [`Grid`]: each row is a grid row of its label cell and
//! its line, with its help and errors in a row under the line, and each
//! section's group surface lies behind its rows. It is built once: what
//! differs between the presenters is shown, hidden or restyled
//! reactively, so switching between them (an idiom change, a theme
//! switch, a window crossing the label column's width) rebuilds no
//! control. Every control keeps its native widget, its value (bound or
//! not) and its keyboard focus.

use super::list::{limit_lines, RowIcon, FALLBACK_ICON};
use super::slot::{self, label_control, tagged, tags, Bound, ControlA11y, Slot};
use super::style::{self, ContentStyles};
use crate::components::layout::{
    aligning_visible_edges, sharing_cell, ColumnWidth, Grid, GridCollapse, GridColumn, GridItem,
};
use crate::protocol::TextAlign;
use crate::reactive::{memo, signal, Memo, Signal};
use crate::style::{Align, Dim, GridCell, GridFloor, Justify};
use crate::theme::{
    use_theme, Color, ColorToken, ComponentStyle, ControlState, FormContext, FormStyle, Insets,
    LabelAlignment, Length, Space, TextRole, Theme,
};
use crate::view::{
    Column, Divider, Dyn, ElementBuilder, ElementKind, GivenWidth, Image, Place, Row,
    ScopedControl, ScopedView, Surface, Switch, Text, View, ViewKey, ViewNode,
};
use std::rc::Rc;

/// The props of a [`Form`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct FormProps {
    /// How labels and controls are laid out. `Automatic` (the default)
    /// asks the idiom in scope, for `context`.
    pub style: FormStyle,
    /// Where the form is presented, for resolving `Automatic`.
    pub context: FormContext,
}

impl Default for FormProps {
    fn default() -> Self {
        Self {
            style: FormStyle::Automatic,
            context: FormContext::Page,
        }
    }
}

/// A form: titled sections of labelled fields, presented in the idiom's
/// form style ([`FormStyle`]; `Automatic` follows
/// [`Idiom::form_style_for`](crate::theme::Idiom::form_style_for), owner's
/// decision D5):
///
/// | Presenter | Used for | Structure |
/// |---|---|---|
/// | Grouped rows | `Grouped`, and `Automatic` on every page | Each section's rows on one group surface, separated by inset dividers. A row has the label (and help) at the leading row inset and the control at the trailing one. |
/// | Label column | `Columns` (`Automatic` in macOS dialogs) | One label column through the whole form, capped at a share of its width (long labels wrap) and aligned to the idiom's label edge; every control starts at one edge, on its label's first baseline; help and errors under the control. |
/// | Stacked labels | `Stacked`, and `Columns` in a window too narrow for a label column | Each label above its control, [`Space::Related`] apart; help and errors under the control. |
///
/// Switching between them (an idiom change, a theme switch, the window
/// crossing the width a label column needs) rebuilds no control: every
/// control keeps its native widget, its value (bound to a signal or not)
/// and its keyboard focus.
///
/// Building the form again (a `Dyn` around it re-ran) keeps the controls of
/// every section and row that is still there, wherever it is now. A section
/// is known by its `key` ([`Section::key`], [`Field::key`]), a row likewise.
/// Without one it is known by its title or label, among those of its own
/// kind (sections, fields, labelled content, navigable rows). Several with
/// the same are told apart by their order, the first is the first again,
/// as long as there are as many of them as before. One whose title or label
/// changed, or whose namesakes came or went, is known by its place between
/// its neighbours, so a count in a label or another language changes
/// nothing. Where the two disagree the label wins: two rows that swap labels
/// swap their controls with them. Give rows keys if their labels are data,
/// or if rows with the same label come and go.
///
/// ```
/// use aluminium_core::prelude::*;
/// use aluminium_core::components::content::{Field, Form, Section};
/// let name = signal(String::new());
/// let launch = signal(false);
/// let form: View = Form::new()
///     .section(
///         Section::new("Library")
///             .field(Field::new("Name", move || TextInput::new().bind(name))),
///     )
///     .section(
///         Section::new("Startup")
///             .footer("Syncing keeps notes up to date on every device.")
///             .field(
///                 Field::toggle("Open at login", launch)
///                     .help("Start in the background when you sign in."),
///             ),
///     )
///     .into();
/// ```
pub struct Form {
    /// The form's props.
    pub props: FormProps,
    /// The `sections` slot, in order.
    pub sections: Vec<Section>,
}

impl Form {
    /// An empty form with the default props.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            props: FormProps::default(),
            sections: Vec::new(),
        }
    }

    /// Lay the form out in `style` instead of asking the idiom.
    pub fn style(mut self, style: FormStyle) -> Self {
        self.props.style = style;
        self
    }

    /// Where the form is presented (a page by default), for resolving
    /// [`FormStyle::Automatic`].
    pub fn context(mut self, context: FormContext) -> Self {
        self.props.context = context;
        self
    }

    /// Append a section.
    pub fn section(mut self, section: Section) -> Self {
        self.sections.push(section);
        self
    }

    /// Append a row to the last section, starting an untitled one if the
    /// form has none.
    pub fn row(mut self, row: impl Into<FormRow>) -> Self {
        if self.sections.is_empty() {
            self.sections.push(Section::untitled());
        }
        let last = self.sections.len() - 1;
        self.sections[last].rows.push(row.into());
        self
    }

    /// Append a field to the last section (see [`Form::row`]).
    pub fn field(self, field: Field) -> Self {
        self.row(field)
    }
}

/// Where a grouped section's labels start when only some of its rows have
/// an icon ([`Section::icon_column`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub enum IconColumn {
    /// While any row of the section has an icon, every row's label starts
    /// after the icons, at one edge, and so do the separators.
    #[default]
    Automatic,
    /// Only a row with an icon leaves room for one: the other rows' labels
    /// start at the row inset. The separator after a row starts at that
    /// row's label.
    PerRow,
}

/// The props of a [`Section`].
#[derive(Clone, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct SectionProps {
    /// The header above the section's rows.
    pub title: Option<String>,
    /// The footnote under them.
    pub footer: Option<String>,
    /// Whether the section's rows are enabled: while it is `false` every
    /// control in them is disabled (whatever its own `enabled`) and their
    /// text, errors apart, is drawn disabled. `None`: enabled.
    pub enabled: Option<Bound<bool>>,
    /// Where the rows' labels start in grouped rows when some have icons.
    pub icon_column: IconColumn,
    /// What tells the section from the form's others.
    pub key: Option<ViewKey>,
}

/// A titled group of rows in a [`Form`].
pub struct Section {
    /// The section's props.
    pub props: SectionProps,
    /// The `rows` slot, in order.
    pub rows: Vec<FormRow>,
}

impl Section {
    /// A section with a header.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            props: SectionProps {
                title: Some(title.into()),
                ..SectionProps::default()
            },
            rows: Vec::new(),
        }
    }

    /// A section without a header.
    pub fn untitled() -> Self {
        Self {
            props: SectionProps::default(),
            rows: Vec::new(),
        }
    }

    /// Tell the section from the form's others by `key` when the form is
    /// built again; its title does without one (see [`Form`]).
    pub fn key(mut self, key: impl Into<ViewKey>) -> Self {
        self.props.key = Some(key.into());
        self
    }

    /// A footnote under the rows.
    pub fn footer(mut self, footer: impl Into<String>) -> Self {
        self.props.footer = Some(footer.into());
        self
    }

    /// Append a row.
    pub fn row(mut self, row: impl Into<FormRow>) -> Self {
        self.rows.push(row.into());
        self
    }

    /// Append a field.
    pub fn field(self, field: Field) -> Self {
        self.row(field)
    }

    /// Append a labelled piece of content.
    pub fn content(self, content: LabeledContent) -> Self {
        self.row(content)
    }

    /// Enable or disable the section's rows together (a group of settings
    /// that depend on a switch above them): a value, or a signal. While
    /// they are disabled, every text of theirs outside a control but an
    /// error is drawn in the disabled label's colour: labels, subtitles,
    /// help and values, a [`LabeledContent`]'s own text included.
    pub fn enabled(mut self, enabled: impl Into<Bound<bool>>) -> Self {
        self.props.enabled = Some(enabled.into());
        self
    }

    /// Where the rows' labels start in grouped rows when only some rows
    /// have an icon: at one edge by default ([`IconColumn::Automatic`]).
    pub fn icon_column(mut self, icon_column: IconColumn) -> Self {
        self.props.icon_column = icon_column;
        self
    }

    /// Append one row per item of a reactive list, keyed: a row whose key
    /// is unchanged keeps its controls (their widgets, values and focus)
    /// when the list changes, as [`list_keyed`](crate::view::list_keyed)
    /// does. `row` builds an item's row (a field, labelled content or a
    /// [`NavigableRow`]).
    ///
    /// Keyed rows are grouped and separated like the section's other rows.
    /// Under a label column each keyed row aligns its own label and
    /// control; the column through the form's other rows does not run
    /// through them.
    pub fn rows_keyed<T, K>(
        mut self,
        items: impl Fn() -> Vec<T> + 'static,
        key: impl Fn(&T) -> K + 'static,
        row: impl Fn(&T) -> FormRow + 'static,
    ) -> Self
    where
        T: 'static,
        K: Eq + std::hash::Hash + Clone + 'static,
    {
        let items = Rc::new(items);
        let key = Rc::new(key);
        let row = Rc::new(row);
        let count: Rc<dyn Fn() -> usize> = {
            let items = items.clone();
            Rc::new(move || items().len())
        };
        let build: Rc<dyn Fn(KeyedEnv) -> View> = Rc::new(move |env: KeyedEnv| {
            let (items, key, row) = (items.clone(), key.clone(), row.clone());
            let source = items.clone();
            let keyer = key.clone();
            // The last item's key, read from the items once per change and
            // shared by the rows (each asking the items itself would read
            // them once per row).
            let last_key = {
                let (items, key) = (items.clone(), key.clone());
                crate::reactive::memo(move || items().last().map(|l| key(l)))
            };
            crate::view::list_keyed(
                move || source(),
                move |item| keyer(item),
                move |_, item| {
                    let own = key(item);
                    let after = env.after.clone();
                    let last: Gate =
                        Rc::new(move || !after() && last_key.with(|l| l.as_ref() == Some(&own)));
                    keyed_row(
                        &row(item),
                        env.p,
                        Last::When(last),
                        env.enabled.clone(),
                        &env.icons,
                    )
                },
            )
        });
        self.rows.push(FormRow::Keyed(KeyedRows { count, build }));
        self
    }
}

/// A reactive yes or no.
type Gate = Rc<dyn Fn() -> bool>;

/// The rows [`Section::rows_keyed`] adds: one row of the section, holding
/// one row per item.
pub struct KeyedRows {
    /// How many rows it holds now, tracked.
    count: Rc<dyn Fn() -> usize>,
    build: Rc<dyn Fn(KeyedEnv) -> View>,
}

/// What keyed rows are presented with.
#[derive(Clone)]
struct KeyedEnv {
    p: Presentation,
    enabled: Option<Gate>,
    /// Whether the section has rows after these, tracked.
    after: Gate,
    /// The section's icon column.
    icons: SectionIcons,
}

/// The most lines a form row's subtitle shows by default. Two, where a
/// list row shows one: a form row has no fixed height, and its text is read
/// once rather than scanned.
const SUBTITLE_LINES: u32 = 2; // a count of lines, not a size: no token

/// The builder methods for what a row shows beside its label, shared by the
/// three row types. `$props` is the path to the fields.
macro_rules! row_details {
    ($row:ident $(, $props:ident)?) => {
        impl $row {
            /// Tell the row from its section's others by `key` when the form
            /// is built again; its label does without one (see [`Form`]).
            pub fn key(mut self, key: impl Into<ViewKey>) -> Self {
                self$(.$props)?.key = Some(key.into());
                self
            }

            /// An icon beside the label: a semantic
            /// [`Icon`](crate::protocol::Icon), its name, or a platform
            /// symbol ([`RowIcon::Symbol`]). It is decoration (assistive
            /// technology skips it), drawn at
            /// [`LayoutMetrics::row_icon_size`](crate::theme::LayoutMetrics).
            ///
            /// Grouped rows show it at the leading edge, centred on the row;
            /// the other presenters before the label, on its first line.
            pub fn icon(mut self, icon: impl Into<RowIcon>) -> Self {
                self$(.$props)?.icon = Some(icon.into());
                self
            }

            /// The icon's colour, `SecondaryLabel` unless set. While the
            /// row's section is disabled the icon is drawn in
            /// `TertiaryLabel` whatever its colour, as the label is.
            pub fn icon_color(mut self, color: impl Into<Color>) -> Self {
                self$(.$props)?.icon_color = Some(color.into());
                self
            }

            /// What the row is, or its state now ("Connected to Home"): a
            /// string or a signal, not shown while it is empty. It is read
            /// first in the control's accessible description.
            ///
            /// Grouped rows and stacked labels show it under the label; a
            /// label column under the control.
            pub fn subtitle(mut self, subtitle: impl Into<Bound<String>>) -> Self {
                self$(.$props)?.subtitle = Some(subtitle.into());
                self
            }

            /// The most lines the subtitle shows, the rest cut with an
            /// ellipsis: 2 by default, `0` for every line.
            pub fn subtitle_lines(mut self, lines: u32) -> Self {
                self$(.$props)?.subtitle_lines = lines;
                self
            }
        }
    };
}

row_details!(NavigableRow);
row_details!(Field, props);
row_details!(LabeledContent);

/// A row that opens something (a page, a detail, a sheet): its label, an
/// optional value, and the idiom's disclosure chevron at the trailing
/// edge. The whole row is one button: clicking it, or pressing it from the
/// keyboard as the platform presses a focused button (Space; Return too
/// where Return goes to the focused control), runs `on_activate`.
pub struct NavigableRow {
    /// The label, and the row's accessible name.
    pub label: String,
    /// A value shown before the chevron (the current choice, a count).
    pub value: Option<Bound<String>>,
    /// An icon beside the label.
    pub icon: Option<RowIcon>,
    /// The icon's colour (`SecondaryLabel` when unset).
    pub icon_color: Option<Color>,
    /// A line under the label saying what the row is or its state.
    pub subtitle: Option<Bound<String>>,
    /// The most lines the subtitle shows (2 by default, 0 for every line).
    pub subtitle_lines: u32,
    /// The row's test id.
    pub test_id: Option<String>,
    /// What tells the row from its section's others.
    pub key: Option<ViewKey>,
    /// What activating the row does.
    pub on_activate: Rc<dyn Fn()>,
}

impl NavigableRow {
    pub fn new(label: impl Into<String>, on_activate: impl Fn() + 'static) -> Self {
        Self {
            label: label.into(),
            value: None,
            icon: None,
            icon_color: None,
            subtitle: None,
            subtitle_lines: SUBTITLE_LINES,
            test_id: None,
            key: None,
            on_activate: Rc::new(on_activate),
        }
    }

    /// A value shown before the chevron: a string or a signal.
    pub fn value(mut self, value: impl Into<Bound<String>>) -> Self {
        self.value = Some(value.into());
        self
    }

    pub fn test_id(mut self, id: impl Into<String>) -> Self {
        self.test_id = Some(id.into());
        self
    }
}

impl From<NavigableRow> for FormRow {
    fn from(row: NavigableRow) -> Self {
        FormRow::Navigable(row)
    }
}

/// One row of a [`Section`].
#[non_exhaustive]
pub enum FormRow {
    Field(Field),
    Content(LabeledContent),
    /// A row that opens something.
    Navigable(NavigableRow),
    /// One row per item of a list ([`Section::rows_keyed`]).
    Keyed(KeyedRows),
}

impl From<Field> for FormRow {
    fn from(field: Field) -> Self {
        FormRow::Field(field)
    }
}

impl From<LabeledContent> for FormRow {
    fn from(content: LabeledContent) -> Self {
        FormRow::Content(content)
    }
}

/// The props of a [`Field`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct FieldProps {
    /// The label: shown beside or above the control, and the control's
    /// accessible name.
    pub label: String,
    /// Help text: shown under the label (grouped) or the control
    /// (stacked), and the control's accessible description.
    pub help: Option<String>,
    /// An error, shown in the danger colour while it is `Some` and not
    /// empty, and read before the help text: a value, or a signal the app's
    /// validation writes. ([`Field::error_with`] derives it from a closure
    /// instead.)
    pub error: Bound<Option<String>>,
    /// Marks the label with an asterisk.
    pub required: bool,
    /// The control shows the label itself (a checkbox's title): the label
    /// is its accessible name but is not drawn beside or above it, and the
    /// control sits in the control column.
    pub labels_itself: bool,
    /// An icon beside the label.
    pub icon: Option<RowIcon>,
    /// The icon's colour (`SecondaryLabel` when unset).
    pub icon_color: Option<Color>,
    /// A line under the label saying what the row is or its state.
    pub subtitle: Option<Bound<String>>,
    /// The most lines the subtitle shows (2 by default, 0 for every line).
    pub subtitle_lines: u32,
    /// What tells the field from its section's other rows.
    pub key: Option<ViewKey>,
}

impl Default for FieldProps {
    fn default() -> Self {
        Self {
            label: String::new(),
            help: None,
            error: Bound::default(),
            required: false,
            labels_itself: false,
            icon: None,
            icon_color: None,
            subtitle: None,
            subtitle_lines: SUBTITLE_LINES,
            key: None,
        }
    }
}

/// A labelled control: label, control, help, error and a required mark.
///
/// The control is labelled by the field for assistive technology: the
/// first control in the slot gets the label as its accessible name and
/// the error and help as its description, unless the app set its own
/// `a11y_label` or `a11y_help`.
pub struct Field {
    /// The field's props.
    pub props: FieldProps,
    /// The `control` slot.
    pub control: Slot,
    /// A Rust adapter for the error (see [`Field::error_with`]). When set
    /// it replaces `props.error`.
    pub error_with: Option<Rc<dyn Fn() -> Option<String>>>,
}

impl Field {
    /// A field labelled `label` around the control `control` builds.
    pub fn new<V: Into<View>>(label: impl Into<String>, control: impl Fn() -> V + 'static) -> Self {
        Self {
            props: FieldProps {
                label: label.into(),
                ..FieldProps::default()
            },
            control: slot::slot(control),
            error_with: None,
        }
    }

    /// A field whose control is a switch bound to `on`.
    pub fn toggle(label: impl Into<String>, on: Signal<bool>) -> Self {
        Self::new(label, move || Switch::new().bind(on))
    }

    /// A checkbox titled `title`, bound to `on`, in the control column
    /// under the controls above it (`DESIGN_SYSTEM.md` §6.4): the title is
    /// the checkbox's own, with no label beside it.
    pub fn checkbox(title: impl Into<String>, on: Signal<bool>) -> Self {
        let title = title.into();
        let shown = title.clone();
        let mut field = Self::new(title, move || {
            crate::view::Checkbox::new(shown.clone()).bind(on)
        });
        field.props.labels_itself = true;
        field
    }

    /// Help text under the label or control, and the control's accessible
    /// description.
    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.props.help = Some(help.into());
        self
    }

    /// An error message: a string, an `Option<String>`, or a
    /// `Signal<Option<String>>` the app's validation writes (`None` or
    /// empty for none).
    pub fn error(mut self, error: impl Into<Bound<Option<String>>>) -> Self {
        self.props.error = error.into();
        self.error_with = None;
        self
    }

    /// The error as a closure of app state, re-run when what it reads
    /// changes: a Rust adapter over [`FieldProps::error`] (`None` or empty
    /// for none).
    pub fn error_with(mut self, error: impl Fn() -> Option<String> + 'static) -> Self {
        self.error_with = Some(Rc::new(error));
        self
    }

    /// The current error, tracked: the adapter if there is one, else the
    /// prop. Empty for none.
    fn error_reader(&self) -> Rc<dyn Fn() -> String> {
        let read: Rc<dyn Fn() -> Option<String>> = match &self.error_with {
            Some(f) => f.clone(),
            None => self.props.error.reader(),
        };
        Rc::new(move || read().unwrap_or_default())
    }

    /// Whether the field can show an error at all.
    fn may_err(&self) -> bool {
        self.error_with.is_some() || !matches!(self.props.error, Bound::Value(None))
    }

    /// Mark the field as required.
    pub fn required(mut self, required: bool) -> Self {
        self.props.required = required;
        self
    }
}

/// A label beside or above read-only content (a value, a status, a
/// button): a form row that is not a field, so its content is not
/// labelled for assistive technology.
pub struct LabeledContent {
    /// The label.
    pub label: String,
    /// An icon beside the label.
    pub icon: Option<RowIcon>,
    /// The icon's colour (`SecondaryLabel` when unset).
    pub icon_color: Option<Color>,
    /// A line under the label saying what the row is or its state.
    pub subtitle: Option<Bound<String>>,
    /// The most lines the subtitle shows (2 by default, 0 for every line).
    pub subtitle_lines: u32,
    /// What tells the row from its section's others.
    pub key: Option<ViewKey>,
    /// The `content` slot.
    pub content: Slot,
}

impl LabeledContent {
    pub fn new<V: Into<View>>(label: impl Into<String>, content: impl Fn() -> V + 'static) -> Self {
        Self {
            label: label.into(),
            icon: None,
            icon_color: None,
            subtitle: None,
            subtitle_lines: SUBTITLE_LINES,
            key: None,
            content: slot::slot(content),
        }
    }
}

// ---------------------------------------------------------------------------
// Presentation

/// How a form is presented in practice.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Presenter {
    Grouped,
    Stacked,
    /// A label column: labels at the trailing edge of a column as wide as
    /// the widest, controls beside them.
    Columns,
}

impl Presenter {
    /// The presenter for a form with `props` under `theme`.
    pub(crate) fn resolve(props: FormProps, theme: &Theme) -> Self {
        let style = match props.style {
            FormStyle::Automatic => theme.idiom.form_style_for(props.context),
            style => style,
        };
        match style {
            FormStyle::Grouped => Presenter::Grouped,
            FormStyle::Columns => Presenter::Columns,
            _ => Presenter::Stacked,
        }
    }
}

/// What a form's presentation follows, beyond tokens (which follow the
/// theme by themselves): read reactively by the nodes that differ between
/// presenters, so nothing is rebuilt.
#[derive(Clone, Copy)]
struct Presentation {
    /// Grouped rows.
    grouped: Memo<bool>,
    /// A label column (neither grouped nor stacked).
    columns: Memo<bool>,
    /// A grouped row's minimum height.
    row_height: Memo<f32>,
    /// Grouped rows apart, each its own card (a non-zero
    /// [`row_gap`]), rather than joined in one group with separators.
    cards: Memo<bool>,
    /// The gap between cards.
    row_gap: Memo<f32>,
    /// The gap after the label column, in points. The control column
    /// beside the label column is at least what the form's own width
    /// leaves after the label column at its widest
    /// ([`LABEL_COLUMN_SHARE`]) and this gap (see [`control_floor_strut`]):
    /// labels wrap rather than take the controls' width, and a form whose
    /// grid cannot give the widest word of a label beside it stacks.
    label_gap: Memo<f32>,
    /// Labels in the label column sit against its trailing edge (the
    /// idiom's [`LabelAlignment`]).
    trailing: Memo<bool>,
    /// The side of a row's icon
    /// ([`LayoutMetrics::row_icon_size`](crate::theme::LayoutMetrics)).
    icon_size: Memo<f32>,
    /// The height of a label's line, which an icon beside it centres on.
    label_line: Memo<f32>,
    /// The narrowest a grouped row's text entry gets beside its label
    /// ([`ENTRY_FLOOR_LINES`]).
    entry_floor: Memo<f32>,
}

impl Presentation {
    /// The room an icon takes before a grouped row's label: its side and
    /// the gap after it. Tracked.
    fn icon_room(&self) -> f32 {
        self.icon_size.get() + self.label_gap.get()
    }
}

/// The share of the form's width the label column may take at most.
pub(crate) const LABEL_COLUMN_SHARE: f32 = 0.4;

/// The narrowest a control beside the label column may be, in points:
/// about 25 characters of a text field at body size. A form whose window
/// cannot give its controls this beside the label column (at most
/// [`LABEL_COLUMN_SHARE`]) stacks its labels instead (`DESIGN_SYSTEM.md`
/// §6.6).
pub(crate) const MIN_CONTROL_WIDTH: f32 = 200.0;

/// The narrowest text entry beside a grouped row's label, in body line
/// heights: room for about eight characters, growing with the text.
const ENTRY_FLOOR_LINES: f32 = 4.0; // a ratio to the theme's metric, not a size

/// The width a form in a window `width` wide lays out in: the window less
/// its margins.
fn form_width(width: f32, theme: &Theme) -> f32 {
    let margin = theme.layout.window_margin;
    width - (margin + margin)
}

/// Whether a label column fits a form `width` wide: the column at its
/// widest, the gap after it, and the narrowest control.
fn label_column_fits(width: f32, theme: &Theme) -> bool {
    width * (1.0 - LABEL_COLUMN_SHARE) - theme.space(Space::Control) >= MIN_CONTROL_WIDTH
}

/// A view built at mount inside a reactive scope of its own, where the
/// theme in scope can be looked up and kept.
pub(crate) fn scoped(build: impl FnOnce() -> View + 'static) -> View {
    scoped_for(None, build)
}

/// [`scoped`], where `told` hears the key the app gives the view.
pub(crate) fn scoped_for(
    told: Option<crate::view::presentation::Collection>,
    build: impl FnOnce() -> View + 'static,
) -> View {
    View {
        place: None,
        node: ViewNode::Scoped(ScopedView {
            shape: crate::view::ViewShape::Unknown,
            build: Box::new(build),
            scope: None,
            control: None,
            inline: None,
            told,
        }),
    }
}

impl From<Form> for View {
    fn from(form: Form) -> View {
        scoped(move || {
            slot::enter_form();
            let theme = use_theme();
            let props = form.props;
            // The form's width, from its window's (a form built outside a
            // window has room for anything).
            let window = crate::runtime::current_window_size();
            let width = {
                let theme = theme.clone();
                memo(move || {
                    window.map_or(f32::INFINITY, |w| {
                        theme.with(|t| form_width(w.get().width, t))
                    })
                })
            };
            let presenter = {
                let theme = theme.clone();
                memo(move || {
                    theme.with(|t| match Presenter::resolve(props, t) {
                        // Too narrow for a label column: labels stack.
                        Presenter::Columns if !label_column_fits(width.get(), t) => {
                            Presenter::Stacked
                        }
                        presenter => presenter,
                    })
                })
            };
            let trailing = {
                let theme = theme.clone();
                memo(move || theme.with(|t| t.idiom.label_alignment == LabelAlignment::Trailing))
            };
            let grouped = memo(move || presenter.get() == Presenter::Grouped);
            let row_gap = {
                let theme = theme.clone();
                memo(move || theme.with(row_gap))
            };
            let label_gap = {
                let theme = theme.clone();
                memo(move || theme.with(|t| t.space(Space::Control)))
            };
            let icon_size = {
                let theme = theme.clone();
                memo(move || theme.with(|t| t.layout.row_icon_size))
            };
            let label_line = {
                let theme = theme.clone();
                memo(move || theme.type_style(TextRole::Body).line_height)
            };
            let p = Presentation {
                grouped,
                columns: memo(move || presenter.get() == Presenter::Columns),
                row_height: memo(move || theme.with(form_row_min_height)),
                cards: memo(move || grouped.get() && row_gap.get() > 0.0),
                row_gap,
                label_gap,
                trailing,
                icon_size,
                label_line,
                entry_floor: memo(move || label_line.get() * ENTRY_FLOOR_LINES),
            };
            present_form(&form, p)
        })
    }
}

/// A field on its own presents as a one-field form.
impl From<Field> for View {
    fn from(field: Field) -> View {
        Form::new().field(field).into()
    }
}

/// A navigable row on its own presents as a one-row form.
impl From<NavigableRow> for View {
    fn from(row: NavigableRow) -> View {
        Form::new().row(row).into()
    }
}

/// Labelled content on its own presents as a one-row form.
impl From<LabeledContent> for View {
    fn from(content: LabeledContent) -> View {
        Form::new().row(content).into()
    }
}

/// The whole form is one grid, so its label column is as wide as the
/// widest label in the form and every control starts at one edge
/// (`DESIGN_SYSTEM.md` §6.4). Each form row is a grid row of its label
/// cell and its line, with its help and error in a row of their own under
/// the line; a section's group surface lies behind its rows. Nothing
/// changes parent between presenters, so switching rebuilds nothing.
fn present_form(form: &Form, p: Presentation) -> View {
    let mut grid = Grid::new()
        .columns([GridColumn::new(ColumnWidth::Fit), GridColumn::fill()])
        .spacing(Length::Points(0.0))
        .collapse(GridCollapse::Stack)
        .placed();
    for (i, section) in form.sections.iter().enumerate() {
        grid = present_section(grid, section, p, i == 0);
    }
    grid.into()
}

/// The form grid's columns: the label column, then the lines.
const FORM_COLUMNS: u16 = 2;

/// A cell across both columns, at its own width at the leading edge.
fn across(view: impl Into<View>) -> GridItem {
    GridItem::new(view).span(FORM_COLUMNS).justify(Align::Start)
}

fn present_section(mut grid: Grid, section: &Section, p: Presentation, first: bool) -> Grid {
    let zero = Length::Points(0.0);
    let title = section.props.title.as_deref();
    let name = ("section", title.unwrap_or_default());
    let place = Place::new(None, section.props.key.clone(), Some(name));
    let part = |name| Place::part(&place, name);
    if !first {
        let gap = Column::new().padding(edge(zero, Space::Group.into(), zero, zero));
        grid = grid.row([across(gap).at(part("gap"))]);
    }
    if let Some(title) = &section.props.title {
        grid = grid.row([across(
            Column::new()
                .margin(edge(zero, zero, zero, Space::SectionHeader.into()))
                .child(tagged(
                    Text::new(title.clone()).text_style(TextRole::Headline),
                    tags::FORM_SECTION_HEADER,
                )),
        )
        .at(part("title"))]);
    }
    let enabled: Option<Gate> = section.props.enabled.as_ref().map(|e| e.reader());
    let rows = &section.rows;
    let icons = SectionIcons::of(section);
    let cells: Vec<Presented> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let after = rows_after(&rows[i + 1..]);
            match row {
                FormRow::Keyed(keyed) => Presented::Keyed(Box::new((keyed.build)(KeyedEnv {
                    p,
                    enabled: enabled.clone(),
                    after: match after {
                        Last::Yes => Rc::new(|| false),
                        Last::No => Rc::new(|| true),
                        Last::When(last) => Rc::new(move || !last()),
                    },
                    icons: icons.clone(),
                }))),
                row => Presented::Row(Box::new(present_row(
                    row,
                    p,
                    after,
                    enabled.clone(),
                    &icons,
                ))),
            }
        })
        .collect();
    let spanned: usize = cells
        .iter()
        .map(|c| match c {
            Presented::Row(row) => row.grid_rows(),
            Presented::Keyed(_) => 1,
        })
        .sum();
    // A section of keyed rows only, all empty, draws no group.
    let empty: Option<Gate> = rows
        .iter()
        .all(|r| matches!(r, FormRow::Keyed(_)))
        .then(|| {
            let counts: Vec<_> = rows
                .iter()
                .filter_map(|r| match r {
                    FormRow::Keyed(k) => Some(k.count.clone()),
                    _ => None,
                })
                .collect();
            Rc::new(move || counts.iter().all(|c| c() == 0)) as Gate
        });
    // The group surface's chrome while grouped in one group, none
    // otherwise: behind the section's rows, not their parent, so the label
    // column runs through every section.
    let (grouped, cards) = (p.grouped, p.cards);
    let surface = group_surface(memo(move || grouped.get() && !cards.get()))
        .hidden(move || cards.get() || empty.as_ref().is_some_and(|e| e()));
    let mut background = Some(
        GridItem::new(tagged(surface, tags::FORM_GROUP))
            .span(FORM_COLUMNS)
            .row_span(u16::try_from(spanned.max(1)).unwrap_or(u16::MAX))
            .behind()
            .justify(Align::Stretch)
            .align(Align::Stretch)
            .at(part("group")),
    );
    for (cell, row) in cells.into_iter().zip(rows) {
        let place = row.place(&place);
        let mut line: Vec<GridItem> = background.take().into_iter().collect();
        let row = match cell {
            Presented::Row(row) => *row,
            Presented::Keyed(view) => {
                line.push(
                    GridItem::new(*view)
                        .span(FORM_COLUMNS)
                        .justify(Align::Stretch)
                        .at(place),
                );
                grid = grid.row(line);
                continue;
            }
        };
        grid = add_row(grid, line, row, cards, &place);
    }
    if let Some(background) = background {
        // A section without rows: its surface alone.
        grid = grid.row([background]);
    }
    if let Some(footer) = &section.props.footer {
        // Under grouped rows the footer starts where their text does, at
        // the row inset, as the platforms' grouped lists draw it; it
        // stretches across the form so it wraps inside the trailing inset.
        let grouped = p.grouped;
        // The label at its own width (it wraps at the column's).
        let text = from_zero(Column::new())
            .grow()
            .align(Align::Start)
            .child(tagged(
                Text::new(footer.clone())
                    .text_style(TextRole::Footnote)
                    .color(ColorToken::SecondaryLabel)
                    .wrap(),
                tags::FORM_SECTION_FOOTER,
            ));
        // A row by visible edges: the footer's text, not its frame, meets
        // the row inset.
        grid = grid.row([GridItem::new(aligning_visible_edges(
            Row::new()
                .margin(edge(zero, Space::SectionHeader.into(), zero, zero))
                .child(inset_spacer(
                    edge(Space::RowInsetHorizontal.into(), zero, zero, zero),
                    grouped,
                ))
                .child(text)
                .child(inset_spacer(
                    edge(zero, zero, Space::RowInsetHorizontal.into(), zero),
                    grouped,
                ))
                .into(),
        ))
        .span(FORM_COLUMNS)
        .justify(Align::Stretch)
        .at(part("footer"))]);
    }
    grid
}

/// Add the cells of `row` to a form's grid, after `line` in the row's first
/// grid row. Each has its place in the row, so what the row has besides its
/// control can come and go.
fn add_row(
    grid: Grid,
    mut line: Vec<GridItem>,
    row: RowCells,
    cards: Memo<bool>,
    place: &Rc<Place>,
) -> Grid {
    let part = |name| Place::part(place, name);
    // The row's own card, shown while grouped rows are cards.
    let card_rows = 1 + usize::from(row.below.is_some());
    line.push(
        GridItem::new(tagged(
            group_surface(cards).hidden(move || !cards.get()),
            tags::FORM_CARD,
        ))
        .span(FORM_COLUMNS)
        .row_span(u16::try_from(card_rows).unwrap_or(u16::MAX))
        .behind()
        .justify(Align::Stretch)
        .align(Align::Stretch)
        .at(part("card")),
    );
    line.push(GridItem::new(row.label).at(part("label")));
    line.push(row.label_gap.at(part("label gap")));
    line.push(GridItem::new(row.line).at(part("line")));
    let mut grid = grid.row(line);
    if let Some(below) = row.below {
        grid = grid.row([
            GridItem::new(Column::new()).at(part("beside below")),
            GridItem::new(below).at(part("below")),
        ]);
    }
    if let Some(separator) = row.separator {
        let separator = GridItem::new(separator).span(FORM_COLUMNS);
        grid = grid.row([separator.at(part("separator"))]);
    }
    grid
}

impl FormRow {
    /// The row's place in the section at `section`: by its key, else by its
    /// label.
    fn place(&self, section: &Rc<Place>) -> Rc<Place> {
        let (key, name) = match self {
            FormRow::Field(field) => (&field.props.key, ("field", field.props.label.as_str())),
            FormRow::Content(content) => (&content.key, ("content", content.label.as_str())),
            FormRow::Navigable(row) => (&row.key, ("navigable", row.label.as_str())),
            FormRow::Keyed(_) => (&None, ("rows", "")),
        };
        Place::new(Some(section), key.clone(), Some(name))
    }

    /// Whether the row itself has an icon (keyed rows have their own).
    fn has_icon(&self) -> bool {
        match self {
            FormRow::Field(field) => field.props.icon.is_some(),
            FormRow::Content(content) => content.icon.is_some(),
            FormRow::Navigable(row) => row.icon.is_some(),
            FormRow::Keyed(_) => false,
        }
    }
}

/// Which rows of a section leave room for an icon before their label in
/// grouped rows ([`IconColumn`]).
#[derive(Clone)]
enum SectionIcons {
    /// A row with an icon only.
    PerRow,
    /// Every row, or none: rows known when the section is built decide.
    Fixed(bool),
    /// Every row while the count, of the mounted keyed rows with an icon,
    /// is not zero.
    Keyed(Signal<usize>),
}

impl SectionIcons {
    fn of(section: &Section) -> Self {
        let rows = &section.rows;
        if section.props.icon_column == IconColumn::PerRow {
            SectionIcons::PerRow
        } else if rows.iter().any(FormRow::has_icon) {
            SectionIcons::Fixed(true)
        } else if rows.iter().any(|r| matches!(r, FormRow::Keyed(_))) {
            SectionIcons::Keyed(signal(0))
        } else {
            SectionIcons::Fixed(false)
        }
    }

    /// Count a keyed row with an icon while the scope being built lives.
    fn hold(&self) {
        if let SectionIcons::Keyed(count) = *self {
            count.update(|n| *n += 1);
            crate::reactive::on_cleanup(move || count.update(|n| *n -= 1));
        }
    }

    /// Whether a row leaves room for an icon now (tracked), or `None` for
    /// one that never does. `own`: the row has an icon.
    fn room(&self, own: bool) -> Option<Gate> {
        match *self {
            SectionIcons::PerRow | SectionIcons::Fixed(false) => {
                own.then(|| Rc::new(|| true) as Gate)
            }
            SectionIcons::Fixed(true) => Some(Rc::new(|| true)),
            SectionIcons::Keyed(count) => Some(Rc::new(move || own || count.get() > 0)),
        }
    }
}

/// A section's row, presented.
enum Presented {
    Row(Box<RowCells>),
    /// Keyed rows: one view across the form, holding them.
    Keyed(Box<View>),
}

/// Whether a row before `after` is the section's last: never with a row
/// that always shows after it, and only while keyed rows after it are all
/// empty.
fn rows_after(after: &[FormRow]) -> Last {
    if after.iter().any(|r| !matches!(r, FormRow::Keyed(_))) {
        return Last::No;
    }
    let counts: Vec<_> = after
        .iter()
        .filter_map(|r| match r {
            FormRow::Keyed(k) => Some(k.count.clone()),
            _ => None,
        })
        .collect();
    if counts.is_empty() {
        Last::Yes
    } else {
        Last::When(Rc::new(move || counts.iter().all(|c| c() == 0)))
    }
}

/// Whether a row is its section's last, so draws no separator after it.
#[derive(Clone)]
enum Last {
    Yes,
    No,
    /// While this holds (rows after it can come and go).
    When(Gate),
}

/// A keyed row: its own form grid of the label column and the line, with
/// its card behind it while grouped rows are cards.
fn keyed_row(
    row: &FormRow,
    p: Presentation,
    last: Last,
    enabled: Option<Gate>,
    icons: &SectionIcons,
) -> View {
    if row.has_icon() {
        icons.hold();
    }
    let row = present_row(row, p, last, enabled, icons);
    let grid = Grid::new()
        .columns([GridColumn::new(ColumnWidth::Fit), GridColumn::fill()])
        .spacing(Length::Points(0.0))
        .collapse(GridCollapse::Stack)
        .placed();
    add_row(
        grid,
        Vec::new(),
        row,
        p.cards,
        &Place::new(None, None, None),
    )
    .into()
}

/// A group surface for a section or a card, painted while `shown` (and
/// bare otherwise). Decoration only, behind the rows: a backdrop, which
/// assistive technology skips (the section's header names the section).
fn group_surface(shown: Memo<bool>) -> Surface {
    let surface = Surface::new().backdrop();
    if native_group_surface() {
        // The platform's own group box (a System Settings group, a boxed
        // list, a settings card) while shown, none otherwise.
        let mut surface = surface;
        surface.el_mut().push_dyn_prop(
            crate::protocol::Prop::SurfaceRole(None),
            Rc::new(move || {
                crate::protocol::Prop::SurfaceRole(
                    shown.get().then_some(crate::protocol::SurfaceRole::Group),
                )
            }),
        );
        surface
    } else {
        style::paint(
            surface,
            move |c: &ContentStyles| {
                if shown.get() {
                    c.group
                } else {
                    ComponentStyle::default()
                }
            },
            || ControlState::Rest,
        )
    }
}

/// The minimum height of a grouped form's row
/// ([`LayoutMetrics::form_row_min_height`](crate::theme::LayoutMetrics):
/// a System Settings row, a WinUI `SettingsCard`, an `AdwActionRow`).
fn form_row_min_height(theme: &crate::theme::Theme) -> f32 {
    theme.layout.form_row_min_height
}

/// The gap between a grouped form's rows
/// ([`LayoutMetrics::row_gap`](crate::theme::LayoutMetrics)): zero joins
/// them in one group with separators (macOS, GNOME); WinUI settings cards
/// stand apart.
fn row_gap(theme: &crate::theme::Theme) -> f32 {
    theme.layout.row_gap
}

/// Whether a grouped section shows the platform's group surface
/// ([`SurfaceRole::Group`](crate::protocol::SurfaceRole::Group)) rather
/// than the theme's `group` style: when the backend paints surface roles
/// and the theme does not ask for themed controls everywhere.
///
/// Read while building: a view built in a `Dyn` is built again when this
/// changes, and only then. The theme is read through a memo, so the `Dyn`
/// does not also rebuild (and restart its controls' timers) on every
/// other theme change.
pub(super) fn native_group_surface() -> bool {
    let roles = crate::runtime::with_current_host(|host, _, _| host.capabilities().surface_roles)
        .unwrap_or(false);
    if !roles {
        return false;
    }
    let theme = crate::theme::use_theme();
    crate::reactive::memo(move || {
        theme.with(|t| t.control_style) != crate::theme::ControlStyle::Themed
    })
    .get()
}

/// A form row's grid cells.
struct RowCells {
    /// The label column's cell.
    label: View,
    /// The gap under it while the grid is stacked.
    label_gap: GridItem,
    /// The line: the control, and the label and help where the presenter
    /// puts them beside or above it.
    line: View,
    /// Help and error under the control, in a row of their own (so the
    /// label aligns with the control, not with them), if the row has any.
    below: Option<View>,
    /// What separates the row from the next, if there is a next.
    separator: Option<View>,
}

impl RowCells {
    fn grid_rows(&self) -> usize {
        1 + usize::from(self.below.is_some()) + usize::from(self.separator.is_some())
    }
}

/// What a row shows besides its control.
struct Line<'a> {
    label: String,
    help: Option<&'a str>,
    /// The error, tracked (empty for none), if the row can have one.
    error: Option<Rc<dyn Fn() -> String>>,
    /// The section's enabled state, if it has one.
    enabled: Option<Gate>,
    /// The row's icon.
    icon: Option<IconLook>,
    /// The row's subtitle.
    subtitle: Option<Subtitle>,
    /// Whether the row leaves room for an icon before its label in grouped
    /// rows, tracked (`None`: never).
    icon_room: Option<Gate>,
    /// A navigable row: the whole row is a button.
    activate: Option<Activate>,
}

/// A row's icon and its colour.
#[derive(Clone)]
struct IconLook {
    icon: RowIcon,
    color: Option<Color>,
    /// The section's enabled state, if it has one.
    enabled: Option<Gate>,
}

impl IconLook {
    fn of(icon: Option<&RowIcon>, color: Option<Color>, enabled: Option<&Gate>) -> Option<Self> {
        Some(Self {
            icon: icon?.clone(),
            color,
            enabled: enabled.cloned(),
        })
    }

    /// The icon, `size` points a side: the platform's where the backend has
    /// it, the bundled drawing otherwise. Without an accessible name, so
    /// decoration. Tracks the section's enabled state.
    fn view(&self, size: f32) -> View {
        let color = if self.enabled.as_ref().is_none_or(|e| e()) {
            self.color.unwrap_or(ColorToken::SecondaryLabel.into())
        } else {
            slot::DISABLED_TEXT.into()
        };
        let semantic = |icon| crate::view::icon(icon).size(size).color(color).into();
        let view = match &self.icon {
            RowIcon::Icon(icon) => semantic(*icon),
            RowIcon::Symbol(name)
                if crate::view::chrome::supports(
                    |c| c.symbol_images,
                    "symbol_images",
                    "a form row's symbol",
                ) =>
            {
                Image::symbol(name.clone())
                    .tint(color)
                    .width(size)
                    .height(size)
                    .into()
            }
            RowIcon::Symbol(_) => semantic(FALLBACK_ICON),
        };
        tagged_view(decoration(view), tags::FORM_ICON)
    }
}

/// A row's subtitle: its text, tracked, and the most lines it shows.
#[derive(Clone)]
struct Subtitle {
    read: Rc<dyn Fn() -> String>,
    text: Bound<String>,
    lines: u32,
    /// The section's enabled state, if it has one.
    enabled: Option<Gate>,
}

impl Subtitle {
    fn of(text: Option<&Bound<String>>, lines: u32, enabled: Option<&Gate>) -> Option<Self> {
        let text = text?.clone();
        Some(Self {
            read: text.reader(),
            text,
            lines,
            enabled: enabled.cloned(),
        })
    }

    fn view(&self) -> View {
        tagged(
            in_section(
                limit_lines(slot::bound_text(Some(&self.text), None), self.lines)
                    .text_style(TextRole::Footnote),
                ColorToken::SecondaryLabel,
                self.enabled.as_ref(),
            ),
            tags::FORM_SUBTITLE,
        )
        .into()
    }

    /// The subtitle where `here` holds, tracked. A row has a place for it in
    /// each presenter and one widget, which is built where it shows; it is
    /// hidden while empty, so it leaves no gap and a change of its text
    /// builds nothing.
    fn place(&self, here: Gate) -> Column {
        let (shown, subtitle) = (self.shown(here.clone()), self.clone());
        Column::new()
            .hidden(move || !shown())
            .child(Dyn::new(move || {
                if here() {
                    subtitle.view()
                } else {
                    Column::new().into()
                }
            }))
    }

    /// Whether the subtitle shows at `here`: it is not empty.
    fn shown(&self, here: Gate) -> Gate {
        let read = self.read.clone();
        Rc::new(move || here() && !read().is_empty())
    }
}

/// What makes a row one button.
struct Activate {
    name: String,
    /// The accessible description, if the row has one.
    description: Option<Rc<dyn Fn() -> String>>,
    test_id: Option<String>,
    on_activate: Rc<dyn Fn()>,
}

/// A form row's grid cells.
fn present_row(
    row: &FormRow,
    p: Presentation,
    last: Last,
    enabled: Option<Gate>,
    icons: &SectionIcons,
) -> RowCells {
    let icon_room = icons.room(row.has_icon());
    match row {
        FormRow::Field(field) => {
            let FieldProps {
                label,
                help,
                required,
                icon,
                icon_color,
                subtitle,
                subtitle_lines,
                ..
            } = &field.props;
            let subtitle = Subtitle::of(subtitle.as_ref(), *subtitle_lines, enabled.as_ref());
            let error = field.may_err().then(|| field.error_reader());
            let mut control = slot::build(&field.control);
            if let Some(gate) = &enabled {
                slot::gate_enabled(&mut control, gate, false);
            }
            if let Some(error) = &error {
                let error = error.clone();
                slot::mark_invalid(&mut control, &(Rc::new(move || !error().is_empty()) as _));
            }
            label_control(
                &mut control,
                &Rc::new(ControlA11y {
                    label: label.clone(),
                    description: describe(subtitle.as_ref(), help.clone(), error.clone()),
                    required: *required,
                }),
            );
            let shown = if field.props.labels_itself {
                String::new()
            } else if *required {
                // The asterisk is a visual mark only: the accessible name
                // stays the label, and the control is marked required for
                // assistive technology instead.
                format!("{label} *")
            } else {
                label.clone()
            };
            let line = Line {
                label: shown,
                help: help.as_deref(),
                error,
                icon: IconLook::of(icon.as_ref(), *icon_color, enabled.as_ref()),
                subtitle,
                icon_room,
                enabled,
                activate: None,
            };
            present_line(line, control, p, last)
        }
        FormRow::Content(content) => {
            let mut view = slot::build(&content.content);
            if let Some(gate) = &enabled {
                // Its text is the row's value.
                slot::gate_enabled(&mut view, gate, true);
            }
            let line = Line {
                label: content.label.clone(),
                help: None,
                error: None,
                icon: IconLook::of(content.icon.as_ref(), content.icon_color, enabled.as_ref()),
                subtitle: Subtitle::of(
                    content.subtitle.as_ref(),
                    content.subtitle_lines,
                    enabled.as_ref(),
                ),
                icon_room,
                enabled,
                activate: None,
            };
            present_line(line, view, p, last)
        }
        FormRow::Navigable(row) => {
            let subtitle =
                Subtitle::of(row.subtitle.as_ref(), row.subtitle_lines, enabled.as_ref());
            let chevron = disclosure(row.value.as_ref(), enabled.as_ref());
            let line = Line {
                label: row.label.clone(),
                help: None,
                error: None,
                icon: IconLook::of(row.icon.as_ref(), row.icon_color, enabled.as_ref()),
                icon_room,
                enabled,
                activate: Some(Activate {
                    name: row.label.clone(),
                    description: describe(subtitle.as_ref(), None, None),
                    test_id: row.test_id.clone(),
                    on_activate: row.on_activate.clone(),
                }),
                subtitle,
            };
            present_line(line, chevron, p, last)
        }
        FormRow::Keyed(_) => unreachable!("keyed rows are presented by their section"),
    }
}

/// The accessible description of a field's control: its subtitle, then its
/// error, while there is one of each, then its help.
fn describe(
    subtitle: Option<&Subtitle>,
    help: Option<String>,
    error: Option<Rc<dyn Fn() -> String>>,
) -> Option<Rc<dyn Fn() -> String>> {
    let subtitle = subtitle.map(|s| s.read.clone());
    let notes: Option<Rc<dyn Fn() -> String>> = match (help, error) {
        (None, None) => None,
        (help, error) => Some(Rc::new(move || {
            let error = error.as_ref().map(|e| e()).unwrap_or_default();
            match (&help, error.is_empty()) {
                (Some(help), false) => format!("{error} {help}"),
                (Some(help), true) => help.clone(),
                (None, _) => error,
            }
        })),
    };
    let Some(subtitle) = subtitle else {
        return notes;
    };
    Some(Rc::new(move || {
        let (subtitle, notes) = (subtitle(), notes.as_ref().map(|n| n()).unwrap_or_default());
        if subtitle.is_empty() || notes.is_empty() {
            return subtitle + &notes;
        }
        // A subtitle is a phrase more often than a sentence ("2 devices"):
        // end it, so speech does not run it into what follows.
        let ended = subtitle.trim_end().ends_with(['.', '!', '?', '…', ':']);
        format!("{subtitle}{} {notes}", if ended { "" } else { "." })
    }))
}

/// `label` with its row's icon before it, centred on its first line. The
/// icon is built where `here` holds, over room the label leaves for it: in
/// the label's own row a long label would not wrap, since a row at the edge
/// of its container is as wide as its content.
fn with_icon(icon: Option<&IconLook>, label: View, p: Presentation, here: Gate) -> View {
    let Some(icon) = icon else {
        return label;
    };
    let mut place = icon_place(icon, p, here).justify(Justify::Center);
    let el = place.el_mut();
    // At the leading edge of the first line.
    el.style.absolute = Some([Some(0.0), Some(0.0), None, None]);
    el.interaction.restyle = Some(Rc::new(move |style| {
        style.height = Dim::Px(p.label_line.get().max(p.icon_size.get()));
    }));
    // The label first: a column's first baseline is its first child's, and
    // the label's has to meet the control's.
    let mut column = Column::new().child(label).child(place);
    column.el_mut().interaction.restyle = Some(Rc::new(move |style| {
        style.padding.left = p.icon_room();
        // An icon taller than the line has half of the rest on each side.
        let rest = (p.icon_size.get() - p.label_line.get()).max(0.0);
        style.padding.top = rest / 2.0; // half: a centre, not a size
        style.padding.bottom = style.padding.top;
    }));
    aligning_visible_edges(column.into())
}

/// The row's icon where `here` holds. A row has a place for it in each
/// presenter and one widget, which is built where it shows.
fn icon_place(icon: &IconLook, p: Presentation, here: Gate) -> Column {
    let (icon, shown) = (icon.clone(), here.clone());
    let mut place = Column::new()
        .hidden(move || !shown())
        .child(Dyn::new(move || {
            if here() {
                icon.view(p.icon_size.get())
            } else {
                Column::new().into()
            }
        }));
    place.el_mut().style.flex_shrink = 0.0;
    place
}

/// A navigable row's trailing content: its value, if any, and the
/// disclosure chevron (decoration: the row is the button).
fn disclosure(value: Option<&Bound<String>>, enabled: Option<&Gate>) -> View {
    let value = value.map(|v| {
        let read = v.reader();
        in_section(
            Text::dynamic(move || read()).text_style(TextRole::Body),
            ColorToken::SecondaryLabel,
            enabled,
        )
    });
    let chevron: View = crate::view::icons::icon(crate::protocol::Icon::ChevronRight)
        .color(ColorToken::TertiaryLabel)
        .into();
    Row::new()
        .gap(Space::Xs)
        .align(Align::Center)
        .children(value)
        .child(tagged_view(decoration(chevron), tags::FORM_DISCLOSURE))
        .into()
}

/// `view`, an image, out of the accessibility tree: without a name alone,
/// one still reads as "image".
fn decoration(mut view: View) -> View {
    if let ViewNode::Element(el) = &mut view.node {
        el.push_static_prop(crate::protocol::Prop::AccessibilityHidden(true));
    }
    view
}

/// `view` with the polish tag `name`, if it is an element.
fn tagged_view(mut view: View, name: &'static str) -> View {
    if let ViewNode::Element(el) = &mut view.node {
        slot::tag(el, name);
    }
    view
}

/// A field's label. It wraps, so a long label beside a control takes more
/// lines rather than the control's width. Drawn disabled while `enabled`
/// is false.
fn label_text(label: &str, enabled: Option<&Gate>) -> View {
    label_text_in(label, None, enabled)
}

/// [`label_text`] with its lines aligned to `align`.
fn label_text_aligned(label: &str, align: TextAlign, enabled: Option<&Gate>) -> View {
    label_text_in(label, Some(align), enabled)
}

fn label_text_in(label: &str, align: Option<TextAlign>, enabled: Option<&Gate>) -> View {
    // The props in the order the label always had (align before wrap), so
    // the mutation streams stay as they were.
    let mut text = Text::new(label.to_string()).text_style(TextRole::Body);
    if let Some(align) = align {
        text = text.align_text(align);
    }
    let mut text = text.wrap();
    if enabled.is_some() {
        text = in_section(text, ColorToken::Label, enabled);
    }
    tagged(text, tags::FORM_LABEL).into()
}

/// `text` in `color`, or in the disabled label's colour while its section's
/// `enabled` is false.
fn in_section(text: Text, color: ColorToken, enabled: Option<&Gate>) -> Text {
    match enabled.cloned() {
        None => text.color(color),
        Some(enabled) => text.dynamic_color(move || {
            if enabled() {
                color
            } else {
                slot::DISABLED_TEXT
            }
        }),
    }
}

fn help_text(help: &str, enabled: Option<&Gate>) -> View {
    tagged(
        in_section(
            Text::new(help.to_string()).text_style(TextRole::Footnote),
            ColorToken::SecondaryLabel,
            enabled,
        )
        .wrap(),
        tags::FORM_HELP,
    )
    .into()
}

fn error_text(error: &Rc<dyn Fn() -> String>) -> View {
    let (text, shown) = (error.clone(), error.clone());
    let message = Text::dynamic(move || text())
        .text_style(TextRole::Footnote)
        .color(ColorToken::Danger)
        .wrap();
    let theme = use_theme();
    // Read once, untracked: a theme change repaints, it does not rebuild.
    let platform = crate::reactive::untrack(|| theme.with(|t| t.idiom.platform));
    if platform != crate::theme::Platform::Windows {
        return tagged(message.hidden(move || shown().is_empty()), tags::FORM_ERROR).into();
    }
    // Windows marks the message with the error glyph as well as its
    // colour, so an error still reads as one in high contrast (where the
    // critical colour is the text colour) and without colour vision
    // (R5-W8). The glyph is the height of the message's first line.
    let line = crate::reactive::untrack(|| theme.type_style(TextRole::Footnote).line_height);
    let glyph: View = crate::view::icons::icon(crate::protocol::Icon::Error)
        .size(line)
        .color(ColorToken::Danger)
        .into();
    tagged(
        Row::new()
            .gap(Space::Xs)
            .align(Align::Start)
            .hidden(move || shown().is_empty())
            .child(tagged_view(glyph, tags::FORM_ERROR_GLYPH))
            .child(tagged(message.grow().min_width(0.0), tags::FORM_ERROR)),
        tags::FORM_ERROR_ROW,
    )
    .into()
}

/// Whether `view` is a control that draws a line of text, and so has a
/// first baseline for a label beside it to meet: a text control, or a row
/// with a line of its own, as layout finds it (any text in a row aligning
/// baselines, else its first view: a number with its unit, but not a
/// slider centred on its value). A column of several views centres, as a
/// tall control does.
fn has_first_baseline(view: &View) -> bool {
    let text = |kind: ElementKind| {
        matches!(
            kind,
            ElementKind::Label
                | ElementKind::Button
                | ElementKind::TextInput
                | ElementKind::SecureInput
                | ElementKind::NumberInput
                | ElementKind::Select
                | ElementKind::Checkbox
                | ElementKind::RadioGroup
        )
    };
    match &view.node {
        ViewNode::Element(el) if el.kind == ElementKind::Row => {
            let line = match el.style.align_items {
                Some(Align::Baseline) => el.children.len(),
                _ => 1,
            };
            el.children.iter().take(line).any(has_first_baseline)
        }
        ViewNode::Element(el) if el.kind == ElementKind::Column => {
            matches!(&el.children[..], [only] if has_first_baseline(only))
        }
        ViewNode::Element(el) => text(el.kind),
        ViewNode::Scoped(sv) => match sv.control {
            Some((ScopedControl::Kind(kind), _)) => text(kind),
            Some((ScopedControl::DateField, _)) => true,
            None => false,
        },
        _ => false,
    }
}

/// Whether `view` is a text field, secure field or text area the app gave
/// no width: under a stacked label it spans the form, as data-entry forms
/// do on every platform. Other controls keep their own size. An ops
/// client's may get a width later, and is one of these with it or without:
/// its line then follows [`client_width`].
fn is_stretchy_entry(view: &View) -> bool {
    let text = |kind: ElementKind| {
        matches!(
            kind,
            ElementKind::TextInput | ElementKind::SecureInput | ElementKind::TextArea
        )
    };
    match &view.node {
        ViewNode::Element(el) => text(el.kind) && el.style.width == Dim::Auto,
        // A control whose tier is resolved at mount says what it is.
        ViewNode::Scoped(sv) => sv.control.is_some_and(|(control, given)| {
            let entry = match control {
                ScopedControl::Kind(kind) => text(kind),
                ScopedControl::DateField => true,
            };
            entry && (matches!(given, GivenWidth::Client(_)) || !given.is_set())
        }),
        _ => false,
    }
}

/// Whether an ops client's entry has a width of its own now; `None` for an
/// app's, which does not change.
fn client_width(view: &View) -> Option<Gate> {
    match &view.node {
        ViewNode::Scoped(sv) => match sv.control {
            Some((_, given @ GivenWidth::Client(_))) => Some(Rc::new(move || given.is_set())),
            _ => None,
        },
        _ => None,
    }
}

/// Whether `view` is a date or time picker's field: a text entry to a
/// form, but one that cannot scroll its text, so it has a width it cannot
/// go below.
fn is_picker_field(view: &View) -> bool {
    matches!(&view.node, ViewNode::Scoped(sv)
        if matches!(sv.control, Some((ScopedControl::DateField, _))))
}

/// Give a stretchy text entry (see [`is_stretchy_entry`]) all of its
/// column's width.
fn stretch(mut view: View) -> View {
    match &mut view.node {
        // All of the column's width: a proportion, not a size.
        ViewNode::Element(el) => el.style.width = Dim::Percent(100.0),
        // A control resolved at mount: stretch whatever it builds (the
        // native entry, or the themed chrome around it).
        ViewNode::Scoped(sv) => {
            let build = std::mem::replace(&mut sv.build, Box::new(unreachable_entry));
            sv.build = Box::new(move || stretch(build()));
        }
        // A control that swaps its tier on a theme change: every build.
        ViewNode::Dyn(dv) if dv.transparent => {
            let build = dv.builder.clone();
            dv.builder = std::rc::Rc::new(move || stretch(build()));
        }
        _ => {}
    }
    view
}

fn unreachable_entry() -> View {
    unreachable!("a scoped view is built once")
}

/// A column that [grows from nothing](from_zero), laid out by what is in it
/// instead: around an entry its client gave a width.
fn its_own_width(style: &mut crate::style::Style) {
    style.flex_basis = Dim::Auto;
    style.flex_grow = 0.0;
}

/// `column` growing from nothing rather than from its content, so columns
/// that share a line split it evenly whatever they hold (a grouped row's
/// label column and a text entry beside it), and an error appearing under
/// a label does not move the control.
fn from_zero(mut column: Column) -> Column {
    column.el_mut().style.flex_basis = Dim::Px(0.0);
    column
}

/// An empty column whose only size is `insets`: a spacer that is shown
/// while grouped, in place of padding (padding is not reactive).
fn inset_spacer(insets: Insets, grouped: Memo<bool>) -> Column {
    Column::new().padding(insets).hidden(move || !grouped.get())
}

/// Insets with one edge set.
fn edge(left: Length, top: Length, right: Length, bottom: Length) -> Insets {
    Insets {
        left,
        top,
        right,
        bottom,
    }
}

/// The label column's cell for `label`: shown only in that presenter,
/// `Space::Control` before the control and against the edge the idiom
/// puts labels at. The column is at most what the control column's floor
/// ([`control_floor_strut`]) leaves, so a long label wraps; a
/// word wider than that stacks the form instead of being clipped, and a
/// stacked label starts at its control's edge (the grid places a cell by
/// its `justify` in columns only). Only text: it is rebuilt when the
/// alignment changes.
fn label_cell(
    label: &str,
    icon: Option<&IconLook>,
    p: Presentation,
    enabled: Option<Gate>,
) -> View {
    let zero = Length::Points(0.0);
    if label.is_empty() && icon.is_none() {
        // Nothing to show: the control column still starts at the column.
        return Column::new().into();
    }
    let (columns, trailing) = (p.columns, p.trailing);
    let label = label.to_string();
    let mut cell = Column::new();
    // The column's edge the idiom puts labels at.
    cell.el_mut().interaction.restyle = Some(Rc::new(move |style| {
        if let Some(cell) = &mut style.semantics_mut().cell {
            cell.justify = Some(if trailing.get() {
                Align::End
            } else {
                Align::Start
            });
        }
    }));
    // Padding, not a margin: taffy takes a justified cell's margin from its
    // room twice, so the widest label would wrap. The cell aligns its
    // label by its text: the text meets the column's edge, and ends
    // `Space::Control` before the control.
    let cell = cell
        .padding(edge(zero, zero, Space::Control.into(), zero))
        .align(Align::Start)
        .hidden(move || !columns.get());
    let here: Gate = Rc::new(move || columns.get());
    let cell = match (label.is_empty(), icon) {
        // The control shows its own label (a checkbox): the icon alone.
        (true, Some(icon)) => cell.child(icon_place(icon, p, here)),
        _ => {
            let text = Dyn::new(move || {
                let align = if trailing.get() {
                    TextAlign::End
                } else {
                    TextAlign::Start
                };
                Column::new()
                    .child(label_text_aligned(&label, align, enabled.as_ref()))
                    .into()
            });
            cell.child(with_icon(icon, text.into(), p, here))
        }
    };
    aligning_visible_edges(cell.into())
}

/// The gap under a label the grid stacks above its control: a cell in the
/// label's place, which beside the control is shorter than the line and
/// so adds nothing.
fn stacked_label_gap(p: Presentation, unlabelled: bool) -> GridItem {
    let columns = p.columns;
    let zero = Length::Points(0.0);
    GridItem::new(sharing_cell(
        Column::new()
            .padding(edge(zero, Space::Related.into(), zero, zero))
            .hidden(move || unlabelled || !columns.get())
            .into(),
    ))
    .align(Align::Start)
}

/// One form row. Built once: switching presenter only hides and shows
/// nodes, so the control is never rebuilt and keeps its native widget, its
/// text (bound or not), and its focus.
///
/// ```text
/// label cell                      columns: [icon, label], capped, wraps
/// Row field                       align Center
///   spacer        grouped: leading row inset
///   Row strut     grouped: the row height, and the icon (or its room)
///   Column body   grow
///     spacer      grouped: top row inset
///     Column above        stacked: [icon, [label, subtitle]], Related
///                         above the line
///     Row line
///       Column lead       grouped: [label], grows; stacked, for a control
///                         that shows its own label: [icon]
///       Column control    [control]; grows for a text entry
///       Column filler     not grouped: the rest of the line, so a
///                         control keeps its own width
///     Row line    in its place for a text entry without a label: all of it
///                 is the entry's ([`lone_entry_line`])
///     Grid line   in its place for a labelled text entry: grouped, two
///                 even columns, or the label above where the entry would
///                 have too little room ([`entry_line`])
///       Column lead       grouped: [label]
///       Column control    [control]
///     Column              grouped: [subtitle, help, error], Xxs under it
///     spacer      grouped: bottom row inset
///   spacer        grouped: trailing row inset
/// Column below    not grouped: [subtitle, help, error], Related under the
///                 line (a stacked label has its subtitle under it instead)
/// Column separator
///   Divider       grouped, between rows
///   spacer        not grouped, between rows: Space::Control
/// ```
///
/// The icon and the subtitle have several places and one widget each,
/// built in the place that shows ([`icon_place`], [`Subtitle::place`]).
fn present_line(line: Line<'_>, control: View, p: Presentation, last: Last) -> RowCells {
    let (grouped, columns) = (p.grouped, p.columns);
    let stacked = move || !grouped.get();
    let zero = Length::Points(0.0);
    let Line {
        label,
        help,
        error,
        enabled,
        icon,
        subtitle,
        icon_room,
        activate,
    } = line;
    // A control that shows its own label (a checkbox) has none drawn: it
    // starts the line, in the control column.
    let unlabelled = label.is_empty();
    let in_groups: Gate = Rc::new(move || grouped.get());
    let in_stack: Gate = Rc::new(move || !grouped.get() && !columns.get());

    // The label beside the control in a grouped row, alone: help and
    // errors go in a row under the line, so the label centres on the
    // control and meets its baseline whatever help there is. Children at
    // their own width, so a label's frame is its text.
    let stretchy = is_stretchy_entry(&control);
    // A labelled entry's line has a gap between columns instead (see
    // `entry_line`).
    let stacks = stretchy && !unlabelled;
    let sized = client_width(&control).filter(|_| stretchy);
    let mut lead = from_zero(Column::new())
        .align(Align::Start)
        .children((!unlabelled).then(|| label_text(&label, enabled.as_ref())));
    if !stacks {
        lead = lead.margin(edge(zero, zero, Space::Control.into(), zero));
    }
    lead = match (unlabelled, &icon) {
        (false, _) => lead.grow().hidden(stacked),
        // Before a control that shows its own label, the icon alone.
        (true, Some(icon)) => {
            let here = in_stack.clone();
            lead.child(icon_place(icon, p, in_stack.clone()))
                .hidden(move || !here())
        }
        (true, None) => lead.hidden(|| true),
    };
    let has_notes = help.is_some() || error.is_some() || subtitle.is_some();
    let grouped_below = has_notes.then(|| {
        let err = error.clone();
        let has_help = help.is_some();
        let has_subtitle = subtitle.as_ref().map(|s| s.shown(in_groups.clone()));
        Column::new()
            .gap(Space::Xxs)
            .margin(edge(zero, Space::Xxs.into(), zero, zero))
            // Shown in grouped rows with something to show, so an empty
            // error leaves no gap.
            .hidden(move || {
                !grouped.get()
                    || (!has_help
                        && err.as_ref().is_none_or(|e| e().is_empty())
                        && has_subtitle.as_ref().is_none_or(|shown| !shown()))
            })
            .children(subtitle.as_ref().map(|s| s.place(in_groups.clone())))
            .children(help.map(|h| help_text(h, enabled.as_ref())))
            .children(error.as_ref().map(error_text))
    });
    // The label's text, not its frame, at the control's edge.
    let above = aligning_visible_edges(
        Column::new()
            .margin(edge(zero, zero, zero, Space::Related.into()))
            .hidden(move || unlabelled || grouped.get() || columns.get())
            .children((!unlabelled).then(|| {
                let label = label_text(&label, enabled.as_ref());
                let label = match &subtitle {
                    None => label,
                    Some(subtitle) => aligning_visible_edges(
                        Column::new()
                            .gap(Space::Xxs)
                            .child(label)
                            .child(subtitle.place(in_stack.clone()))
                            .into(),
                    ),
                };
                with_icon(icon.as_ref(), label, p, in_stack.clone())
            }))
            .into(),
    );
    let below = has_notes.then(|| {
        let has_help = help.is_some();
        let err = error.clone();
        // A stacked label has its subtitle under it.
        let here: Gate = if unlabelled {
            Rc::new(stacked)
        } else {
            Rc::new(move || columns.get())
        };
        let has_subtitle = subtitle.as_ref().map(|s| s.shown(here.clone()));
        Column::new()
            .gap(Space::Xxs)
            .margin(edge(zero, Space::Related.into(), zero, zero))
            // Hidden while there is nothing under the control, so no gap is
            // left for it.
            .hidden(move || {
                grouped.get()
                    || (!has_help
                        && err.as_ref().is_none_or(|e| e().is_empty())
                        && has_subtitle.as_ref().is_none_or(|shown| !shown()))
            })
            .children(subtitle.as_ref().map(|s| s.place(here)))
            .children(help.map(|h| help_text(h, enabled.as_ref())))
            .children(error.as_ref().map(error_text))
            .into()
    });
    // The label meets a control's first baseline (§6.4); a control that
    // draws no text (a switch, a slider) has none, and centres instead.
    let line_align = if has_first_baseline(&control) {
        Align::Baseline
    } else {
        Align::Center
    };
    // By its visible edges, so a value's text (or a unit's, ending a row)
    // ends at the row inset as a field's bezel does.
    let line: View = if stacks {
        entry_line(lead, control, line_align, sized, p)
    } else if stretchy {
        lone_entry_line(lead, control, line_align, sized)
    } else {
        let control = aligning_visible_edges(Column::new().child(control).into());
        let filler = Column::new()
            .grow()
            .hidden(move || grouped.get() && !unlabelled);
        Row::new()
            .align(line_align)
            .child(lead)
            .child(control)
            .child(filler)
            .into()
    };

    // The icon, or its room, before a grouped row's label. The last child
    // of the strut, so a row that gains one keeps its control's widget.
    let icon_cell = icon_room.clone().map(|room| {
        let mut cell = Column::new().children(
            icon.as_ref()
                .map(|icon| icon_place(icon, p, in_groups.clone())),
        );
        let style = &mut cell.el_mut().style;
        style.flex_shrink = 0.0;
        cell.el_mut().interaction.restyle = Some(Rc::new(move |style| {
            style.width = Dim::Px(p.icon_room());
        }));
        cell.hidden(move || !room())
    });
    // Hidden outside grouped rows, so the line's first baseline is the
    // control's rather than an empty spacer's.
    let strut = Row::new()
        .align(Align::Center)
        .hidden(move || !grouped.get())
        .child(Dyn::new(move || {
            Column::new().min_height(p.row_height.get()).into()
        }))
        .children(icon_cell);
    // By its visible edges, so a grouped row's label (and a stacked one,
    // and the help under it) starts its text at the row inset or the
    // control's edge, not its frame.
    let body = Column::new()
        .grow()
        .child(inset_spacer(
            edge(zero, Space::RowInsetVertical.into(), zero, zero),
            grouped,
        ))
        .child(above)
        .child(line)
        .children(grouped_below)
        .child(inset_spacer(
            edge(zero, zero, zero, Space::RowInsetVertical.into()),
            grouped,
        ))
        .child(control_floor_strut(p));
    let body = aligning_visible_edges(body.into());
    let field = Row::new()
        .align(Align::Center)
        .child(inset_spacer(
            edge(Space::RowInsetHorizontal.into(), zero, zero, zero),
            grouped,
        ))
        .child(strut)
        .child(body)
        .child(inset_spacer(
            edge(zero, zero, Space::RowInsetHorizontal.into(), zero),
            grouped,
        ));

    let cards = p.cards;
    let separator = (!matches!(last, Last::Yes)).then(|| {
        // Inset at the leading edge to the labels, like the platforms'
        // grouped lists: past the icons where the row leaves room for one.
        let mut divider =
            Divider::new().margin(edge(Space::RowInsetHorizontal.into(), zero, zero, zero));
        if let Some(room) = icon_room {
            divider.el_mut().interaction.restyle = Some(Rc::new(move |style| {
                if room() {
                    style.margin.left += p.icon_room();
                }
            }));
        }
        Column::new()
            .child(divider.hidden(move || stacked() || cards.get()))
            // Cards apart.
            .child(
                Column::new()
                    .hidden(move || !cards.get())
                    .child(Dyn::new(move || {
                        Column::new().min_height(p.row_gap.get()).into()
                    })),
            )
            .child(
                inset_spacer(edge(zero, Space::Control.into(), zero, zero), grouped)
                    .hidden(move || grouped.get()),
            )
    });
    let separator = separator.map(|column| match last {
        // Shown while a row follows.
        Last::When(last) => Column::new().hidden(move || last()).child(column).into(),
        _ => column.into(),
    });
    let line: View = match activate {
        None => field.into(),
        Some(activate) => button_row(field, activate, enabled.clone()),
    };
    RowCells {
        label_gap: stacked_label_gap(p, unlabelled && icon.is_none()),
        label: label_cell(&label, icon.as_ref(), p, enabled),
        line,
        below,
        separator,
    }
}

/// The line of a labelled text entry: `lead` (its label, shown in grouped
/// rows) and the entry. In grouped rows the two split the line evenly, the
/// entry getting more where a long label wraps into less, never less than
/// [`Presentation::entry_floor`]. Where the label's widest word does not
/// leave it that much, the line stacks: the label above its entry
/// ([`GridCollapse::Stack`], decided from the line's own width, so row by
/// row and whatever took the room: an icon column, large text or a narrow
/// pane). In the other presenters the entry has the line.
///
/// An ops client's entry says with `sized` whether it has a width of its
/// own now. While it has, the line is the one any other control gets: a
/// row of the label and the control, which nothing stretches.
fn entry_line(
    mut lead: Column,
    control: View,
    align: Align,
    sized: Option<Gate>,
    p: Presentation,
) -> View {
    if let Some(on) = sized.clone() {
        // The gap a row of other controls has after its label.
        let zero = Length::Points(0.0);
        lead = lead.margin(edge(zero, zero, Space::Control.into(), zero));
        lead.el_mut().interaction.restyle = Some(Rc::new(move |style| {
            if !on() {
                style.margin = crate::style::Edges::default();
            }
        }));
    }
    let grouped = p.grouped;
    let picker = is_picker_field(&control);
    // In grouped rows the floor is the entry's width to grow from, and to
    // shrink from in a line narrower still: the grid counts it as the
    // least its column takes, whatever width the entry has of its own. A
    // picker's parts are the least it takes instead, so it is never cut off
    // beside its label.
    // Elsewhere the entry has the line to itself and grows from nothing,
    // but its own width is still what the form asks its container for.
    let mut control = from_zero(Column::new()).child(stretch(control)).grow();
    let on = sized.clone();
    control.el_mut().interaction.restyle = Some(Rc::new(move |style| {
        if on.as_ref().is_some_and(|on| on()) {
            return its_own_width(style);
        }
        if grouped.get() {
            style.width = match picker {
                true => Dim::Auto,
                false => Dim::Px(p.entry_floor.get()),
            };
            style.flex_basis = Dim::Auto;
        }
        if grouped.get() || picker {
            // A picker wraps its parts in a line narrower than all of them.
            style.min_width = Dim::Px(0.0);
        }
    }));
    let cell = |view: View, column| {
        crate::components::layout::edit_style(view, move |style| {
            style.semantics_mut().cell = Some(GridCell {
                row: 0,
                column,
                span: 1,
                row_span: 1,
                justify: None,
                behind: false,
            });
        })
    };
    // A row's element, laid out as a grid, not a `Grid`: a line that takes
    // another's place (a settings page's, on a tab change) then keeps its
    // label's widget. And its edges stay its parent's to align.
    let mut line = Row::new()
        .align(align)
        .child(cell(lead.into(), 0))
        .child(cell(
            Row::new()
                .child(aligning_visible_edges(control.into()))
                .into(),
            1,
        ));
    let el = line.el_mut();
    el.style.grid_mut().collapse = GridCollapse::Stack;
    el.style.set_row_gap(Space::Related.into());
    el.interaction.restyle = Some(Rc::new(move |style| {
        if sized.as_ref().is_some_and(|on| on()) {
            style.semantics_mut().grid = None;
            return;
        }
        let grouped = grouped.get();
        style.grid_mut().columns = if grouped {
            vec![GridColumn::fill(), GridColumn::fill()]
        } else {
            // The label's column is empty, and so takes no width.
            vec![GridColumn::fit(), GridColumn::fill()]
        };
        style.gap = if grouped { p.label_gap.get() } else { 0.0 };
    }));
    line.into()
}

/// The line of a text entry without a label: all of it is the entry's, or as
/// much as the width its client gave it (`sized`). `lead` is hidden, or has
/// the row's icon.
///
/// Its nodes are those of an [`entry_line`], so the entry keeps its widget
/// when it gets a label.
fn lone_entry_line(lead: Column, control: View, align: Align, sized: Option<Gate>) -> View {
    // All the room there is, or its own width.
    let own: Option<crate::view::Restyle> = sized.map(|sized| {
        Rc::new(move |style: &mut crate::style::Style| {
            if sized() {
                its_own_width(style);
            }
        }) as _
    });
    let mut entry = from_zero(Column::new()).grow().child(stretch(control));
    entry.el_mut().interaction.restyle = own.clone();
    let mut around = Row::new()
        .grow()
        .child(aligning_visible_edges(entry.into()));
    around.el_mut().style.flex_basis = Dim::Px(0.0);
    around.el_mut().interaction.restyle = own;
    Row::new().align(align).child(lead).child(around).into()
}

/// The control column's floor in the label column presenter, as a strut
/// no taller than nothing: what the form grid's own width leaves after
/// the label column at its widest ([`LABEL_COLUMN_SHARE`]) and the gap
/// after it ([`GridFloor`]). The grid keeps its fill column at least this
/// wide, and stacks (`GridCollapse::Stack`) when a label's widest word
/// does not fit beside it. Relative to the form rather than its window,
/// so forms side by side each keep their label column. Last in the line,
/// so the line's first baseline stays the control's.
fn control_floor_strut(p: Presentation) -> Column {
    let (columns, gap) = (p.columns, p.label_gap);
    Column::new()
        .hidden(move || !columns.get())
        .child(Dyn::new(move || {
            let mut strut = Column::new();
            strut.el_mut().style.semantics_mut().grid_floor = Some(GridFloor {
                leave: LABEL_COLUMN_SHARE,
                less: gap.get(),
            });
            strut.into()
        }))
}

/// A navigable row's line as one button: named by its label, pressed like
/// any button, highlighted under the pointer.
fn button_row(field: Row, activate: Activate, enabled: Option<Gate>) -> View {
    let Activate {
        name,
        description,
        test_id,
        on_activate,
    } = activate;
    let on = move || enabled.as_ref().is_none_or(|e| e());
    let hovered = crate::reactive::signal(false);
    let run = {
        let on = on.clone();
        move || {
            if on() {
                on_activate();
            }
        }
    };
    let mut surface = Surface::new()
        .a11y_role(crate::protocol::AccessibilityRole::Button)
        .a11y_label(name)
        .on_hover(move |inside| hovered.set(inside))
        // Focusable as a clickable surface: Space presses it, and Return
        // where the platform gives Return to the focused control.
        .on_click(run)
        .child(field);
    if let Some(id) = test_id {
        surface = surface.test_id(id);
    }
    if let Some(description) = description {
        surface.el_mut().push_dyn_prop(
            crate::protocol::Prop::AccessibilityHelp(String::new()),
            Rc::new(move || crate::protocol::Prop::AccessibilityHelp(description())),
        );
    }
    {
        let on = on.clone();
        surface.el_mut().push_dyn_prop(
            crate::protocol::Prop::Enabled(true),
            Rc::new(move || crate::protocol::Prop::Enabled(on())),
        );
    }
    let surface = style::paint(
        surface,
        move |c: &ContentStyles| {
            if hovered.get() {
                c.list_row
            } else {
                ComponentStyle::default()
            }
        },
        move || {
            if !on() {
                ControlState::Disabled
            } else if hovered.get() {
                ControlState::Hover
            } else {
                ControlState::Rest
            }
        },
    );
    tagged(surface, tags::FORM_NAVIGABLE_ROW).into()
}
