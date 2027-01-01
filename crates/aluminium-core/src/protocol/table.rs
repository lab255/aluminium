//! The table's vocabulary (`WAVE6.md` §2.1, protocol version 16): row and
//! column identity, the model, row content, edits and the anchor, the
//! selection's intents and the look a themed table is drawn with.
//!
//! `WidgetKind::Table` and its props, mutations and events are declared in
//! [`protocol`](super); this module holds the types they carry. A list is
//! a table with one column and no header. See "Tables" in
//! `docs/BACKEND_CONTRACT.md` for what a backend does with them.

use super::{ColorValue, Icon, TextAlign, Truncation, WidgetId};

/// A row's identity: one per key, allocated by the core, never reused. A
/// move, a sort, a filter that keeps the key and a reset that keeps the key
/// all keep the id; a key that is removed and added again gets a new one.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct RowId(pub u64);

/// A column's identity within its table, from the core.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct ColumnId(pub u32);

/// `count` rows from index `first`, at some revision of the model.
///
/// A model holds at most `u32::MAX` rows, so a range ends at or before
/// `u32::MAX`: [`RowRange::new`] refuses one that would not, and a range
/// decoded from the wire that breaks the rule is a core bug (it panics in
/// the headless reference; native backends log and ignore the message).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct RowRange {
    pub first: u32,
    pub count: u32,
}

impl RowRange {
    /// The range, unless it would end past `u32::MAX`.
    pub const fn new(first: u32, count: u32) -> Option<Self> {
        match first.checked_add(count) {
            Some(_) => Some(Self { first, count }),
            None => None,
        }
    }

    /// One past the last row; `None` for a range that breaks the rule
    /// above (only a decoded one can).
    pub const fn end(self) -> Option<u32> {
        self.first.checked_add(self.count)
    }

    /// Whether row `index` is in the range. Total: widened arithmetic,
    /// so it is right even for a range that breaks the rule.
    pub const fn contains(self, index: u32) -> bool {
        index >= self.first && (index as u64) < self.first as u64 + self.count as u64
    }
}

/// A row by position and, where the backend holds it, by id. `id` is
/// `None` only for a row the backend does not hold.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct RowRef {
    pub index: u32,
    pub id: Option<RowId>,
}

impl RowRef {
    pub const fn new(index: u32, id: Option<RowId>) -> Self {
        Self { index, id }
    }
}

/// One cell's hosted content: the native home of the core widgets an app
/// puts in a cell (`NativeParent::TableCell`). `mount` counts up each time
/// the core builds that cell's content anew.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct CellKey {
    pub table: WidgetId,
    pub row: RowId,
    pub column: ColumnId,
    pub mount: u32,
}

impl CellKey {
    pub const fn new(table: WidgetId, row: RowId, column: ColumnId, mount: u32) -> Self {
        Self {
            table,
            row,
            column,
            mount,
        }
    }
}

/// Which control assistive technology sees.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum TableSemantics {
    /// A list: one column, rows are list items.
    #[default]
    List,
    /// A table: rows of cells under column headers.
    Table,
}

/// How many rows the user can select.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum TableSelection {
    /// None: a click is still reported (empty ranges, the row as `lead`),
    /// so the core knows which row Return activates.
    #[default]
    None,
    Single,
    Multiple,
}

/// What activates a row with the pointer. Resolved by the core from the
/// app's choice and the platform's convention.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum RowActivation {
    #[default]
    DoubleClick,
    SingleClick,
}

/// The table's place in the window's design.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum TableStyle {
    /// In content.
    #[default]
    Plain,
    /// A sidebar's source list.
    Sidebar,
    /// Filling a pane, edge to edge.
    Pane,
}

/// How rows are told apart. Resolved by the core.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum RowSeparators {
    #[default]
    None,
    Lines,
    /// Alternating row backgrounds.
    Alternating,
}

/// The direction of a sort.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum SortDirection {
    #[default]
    Ascending,
    Descending,
}

/// The column the rows are sorted by, and how. Sorting happens in the
/// core; the backend only shows the mark.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct TableSort {
    pub column: ColumnId,
    pub direction: SortDirection,
}

impl TableSort {
    pub const fn new(column: ColumnId, direction: SortDirection) -> Self {
        Self { column, direction }
    }
}

/// One column of a [`TableModel`].
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct TableColumnSpec {
    pub id: ColumnId,
    pub title: String,
    pub width: f32,
    pub min: f32,
    pub max: Option<f32>,
    pub align: TextAlign,
    pub resizable: bool,
    pub sortable: bool,
}

