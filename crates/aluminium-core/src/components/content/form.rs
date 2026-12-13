//! `Form`, `Section`, `Field` and `LabeledContent`.
//!
//! A form is presented by the idiom in scope (`DESIGN_SYSTEM.md` §5.2 and
//! §6.4), chosen from [`FormStyle`] (owner's decision D5 for
//! `Automatic`):
//!
//! | Presenter | Used for | Structure |
//! |---|---|---|
//! | Grouped rows | `Grouped`, and `Automatic` on every page | Each section's rows on one group surface, separated by inset dividers. A row has the label (and help) at the leading row inset and the control at the trailing one. |
//! | Label column | `Columns` (`Automatic` in macOS dialogs) | One label column through the whole form, as wide as its widest label up to [`LABEL_COLUMN_SHARE`] of the form (longer labels wrap), labels at the idiom's [`LabelAlignment`] edge; every control starts at one edge, label and control on one first baseline; help and errors under the control. |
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

use super::slot::{self, label_control, tagged, tags, Bound, ControlA11y, Slot};
use super::style::{self, ContentStyles};
use crate::components::layout::{ColumnWidth, Grid, GridColumn, GridItem};
use crate::protocol::TextAlign;
use crate::reactive::{memo, Memo, Signal};
use crate::style::{Align, Dim};
use crate::theme::{
    use_theme, ColorToken, ComponentStyle, ControlState, FormContext, FormStyle, Insets,
    LabelAlignment, Length, Space, TextRole, Theme,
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
/// | Label column | `Columns` (`Automatic` in macOS dialogs) | One label column through the whole form, capped at a share of its width (long labels wrap) and aligned to the idiom's label edge; every control starts at one edge, on its label's first baseline; help and errors under the control. |
/// | Stacked labels | `Stacked`, and `Columns` in a window too narrow for a label column | Each label above its control, [`Space::Related`] apart; help and errors under the control. |
///
/// Switching between them (an idiom change, a theme switch, the window
/// crossing the width a label column needs) rebuilds no control: every
/// control keeps its native widget, its value (bound to a signal or not)
/// and its keyboard focus.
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
    /// The control shows the label itself (a checkbox's title): the label
    /// is its accessible name but is not drawn beside or above it, and the
    /// control sits in the control column.
    pub labels_itself: bool,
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
    /// Grouped rows apart, each its own card (a non-zero
    /// [`row_gap`]), rather than joined in one group with separators.
    cards: Memo<bool>,
    /// The gap between cards.
    row_gap: Memo<f32>,
    /// The widest a label in the label column may be, in points: labels
    /// wrap rather than take the controls' width.
    label_cap: Memo<f32>,
    /// Labels in the label column sit against its trailing edge (the
    /// idiom's [`LabelAlignment`]).
    trailing: Memo<bool>,
}

/// The share of the form's width the label column may take at most.
pub(crate) const LABEL_COLUMN_SHARE: f32 = 0.4;

