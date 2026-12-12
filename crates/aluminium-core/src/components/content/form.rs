//! `Form`, `Section`, `Field` and `LabeledContent`.
//!
//! A form is presented by the idiom in scope (`DESIGN_SYSTEM.md` §5.2 and
//! §6.4), chosen from [`FormStyle`] (owner's decision D5 for
//! `Automatic`):
//!
//! | Presenter | Used for | Structure |
//! |---|---|---|
//! | Grouped rows | `Grouped`, and `Automatic` on every page | Each section's rows on one group surface, separated by inset dividers. A row has the label (and help) at the leading row inset and the control at the trailing one. |
//! | Stacked labels | `Stacked`, and `Columns` until WS-9 Phase B's `Grid` lands | Each label above its control, [`Space::Related`] apart; help and errors under the control. |
//!
//! A form is built once: what differs between the presenters is shown,
//! hidden or restyled reactively, so switching between them (an idiom
//! change, a theme switch) rebuilds no control. Every control keeps its
//! native widget, its value (bound or not) and its keyboard focus.

use super::slot::{self, label_control, tagged, tags, Bound, ControlA11y, Slot};
use super::style::{self, ContentStyles};
use crate::components::layout::{Grid, GridColumn, GridItem};
use crate::protocol::ControlSize;
use crate::reactive::{memo, Memo, Signal};
use crate::style::{Align, Dim};
use crate::theme::{
    use_theme, ColorToken, ComponentStyle, ControlState, FormContext, FormStyle, Insets, Length,
    Space, TextRole, Theme,
};
use crate::view::{
    Column, Divider, Dyn, ElementBuilder, ElementKind, Row, ScopedView, Surface, Switch, Text,
    View, ViewNode,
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
/// | Stacked labels | `Stacked`, and `Columns` until WS-9 Phase B's `Grid` lands | Each label above its control, [`Space::Related`] apart; help and errors under the control. |
///
/// Switching between them (an idiom change, a theme switch) rebuilds no
/// control: every control keeps its native widget, its value (bound to a
/// signal or not) and its keyboard focus.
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

/// The props of a [`Section`].
#[derive(Clone, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct SectionProps {
    /// The header above the section's rows.
    pub title: Option<String>,
    /// The footnote under them.
    pub footer: Option<String>,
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
                footer: None,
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
}

/// One row of a [`Section`].
#[non_exhaustive]
pub enum FormRow {
    Field(Field),
    Content(LabeledContent),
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
#[derive(Clone, Debug, Default)]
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
    /// The `content` slot.
    pub content: Slot,
}

