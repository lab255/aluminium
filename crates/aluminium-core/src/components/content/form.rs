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
//! Both presenters build the same element skeleton, so switching between
//! them (an idiom change, a theme switch) patches the form in place: every
//! control keeps its native widget, its value and its keyboard focus. Only
//! labels and help text move between the leading column and the lines
//! above and below the control.

use super::slot::{self, label_control, tagged, tags, ControlA11y, Slot, TextSource};
use super::style::{self, ContentStyles};
use crate::protocol::ControlSize;
use crate::reactive::{memo, Signal};
use crate::style::{Align, Dim};
use crate::theme::{
    use_theme, ColorToken, ComponentStyle, ControlState, FormContext, FormStyle, Insets, Length,
    Space, TextRole, Theme,
};
use crate::view::{
    Column, Divider, Dyn, ElementKind, Row, ScopedView, Surface, Switch, Text, View, ViewNode,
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
/// Switching between them (an idiom change, a theme switch) patches the
/// form in place: every control keeps its native widget, its value and its
/// keyboard focus.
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
    /// An error, shown in the danger colour while it is not empty and read
    /// before the help text. Usually follows a validation signal.
    pub error: Option<TextSource>,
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

    /// An error message: a string, or a closure that returns the current
    /// one (empty for none).
    pub fn error(mut self, error: impl Into<TextSource>) -> Self {
        self.props.error = Some(error.into());
        self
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
}

impl Presenter {
    /// The presenter for a form with `props` under `theme`. A label column
    /// (`Columns`) presents as stacked labels until WS-9 Phase B's `Grid`.
    pub(crate) fn resolve(props: FormProps, theme: &Theme) -> Self {
        let style = match props.style {
            FormStyle::Automatic => theme.idiom.form_style_for(props.context),
            style => style,
        };
        match style {
            FormStyle::Grouped => Presenter::Grouped,
            _ => Presenter::Stacked,
        }
    }
}

/// Everything about the theme a presentation depends on beyond tokens
/// (which follow the theme by themselves). The form is rebuilt, in place,
/// only when this changes.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Presentation {
    presenter: Presenter,
    row_height: f32,
}

impl Presentation {
    fn of(props: FormProps, theme: &Theme) -> Self {
        Self {
            presenter: Presenter::resolve(props, theme),
            row_height: theme.layout.row_height(ControlSize::Regular),
        }
    }

    fn grouped(self) -> bool {
        self.presenter == Presenter::Grouped
    }
}

/// A view built at mount inside a reactive scope of its own, where the
/// theme in scope can be looked up and kept.
pub(crate) fn scoped(build: impl FnOnce() -> View + 'static) -> View {
    View {
        node: ViewNode::Scoped(ScopedView {
            build: Box::new(build),
            scope: None,
        }),
    }
}

