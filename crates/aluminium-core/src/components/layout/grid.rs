//! `Grid`.

use super::{aligning_visible_edges, edit_style, ControlSizeScope};
use crate::protocol::ControlSize;
use crate::style::{Align, GridCell};
use crate::theme::{Insets, Length, Space};
use crate::view::{Column, Place, View, ViewKey};
use std::collections::HashMap;
use std::rc::Rc;

/// How wide a [`GridColumn`] is.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub enum ColumnWidth {
    /// As wide as its widest cell (a form's label column). It gives up
    /// width, down to its cells' narrowest, only when the grid is too
    /// narrow for every column's content.
    Fit,
    /// A share of the width the other columns leave: `Fill(1.0)` beside
    /// `Fill(2.0)` gets a third.
    Fill(f32),
    /// A fixed width in points.
    Points(f32),
}

/// A grid column: its width and how its cells align horizontally.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct GridColumn {
    /// The column's width.
    pub width: ColumnWidth,
    /// How the column's cells sit across it; `None` stretches them to its
    /// width. A cell can override it ([`GridItem::justify`]).
    pub align: Option<Align>,
}

impl GridColumn {
    /// A column as wide as its widest cell, its cells at its leading edge.
    pub const fn fit() -> Self {
        Self {
            width: ColumnWidth::Fit,
            align: Some(Align::Start),
        }
    }

    /// A column taking the width left over (one share), its cells
    /// stretched across it.
    pub const fn fill() -> Self {
        Self {
            width: ColumnWidth::Fill(1.0),
            align: None,
        }
    }

    /// A column of `width`.
    pub const fn new(width: ColumnWidth) -> Self {
        Self { width, align: None }
    }

    /// How the column's cells sit across it.
    pub const fn align(mut self, align: Align) -> Self {
        self.align = Some(align);
        self
    }

    /// The column's taffy track. (A [`GridCollapse::Stack`] grid's fill
    /// columns get their cells' minimum as the track's minimum during
    /// layout, while the grid keeps its columns.)
    pub(crate) fn track(&self) -> taffy::GridTemplateComponent<String> {
        use taffy::prelude::*;
        let track: TrackSizingFunction = match self.width {
            ColumnWidth::Fit => minmax(min_content(), max_content()),
            ColumnWidth::Fill(share) => minmax(length(0.0_f32), fr(share.max(0.0))),
            ColumnWidth::Points(points) => length(points.max(0.0)),
        };
        taffy::GridTemplateComponent::Single(track)
    }
}

/// What a [`Grid`] does when it is narrower than its columns need.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub enum GridCollapse {
    /// Keep the columns; cells shrink and may overflow.
    #[default]
    Never,
    /// Lay the cells out as one column, in row-major order, while the
    /// grid's own width is less than its columns' minimum widths plus the
    /// gaps between them; back to columns when it is wide enough. While it
    /// has columns, a [`ColumnWidth::Fill`] column is never narrower than
    /// its cells' minimum width. The
    /// decision uses the grid's width, not the window's, and no widget is
    /// created or destroyed either way. A cell spanning rows takes a
    /// stacked row of its own like any other; a [`GridItem::behind`] cell
    /// (a section background) spans the stacked rows of the rows it
    /// covers.
    Stack,
}

/// The props of a [`Grid`].
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub struct GridProps {
    /// The columns, leading to trailing.
    pub columns: Vec<GridColumn>,
    /// The gap between rows.
    pub row_spacing: Length,
    /// The gap between columns.
    pub column_spacing: Length,
    /// Padding inside the grid, around its cells; `None` for none. Tokens
    /// resolve against the theme in scope.
    pub padding: Option<Insets>,
    /// How cells sit in their row: [`Align::Baseline`] (the default) lines
    /// up their first baselines; a cell can override it
    /// ([`GridItem::align`]).
    pub align: Align,
    /// The control size the grid's controls inherit (see
    /// [`ControlSizeScope`]); `None` leaves them as they are.
    pub control_size: Option<ControlSize>,
    /// What the grid does when it is too narrow for its columns.
    pub collapse: GridCollapse,
}