impl TableColumnSpec {
    /// A resizable, unsortable, leading-aligned column `width` points wide
    /// with no maximum and a minimum of 0.
    pub fn new(id: ColumnId, title: impl Into<String>, width: f32) -> Self {
        Self {
            id,
            title: title.into(),
            width,
            min: 0.0,
            max: None,
            align: TextAlign::Start,
            resizable: true,
            sortable: false,
        }
    }
}

/// Everything about a table but its rows: [`Prop::TableModel`](super::Prop::TableModel),
/// resent whole on any change.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct TableModel {
    pub semantics: TableSemantics,
    /// Never empty; a list has one.
    pub columns: Vec<TableColumnSpec>,
    pub header: bool,
    /// All columns or none: GTK has one switch.
    pub reorderable_columns: bool,
    pub selection: TableSelection,
    pub activation: RowActivation,
    pub style: TableStyle,
    pub separators: RowSeparators,
    /// The estimate, for a row whose height is not known.
    pub row_height: f32,
    pub row_gap: f32,
    pub sort: Option<TableSort>,
}

impl TableModel {
    /// A list: one column, no header, no selection, `row_height` as the
    /// estimate.
    pub fn new(columns: Vec<TableColumnSpec>, row_height: f32) -> Self {
        Self {
            semantics: TableSemantics::List,
            columns,
            header: false,
            reorderable_columns: false,
            selection: TableSelection::None,
            activation: RowActivation::DoubleClick,
            style: TableStyle::Plain,
            separators: RowSeparators::None,
            row_height,
            row_gap: 0.0,
            sort: None,
        }
    }
}

/// A cell's icon.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum TableIcon {
    Icon(Icon),
    /// A platform symbol by name (an SF Symbol, an icon theme name).
    Symbol(String),
}

/// A cell's text emphasis.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum CellTone {
    #[default]
    Primary,
    Secondary,
}

/// Where a hosted view sits in its cell.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum HostedPlacement {
    /// After the cell's text, at its trailing edge.
    #[default]
    Trailing,
    /// The whole cell; the cell has no text of its own.
    Fill,
}

/// A cell that hosts core widgets: their host's size and place. The
/// widgets arrive as `Create`s under `NativeParent::TableCell` with the
/// same `mount`, after the row's `PutRows`.
#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct HostedCell {
    pub mount: u32,
    pub width: f32,
    pub height: f32,
    pub placement: HostedPlacement,
}

impl HostedCell {
    pub const fn new(mount: u32, width: f32, height: f32, placement: HostedPlacement) -> Self {
        Self {
            mount,
            width,
            height,
            placement,
        }
    }
}

/// One cell of a [`TableRow`]: data the backend draws natively.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct TableCell {
    /// The title; empty for none.
    pub text: String,
    /// The second line; empty for none.
    pub detail: String,
    /// At least 1.
    pub text_lines: u8,
    /// At least 1.
    pub detail_lines: u8,
    /// Resolved: `None`, `End` or `Middle`.
    pub truncation: Truncation,
    pub detail_truncation: Truncation,
    pub icon: Option<TableIcon>,
    /// Tabular digits.
    pub digits: bool,
    pub tone: CellTone,
    pub hosted: Option<HostedCell>,
}

impl TableCell {
    /// One line of primary text, cut at the end.
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            detail: String::new(),
            text_lines: 1,
            detail_lines: 1,
            truncation: Truncation::End,
            detail_truncation: Truncation::End,
            icon: None,
            digits: false,
            tone: CellTone::Primary,
            hosted: None,
        }
    }
}

/// One row's content, with its exact height from the core.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct TableRow {
    pub id: RowId,
    pub index: u32,
    /// Exact, measured by the core.
    pub height: f32,
    pub enabled: bool,
    /// One per column, in column order.
    pub cells: Vec<TableCell>,
    /// Accessibility: the row's name, help and identifier.
    pub label: String,
    pub help: String,
    pub identifier: String,
}

impl TableRow {
    /// An enabled row with no accessibility text of its own.
    pub fn new(id: RowId, index: u32, height: f32, cells: Vec<TableCell>) -> Self {
        Self {
            id,
            index,
            height,
            enabled: true,
            cells,
            label: String::new(),
            help: String::new(),
            identifier: String::new(),
        }
    }
}