/// The narrowest a control beside the label column may be, in points:
/// about 25 characters of a text field at body size. A form whose window
/// cannot give its controls this beside the label column (at most
/// [`LABEL_COLUMN_SHARE`]) stacks its labels instead (`DESIGN_SYSTEM.md`
/// §6.6).
pub(crate) const MIN_CONTROL_WIDTH: f32 = 200.0;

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
            let p = Presentation {
                grouped,
                columns: memo(move || presenter.get() == Presenter::Columns),
                row_height: memo(move || theme.with(form_row_min_height)),
                cards: memo(move || grouped.get() && row_gap.get() > 0.0),
                row_gap,
                label_cap: memo(move || (width.get() * LABEL_COLUMN_SHARE).floor()),
                trailing,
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

/// The whole form is one grid, so its label column is as wide as the
/// widest label in the form and every control starts at one edge
/// (`DESIGN_SYSTEM.md` §6.4). Each form row is a grid row of its label
/// cell and its line, with its help and error in a row of their own under
/// the line; a section's group surface lies behind its rows. Nothing
/// changes parent between presenters, so switching rebuilds nothing.
fn present_form(form: &Form, p: Presentation) -> View {
    let mut grid = Grid::new()
        .columns([GridColumn::new(ColumnWidth::Fit), GridColumn::fill()])
        .spacing(Length::Points(0.0));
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
    if !first {
        grid = grid.row([across(Column::new().padding(edge(
            zero,
            Space::Group.into(),
            zero,
            zero,
        )))]);
    }
    if let Some(title) = &section.props.title {
        grid = grid.row([across(
            Column::new()
                .margin(edge(zero, zero, zero, Space::SectionHeader.into()))
                .child(tagged(
                    Text::new(title.clone()).text_style(TextRole::Headline),
                    tags::FORM_SECTION_HEADER,
                )),
        )]);
    }
    let count = section.rows.len();
    let cells: Vec<RowCells> = section
        .rows
        .iter()
        .enumerate()
        .map(|(i, row)| present_row(row, p, i + 1 == count))
        .collect();
    let spanned: usize = cells.iter().map(RowCells::grid_rows).sum();
    // The group surface's chrome while grouped in one group, none
    // otherwise: behind the section's rows, not their parent, so the label
    // column runs through every section.
    let (grouped, cards) = (p.grouped, p.cards);
    let surface =
        group_surface(memo(move || grouped.get() && !cards.get())).hidden(move || cards.get());
    let mut background = Some(
        GridItem::new(tagged(surface, tags::FORM_GROUP))
            .span(FORM_COLUMNS)
            .row_span(u16::try_from(spanned.max(1)).unwrap_or(u16::MAX))
            .behind()
            .justify(Align::Stretch)
            .align(Align::Stretch),
    );
    for row in cells {
        let mut line: Vec<GridItem> = background.take().into_iter().collect();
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
            .align(Align::Stretch),
        );
        line.push(GridItem::new(row.label));
        line.push(GridItem::new(row.line));
        grid = grid.row(line);
        if let Some(below) = row.below {
            grid = grid.row([GridItem::new(Column::new()), GridItem::new(below)]);
        }
        if let Some(separator) = row.separator {
            grid = grid.row([GridItem::new(separator).span(FORM_COLUMNS)]);
        }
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
        grid = grid.row([GridItem::new(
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
                )),
        )
        .span(FORM_COLUMNS)
        .justify(Align::Stretch)]);
    }
    grid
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

// TODO(WS-9D): `LayoutMetrics::form_row_min_height` and `row_gap`
// (docs/design/WAVE4B.md §3); these are its proposed values until then.

/// The minimum height of a grouped form's row: System Settings rows (36),
/// a WinUI `SettingsCard` (68), an `AdwActionRow` (50).
fn form_row_min_height(theme: &crate::theme::Theme) -> f32 {
    match theme.idiom.platform {
        crate::theme::Platform::MacOS => 36.0,   // System Settings row
        crate::theme::Platform::Windows => 68.0, // SettingsCard MinHeight
        _ => 50.0,                               // AdwActionRow min-height
    }
}

/// The gap between a grouped form's rows: zero joins them in one group
/// with separators (macOS, GNOME); WinUI settings cards are 4 apart.
fn row_gap(theme: &crate::theme::Theme) -> f32 {
    match theme.idiom.platform {
        crate::theme::Platform::Windows => 4.0, // SettingsCard spacing
        _ => 0.0,
    }
}

/// Whether a grouped section shows the platform's group surface
/// ([`SurfaceRole::Group`](crate::protocol::SurfaceRole::Group)) rather
/// than the theme's `group` style: when the backend paints surface roles
/// and the theme does not ask for themed controls everywhere.
pub(super) fn native_group_surface() -> bool {
    crate::theme::use_control_style() != crate::theme::ControlStyle::Themed
        && crate::runtime::with_current_host(|host, _, _| host.capabilities().surface_roles)
            .unwrap_or(false)
}

/// A form row's grid cells.
struct RowCells {
    /// The label column's cell.
    label: View,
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
}