impl Default for GridProps {
    fn default() -> Self {
        Self {
            columns: vec![GridColumn::fit(), GridColumn::fill()],
            row_spacing: Length::Space(Space::Control, 1.0),
            column_spacing: Length::Space(Space::Control, 1.0),
            padding: None,
            align: Align::Baseline,
            control_size: None,
            collapse: GridCollapse::Never,
        }
    }
}

/// One cell's content and how it sits in its cell.
pub struct GridItem {
    /// The `content` slot.
    pub content: View,
    /// How many columns the cell spans (at least one).
    pub span: u16,
    /// How many rows the cell spans, from its own down (at least one). A
    /// spanning cell shares the rows below with their own cells, so it can
    /// sit behind them (a section's background); it stays out of their
    /// baseline alignment.
    pub row_span: u16,
    /// The cell lies behind the cells after it: they start at its column
    /// rather than after it, and are drawn above it (a background).
    pub behind: bool,
    /// Horizontal alignment in the cell, overriding the column's.
    pub justify: Option<Align>,
    /// Vertical alignment in the row, overriding the grid's.
    pub align: Option<Align>,
}

impl GridItem {
    /// A one-column cell holding `content`.
    pub fn new(content: impl Into<View>) -> Self {
        Self {
            content: content.into(),
            span: 1,
            row_span: 1,
            behind: false,
            justify: None,
            align: None,
        }
    }

    /// Tell this cell from the others of its row by `key`: see
    /// [`View::key`].
    pub fn key(mut self, key: impl Into<ViewKey>) -> Self {
        self.content = self.content.key(key);
        self
    }

    /// This cell at `place` in a grid whose cells all have theirs
    /// ([`Grid::placed`]).
    pub(crate) fn at(mut self, place: Rc<Place>) -> Self {
        self.content = self.content.at(place);
        self
    }

    /// Span `columns` columns.
    pub fn span(mut self, columns: u16) -> Self {
        self.span = columns.max(1);
        self
    }

    /// Span `rows` rows, from this cell's down. Cells the rows below place
    /// in the same columns overlap it, drawn after it (above).
    pub fn row_span(mut self, rows: u16) -> Self {
        self.row_span = rows.max(1);
        self
    }

    /// Lie behind the cells after it (see [`GridItem::behind`]): with
    /// [`GridItem::span`] and [`GridItem::row_span`], a background for a
    /// block of cells, such as a form section's group surface. A `Surface`
    /// cell becomes a backdrop (`Prop::Backdrop`, hidden from assistive
    /// technology), so every backend draws it below the cells over it. It
    /// fills its area (stretched both ways, out of the row's baseline
    /// alignment) unless [`justify`](Self::justify) or
    /// [`align`](Self::align) say otherwise, and a stacked grid keeps it
    /// behind the same cells.
    pub fn behind(mut self) -> Self {
        self.behind = true;
        self.content = mark_backdrop(self.content);
        self
    }

    /// Horizontal alignment in the cell.
    pub fn justify(mut self, justify: Align) -> Self {
        self.justify = Some(justify);
        self
    }

    /// Vertical alignment in the row.
    pub fn align(mut self, align: Align) -> Self {
        self.align = Some(align);
        self
    }
}

/// `view` as a cell that lies in the cell before it, taking no column.
/// Stacked, it follows that cell on a row of its own like any other, so an
/// empty one is a gap that only a stacked grid has. The mark is on the
/// content, so [`GridItem`] stays plain data.
pub(crate) fn sharing_cell(mut view: View) -> View {
    if let crate::view::ViewNode::Element(el) = &mut view.node {
        el.style.semantics_mut().shares_cell = true;
    }
    view
}

/// Whether `view` is a [`sharing_cell`].
fn shares_cell(view: &View) -> bool {
    match &view.node {
        crate::view::ViewNode::Element(el) => el.style.semantics().is_some_and(|s| s.shares_cell),
        _ => false,
    }
}

/// `view` as a backdrop, if it is a `Surface`.
fn mark_backdrop(mut view: View) -> View {
    if let crate::view::ViewNode::Element(el) = &mut view.laid_out().node {
        let marked = el
            .props
            .iter()
            .any(|p| matches!(p, crate::protocol::Prop::Backdrop(_)));
        if el.kind == crate::view::ElementKind::Surface && !marked {
            el.push_static_prop(crate::protocol::Prop::Backdrop(true));
            el.push_static_prop(crate::protocol::Prop::AccessibilityHidden(true));
        }
    }
    view
}