impl LabeledContent {
    pub fn new<V: Into<View>>(label: impl Into<String>, content: impl Fn() -> V + 'static) -> Self {
        Self {
            label: label.into(),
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
}

/// A view built at mount inside a reactive scope of its own, where the
/// theme in scope can be looked up and kept.
pub(crate) fn scoped(build: impl FnOnce() -> View + 'static) -> View {
    View {
        node: ViewNode::Scoped(ScopedView {
            build: Box::new(build),
            scope: None,
            control: None,
        }),
    }
}

impl From<Form> for View {
    fn from(form: Form) -> View {
        scoped(move || {
            let theme = use_theme();
            let props = form.props;
            let presenter = {
                let theme = theme.clone();
                memo(move || theme.with(|t| Presenter::resolve(props, t)))
            };
            let p = Presentation {
                grouped: memo(move || presenter.get() == Presenter::Grouped),
                columns: memo(move || presenter.get() == Presenter::Columns),
                row_height: memo(move || theme.with(|t| t.layout.row_height(ControlSize::Regular))),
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

/// Labelled content on its own presents as a one-row form.
impl From<LabeledContent> for View {
    fn from(content: LabeledContent) -> View {
        Form::new().row(content).into()
    }
}

fn present_form(form: &Form, p: Presentation) -> View {
    Column::new()
        .gap(Space::Group)
        .children(
            form.sections
                .iter()
                .map(|section| present_section(section, p)),
        )
        .into()
}

fn present_section(section: &Section, p: Presentation) -> View {
    let mut column = Column::new().gap(Space::SectionHeader);
    if let Some(title) = &section.props.title {
        column = column.child(tagged(
            Text::new(title.clone()).text_style(TextRole::Headline),
            tags::FORM_SECTION_HEADER,
        ));
    }
    let count = section.rows.len();
    // One grid row per form row: the label column's cell (shown only in
    // that presenter, so the column is empty, and takes no width, in the
    // others) and the row itself. The control never changes parent, so
    // switching presenter rebuilds nothing.
    let mut grid = Grid::new()
        .columns([GridColumn::fit().align(Align::End), GridColumn::fill()])
        .spacing(Length::Points(0.0));
    for (i, row) in section.rows.iter().enumerate() {
        let (label, body) = present_row(row, p, i + 1 == count);
        grid = grid.row([GridItem::new(label), GridItem::new(body)]);
    }
    let mut surface = Surface::new().child(grid);
    if let Some(title) = &section.props.title {
        surface = surface.a11y_label(title.clone());
    }
    // The group surface's chrome while grouped; none otherwise.
    let grouped = p.grouped;
    let surface = style::paint(
        surface,
        move |c: &ContentStyles| {
            if grouped.get() {
                c.group
            } else {
                ComponentStyle::default()
            }
        },
        || ControlState::Rest,
    );
    column = column.child(tagged(surface, tags::FORM_GROUP));
    if let Some(footer) = &section.props.footer {
        column = column.child(tagged(
            Text::new(footer.clone())
                .text_style(TextRole::Footnote)
                .color(ColorToken::SecondaryLabel)
                .wrap(),
            tags::FORM_SECTION_FOOTER,
        ));
    }
    column.into()
}

/// What a row shows besides its control.
struct Line<'a> {
    label: String,
    help: Option<&'a str>,
    /// The error, tracked (empty for none), if the row can have one.
    error: Option<Rc<dyn Fn() -> String>>,
}

/// A form row's two grid cells: its label-column cell and the row.
fn present_row(row: &FormRow, p: Presentation, last: bool) -> (View, View) {
    match row {
        FormRow::Field(field) => {
            let FieldProps {
                label,
                help,
                required,
                ..
            } = &field.props;
            let error = field.may_err().then(|| field.error_reader());
            let mut control = slot::build(&field.control);
            label_control(
                &mut control,
                &Rc::new(ControlA11y {
                    label: label.clone(),
                    description: describe(help.clone(), error.clone()),
                    required: *required,
                }),
            );
            let shown = if *required {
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
            };
            present_line(line, control, p, last)
        }
        FormRow::Content(content) => {
            let view = slot::build(&content.content);
            let line = Line {
                label: content.label.clone(),
                help: None,
                error: None,
            };
            present_line(line, view, p, last)
        }
    }
}

/// The accessible description of a field's control: its error (while
/// there is one), then its help.
fn describe(
    help: Option<String>,
    error: Option<Rc<dyn Fn() -> String>>,
) -> Option<Rc<dyn Fn() -> String>> {
    match (help, error) {
        (None, None) => None,
        (help, error) => Some(Rc::new(move || {
            let error = error.as_ref().map(|e| e()).unwrap_or_default();
            match (&help, error.is_empty()) {
                (Some(help), false) => format!("{error} {help}"),
                (Some(help), true) => help.clone(),
                (None, _) => error,
            }
        })),
    }
}

/// A field's label. It wraps, so a long label beside a control takes more
/// lines rather than the control's width.
fn label_text(label: &str) -> View {
    tagged(
        Text::new(label.to_string())
            .text_style(TextRole::Body)
            .wrap(),
        tags::FORM_LABEL,
    )
    .into()
}

fn help_text(help: &str) -> View {
    tagged(
        Text::new(help.to_string())
            .text_style(TextRole::Footnote)
            .color(ColorToken::SecondaryLabel)
            .wrap(),
        tags::FORM_HELP,
    )
    .into()
}

fn error_text(error: &Rc<dyn Fn() -> String>) -> View {
    let (text, shown) = (error.clone(), error.clone());
    tagged(
        Text::dynamic(move || text())
            .text_style(TextRole::Footnote)
            .color(ColorToken::Danger)
            .wrap()
            .hidden(move || shown().is_empty()),
        tags::FORM_ERROR,
    )
    .into()
}

/// Whether `view` is a text field, secure field or text area the app gave
/// no width: under a stacked label it spans the form, as data-entry forms
/// do on every platform. Other controls keep their own size.
fn is_stretchy_entry(view: &View) -> bool {
    let entry = |kind: ElementKind, width: Dim| {
        matches!(
            kind,
            ElementKind::TextInput | ElementKind::SecureInput | ElementKind::TextArea
        ) && width == Dim::Auto
    };
    match &view.node {
        ViewNode::Element(el) => entry(el.kind, el.style.width),
        // A control whose tier is resolved at mount says what it is.
        ViewNode::Scoped(sv) => sv.control.is_some_and(|(kind, width)| entry(kind, width)),
        _ => false,
    }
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
        _ => {}
    }
    view
}

fn unreachable_entry() -> View {
    unreachable!("a scoped view is built once")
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
/// `Space::Control` before the control.
fn label_cell(label: &str, columns: Memo<bool>) -> View {
    let zero = Length::Points(0.0);
    Column::new()
        .margin(edge(zero, zero, Space::Control.into(), zero))
        .hidden(move || !columns.get())
        .child(label_text(label))
        .into()
}

/// One form row. Built once: switching presenter only hides and shows
/// nodes, so the control is never rebuilt and keeps its native widget, its
/// text (bound or not), and its focus.
///
/// ```text
/// Column outer
///   Row field                     align Center
///     spacer        grouped: leading row inset
///     Dyn strut     grouped: the row height
///     Column body   grow
///       spacer      grouped: top row inset
///       Column above        stacked: [label], Related above the line
///       Row line
///         Column lead       grouped: [label, help, error], grows
///         Column control    [control]; grows for a text entry
///         Column filler     stacked: the rest of the line, so a control
///                           keeps its own width
///       Column below        stacked: [help, error], Related under the line
///       spacer      grouped: bottom row inset
///     spacer        grouped: trailing row inset
///   Divider          grouped, between rows
///   spacer           stacked, between rows: Space::Control
/// ```
fn present_line(line: Line<'_>, control: View, p: Presentation, last: bool) -> (View, View) {
    let (grouped, columns) = (p.grouped, p.columns);
    let stacked = move || !grouped.get();
    let zero = Length::Points(0.0);
    let Line { label, help, error } = line;

    // Children at their own width, so a label's frame is its text.
    let lead = from_zero(Column::new())
        .gap(Space::Xxs)
        .grow()
        .align(Align::Start)
        .margin(edge(zero, zero, Space::Control.into(), zero))
        .hidden(stacked)
        .child(label_text(&label))
        .children(help.map(help_text))
        .children(error.as_ref().map(error_text));
    let above = Column::new()
        .margin(edge(zero, zero, zero, Space::Related.into()))
        .hidden(move || grouped.get() || columns.get())
        .child(label_text(&label));
    let below = {
        let has_help = help.is_some();
        let err = error.clone();
        Column::new()
            .gap(Space::Xxs)
            .margin(edge(zero, Space::Related.into(), zero, zero))
            // Hidden while there is nothing under the control, so no gap is
            // left for it.
            .hidden(move || {
                grouped.get() || (!has_help && err.as_ref().is_none_or(|e| e().is_empty()))
            })
            .children(help.map(help_text))
            .children(error.as_ref().map(error_text))
    };
    let stretchy = is_stretchy_entry(&control);
    let control = if stretchy {
        from_zero(Column::new()).grow().child(stretch(control))
    } else {
        Column::new().child(control)
    };
    let filler = Column::new()
        .grow()
        .hidden(move || grouped.get() || stretchy);
    let line = Row::new()
        .align(Align::Center)
        .child(lead)
        .child(control)
        .child(filler);

    let strut = Dyn::new(move || {
        if grouped.get() {
            Column::new().min_height(p.row_height.get()).into()
        } else {
            Column::new().into()
        }
    });
    let body = Column::new()
        .grow()
        .child(inset_spacer(
            edge(zero, Space::RowInsetVertical.into(), zero, zero),
            grouped,
        ))
        .child(above)
        .child(line)
        .child(below)
        .child(inset_spacer(
            edge(zero, zero, zero, Space::RowInsetVertical.into()),
            grouped,
        ));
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

    let mut outer = Column::new().child(field);
    if !last {
        outer = outer
            // Inset at the leading edge, like the platforms' grouped lists.
            .child(
                Divider::new()
                    .margin(edge(Space::RowInsetHorizontal.into(), zero, zero, zero))
                    .hidden(stacked),
            )
            .child(
                inset_spacer(edge(zero, Space::Control.into(), zero, zero), grouped)
                    .hidden(move || grouped.get()),
            );
    }
    (label_cell(&label, columns), outer.into())
}