/// One edit of the row model, carried by `Mutation::EditRows`. Each raises
/// the model's revision by one. The backend shifts what it holds (rows,
/// heights, selection) as the headless reference defines.
#[derive(Clone, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum RowEdit {
    /// Remove `removed` rows at `at`, then insert `inserted` rows there.
    Splice {
        at: u32,
        removed: u32,
        inserted: u32,
    },
    /// Move `count` rows from `from` to `to`, which counts after the
    /// removal.
    Move { from: u32, count: u32, to: u32 },
    /// `count` rows, all new but those in `held`: the new index of every
    /// held row that stays. A reset cannot be mapped through.
    Reset { count: u32, held: Vec<(RowId, u32)> },
}

/// What stays in place across one edit. By default (`KeepTop`) the anchor
/// is the topmost row in view, at its distance from the viewport's top.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum AnchorRule {
    #[default]
    KeepTop,
    /// Keep this row in place; if it is not held, `KeepTop`.
    KeepRow(RowId),
    /// Keep the plain scroll offset.
    KeepOffset,
    /// Go to the start.
    Start,
    /// Go to the start only if the view was there.
    StartIfAtStart,
}

/// Where `Mutation::ScrollToRow` puts its row.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum RowAlign {
    /// The least scroll that shows it.
    #[default]
    Nearest,
    Start,
    Center,
    End,
}

/// A key's step for the selection (`SelectIntent::Move`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum RowStep {
    Up,
    Down,
    /// Page Up, with the rows a page holds.
    PageUp(u32),
    PageDown(u32),
    Home,
    End,
}

/// What a key asked of the selection. The core's `SelectionModel` decides,
/// since only it knows which unbuilt rows are enabled.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum SelectIntent {
    /// Select All.
    All,
    /// Move the lead, extending the selection with Shift.
    Move { step: RowStep, extend: bool },
    /// Toggle the lead row (Ctrl-Space, ⌘-click by keyboard).
    ToggleLead,
}

/// The rows an activation names, as they were at the key press or click.
#[derive(Clone, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum ActivationTargets {
    Row(RowRef),
    /// Several rows, at the event's revision.
    Ranges(Vec<RowRange>),
}

/// What `Event::LocateRow` looks for.
#[derive(Clone, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum RowQuery {
    Id(RowId),
    /// The first row after `after` (from the first row when `None`) whose
    /// name equals the whole text.
    Name {
        text: String,
        after: Option<RowId>,
    },
    /// The same, by accessibility identifier.
    Identifier {
        text: String,
        after: Option<RowId>,
    },
}

/// One row state's colours in a [`TableLook`].
#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct RowLook {
    pub background: ColorValue,
    /// The title's colour.
    pub title: ColorValue,
    /// The detail's colour.
    pub detail: ColorValue,
}

impl RowLook {
    pub fn new(
        background: impl Into<ColorValue>,
        title: impl Into<ColorValue>,
        detail: impl Into<ColorValue>,
    ) -> Self {
        Self {
            background: background.into(),
            title: title.into(),
            detail: detail.into(),
        }
    }
}

/// How a themed table is drawn: resolved colours, radii and border widths,
/// [`Prop::TableLook`](super::Prop::TableLook). The core sends it whenever
/// the theme in scope is not the platform's own preset, and always on
/// Win32, whose backend draws its rows; `None` means the platform's own look
/// ([`PlatformMetrics::own_table_look`](crate::metrics::PlatformMetrics::own_table_look)).
#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct TableLook {
    /// Behind the rows.
    pub background: ColorValue,
    /// The header: its background, its titles, and its marks (the sort
    /// arrow) as `detail`.
    pub header: RowLook,
    pub row: RowLook,
    pub hovered: RowLook,
    pub selected: RowLook,
    /// A selected row while the table does not have the focus.
    pub selected_unfocused: RowLook,
    pub disabled: RowLook,
    /// Every other row, with `RowSeparators::Alternating`: its background
    /// and both text colours.
    pub alternate: RowLook,
    /// The line between rows, with `RowSeparators::Lines`, and under the
    /// header.
    pub separator: ColorValue,
    pub separator_width: f32,
    /// The table's outer border.
    pub border: ColorValue,
    pub border_width: f32,
    /// The table's corners.
    pub corner_radius: f32,
    /// A row's selection and hover highlight's corners.
    pub row_radius: f32,
}

impl TableLook {
    /// A look with `row` for every row state and the header, `background`
    /// behind and between them, and no lines, border or radii.
    pub fn new(background: impl Into<ColorValue>, row: RowLook) -> Self {
        let background = background.into();
        Self {
            background,
            header: row,
            row,
            hovered: row,
            selected: row,
            selected_unfocused: row,
            disabled: row,
            alternate: row,
            separator: background,
            separator_width: 0.0,
            border: background,
            border_width: 0.0,
            corner_radius: 0.0,
            row_radius: 0.0,
        }
    }
}