impl<V: Into<View>> From<V> for GridItem {
    fn from(content: V) -> Self {
        GridItem::new(content)
    }
}

/// Rows and columns with shared column widths, on the layout engine's CSS
/// grid: every cell in a column has the column's width, so a form's labels
/// line up in a column as wide as the widest of them and its controls share
/// a leading edge. Gaps are [`Space::Control`] unless set, and each row
/// aligns its cells' first baselines.
///
/// Rows are added whole with [`Grid::row`]; a row with fewer cells than
/// there are columns leaves the rest of it empty.
///
/// When the grid is built again with other rows, a row added with
/// [`Grid::keyed_row`] keeps its widgets (and the text and focus in them)
/// wherever it is now. The others are matched in order, which keeps the
/// ones around a change; where rows of the same cells come and go, or
/// change places, give them keys. A row's text is never taken for its key:
/// it is often data that several rows have.
///
/// ```
/// use aluminium_core::prelude::*;
/// use aluminium_core::components::layout::{Grid, GridColumn, GridItem};
/// let form: View = Grid::new()
///     .columns([GridColumn::fit().align(Align::End), GridColumn::fill()])
///     .row([GridItem::new(Text::new("Name:")), GridItem::new(TextInput::new())])
///     .row([GridItem::new(Text::new("Email address:")), GridItem::new(TextInput::new())])
///     .row([GridItem::new(Checkbox::new("Subscribe")).span(2)])
///     .into();
/// ```
pub struct Grid {
    /// The grid's props.
    pub props: GridProps,
    /// The `cells` slot: rows of cells, in order.
    pub rows: Vec<Vec<GridItem>>,
    /// The keys of the rows that have one, by their index.
    keys: HashMap<usize, ViewKey>,
    /// See [`Grid::placed`].
    placed: bool,
}

impl Grid {
    /// An empty grid with the default props: a fitted column, then a
    /// filling one.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::with_props(GridProps::default())
    }

    /// An empty grid with `props`.
    pub fn with_props(props: GridProps) -> Self {
        Self {
            props,
            rows: Vec::new(),
            keys: HashMap::new(),
            placed: false,
        }
    }

    /// The columns, leading to trailing.
    pub fn columns(mut self, columns: impl IntoIterator<Item = GridColumn>) -> Self {
        self.props.columns = columns.into_iter().collect();
        self
    }

    /// The gap between rows and between columns: a [`Space`] or points.
    pub fn gap(mut self, gap: impl Into<Length>) -> Self {
        let gap = gap.into();
        self.props.row_spacing = gap;
        self.props.column_spacing = gap;
        self
    }

    /// The gap between rows.
    pub fn row_gap(mut self, gap: impl Into<Length>) -> Self {
        self.props.row_spacing = gap.into();
        self
    }

    /// The gap between columns.
    pub fn column_gap(mut self, gap: impl Into<Length>) -> Self {
        self.props.column_spacing = gap.into();
        self
    }

    /// Another name for [`gap`](Self::gap).
    pub fn spacing(self, spacing: impl Into<Length>) -> Self {
        self.gap(spacing)
    }

    /// Another name for [`row_gap`](Self::row_gap).
    pub fn row_spacing(self, spacing: impl Into<Length>) -> Self {
        self.row_gap(spacing)
    }

    /// Another name for [`column_gap`](Self::column_gap).
    pub fn column_spacing(self, spacing: impl Into<Length>) -> Self {
        self.column_gap(spacing)
    }

    /// How cells sit in their row.
    pub fn align(mut self, align: Align) -> Self {
        self.props.align = align;
        self
    }

    /// Padding around the cells: a [`Space`], an [`Insets`], points, or a
    /// `(horizontal, vertical)` pair. Tokens follow the theme.
    pub fn padding(mut self, padding: impl Into<Insets>) -> Self {
        self.props.padding = Some(padding.into());
        self
    }

    /// The control size the grid's controls inherit.
    pub fn control_size(mut self, size: ControlSize) -> Self {
        self.props.control_size = Some(size);
        self
    }

    /// What the grid does when it is too narrow for its columns: with
    /// [`GridCollapse::Stack`] its cells become one column.
    pub fn collapse(mut self, collapse: GridCollapse) -> Self {
        self.props.collapse = collapse;
        self
    }

    /// Append a row of cells.
    pub fn row(mut self, cells: impl IntoIterator<Item = impl Into<GridItem>>) -> Self {
        self.rows.push(cells.into_iter().map(Into::into).collect());
        self
    }

    /// Append a row of cells known by `key` among the grid's rows, as a
    /// view is among its siblings ([`View::key`]): the cells keep their
    /// widgets while the row moves, or others come and go around it.
    ///
    /// ```
    /// use aluminium_core::prelude::*;
    /// use aluminium_core::components::layout::{Grid, GridItem};
    /// let mut grid = Grid::new();
    /// for (id, name) in [(1, "Ada"), (2, "Grace")] {
    ///     let cells = [GridItem::new(Text::new(name)), GridItem::new(TextInput::new())];
    ///     grid = grid.keyed_row(id, cells);
    /// }
    /// ```
    pub fn keyed_row(
        mut self,
        key: impl Into<ViewKey>,
        cells: impl IntoIterator<Item = impl Into<GridItem>>,
    ) -> Self {
        self.keys.insert(self.rows.len(), key.into());
        self.row(cells)
    }

    /// The cells say themselves where they are, or are told apart without
    /// their rows (an ops client's, which may move from row to row).
    pub(crate) fn placed(mut self) -> Self {
        self.placed = true;
        self
    }
}