/// A form row's grid cells.
fn present_row(row: &FormRow, p: Presentation, last: bool) -> RowCells {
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

/// [`label_text`] with its lines aligned to `align`.
fn label_text_aligned(label: &str, align: TextAlign) -> View {
    tagged(
        Text::new(label.to_string())
            .text_style(TextRole::Body)
            .align_text(align)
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
/// Whether `view` is a control that draws a line of text, and so has a
/// first baseline for a label beside it to meet.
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
        ViewNode::Element(el) => text(el.kind),
        ViewNode::Scoped(sv) => sv.control.is_some_and(|(kind, _)| text(kind)),
        _ => false,
    }
}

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
/// `Space::Control` before the control, at most [`Presentation::label_cap`]
/// wide (it wraps) and against the edge the idiom puts labels at. Only
/// text: it is rebuilt when the cap or the alignment changes.
fn label_cell(label: &str, p: Presentation) -> View {
    let zero = Length::Points(0.0);
    if label.is_empty() {
        // Nothing to show: the control column still starts at the column.
        return Column::new().into();
    }
    let (columns, cap, trailing) = (p.columns, p.label_cap, p.trailing);
    let label = label.to_string();
    Column::new()
        .margin(edge(zero, zero, Space::Control.into(), zero))
        .hidden(move || !columns.get())
        .child(Dyn::new(move || {
            let (align, text_align) = if trailing.get() {
                (Align::End, TextAlign::End)
            } else {
                (Align::Start, TextAlign::Start)
            };
            Column::new()
                .align(align)
                .child(
                    Column::new()
                        .max_width(cap.get())
                        .child(label_text_aligned(&label, text_align)),
                )
                .into()
        }))
        .into()
}

/// One form row. Built once: switching presenter only hides and shows
/// nodes, so the control is never rebuilt and keeps its native widget, its
/// text (bound or not), and its focus.
///
/// ```text
/// label cell                      columns: [label], capped, wraps
/// Row field                       align Center
///   spacer        grouped: leading row inset
///   Dyn strut     grouped: the row height
///   Column body   grow
///     spacer      grouped: top row inset
///     Column above        stacked: [label], Related above the line
///     Row line
///       Column lead       grouped: [label, help, error], grows
///       Column control    [control]; grows for a text entry
///       Column filler     not grouped: the rest of the line, so a
///                         control keeps its own width
///     spacer      grouped: bottom row inset
///   spacer        grouped: trailing row inset
/// Column below    not grouped: [help, error], Related under the line
/// Column separator
///   Divider       grouped, between rows
///   spacer        not grouped, between rows: Space::Control
/// ```
fn present_line(line: Line<'_>, control: View, p: Presentation, last: bool) -> RowCells {
    let (grouped, columns) = (p.grouped, p.columns);
    let stacked = move || !grouped.get();
    let zero = Length::Points(0.0);
    let Line { label, help, error } = line;
    // A control that shows its own label (a checkbox) has none drawn: it
    // starts the line, in the control column.
    let unlabelled = label.is_empty();

    // The label beside the control in a grouped row, alone: help and
    // errors go in a row under the line, so the label centres on the
    // control and meets its baseline whatever help there is. Children at
    // their own width, so a label's frame is its text.
    let mut lead = from_zero(Column::new())
        .align(Align::Start)
        .margin(edge(zero, zero, Space::Control.into(), zero))
        .hidden(move || stacked() || unlabelled)
        .children((!unlabelled).then(|| label_text(&label)));
    if !unlabelled {
        lead = lead.grow();
    }
    let has_notes = help.is_some() || error.is_some();
    let grouped_below = has_notes.then(|| {
        let err = error.clone();
        let has_help = help.is_some();
        Column::new()
            .gap(Space::Xxs)
            .margin(edge(zero, Space::Xxs.into(), zero, zero))
            // Shown in grouped rows with something to show, so an empty
            // error leaves no gap.
            .hidden(move || {
                !grouped.get() || (!has_help && err.as_ref().is_none_or(|e| e().is_empty()))
            })
            .children(help.map(help_text))
            .children(error.as_ref().map(error_text))
    });
    let above = Column::new()
        .margin(edge(zero, zero, zero, Space::Related.into()))
        .hidden(move || unlabelled || grouped.get() || columns.get())
        .children((!unlabelled).then(|| label_text(&label)));
    let below = (help.is_some() || error.is_some()).then(|| {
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
            .into()
    });
    let stretchy = is_stretchy_entry(&control);
    // The label meets a control's first baseline (§6.4); a control that
    // draws no text (a switch, a slider) has none, and centres instead.
    let line_align = if has_first_baseline(&control) {
        Align::Baseline
    } else {
        Align::Center
    };
    let control = if stretchy {
        from_zero(Column::new()).grow().child(stretch(control))
    } else {
        Column::new().child(control)
    };
    let filler = Column::new()
        .grow()
        .hidden(move || (grouped.get() && !unlabelled) || stretchy);
    let line = Row::new()
        .align(line_align)
        .child(lead)
        .child(control)
        .child(filler);

    // Hidden outside grouped rows, so the line's first baseline is the
    // control's rather than an empty spacer's.
    let strut = Column::new()
        .hidden(move || !grouped.get())
        .child(Dyn::new(move || {
            Column::new().min_height(p.row_height.get()).into()
        }));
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

    let cards = p.cards;
    let separator = (!last).then(|| {
        Column::new()
            // Inset at the leading edge, like the platforms' grouped lists.
            .child(
                Divider::new()
                    .margin(edge(Space::RowInsetHorizontal.into(), zero, zero, zero))
                    .hidden(move || stacked() || cards.get()),
            )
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
            .into()
    });
    RowCells {
        label: label_cell(&label, p),
        line: field.into(),
        below,
        separator,
    }
}