impl From<Form> for View {
    fn from(form: Form) -> View {
        let form = Rc::new(form);
        scoped(move || {
            let theme = use_theme();
            let props = form.props;
            let presentation = memo(move || theme.with(|t| Presentation::of(props, t)));
            Dyn::new(move || present_form(&form, presentation.get())).into()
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

/// No container chrome: what a stacked form's section surface takes.
fn bare(_: &ContentStyles) -> ComponentStyle {
    ComponentStyle::default()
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
    let rows = section
        .rows
        .iter()
        .enumerate()
        .map(|(i, row)| present_row(row, p, i + 1 == count));
    let (pick, gap): (style::Pick, Length) = if p.grouped() {
        (|c| c.group, Length::Points(0.0))
    } else {
        (bare, Space::Control.into())
    };
    let mut surface = Surface::new().gap(gap).children(rows);
    if let Some(title) = &section.props.title {
        surface = surface.a11y_label(title.clone());
    }
    let surface = style::paint(surface, pick, || ControlState::Rest, None);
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

fn present_row(row: &FormRow, p: Presentation, last: bool) -> View {
    match row {
        FormRow::Field(field) => {
            let FieldProps {
                label,
                help,
                error,
                required,
            } = &field.props;
            let mut control = slot::build(&field.control);
            let description = describe(help.clone(), error.clone());
            label_control(
                &mut control,
                &Rc::new(ControlA11y {
                    label: label.clone(),
                    description,
                }),
            );
            let shown = if *required {
                // The asterisk is a visual mark only: the accessible name
                // stays the label (required-ness needs an accessibility
                // property the protocol does not have yet).
                format!("{label} *")
            } else {
                label.clone()
            };
            present_line(&shown, help.as_deref(), error.as_ref(), control, p, last)
        }
        FormRow::Content(content) => {
            let view = slot::build(&content.content);
            present_line(&content.label, None, None, view, p, last)
        }
    }
}

/// The accessible description of a field's control: its error (while
/// there is one), then its help.
fn describe(help: Option<String>, error: Option<TextSource>) -> Option<Rc<dyn Fn() -> String>> {
    match (help, error) {
        (None, None) => None,
        (help, error) => Some(Rc::new(move || {
            let error = error.as_ref().map(TextSource::get).unwrap_or_default();
            match (&help, error.is_empty()) {
                (Some(help), false) => format!("{error} {help}"),
                (Some(help), true) => help.clone(),
                (None, _) => error,
            }
        })),
    }
}

fn label_text(label: &str) -> View {
    tagged(
        Text::new(label.to_string()).text_style(TextRole::Body),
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

fn error_text(error: &TextSource) -> View {
    let text = match error {
        TextSource::Static(s) => Text::new(s.clone()),
        TextSource::Dynamic(f) => {
            let f = f.clone();
            Text::dynamic(move || f())
        }
    };
    let shown = error.clone();
    tagged(
        text.text_style(TextRole::Footnote)
            .color(ColorToken::Danger)
            .wrap()
            .hidden(move || shown.get().is_empty()),
        tags::FORM_ERROR,
    )
    .into()
}

/// Under a stacked label, a text field, secure field or text area spans
/// the form, as data-entry forms do on every platform, unless the app gave
/// it a width. Other controls keep their own size.
fn stretch_text_entry(mut view: View) -> View {
    if let ViewNode::Element(el) = &mut view.node {
        let entry = matches!(
            el.kind,
            ElementKind::TextInput | ElementKind::SecureInput | ElementKind::TextArea
        );
        if entry && el.style.width == Dim::Auto {
            // All of the column's width: a proportion, not a size.
            el.style.width = Dim::Percent(100.0);
        }
    }
    view
}

/// One form row. The skeleton is the same in both presenters, so a
/// re-presentation reuses every node down to the control:
///
/// ```text
/// Column outer
///   Column field         grouped: row insets, row height
///     Column above       stacked: [label]          (hidden when grouped)
///     Row line
///       Column lead      grouped: [label, help, error]  (hidden when stacked)
///       Column trail     [control]
///     Column below       stacked: [help, error]    (hidden when grouped or empty)
///   Divider              grouped, between rows
/// ```
fn present_line(
    label: &str,
    help: Option<&str>,
    error: Option<&TextSource>,
    control: View,
    p: Presentation,
    last: bool,
) -> View {
    let grouped = p.grouped();
    // Children at their own width, so a label's frame is its text.
    let mut lead = Column::new()
        .gap(Space::Xxs)
        .grow()
        .align(Align::Start)
        .hidden(!grouped);
    let mut above = Column::new().hidden(grouped);
    let mut below = Column::new().gap(Space::Xxs);
    if grouped {
        lead = lead.child(label_text(label));
        lead = lead.children(help.map(help_text));
        lead = lead.children(error.map(error_text));
        below = below.hidden(true);
    } else {
        above = above.child(label_text(label));
        below = below.children(help.map(help_text));
        below = below.children(error.map(error_text));
        // Hidden while there is nothing under the control, so no gap is
        // left for it.
        let has_help = help.is_some();
        let error = error.cloned();
        below =
            below.hidden(move || !has_help && error.as_ref().is_none_or(|e| e.get().is_empty()));
    }
    let trail = if grouped {
        // The control keeps its own size at the trailing row inset.
        Column::new().align(Align::End).child(control)
    } else {
        Column::new().grow().child(stretch_text_entry(control))
    };
    let line = Row::new()
        .align(Align::Center)
        .gap(Space::Control)
        .child(lead)
        .child(trail);
    let mut field = Column::new()
        .gap(Space::Related)
        .child(above)
        .child(line)
        .child(below);
    if grouped {
        field = field.padding(Insets::ROW).min_height(p.row_height);
    }
    let mut outer = Column::new().child(field);
    if grouped && !last {
        // Inset at the leading edge, like the platforms' grouped lists.
        outer = outer.child(Divider::new().margin(Insets {
            left: Space::RowInsetHorizontal.into(),
            top: Length::Points(0.0),
            right: Length::Points(0.0),
            bottom: Length::Points(0.0),
        }));
    }
    outer.into()
}