/// `cell` as one of the cells of `row`, by its own key if it has one.
fn in_row(cell: View, row: &Rc<Place>) -> View {
    // The app's goes along by itself (`View::at`).
    let key = cell.place.as_ref().and_then(|place| place.key.clone());
    let key = key.filter(|key| !key.is_the_apps());
    cell.at(Place::new(Some(row), key, None))
}

impl From<Grid> for View {
    fn from(grid: Grid) -> View {
        let Grid {
            props,
            rows,
            mut keys,
            placed,
        } = grid;
        let mut cells = Vec::new();
        for (row, items) in rows.into_iter().enumerate() {
            let place = (!placed).then(|| Place::new(None, keys.remove(&row), None));
            let row = u16::try_from(row).unwrap_or(u16::MAX);
            let mut column = 0u16;
            let mut before = 0u16;
            for item in items {
                let next = column;
                let sharing = shares_cell(&item.content);
                if sharing {
                    column = before;
                }
                // A cell behind others is a background: it fills its area
                // unless told otherwise, rather than taking the column's
                // alignment or the row's baseline.
                let stretch = item.behind.then_some(Align::Stretch);
                let justify = item
                    .justify
                    .or(stretch)
                    .or_else(|| props.columns.get(usize::from(column)).and_then(|c| c.align));
                let cell = GridCell {
                    row,
                    column,
                    span: item.span,
                    row_span: item.row_span,
                    justify,
                    behind: item.behind,
                };
                let align = item.align.or(stretch);
                let content = match &place {
                    Some(row) => in_row(item.content, row),
                    None => item.content,
                };
                cells.push(edit_style(content, move |s| {
                    s.semantics_mut().cell = Some(cell);
                    s.semantics_mut().shares_cell = false;
                    if let Some(align) = align {
                        s.align_self = Some(align);
                    }
                }));
                if sharing {
                    column = next;
                } else if !item.behind {
                    before = column;
                    column = column.saturating_add(item.span);
                }
            }
        }
        let columns = props.columns;
        let collapse = props.collapse;
        let row_spacing = props.row_spacing;
        let mut container = Column::new()
            .gap(props.column_spacing)
            .align(props.align)
            .children(cells);
        if let Some(padding) = props.padding {
            container = container.padding(padding);
        }
        let view = edit_style(aligning_visible_edges(container.into()), move |s| {
            s.grid_mut().columns = columns.clone();
            s.grid_mut().collapse = collapse;
            s.set_row_gap(row_spacing);
        });
        match props.control_size {
            Some(size) => ControlSizeScope::new(size, view).into(),
            None => view,
        }
    }
}
