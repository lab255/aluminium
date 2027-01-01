//! `Table`, and the native rows both it and a `List` that builds only the
//! visible rows stand on (`WAVE6.md` §3).
//!
//! A table is keyed rows of cells under column headers. Its text cells are
//! data the backend draws natively; a view the app puts in a cell
//! ([`Cell::view`]) is a core widget hosted in it. It builds only the rows
//! on screen and a few around them ([`BuildRows::Visible`], the default
//! for a table), so it scales to a million rows; the rows core
//! ([`crate::rows`]) keeps the keys, the selection and what the backend
//! holds.
//!
//! Without [`Capabilities::tables`](crate::Capabilities::tables) a table
//! is a composed grid in a scroll view (header buttons, the same cells as
//! labels) that builds every row; a `List` is today's composed list.

use super::list::{RowIcon, Selection, SelectionMode};
use super::slot::{self, Slot};
use crate::controls::Model;
use crate::protocol::{
    AccessibilityActions, ColumnId, Event, Mutation, Prop, RowAlign, RowEdit, RowRange,
    SortDirection, TableCell, TableColumnSpec, TableIcon, TableModel, TableSemantics, TableSort,
    TextAlign, Truncation, WidgetId,
};
use crate::reactive::{effect, memo, signal, untrack, Memo, Signal};
use crate::rows::{Info, Out, Overscan, RowContent, RowSource, RowStore, RowsCore};
use crate::runtime::{held, FocusHandle, OwnerReply, WidgetOwner};
use crate::theme::{use_theme, Length, Space, TextRole};
use crate::view::presentation::Collection;
use crate::view::{Element, ElementKind, Menu, View, ViewNode};
use std::borrow::Cow;
use std::cell::{Cell as StdCell, RefCell};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::ops::Range;
use std::rc::{Rc, Weak};

// ---------------------------------------------------------------------------
// Options (§3.3)

/// Which rows a list or table builds.
#[doc(alias = "virtualization")]
#[doc(alias = "virtualisation")]
#[doc(alias = "virtualized")]
#[doc(alias = "virtualised")]
#[doc(alias = "lazy")]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum BuildRows {
    /// Every row, when the list is mounted. State inside a row lasts as
    /// long as the row.
    All,
    /// The rows on screen and a few around them, as the user scrolls.
    Visible,
}

/// What the rows core knows of a row nobody has built: whether it is
/// enabled, and its text for type-to-select and search. Cheap to make;
/// see [`List::row_info`](super::List::row_info).
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct RowInfo<'a> {
    pub search: Cow<'a, str>,
    pub enabled: bool,
}

impl<'a> RowInfo<'a> {
    /// An enabled row found by `search`.
    pub fn new(search: impl Into<Cow<'a, str>>) -> Self {
        Self {
            search: search.into(),
            enabled: true,
        }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// How tall rows are.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub enum RowHeight {
    /// The platform's row height or the row's text lines, whichever is
    /// taller.
    #[default]
    Automatic,
    /// The first row's height for every row.
    Uniform,
    /// This height for every row.
    Fixed(Length),
}

/// What activates a row with the pointer. Return always activates when
/// there is an `on_activate`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum Activation {
    /// A double click.
    #[default]
    Automatic,
    SingleClick,
    DoubleClick,
}

/// How rows are told apart.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum Separators {
    /// On a `List`, none. On a `Table`, none on macOS and Windows and lines
    /// on GNOME.
    #[default]
    Automatic,
    None,
    Lines,
    Alternating,
}

/// What stays in place after a sort or a filter.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum AfterReorder {
    /// The lead row stays where it was on screen if it can.
    #[default]
    KeepLead,
    /// The scroll offset stays.
    KeepOffset,
    /// Back to the first row.
    ScrollToTop,
}

/// What rows added above the viewport do.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum Insertion {
    /// The rows on screen do not move.
    #[default]
    KeepVisible,
    /// While the list is scrolled to its top, it stays there and shows
    /// the new rows.
    StayAtStart,
}

/// Who sorts the rows.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum SortMode {
    /// A click on a column with `sort_by` sorts the rows: ascending, then
    /// descending. Ties keep their order.
    #[default]
    Builtin,
    /// Only the sort signal changes; the app sorts its items.
    App,
}

/// The column the rows are sorted by, and how.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub struct SortOrder {
    /// The column's id (`TableColumn::new`'s first argument).
    pub column: String,
    pub direction: SortDirection,
}

impl SortOrder {
    pub fn new(column: impl Into<String>, direction: SortDirection) -> Self {
        Self {
            column: column.into(),
            direction,
        }
    }

    pub fn ascending(column: impl Into<String>) -> Self {
        Self::new(column, SortDirection::Ascending)
    }

    pub fn descending(column: impl Into<String>) -> Self {
        Self::new(column, SortDirection::Descending)
    }
}

/// Column widths and order, as plain data an app may store and give back
/// ([`Table::layout`]).
#[derive(Clone, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct TableLayout {
    /// Each resized column's width, by column id. A `min` and `max` the app
    /// gives a flexible column hold for it.
    pub widths: Vec<(String, f32)>,
    /// The columns' order, by id; empty for the declared order.
    pub order: Vec<String>,
}

/// The strings a list or table speaks, for localising.
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct TableStrings {
    /// Announced after a sort: `{column}` is the column's title.
    pub sorted_ascending: String,
    pub sorted_descending: String,
}

impl Default for TableStrings {
    fn default() -> Self {
        Self {
            sorted_ascending: "Sorted by {column}, ascending".into(),
            sorted_descending: "Sorted by {column}, descending".into(),
        }
    }
}

impl TableStrings {
    /// What a sort by `column` in `direction` announces.
    pub fn sorted(&self, column: &str, direction: SortDirection) -> String {
        let pattern = match direction {
            SortDirection::Descending => &self.sorted_descending,
            _ => &self.sorted_ascending,
        };
        pattern.replace("{column}", column)
    }
}

/// A column's width.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub enum TableColumnWidth {
    /// As wide as its header and the rows built so far; it only grows.
    Fit,
    /// This width.
    Fixed(Length),
    /// Between `min` and `max`, sharing the width left with the other
    /// flexible columns: each has its `ideal` width and an equal part of
    /// what the table has beyond that, or gives up a part of what it lacks,
    /// so the columns end at the table's edge. A table too narrow for every
    /// `min` scrolls sideways. `None` for each takes it from the content:
    /// `min` fits the title and the sort mark, and `ideal` is twice that.
    /// That `min` is a default and no bound: an `ideal` or `max` given here,
    /// and a width in the [`TableLayout`], win over it. A `min` given here
    /// wins over all of them.
    ///
    /// A width the user gives a column stays until the layout forgets it
    /// ([`Table::layout`]); the flexible columns after it make up the
    /// difference, then those before it if the last column would end up
    /// outside the table.
    Flexible {
        min: Option<Length>,
        ideal: Option<Length>,
        max: Option<Length>,
    },
}

impl TableColumnWidth {
    /// Flexible, every bound from the content.
    pub const fn flexible() -> Self {
        TableColumnWidth::Flexible {
            min: None,
            ideal: None,
            max: None,
        }
    }
}

impl Default for TableColumnWidth {
    fn default() -> Self {
        Self::flexible()
    }
}

// ---------------------------------------------------------------------------
// Scrolling from code

struct HandleState<K> {
    /// Scroll requests made before the table was mounted, or between.
    target: RefCell<Option<Weak<dyn HandleTarget<K>>>>,
    visible: Signal<Range<usize>>,
}

pub(crate) trait HandleTarget<K> {
    fn scroll_to(&self, key: &K, align: RowAlign) -> bool;

    /// The rows are of something else from now on, whatever their keys say:
    /// no row keeps a view of what it was. Rows that are all built anew when
    /// they change have none.
    fn of_another(&self) {}
}

/// Scrolls a list or table from code and reports the rows in view.
///
/// ```
/// use aluminium_core::prelude::*;
/// use aluminium_core::components::content::{BuildRows, List, ListRow, RowsHandle};
/// use aluminium_core::protocol::RowAlign;
///
/// let handle = RowsHandle::new();
/// let list: View = List::new(|| (0..10_000u32).collect(), |n| *n, |n| ListRow::new(n.to_string()))
///     .build_rows(BuildRows::Visible)
///     .handle(&handle)
///     .into();
/// handle.scroll_to(&5_000, RowAlign::Center);
/// ```
pub struct RowsHandle<K: 'static>(Rc<HandleState<K>>);

impl<K: 'static> Clone for RowsHandle<K> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<K: 'static> Default for RowsHandle<K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: 'static> RowsHandle<K> {
    pub fn new() -> Self {
        Self(Rc::new(HandleState {
            target: RefCell::new(None),
            visible: signal(0..0),
        }))
    }

    /// Scroll so the row of `key` shows, aligned as `align` says. A list
    /// that builds every row brings it into view (`Nearest`). Returns
    /// whether the row is in a mounted list.
    ///
    /// Called while a scope is built
    /// ([`ThemeScope::new_with`](crate::ThemeScope::new_with)), it is done at the
    /// scope's turn, after the views in front of it are mounted, and `true`
    /// only means that it was taken.
    pub fn scroll_to(&self, key: &K, align: RowAlign) -> bool
    where
        K: Clone,
    {
        if held::early() {
            let (rows, key) = (self.clone(), key.clone());
            held::hold(move || {
                rows.scroll_to(&key, align);
            });
            return true;
        }
        let target = self.0.target.borrow().as_ref().and_then(Weak::upgrade);
        target.is_some_and(|t| t.scroll_to(key, align))
    }

    /// The rows in view, as indexes; the whole list where every row is
    /// built. While something is built, those from before the rebuild; what
    /// reads them runs again when they change.
    pub fn visible_rows(&self) -> Memo<Range<usize>> {
        let visible = self.0.visible;
        memo(move || visible.get())
    }

    /// See [`HandleTarget::of_another`].
    pub(crate) fn of_another(&self) {
        let target = self.0.target.borrow().as_ref().and_then(Weak::upgrade);
        if let Some(target) = target {
            target.of_another();
        }
    }

    pub(crate) fn attach(&self, target: Weak<dyn HandleTarget<K>>) {
        *self.0.target.borrow_mut() = Some(target);
    }

    pub(crate) fn set_visible(&self, rows: Range<usize>) {
        if self.0.visible.get_untracked() != rows {
            self.0.visible.set(rows);
        }
    }
}

// ---------------------------------------------------------------------------
// Cells and columns

/// One cell of a [`Table`]: text the backend draws, or a view.
#[derive(Clone)]
pub struct Cell {
    pub props: CellProps,
    /// A view hosted in the cell (`Cell::view`).
    view: Option<Rc<dyn Fn() -> View>>,
}

/// A cell as plain data (rule 10).
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub struct CellProps {
    pub text: String,
    pub detail: String,
    pub icon: Option<RowIcon>,
    /// The most lines of the text and the detail; at least 1.
    pub lines: u8,
    pub detail_lines: u8,
    pub truncation: Truncation,
    /// Tabular digits, aligned at the trailing edge.
    pub digits: bool,
    pub secondary: bool,
}

impl Default for CellProps {
    fn default() -> Self {
        Self {
            text: String::new(),
            detail: String::new(),
            icon: None,
            lines: 1,
            detail_lines: 1,
            truncation: Truncation::End,
            digits: false,
            secondary: false,
        }
    }
}

impl Cell {
    /// A text cell.
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            props: CellProps {
                text: text.into(),
                ..CellProps::default()
            },
            view: None,
        }
    }

    /// A number: tabular digits, at the trailing edge.
    pub fn number(text: impl Into<String>) -> Self {
        let mut cell = Self::text(text);
        cell.props.digits = true;
        cell
    }

    /// A view hosted in the cell: any core widget. It keeps its row built
    /// while it has the focus, marked text or a held pointer.
    /// When the row changes it is built again, and its controls stay.
    pub fn view<V: Into<View>>(build: impl Fn() -> V + 'static) -> Self {
        Self {
            props: CellProps::default(),
            view: Some(Rc::new(move || build().into())),
        }
    }

    /// A second line, in the secondary colour.
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.props.detail = detail.into();
        self
    }

    /// An icon at the leading edge.
    pub fn icon(mut self, icon: impl Into<RowIcon>) -> Self {
        self.props.icon = Some(icon.into());
        self
    }

    /// At most `lines` lines of text (1 by default).
    pub fn lines(mut self, lines: u8) -> Self {
        self.props.lines = lines.max(1);
        self
    }

    /// How text that does not fit is cut (at the end by default).
    pub fn truncation(mut self, truncation: Truncation) -> Self {
        self.props.truncation = truncation;
        self
    }

    /// In the secondary colour.
    pub fn secondary(mut self) -> Self {
        self.props.secondary = true;
        self
    }

    fn table_cell(&self) -> TableCell {
        let mut cell = table_cell(&self.props);
        // Its mount and size are the rows core's to fill in.
        if self.view.is_some() {
            cell.hosted = Some(crate::protocol::HostedCell::new(
                0,
                0.0,
                0.0,
                crate::protocol::HostedPlacement::Fill,
            ));
        }
        cell
    }
}

pub(crate) fn table_icon(icon: &RowIcon) -> TableIcon {
    match icon {
        RowIcon::Icon(icon) => TableIcon::Icon(*icon),
        RowIcon::Symbol(name) => TableIcon::Symbol(name.clone()),
    }
}

fn table_cell(p: &CellProps) -> TableCell {
    let mut cell = TableCell::text(p.text.clone());
    cell.detail = p.detail.clone();
    cell.text_lines = p.lines.max(1);
    cell.detail_lines = p.detail_lines.max(1);
    cell.truncation = p.truncation;
    cell.icon = p.icon.as_ref().map(table_icon);
    cell.digits = p.digits;
    cell.tone = if p.secondary {
        crate::protocol::CellTone::Secondary
    } else {
        crate::protocol::CellTone::Primary
    };
    cell
}

type CellFn<T> = Rc<dyn Fn(&T) -> Cell>;
type Compare<T> = Rc<dyn Fn(&T, &T) -> Ordering>;

/// One column of a [`Table`].
pub struct TableColumn<T: 'static> {
    id: String,
    title: String,
    cell: CellFn<T>,
    width: TableColumnWidth,
    sort_by: Option<Compare<T>>,
    sortable: bool,
    resizable: bool,
    /// `None`: leading, or trailing once the column's cells are numbers.
    align: Option<TextAlign>,
}

impl<T: 'static> TableColumn<T> {
    /// A column `id` (stable, for sorting and the layout) titled `title`,
    /// whose cell for each item `cell` makes.
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        cell: impl Fn(&T) -> Cell + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            cell: Rc::new(cell),
            width: TableColumnWidth::default(),
            sort_by: None,
            sortable: true,
            resizable: true,
            align: None,
        }
    }

    pub fn width(mut self, width: TableColumnWidth) -> Self {
        self.width = width;
        self
    }

    /// Sort the rows by this column with `compare` when its header is
    /// clicked: ascending, then descending. Ties keep their order.
    pub fn sort_by(mut self, compare: impl Fn(&T, &T) -> Ordering + 'static) -> Self {
        self.sort_by = Some(Rc::new(compare));
        self
    }

    /// A header click never sorts by this column.
    pub fn unsortable(mut self) -> Self {
        self.sortable = false;
        self
    }

    /// Whether the user can resize the column (yes by default).
    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    /// Align the column's text and its header title. By default a column
    /// is leading, and trailing when its cells are numbers
    /// ([`Cell::number`]), as Activity Monitor's are.
    pub fn align(mut self, align: TextAlign) -> Self {
        self.align = Some(align);
        self
    }
}

/// Natural order of two strings: case is ignored and runs of digits
/// compare by value, so "file 9" comes before "file 10".
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        s.push(c);
                        it.next();
                    }
                    s
                };
                let (da, db) = (take(&mut a), take(&mut b));
                let (ta, tb) = (da.trim_start_matches('0'), db.trim_start_matches('0'));
                let order = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                let order = x.to_lowercase().cmp(y.to_lowercase()).then(Ordering::Equal);
                if order != Ordering::Equal {
                    return order;
                }
                a.next();
                b.next();
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The native rows: one `WidgetKind::Table` the rows core drives

/// Where a native list's or table's items come from.
pub(crate) enum Items<T: 'static> {
    /// A closure, read reactively; every run is diffed by key.
    Closure(Rc<dyn Fn() -> Vec<T>>),
    /// A store: each edit costs what it changed.
    Store(RowStore<T>),
}

/// What a row's height and text lines are measured with, from the theme.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct RowMetrics {
    /// The platform's row height: the estimate, and every row's least.
    pub height: f32,
    /// One line of a title and of a subtitle.
    pub line: f32,
    pub detail_line: f32,
    /// Above and below a row's text, without and with a subtitle.
    pub inset: f32,
    pub detail_inset: f32,
    pub mode: RowHeight,
}

impl RowMetrics {
    /// The height of a row whose tallest cell shows `lines` title lines
    /// and `detail_lines` subtitle lines (0 for no subtitle).
    pub fn height_of(&self, lines: u32, detail_lines: u32) -> f32 {
        match self.mode {
            RowHeight::Fixed(_) | RowHeight::Uniform => return self.height,
            RowHeight::Automatic => {}
        }
        let inset = if detail_lines > 0 {
            self.detail_inset
        } else {
            self.inset
        };
        let text = lines.max(1) as f32 * self.line + detail_lines as f32 * self.detail_line;
        self.height.max((text + 2.0 * inset).ceil()) // an inset above and below
    }
}

/// Everything a native list or table mounts with.
pub(crate) struct NativeParts<T: 'static, K: 'static> {
    pub label: Option<String>,
    pub items: Items<T>,
    pub key: Rc<dyn Fn(&T) -> K>,
    /// A row's content.
    pub content: ContentFn<T>,
    /// A row's hosted views, by column.
    pub hosted: Option<HostedFn<T>>,
    /// Whether a row is enabled and its search text.
    pub info: Rc<dyn Fn(&T) -> Info>,
    pub identifier: Rc<dyn Fn(&T) -> String>,
    /// Everything but the rows (tracked: the theme, the sort, the columns).
    pub model: Rc<dyn Fn() -> TableModel>,
    pub metrics: Rc<dyn Fn() -> RowMetrics>,
    pub selection: Selection<K>,
    pub on_activate: Option<Rc<dyn Fn(Vec<K>)>>,
    pub context_menu: Option<Rc<dyn Fn(Vec<K>) -> Menu>>,
    /// The collection it shows, for its menu.
    pub of: Option<Collection>,
    pub empty: Option<Slot>,
    pub overscan: Overscan,
    pub build_all: bool,
    pub after_reorder: AfterReorder,
    pub insertion: Insertion,
    pub type_select: bool,
    pub handle: Option<RowsHandle<K>>,
    /// A header click asked for a sort by this column.
    pub on_sort: Option<Rc<dyn Fn(ColumnId)>>,
    /// The user resized or moved a column (`ColumnResized`, `ColumnMoved`).
    pub on_columns: Option<ColumnsFn>,
    /// The rows' order, applied to the closure's items (a built-in sort).
    pub order: Option<OrderFn<T>>,
    /// How the element sizes: fill (grow) or at most this height.
    pub max_height: Option<f32>,
    /// The drawn look, where the platform does not draw its own (tracked).
    pub look: Rc<dyn Fn() -> Option<crate::protocol::TableLook>>,
    pub test_id: Option<String>,
    /// Run after each batch of rows is sent, with nothing borrowed: a
    /// table's `Fit` columns grow to what its built cells measured.
    pub after_rows: Option<Rc<dyn Fn()>>,
    /// Whether `on_activate` does anything now ([`Table::activates_while`]).
    pub activates: Option<Rc<dyn Fn() -> bool>>,
    /// A context click on a row outside the selection selects it (not in
    /// a sidebar's source list).
    pub menu_selects: bool,
    /// Padding round the table alone, not its empty state: a list's rows
    /// are inset in its box as the composed list's are, while its empty
    /// state takes the whole box as the composed one's does (`lists-pair`).
    pub inset: Option<crate::theme::Space>,
    /// Told the table's width whenever layout changes it.
    pub shown_width: Option<Signal<f32>>,
}

/// A row's hosted views, by column.
pub(crate) type HostedFn<T> = Rc<dyn Fn(&T) -> Vec<(ColumnId, ViewFn)>>;
/// A row's content from its item.
pub(crate) type ContentFn<T> = Rc<dyn Fn(&T, &RowMetrics) -> RowContent>;
/// Told of a column resized or moved.
pub(crate) type ColumnsFn = Rc<dyn Fn(&Event)>;
/// The rows' order: the items' indexes in the order the rows show them,
/// or `None` for the items' own order. Tracked (the sort signal).
pub(crate) type OrderFn<T> = Rc<dyn Fn(&[T]) -> Option<Vec<usize>>>;
type RowPred<T> = Rc<dyn Fn(&T) -> bool>;
type RowText<T> = Rc<dyn Fn(&T) -> String>;
pub(crate) type ViewFn = Rc<dyn Fn() -> View>;

#[cfg(test)]
thread_local! {
    /// How many popovers the table that was last told of one holds rows for.
    pub(crate) static HELD: StdCell<usize> = const { StdCell::new(0) };
}

/// The state the backend draws a hosted cell's row in, for the colours of
/// what is in it: context of the cell's scope. Tracked when read.
#[derive(Clone)]
pub(crate) struct HostedRowState(pub(crate) Rc<dyn Fn() -> crate::theme::ControlState>);

struct Native<T: 'static, K: 'static> {
    core: RefCell<RowsCore<K>>,
    /// A sorted store's rows in the order shown, as store indexes.
    store_order: RefCell<Option<Vec<usize>>>,
    /// The closure's items as last read, in their order.
    items: RefCell<Rc<Vec<T>>>,
    store: Option<RowStore<T>>,
    inbox: Option<Rc<crate::rows::store::Inbox<T, K>>>,
    key: Rc<dyn Fn(&T) -> K>,
    content: ContentFn<T>,
    hosted: Option<HostedFn<T>>,
    info: Rc<dyn Fn(&T) -> Info>,
    identifier: Rc<dyn Fn(&T) -> String>,
    metrics: StdCell<RowMetrics>,
    /// Under `RowHeight::Uniform`, the first row's height by the automatic
    /// rule: every row's height, and the model's estimate.
    uniform: Signal<Option<f32>>,
    after_rows: Option<Rc<dyn Fn()>>,
    selection: Selection<K>,
    on_activate: Option<Rc<dyn Fn(Vec<K>)>>,
    after_reorder: AfterReorder,
    insertion: Insertion,
    type_select: bool,
    on_sort: Option<Rc<dyn Fn(ColumnId)>>,
    on_columns: Option<ColumnsFn>,
    handle: FocusHandle,
    rows_handle: Option<RowsHandle<K>>,
    /// The keys as of the last read, before the table is mounted.
    pending: RefCell<Option<Vec<K>>>,
    /// Counts the changes of the rows, or of what is known of them.
    changes: Signal<usize>,
    /// Where each key is, built when the app's selection is read.
    key_index: RefCell<Option<HashMap<K, u32>>>,
    /// The revision and the last row id reached, carried to a core that
    /// takes the widget over.
    revision: Rc<StdCell<crate::rows::core::Carried>>,
    /// The number of rows, for the empty slot.
    count: Signal<usize>,
    /// The selection last written to the app's signal, as indexes.
    written: RefCell<Option<Vec<u32>>>,
    /// The same, as the keys written: the signal's echo of them needs no
    /// lookup (no key-to-index map of every row after a click).
    written_keys: RefCell<Option<Vec<K>>>,
    /// The natural height last given the table: its rows' height.
    natural: StdCell<Option<f32>>,
    /// For the duplicate-key warning (debug builds, once): the list's name,
    /// and whether it was given.
    name: String,
    warned_duplicates: StdCell<bool>,
    /// The hosted cells mounted, by cell.
    cells: RefCell<HashMap<crate::protocol::CellKey, crate::rows::hosted::CellMount>>,
    /// The scope the table was built in: its cells' scopes go under it,
    /// so they see what it sees (the theme).
    scope: Option<crate::reactive::Scope>,
    /// The model's columns and their widths, in order, and its row height
    /// and gap: where and how big hosted cells are.
    widths: RefCell<Vec<(ColumnId, f32)>>,
    rows_geometry: StdCell<(f32, f32)>,
    /// The model and the look last read.
    model: RefCell<Option<TableModel>>,
    look: StdCell<Option<crate::protocol::TableLook>>,
    /// Whether it had a widget already. The next is a new one.
    mounted_before: StdCell<bool>,
    /// Each built row's reactive scope: what its building made (effects
    /// in a row closure) and the tracker of what it read. Disposed when
    /// the row is built again or released.
    row_scopes: RefCell<HashMap<crate::protocol::RowId, crate::reactive::Scope>>,
    /// Each mounted hosted cell's scope, under the table's: what reading
    /// its content made (a List's row closure runs again for it). Disposed
    /// only after the cell's controls are unmounted, so no control outlives
    /// state its callbacks read, a row rebuilt while one is focused included.
    cell_scopes: RefCell<HashMap<crate::protocol::CellKey, crate::reactive::Scope>>,
    /// The fallback that settles rows unpinned by focus leaving the table.
    settle_timer: RefCell<Option<crate::timer::IntervalHandle>>,
    /// The keyboard focus, as the backends draw a selection by it: whether
    /// the table has it, or (`focus_within`) a control in one of its cells.
    focused: Signal<bool>,
    /// Counts the writes of the selection, which hosted cells follow.
    selections: Signal<usize>,
    /// Popovers anchored in hosted cells, by row, and whether each is
    /// still open: their rows are pinned (`Pin::Popover`) until they close.
    popovers: RefCell<Vec<(crate::protocol::RowId, IsOpen)>>,
    /// Rows whose reads changed, and whether the info of rows not built
    /// did; `dirty_tick` runs the effect that rebuilds them.
    dirty: Rc<RefCell<(HashSet<crate::protocol::RowId>, bool)>>,
    dirty_tick: Signal<u64>,
    /// Counts how often the rows went on as something else
    /// ([`HandleTarget::of_another`]).
    others: Signal<u64>,
    /// What the info of rows not built read (`row_info`).
    info_tracker: crate::reactive::Tracker,
    /// What measuring the first row under `RowHeight::Uniform` read: a
    /// change bumps the tick an effect measures it again on.
    uniform_tracker: crate::reactive::Tracker,
    /// What the context menu being opened acts on, from the row asked
    /// about: `Some(None)` for none, `None` for the selection.
    menu_target: RefCell<Option<Option<Vec<K>>>>,
}

impl<T: 'static, K: Eq + Hash + Clone + 'static> Native<T, K> {
    /// Under `RowHeight::Uniform`, measure the first row again; a change
    /// reaches the model and every row's height (the model's effect). What
    /// the measuring reads is tracked: a change measures it again.
    fn measure_uniform(&self) {
        let m = self.metrics.get();
        let height = match m.mode {
            RowHeight::Uniform => {
                let auto = RowMetrics {
                    mode: RowHeight::Automatic,
                    ..m
                };
                // In a scope of its own, ended at once: what the row's
                // closure makes is not kept.
                let (scope, h) = crate::reactive::create_scope(|| {
                    untrack(|| {
                        self.uniform_tracker
                            .track(|| self.with_item(0, |t| (self.content)(t, &auto).height))
                    })
                });
                crate::reactive::dispose_scope(scope);
                h
            }
            _ => None,
        };
        if self.uniform.get_untracked() != height {
            self.uniform.set(height);
        }
    }

    fn with_item<R>(&self, index: u32, f: impl FnOnce(&T) -> R) -> Option<R> {
        match &self.store {
            Some(store) => {
                let at = match &*self.store_order.borrow() {
                    Some(order) => *order.get(index as usize)?,
                    None => index as usize,
                };
                store.with_row(at, f)
            }
            None => self.items.borrow().get(index as usize).map(f),
        }
    }

    fn table(&self) -> Option<WidgetId> {
        self.core.borrow().table()
    }

    /// Apply the rows core's output, in order.
    fn apply(self: &Rc<Self>, outs: Vec<Out>) {
        let mut batch = Vec::new();
        let mut outs = outs.into_iter().peekable();
        while let Some(out) = outs.next() {
            match out {
                Out::Mutation(m) => batch.push(m),
                Out::Mount { cell, index } | Out::Refresh { cell, index } => {
                    self.flush(&mut batch);
                    self.build_cell(cell, index);
                    // The row is sized when it has all its views.
                    let row = |o: &Out| match o {
                        Out::Mount { cell: c, .. } | Out::Refresh { cell: c, .. } => {
                            c.row == cell.row
                        }
                        _ => false,
                    };
                    if outs.peek().is_some_and(row) {
                        continue;
                    }
                    let mut sized = Vec::new();
                    self.size_rows(Some(&HashSet::from([cell.row])), &mut sized);
                    batch.extend(sized.into_iter().filter_map(|o| match o {
                        Out::Mutation(m) => Some(m),
                        _ => None,
                    }));
                }
                Out::Unmount(cell) => {
                    self.flush(&mut batch);
                    self.unmount_cell(cell);
                }
                Out::Released(rows) => {
                    let mut scopes = self.row_scopes.borrow_mut();
                    let gone: Vec<_> = rows.iter().filter_map(|id| scopes.remove(id)).collect();
                    drop(scopes);
                    for scope in gone {
                        crate::reactive::dispose_scope(scope);
                    }
                }
            }
        }
        self.flush(&mut batch);
        self.revision.set(self.core.borrow().carried());
        // The rows' height is the table's natural height: as tall as its
        // rows where nothing else sizes it, as a composed list is.
        let height = {
            let (estimate, gap) = self.rows_geometry.get();
            self.core.borrow().total_height(estimate, gap) as f32
        };
        if self.natural.get() != Some(height) && self.handle.set_natural_height(Some(height)) {
            self.natural.set(Some(height));
        }
        // Rows above may have moved what is mounted.
        if let Ok(cells) = self.cells.try_borrow() {
            for (cell, root) in cells.iter() {
                self.place_cell(*cell, root);
            }
        }
        if let Some(f) = &self.after_rows {
            f();
        }
    }

    fn flush(&self, batch: &mut Vec<Mutation>) {
        if batch.is_empty() {
            return;
        }
        let sent = self.handle.emit_all(std::mem::take(batch));
        debug_assert!(sent, "a mounted table's mutations could not be sent");
    }

    /// Build `cell`'s content, mounted as a cell root or matched with what the
    /// cell shows, to be sized with its row.
    fn build_cell(self: &Rc<Self>, cell: crate::protocol::CellKey, index: u32) {
        let Some(hosted) = &self.hosted else {
            return;
        };
        // A root already there stays, with the controls that are still in
        // it. What they followed ends first, as in any rebuild.
        let root = self.cells.borrow_mut().remove(&cell);
        let root = root.map(crate::rows::hosted::CellMount::end);
        if let Some(old) = self.cell_scopes.borrow_mut().remove(&cell) {
            crate::reactive::dispose_scope(old);
        }
        // In the cell's own scope: what the builder makes (a List's row
        // closure runs again) ends when the cell is unmounted, not before.
        let read =
            || crate::reactive::create_scope(|| untrack(|| self.with_item(index, |t| hosted(t))));
        let (scope, views) = match self.scope {
            Some(table) if crate::reactive::scope_is_alive(table) => {
                crate::reactive::run_in_scope(table, read)
            }
            _ => read(),
        };
        let Some((_, build)) = views
            .unwrap_or_default()
            .into_iter()
            .find(|(c, _)| *c == cell.column)
        else {
            crate::reactive::dispose_scope(scope);
            return;
        };
        self.cell_scopes.borrow_mut().insert(cell, scope);
        let state = self.row_state(cell.row);
        let build: Rc<dyn Fn() -> View> = Rc::new(move || {
            crate::reactive::provide_context(state.clone());
            build()
        });
        let root = match root {
            Some(root) => Some(root.build(self.scope, build)),
            None => self.handle.mount_cell(cell, self.scope, build),
        };
        if let Some(root) = root {
            self.cells.borrow_mut().insert(cell, root);
        }
    }

    /// The state `row` is drawn in, as [`HostedRowState`] says.
    fn row_state(self: &Rc<Self>, row: crate::protocol::RowId) -> HostedRowState {
        use crate::theme::ControlState;
        let native = Rc::downgrade(self);
        let last = StdCell::new(ControlState::Rest);
        HostedRowState(Rc::new(move || {
            let Some(native) = native.upgrade() else {
                return last.get();
            };
            native.selections.get();
            native.changes.get();
            // The core is busy while it mounts: this runs again after.
            let state = untrack(|| {
                let mut core = native.core.try_borrow_mut().ok()?;
                let index = core.index_of_id(row)?;
                Some(match core.selection().contains(index) {
                    _ if !core.is_enabled(index, &*native) => ControlState::Disabled,
                    true => ControlState::Selected,
                    false => ControlState::Rest,
                })
            });
            let state = match state.unwrap_or(last.get()) {
                // A selection without the focus is the style's `pressed`.
                ControlState::Selected if !native.focused.get() => ControlState::Pressed,
                state => state,
            };
            last.set(state);
            state
        }))
    }

    /// Follow the keyboard focus into and out of the table and its cells.
    fn follow_focus(&self, event: &Event) {
        let Event::FocusChanged { id, focused } = event else {
            return;
        };
        // Windows draws the focused selection for the table's own focus
        // only; AppKit and GTK for one inside it too.
        let own = Some(*id) == self.table();
        let follows = own || mounting_platform() != crate::theme::Platform::Windows;
        if follows && self.focused.get_untracked() != *focused {
            self.focused.set(*focused);
        }
    }

    /// The content of `changed` is not what was measured: size their rows
    /// again.
    fn hosted_changed(self: &Rc<Self>, changed: &[crate::protocol::CellKey]) {
        self.unpin_gone();
        self.settle(false);
        let mut out = Vec::new();
        self.size_rows(Some(&changed.iter().map(|c| c.row).collect()), &mut out);
        if !out.is_empty() {
            self.apply(out);
        }
    }

    /// Size the mounted cells of `rows` (of every row, without it), from
    /// the top row down, and put each row that changed again (`out`).
    fn size_rows(&self, rows: Option<&HashSet<crate::protocol::RowId>>, out: &mut Vec<Out>) {
        let Ok(cells) = self.cells.try_borrow() else {
            return;
        };
        let mut found: Vec<_> = {
            let (core, widths) = (self.core.borrow(), self.widths.borrow());
            let wanted = cells
                .iter()
                .filter(|(c, _)| rows.is_none_or(|rows| rows.contains(&c.row)));
            let place = |c: &crate::protocol::CellKey| {
                let column = widths.iter().position(|(id, _)| *id == c.column);
                (core.index_of_id(c.row), c.row, column, c.mount)
            };
            wanted
                .map(|(cell, root)| (place(cell), *cell, root))
                .collect()
        };
        // The map has no order of its own, and what is sent needs one.
        found.sort_unstable_by_key(|(place, ..)| *place);
        for row in found.chunk_by(|(_, a, _), (_, b, _)| a.row == b.row) {
            self.size_row(
                row[0].1.row,
                row.iter().map(|(_, c, root)| (*c, *root)),
                out,
            );
        }
    }

    /// Lay the hosted cells of one row out. A cell that fills is as tall as
    /// its row, and the row as the tallest of them: all are measured before
    /// the first gets its size.
    fn size_row<'a>(
        &self,
        row: crate::protocol::RowId,
        cells: impl Iterator<Item = (crate::protocol::CellKey, &'a crate::rows::hosted::CellMount)>
            + Clone,
        out: &mut Vec<Out>,
    ) {
        use crate::protocol::HostedPlacement;
        let mut measured = Vec::new();
        for (cell, root) in cells.clone() {
            let Some(placement) = self.core.borrow().hosted_slot(cell) else {
                continue;
            };
            let widths = self.widths.borrow();
            let width = widths.iter().find(|(c, _)| *c == cell.column);
            let width = width.map_or(0.0, |(_, w)| *w);
            drop(widths);
            let (fills, w, h) = match placement {
                // Its own size, no wider than the column (a column 0 wide,
                // a list's, fills the table: no bound).
                HostedPlacement::Trailing => {
                    let (w, h) = root.measure(None);
                    (false, if width > 0.0 { w.min(width) } else { w }, h)
                }
                // The column's width and the row's height.
                _ => (true, width, root.measure(Some(width)).1),
            };
            measured.push((cell, root, fills, w, h));
        }
        // A row is as tall as its views where the height is automatic.
        let needs: Option<Vec<_>> = (self.metrics.get().mode == RowHeight::Automatic)
            .then(|| measured.iter().map(|m| (m.0.column, m.4)).collect());
        let height = match measured.is_empty() {
            true => None,
            false => self.core.borrow_mut().height_with(row, needs.as_deref()),
        };
        if let Some(height) = height {
            let sizes: Vec<_> = measured
                .into_iter()
                .map(|(cell, root, fills, w, h)| {
                    let size = (w, if fills { h.max(height) } else { h });
                    root.resize(size);
                    (cell, size)
                })
                .collect();
            let mut core = self.core.borrow_mut();
            core.cells_sized(row, height, &sizes, out);
        }
        for (cell, root) in cells {
            self.place_cell(cell, root);
        }
    }

    /// Tell `cell`'s root where the cell is in the table, by the rows
    /// core's row geometry.
    fn place_cell(&self, cell: crate::protocol::CellKey, root: &crate::rows::hosted::CellMount) {
        let core = self.core.borrow();
        let Some(index) = core.index_of_id(cell.row) else {
            return;
        };
        let (estimate, gap) = self.rows_geometry.get();
        let y = core.top_of(index, estimate, gap) as f32;
        let x = self
            .widths
            .borrow()
            .iter()
            .take_while(|(c, _)| *c != cell.column)
            .map(|(_, w)| w)
            .sum();
        root.place((x, y));
    }

    fn unmount_cell(&self, cell: crate::protocol::CellKey) {
        let mount = self.cells.borrow_mut().remove(&cell);
        drop(mount);
        // Then what its controls read.
        let scope = self.cell_scopes.borrow_mut().remove(&cell);
        if let Some(scope) = scope {
            crate::reactive::dispose_scope(scope);
        }
    }

    /// Where `key` is now.
    fn index_of(&self, key: &K) -> Option<u32> {
        let mut index = self.key_index.borrow_mut();
        let map = index.get_or_insert_with(|| {
            let core = self.core.borrow();
            core.keys()
                .keys()
                .iter()
                .enumerate()
                .map(|(i, k)| (k.clone(), i as u32))
                .collect()
        });
        map.get(key).copied()
    }

    fn keys_of(&self, rows: &[u32]) -> Vec<K> {
        let core = self.core.borrow();
        rows.iter()
            .filter_map(|i| core.keys().key(*i).cloned())
            .collect()
    }

    /// The lead row's id, read before an edit: [`Native::anchor_rule`]
    /// runs while the core is being edited.
    fn lead_id(&self) -> Option<crate::protocol::RowId> {
        let core = self.core.borrow();
        core.selection().lead().and_then(|l| core.keys().id(l))
    }

    /// The anchor rule of an edit of the keys read again (a sort or a
    /// filter): as [`Native::anchor_rule`], except that under
    /// `AfterReorder::ScrollToTop` any edit but a plain insertion goes to
    /// the start, as a reset does.
    fn reorder_rule(
        &self,
        edit: &RowEdit,
        lead: Option<crate::protocol::RowId>,
    ) -> crate::protocol::AnchorRule {
        let inserts = matches!(edit, RowEdit::Splice { removed: 0, .. });
        if self.after_reorder == AfterReorder::ScrollToTop && !inserts {
            return crate::protocol::AnchorRule::Start;
        }
        self.anchor_rule(edit, lead)
    }

    /// The anchor rule of one edit, by §3.3's overrides; `lead` is the
    /// lead row before it ([`Native::lead_id`]).
    fn anchor_rule(
        &self,
        edit: &RowEdit,
        lead: Option<crate::protocol::RowId>,
    ) -> crate::protocol::AnchorRule {
        use crate::protocol::AnchorRule;
        match edit {
            RowEdit::Reset { held, .. } => match self.after_reorder {
                AfterReorder::KeepLead => {
                    match lead.filter(|id| held.iter().any(|(h, _)| h == id)) {
                        Some(id) => AnchorRule::KeepRow(id),
                        None => AnchorRule::KeepTop,
                    }
                }
                AfterReorder::KeepOffset => AnchorRule::KeepOffset,
                AfterReorder::ScrollToTop => AnchorRule::Start,
            },
            _ => match self.insertion {
                Insertion::KeepVisible => AnchorRule::KeepTop,
                Insertion::StayAtStart => AnchorRule::StartIfAtStart,
            },
        }
    }

    /// Read the items again (tracked by the caller's effect): their keys
    /// in the rows' order, or `None` for a store that is not sorted (its
    /// edits say what changed, without a key of every row). `first` reads
    /// a store's keys too.
    fn read_keys(
        &self,
        items: &Items<T>,
        order: &Option<OrderFn<T>>,
        first: bool,
    ) -> Option<Vec<K>> {
        match items {
            Items::Closure(f) => {
                let mut items = f();
                if let Some(perm) = order.as_ref().and_then(|o| o(&items)) {
                    let mut slots: Vec<Option<T>> = items.into_iter().map(Some).collect();
                    items = perm
                        .into_iter()
                        .filter_map(|i| slots.get_mut(i).and_then(Option::take))
                        .collect();
                }
                let keys = items.iter().map(|t| (self.key)(t)).collect();
                *self.items.borrow_mut() = Rc::new(items);
                Some(keys)
            }
            Items::Store(store) => {
                store.track();
                store.with(|rows| {
                    let perm = order.as_ref().and_then(|o| o(rows));
                    let was_sorted = self.store_order.borrow().is_some();
                    let keys = match &perm {
                        Some(perm) => Some(perm.iter().map(|i| (self.key)(&rows[*i])).collect()),
                        // Back in the store's order: every key, once.
                        None if first || was_sorted => {
                            Some(rows.iter().map(|t| (self.key)(t)).collect())
                        }
                        None => None,
                    };
                    *self.store_order.borrow_mut() = perm;
                    keys
                })
            }
        }
    }

    /// The items changed: tell the backend.
    fn items_changed(self: &Rc<Self>, keys: Option<Vec<K>>) {
        *self.key_index.borrow_mut() = None;
        if let Some(keys) = &keys {
            self.check_unique(keys);
        }
        self.measure_uniform();
        if self.table().is_none() {
            if let Some(keys) = keys {
                self.count.set(keys.len());
                *self.pending.borrow_mut() = Some(keys);
            } else if let Some(store) = &self.store {
                self.count.set(store.len());
                if let Some(inbox) = &self.inbox {
                    inbox.clear();
                }
                *self.pending.borrow_mut() =
                    Some(store.with(|items| items.iter().map(|t| (self.key)(t)).collect()));
            }
            return;
        }
        let mut out = Vec::new();
        let changed = match keys {
            Some(keys) => {
                // Read whole: the store's edits are in them.
                if let Some(inbox) = &self.inbox {
                    inbox.clear();
                }
                let lead = self.lead_id();
                let mut core = self.core.borrow_mut();
                core.set_keys(keys, |e| self.reorder_rule(e, lead), &**self, &mut out)
            }
            None => self.store_edits(&mut out),
        };
        let count = self.core.borrow().len() as usize;
        self.apply(out);
        if self.count.get_untracked() != count {
            self.count.set(count);
        }
        self.changes.update(|n| *n += 1);
        self.selection_after(changed);
        self.publish_visible();
    }

    /// Keys must be unique: a repeated key is a row of its own, which a
    /// selection by that key cannot tell from the other. Warn once, in
    /// debug builds, on the keys read whole (not a store's single edits).
    fn check_unique(&self, keys: &[K]) {
        if !cfg!(debug_assertions) || self.warned_duplicates.get() {
            return;
        }
        let mut seen = HashSet::with_capacity(keys.len());
        if keys.iter().any(|k| !seen.insert(k)) {
            self.warned_duplicates.set(true);
            warn(format!(
                "aluminium: {} has two rows with the same key; keys must be unique (each \
                 such row is a row of its own, and a selection by that key picks only one)",
                self.name
            ));
        }
    }

    /// Drain the store's edits into the rows core.
    fn store_edits(self: &Rc<Self>, out: &mut Vec<Out>) -> bool {
        use crate::rows::core::StoreKeys;
        use crate::rows::store::KeyedEdit;
        let Some(inbox) = &self.inbox else {
            return false;
        };
        let edits: Vec<StoreKeys<K>> = inbox
            .drain()
            .into_iter()
            .map(|edit| match edit {
                KeyedEdit::Splice { at, removed, keys } => StoreKeys::Splice {
                    at: at as u32,
                    removed: removed as u32,
                    keys,
                },
                KeyedEdit::Move { from, count, to } => StoreKeys::Move {
                    from: from as u32,
                    count: count as u32,
                    to: to as u32,
                },
                KeyedEdit::Changed(index) => StoreKeys::Changed(index as u32),
                KeyedEdit::All(keys) => {
                    self.check_unique(&keys);
                    StoreKeys::All(keys)
                }
            })
            .collect();
        if edits.is_empty() {
            return false;
        }
        let lead = self.lead_id();
        let rule = |e: &RowEdit| match e {
            // A moved block keeps the rows on screen where they are.
            RowEdit::Move { .. } => crate::protocol::AnchorRule::KeepTop,
            _ => self.anchor_rule(e, lead),
        };
        // `set_all`: the keys read again, as a closure's are.
        let reorder = |e: &RowEdit| self.reorder_rule(e, lead);
        let mut core = self.core.borrow_mut();
        core.store_edits(edits, rule, reorder, &**self, out)
    }

    /// The keys the app's signal holds now. Untracked.
    fn app_keys(&self) -> Vec<K> {
        untrack(|| match self.selection {
            Selection::None => Vec::new(),
            Selection::Single(sig) => sig.get().into_iter().collect(),
            Selection::Multiple(sig) => sig.get(),
        })
    }

    /// The rows changed, and with them the core's selection (`changed`). A
    /// selection the app set in the same update is the last word, though
    /// its effect has not run yet: it is taken on the new rows, not
    /// overwritten with what is left of the one before.
    fn selection_after(self: &Rc<Self>, changed: bool) {
        let seen = {
            let written = self.written_keys.borrow();
            let written = written.as_deref().unwrap_or_default();
            untrack(|| match self.selection {
                Selection::None => true,
                Selection::Single(sig) => sig.with(|key| key.as_slice() == written),
                Selection::Multiple(sig) => sig.with(|keys| *keys == written),
            })
        };
        if !seen {
            // The rows' indexes are not those of the last write.
            *self.written.borrow_mut() = Some(self.core.borrow().selected());
            self.app_selected(self.app_keys());
        }
        if changed || !seen {
            self.write_selection();
        }
    }

    /// The app's selection signal changed: select its keys.
    fn app_selected(self: &Rc<Self>, keys: Vec<K>) {
        if self.table().is_none() {
            return;
        }
        // What the core just wrote, coming back: nothing to select.
        if self.written_keys.borrow().as_ref() == Some(&keys) {
            return;
        }
        let mut rows: Vec<u32> = keys.iter().filter_map(|k| self.index_of(k)).collect();
        rows.sort_unstable();
        let all = keys.iter().all(|k| self.index_of(k).is_some());
        if all && self.written.borrow().as_ref() == Some(&rows) {
            // The same rows, said otherwise (another order): seen.
            *self.written_keys.borrow_mut() = Some(keys);
            return;
        }
        let lead = match self.selection {
            Selection::Single(_) => rows.last().copied(),
            _ => None,
        };
        let ranges = crate::rows::normalize(
            rows.iter()
                .map(|i| RowRange::new(*i, 1).expect("one row"))
                .collect(),
        );
        let mut out = Vec::new();
        self.core
            .borrow_mut()
            .select(ranges, lead, &**self, &mut out);
        self.apply(out);
        // Rows the core refused (disabled, gone) leave the app's signal.
        self.write_selection();
    }

    /// Write the core's selection to the app's signal, if it differs.
    fn write_selection(&self) {
        let rows = self.core.borrow().selected();
        *self.written.borrow_mut() = Some(rows.clone());
        self.selections.update(|n| *n += 1);
        match self.selection {
            Selection::None => {}
            Selection::Single(sig) => {
                let lead = self.core.borrow().selection().lead();
                let row = lead.filter(|l| rows.contains(l)).or(rows.first().copied());
                let key = row.and_then(|r| self.keys_of(&[r]).pop());
                *self.written_keys.borrow_mut() = Some(key.iter().cloned().collect());
                if untrack(|| sig.get()) != key {
                    sig.set(key);
                }
            }
            Selection::Multiple(sig) => {
                let keys = self.keys_of(&rows);
                *self.written_keys.borrow_mut() = Some(keys.clone());
                if untrack(|| sig.with(|cur| *cur != keys)) {
                    sig.set(keys);
                }
            }
        }
    }

    fn publish_visible(&self) {
        let Some(handle) = &self.rows_handle else {
            return;
        };
        let range = self
            .core
            .borrow()
            .visible()
            .map_or(0..0, |r| r.first as usize..(r.first + r.count) as usize);
        handle.set_visible(range);
    }

    /// The rows an action acts on: the selected, enabled rows in list
    /// order.
    fn targets(&self) -> Vec<K> {
        let rows = self.core.borrow().selected();
        let rows: Vec<u32> = rows
            .into_iter()
            .filter(|i| self.core.borrow_mut().is_enabled(*i, self))
            .collect();
        self.keys_of(&rows)
    }

    /// Whether the rows `keys` are all there, and none is disabled. Tracked.
    fn may_act_on(&self, keys: &[K]) -> bool {
        self.changes.get();
        let enabled = |i| self.core.borrow_mut().is_enabled(i, self);
        untrack(|| {
            keys.iter()
                .all(|key| self.index_of(key).is_some_and(enabled))
        })
    }

    /// Build again the rows whose reads changed.
    fn rows_dirty(self: &Rc<Self>) {
        let (ids, info) = {
            let mut dirty = self.dirty.borrow_mut();
            let ids: Vec<_> = dirty.0.drain().collect();
            (ids, std::mem::take(&mut dirty.1))
        };
        if (ids.is_empty() && !info) || self.table().is_none() {
            return;
        }
        let mut out = Vec::new();
        let changed = self
            .core
            .borrow_mut()
            .rows_changed(&ids, info, &**self, &mut out);
        self.apply(out);
        self.changes.update(|n| *n += 1);
        self.selection_after(changed);
    }

    fn mounted(self: &Rc<Self>, taken_over: Option<crate::rows::core::Carried>) {
        let Some(table) = self.handle.widget() else {
            return;
        };
        if self.mounted_before.replace(true) {
            self.start_over(table);
        }
        let me: Rc<dyn WidgetOwner> = Rc::new(Owner(Rc::downgrade(self)));
        self.handle.own(me);
        // A widget taken over from an earlier build may have the focus.
        if self.handle.is_focused() != self.focused.get_untracked() {
            self.focused.update(|f| *f = !*f);
        }
        let keys = self.pending.borrow_mut().take().unwrap_or_default();
        let mut out = Vec::new();
        {
            let mut core = self.core.borrow_mut();
            if let Some(carried) = taken_over {
                core.take_over(carried);
            }
            core.mount(table, keys, taken_over.is_some(), &**self, &mut out);
        }
        self.apply(out);
        self.handle.set_carried(self.revision.clone());
        // The app's selection, now that rows have ids.
        let selected = self.app_keys();
        if !selected.is_empty() {
            self.app_selected(selected);
        }
    }

    /// Mounted again on the new widget `table`: it gets the model and the
    /// look as they are now, not as they were when the list was built, and
    /// then every row.
    fn start_over(self: &Rc<Self>, table: WidgetId) {
        // What ended with the widget before, while the core was borrowed.
        let cells = self.cell_scopes.take().into_values();
        let ended: Vec<_> = cells.chain(self.row_scopes.take().into_values()).collect();
        for scope in ended {
            crate::reactive::dispose_scope(scope);
        }
        self.popovers.borrow_mut().clear();
        self.menu_target.take();
        self.written.take();
        self.written_keys.take();
        self.natural.set(None);
        let keys = self.core.borrow_mut().start_over();
        // What changed meanwhile waits already.
        self.pending.borrow_mut().get_or_insert(keys);
        let (Some(model), look) = (self.model.borrow().clone(), self.look.get()) else {
            return;
        };
        let columns = model.columns.iter();
        *self.widths.borrow_mut() = columns.clone().map(|c| (c.id, c.width)).collect();
        self.rows_geometry.set((model.row_height, model.row_gap));
        let ids = columns.map(|c| c.id).collect();
        let mut core = self.core.borrow_mut();
        core.set_columns(ids, &**self, &mut Vec::new());
        drop(core);
        let props = [
            Prop::TableModel(Box::new(model)),
            Prop::TableLook(look.map(Box::new)),
        ];
        let send = props.map(|prop| Mutation::SetProp { id: table, prop });
        self.handle.emit_all(send.into());
    }

    /// A popover opened anchored on hosted widget `widget`: its row stays
    /// built until the popover closes.
    fn popover_opened(self: &Rc<Self>, widget: WidgetId, open: Rc<dyn Fn() -> bool>) {
        let Some(cell) = self.handle.cell_of_widget(widget) else {
            return;
        };
        // A popover that goes on for a control built again is held already.
        let held = |(row, held): &(_, _)| *row == cell.row && Rc::ptr_eq(held, &open);
        if self.popovers.borrow().iter().any(held) {
            return;
        }
        let mut out = Vec::new();
        self.core
            .borrow_mut()
            .pin(cell.row, crate::rows::core::Pin::Popover, true, &mut out);
        self.popovers.borrow_mut().push((cell.row, open));
        #[cfg(test)]
        HELD.with(|held| held.set(self.popovers.borrow().len()));
        self.apply(out);
    }

    /// Unpin the rows of popovers that have closed since (before the rows
    /// core hears an event that may release rows).
    fn unpin_closed_popovers(self: &Rc<Self>) {
        let closed: Vec<crate::protocol::RowId> = {
            let mut popovers = self.popovers.borrow_mut();
            if popovers.is_empty() {
                return;
            }
            let mut closed = Vec::new();
            popovers.retain(|(row, open)| {
                let keep = open();
                if !keep {
                    closed.push(*row);
                }
                keep
            });
            // A row another open popover is anchored in stays pinned.
            closed.retain(|row| !popovers.iter().any(|(r, _)| r == row));
            closed
        };
        let mut out = Vec::new();
        for row in closed {
            self.core
                .borrow_mut()
                .pin(row, crate::rows::core::Pin::Popover, false, &mut out);
        }
        self.apply(out);
    }

    /// Unpin the rows of hosted widgets destroyed since.
    fn unpin_gone(self: &Rc<Self>) {
        let mut out = Vec::new();
        let there = |id| self.handle.cell_of_widget(id).is_some();
        self.core.borrow_mut().unpin_gone(there, &mut out);
        self.apply(out);
    }

    /// Build again what the rows' pins kept of what they were before.
    fn of_another(self: &Rc<Self>) {
        if self.table().is_none() {
            return;
        }
        self.popovers.borrow_mut().clear();
        let mut out = Vec::new();
        self.core.borrow_mut().of_another(&**self, &mut out);
        self.apply(out);
    }

    /// Build the rows waiting to settle (`now`), and if rows still wait,
    /// arm a timer to: focus that leaves the table brings it no event.
    fn settle(self: &Rc<Self>, now: bool) {
        if now {
            let mut out = Vec::new();
            self.core.borrow_mut().settle(&**self, &mut out);
            self.apply(out);
        }
        if !self.core.borrow().has_settling() {
            return;
        }
        if let Some(old) = self.settle_timer.borrow_mut().take() {
            old.cancel();
        }
        let native = Rc::downgrade(self);
        let timer = crate::timer::try_interval(1, move || {
            if let Some(native) = native.upgrade() {
                if let Some(t) = native.settle_timer.borrow().as_ref() {
                    t.cancel();
                }
                native.settle(true);
            }
        })
        .ok();
        *self.settle_timer.borrow_mut() = timer;
    }

    fn event(self: &Rc<Self>, event: Event) {
        if matches!(event, Event::TableTypeSelect { .. }) && !self.type_select {
            return;
        }
        // Rows an earlier event unpinned are built again after this one's
        // pins (focus arriving in their row pins it again first).
        let settle = self.core.borrow().has_settling();
        self.unpin_closed_popovers();
        self.unpin_gone();
        // A widget in a hosted cell: the core learns its row.
        let hosted = match &event {
            Event::FocusChanged { id, .. }
            | Event::TextEdited(crate::protocol::TextEdit { id, .. })
            | Event::Pointer(crate::protocol::PointerEvent { id, .. }) => Some(*id),
            _ => None,
        };
        if let Some(widget) = hosted.filter(|id| Some(*id) != self.table()) {
            if let Some(cell) = self.handle.cell_of_widget(widget) {
                self.core.borrow_mut().hosted_widget(widget, cell.row, true);
            }
        }
        self.follow_focus(&event);
        let mut out = Vec::new();
        let fx = self.core.borrow_mut().event(&event, &**self, &mut out);
        self.apply(out);
        self.settle(settle);
        if fx.selection_changed {
            self.write_selection();
        }
        if matches!(event, Event::RowsVisible { .. }) {
            self.publish_visible();
        }
        if !fx.activate.is_empty() {
            if let Some(f) = &self.on_activate {
                let keys = self.keys_of(&fx.activate);
                f(keys);
            }
        }
        if let Some(target) = fx.menu {
            use crate::rows::core::MenuTarget;
            *self.menu_target.borrow_mut() = Some(match target {
                MenuTarget::None => None,
                MenuTarget::Selection => Some(self.targets()),
                MenuTarget::Row(i) => Some(self.keys_of(&[i])),
            });
        }
        if let (Some(column), Some(sort)) = (fx.sort, &self.on_sort) {
            sort(column);
        }
        if let (true, Some(columns)) = (fx.columns_changed, &self.on_columns) {
            columns(&event);
        }
    }
}

impl<T: 'static, K: Eq + Hash + Clone + 'static> RowSource for Native<T, K> {
    fn build(&self, index: u32, id: crate::protocol::RowId) -> RowContent {
        use crate::reactive::{create_scope, dispose_scope, run_in_scope, tracker};
        let metrics = self.metrics.get();
        if let Some(old) = self.row_scopes.borrow_mut().remove(&id) {
            dispose_scope(old);
        }
        // The row's own scope, under the table's, and a tracker of what
        // its building reads: a change builds it again.
        let (dirty, tick) = (self.dirty.clone(), self.dirty_tick);
        let make = || {
            create_scope(|| {
                let reads = tracker(move || {
                    dirty.borrow_mut().0.insert(id);
                    tick.update(|t| *t += 1);
                });
                untrack(|| reads.track(|| self.with_item(index, |t| (self.content)(t, &metrics))))
            })
        };
        let (scope, content) = match self.scope {
            Some(table) if crate::reactive::scope_is_alive(table) => run_in_scope(table, make),
            _ => make(),
        };
        self.row_scopes.borrow_mut().insert(id, scope);
        let mut content = content.expect("a row in range");
        if metrics.mode == RowHeight::Uniform {
            if let Some(height) = self.uniform.get_untracked() {
                content.height = height;
            }
        }
        content
    }

    fn info(&self, index: u32) -> Info {
        untrack(|| {
            self.info_tracker
                .track(|| self.with_item(index, |t| (self.info)(t)))
        })
        .unwrap_or(Info {
            enabled: false,
            search: String::new(),
        })
    }

    fn identifier(&self, index: u32) -> String {
        untrack(|| self.with_item(index, |t| (self.identifier)(t))).unwrap_or_default()
    }
}

/// The rows core as the widget's owner: hears its events.
struct Owner<T: 'static, K: 'static>(Weak<Native<T, K>>);

impl<T: 'static, K: Eq + Hash + Clone + 'static> WidgetOwner for Owner<T, K> {
    fn event(&self, event: Event) -> OwnerReply {
        if let Some(native) = self.0.upgrade() {
            native.event(event);
        }
        OwnerReply::default()
    }

    fn anchor_held(&self, widget: WidgetId, open: Rc<dyn Fn() -> bool>) {
        if let Some(native) = self.0.upgrade() {
            native.popover_opened(widget, open);
        }
    }

    fn hosted_changed(&self, cells: &[crate::protocol::CellKey]) {
        if let Some(native) = self.0.upgrade() {
            native.hosted_changed(cells);
        }
    }
}

/// Follows the table widget: mounted, taken over by a rebuild, gone.
struct Observer<T: 'static, K: 'static>(Weak<Native<T, K>>);

impl<T: 'static, K: Eq + Hash + Clone + 'static> crate::runtime::MountObserver for Observer<T, K> {
    fn mounted(
        &self,
        handle: &FocusHandle,
        _ui: crate::runtime::UiHandle,
        previous: Option<Rc<dyn crate::runtime::MountObserver>>,
    ) {
        let carried = handle
            .take_carried()
            // Mounted again on a new widget, it is this table's own.
            .filter(|_| previous.is_some())
            .and_then(|c| c.downcast::<StdCell<crate::rows::core::Carried>>().ok())
            .map(|c| c.get());
        if let Some(native) = self.0.upgrade() {
            native.mounted(carried);
        }
    }

    fn unmounted(&self) -> Option<u64> {
        // The core is borrowed: only forget the widget. Its hosted cells'
        // roots go with the table's node.
        if let Some(native) = self.0.upgrade() {
            if let Ok(mut core) = native.core.try_borrow_mut() {
                let mut out = Vec::new();
                core.unmount(&mut out);
            }
            if let Ok(mut cells) = native.cells.try_borrow_mut() {
                let gone: Vec<_> = cells.drain().collect();
                drop(cells);
                // Each mount's own drop parks what it holds.
                for (_, mount) in gone {
                    mount.abandon();
                }
            }
        }
        None
    }

    fn ends_mid_line(&self) -> bool {
        false
    }
}

impl<T: 'static, K: Eq + Hash + Clone + 'static> HandleTarget<K> for Native<T, K> {
    fn scroll_to(&self, key: &K, align: RowAlign) -> bool {
        let Some(index) = self.index_of(key) else {
            return false;
        };
        let mut out = Vec::new();
        self.core.borrow().scroll_to(index, align, &mut out);
        let ms: Vec<Mutation> = out
            .into_iter()
            .filter_map(|o| match o {
                Out::Mutation(m) => Some(m),
                _ => None,
            })
            .collect();
        !ms.is_empty() && self.handle.emit_all(ms)
    }

    fn of_another(&self) {
        self.others.update(|n| *n += 1);
    }
}

/// Mount a native list or table.
pub(crate) fn mount_native<T: 'static, K: Eq + Hash + Clone + 'static>(
    parts: NativeParts<T, K>,
) -> View {
    let NativeParts {
        label,
        items,
        key,
        content,
        hosted,
        info,
        identifier,
        model,
        metrics,
        selection,
        on_activate,
        context_menu,
        of,
        empty,
        overscan,
        build_all,
        after_reorder,
        insertion,
        type_select,
        handle: rows_handle,
        on_sort,
        on_columns,
        order,
        max_height,
        test_id,
        look,
        menu_selects,
        after_rows,
        activates,
        inset,
        shown_width,
    } = parts;
    let can_activate = on_activate.is_some();
    let mode = match selection.mode() {
        SelectionMode::None => crate::protocol::TableSelection::None,
        SelectionMode::Single => crate::protocol::TableSelection::Single,
        _ => crate::protocol::TableSelection::Multiple,
    };
    let mut core = RowsCore::new(mode, overscan, build_all);
    core.set_can_activate(can_activate);
    core.set_menu_selects(menu_selects);
    let store = match &items {
        Items::Store(s) => Some(s.clone()),
        Items::Closure(_) => None,
    };
    let inbox = store.as_ref().map(|s| s.subscribe(key.clone()));
    let handle = FocusHandle::new();
    let dirty: Rc<RefCell<(HashSet<crate::protocol::RowId>, bool)>> = Rc::default();
    let dirty_tick = signal(0u64);
    let uniform_tick = signal(0u64);
    let native = Rc::new(Native {
        core: RefCell::new(core),
        items: RefCell::new(Rc::new(Vec::new())),
        store_order: RefCell::new(None),
        store,
        inbox,
        key,
        content,
        hosted,
        info,
        identifier,
        metrics: StdCell::new(untrack(|| metrics())),
        uniform: signal(None),
        after_rows,
        selection,
        on_activate,
        after_reorder,
        insertion,
        type_select,
        on_sort,
        on_columns,
        handle: handle.clone(),
        rows_handle: rows_handle.clone(),
        pending: RefCell::new(None),
        changes: signal(0),
        key_index: RefCell::new(None),
        revision: Rc::new(StdCell::new(Default::default())),
        count: signal(0),
        written: RefCell::new(None),
        written_keys: RefCell::new(None),
        natural: StdCell::new(None),
        name: list_name(&label),
        warned_duplicates: StdCell::new(false),
        cells: RefCell::new(HashMap::new()),
        scope: crate::reactive::current_scope(),
        row_scopes: RefCell::default(),
        cell_scopes: RefCell::default(),
        settle_timer: RefCell::new(None),
        focused: signal(false),
        selections: signal(0),
        popovers: RefCell::default(),
        menu_target: RefCell::new(None),
        dirty: dirty.clone(),
        dirty_tick,
        others: signal(0),
        info_tracker: {
            let dirty = dirty.clone();
            crate::reactive::tracker(move || {
                dirty.borrow_mut().1 = true;
                dirty_tick.update(|t| *t += 1);
            })
        },
        uniform_tracker: crate::reactive::tracker(move || uniform_tick.update(|t| *t += 1)),
        widths: RefCell::new(Vec::new()),
        rows_geometry: StdCell::new((0.0, 0.0)),
        model: RefCell::new(None),
        look: StdCell::new(None),
        mounted_before: StdCell::new(false),
    });
    if let Some(h) = &rows_handle {
        let target: Rc<dyn HandleTarget<K>> = native.clone();
        h.attach(Rc::downgrade(&target));
        // The handle holds the target weakly: the effect below keeps it.
        let keep = target;
        crate::reactive::on_cleanup(move || drop(keep));
    }
    handle.set_observer(Rc::new(Observer(Rc::downgrade(&native))));

    // The items: diffed by key on every run, or a store's edits.
    {
        let native = native.clone();
        let first = StdCell::new(true);
        effect(move || {
            let keys = native.read_keys(&items, &order, first.replace(false));
            untrack(|| native.items_changed(keys));
        });
    }
    // Rows whose reads changed: built again (sent if they differ).
    {
        let native = native.clone();
        effect(move || {
            dirty_tick.get();
            untrack(|| native.rows_dirty());
        });
    }
    // The rows are of something else. After the effect above that reads them:
    // they came in the same update.
    {
        let native = native.clone();
        effect(move || {
            if native.others.get() > 0 {
                untrack(|| native.of_another());
            }
        });
    }
    // What the first row's measuring read changed (`RowHeight::Uniform`):
    // measure it again; the model's effect follows `uniform`.
    {
        let native = native.clone();
        effect(move || {
            if uniform_tick.get() > 0 {
                untrack(|| native.measure_uniform());
            }
        });
    }
    // The app's selection.
    {
        let native = native.clone();
        effect(move || {
            let keys: Vec<K> = match native.selection {
                Selection::None => Vec::new(),
                Selection::Single(sig) => sig.get().into_iter().collect(),
                Selection::Multiple(sig) => sig.get(),
            };
            untrack(|| native.app_selected(keys));
        });
    }
    // The model: resent whole on a change; a new row metric forgets every
    // height.
    let uniform = native.uniform;
    let model = move || {
        let mut m = model();
        if let Some(height) = uniform.get() {
            m.row_height = height;
        }
        m
    };
    let first_model = untrack(&model);
    let column_ids = |m: &TableModel| m.columns.iter().map(|c| c.id).collect::<Vec<_>>();
    let column_widths = |m: &TableModel| m.columns.iter().map(|c| (c.id, c.width)).collect();
    *native.widths.borrow_mut() = column_widths(&first_model);
    native
        .rows_geometry
        .set((first_model.row_height, first_model.row_gap));
    native
        .core
        .borrow_mut()
        .set_columns(column_ids(&first_model), &*native, &mut Vec::new());
    {
        let native = native.clone();
        *native.model.borrow_mut() = Some(first_model.clone());
        let last_uniform = StdCell::new(untrack(|| uniform.get()));
        effect(move || {
            let now = model();
            let m = metrics();
            let u = uniform.get();
            untrack(|| {
                let Some(id) = native.table() else {
                    *native.model.borrow_mut() = Some(now);
                    native.metrics.set(m);
                    return;
                };
                if native.model.borrow().as_ref() != Some(&now) {
                    *native.model.borrow_mut() = Some(now.clone());
                    let columns = column_ids(&now);
                    let widths: Vec<(ColumnId, f32)> = column_widths(&now);
                    let narrower_or_wider = widths.iter().any(|w| {
                        native
                            .widths
                            .borrow()
                            .iter()
                            .any(|o| o.0 == w.0 && o.1 != w.1)
                    });
                    *native.widths.borrow_mut() = widths;
                    native.rows_geometry.set((now.row_height, now.row_gap));
                    native.handle.emit_all(vec![Mutation::SetProp {
                        id,
                        prop: Prop::TableModel(Box::new(now)),
                    }]);
                    // Rows follow the columns' new order.
                    let mut out = Vec::new();
                    native
                        .core
                        .borrow_mut()
                        .set_columns(columns, &*native, &mut out);
                    // Text in a view wraps at the new widths.
                    if narrower_or_wider {
                        native.core.borrow_mut().widths_changed(&mut out);
                    }
                    // Hosted cells take their columns' new widths.
                    native.size_rows(None, &mut out);
                    native.apply(out);
                }
                let remeasured = last_uniform.replace(u) != u;
                if native.metrics.get() != m || remeasured {
                    native.metrics.set(m);
                    // The first row's height is by the new metrics too.
                    native.measure_uniform();
                    let mut out = Vec::new();
                    native.core.borrow_mut().forget_heights(&*native, &mut out);
                    native.apply(out);
                }
            });
        });
    }

    let mut el = Box::new(Element::new(ElementKind::Table));
    el.push_static_prop(Prop::TableModel(Box::new(first_model)));
    // The effect below follows it, not what this table is built in.
    let first_look = untrack(|| look());
    if let Some(l) = first_look {
        el.push_static_prop(Prop::TableLook(Some(Box::new(l))));
    }
    // Assistive technology may press a row where that does something.
    match activates.filter(|_| can_activate) {
        Some(now) => el.push_dynamic(Prop::AccessibilityActions, move || match now() {
            true => AccessibilityActions::PRESS,
            false => AccessibilityActions::NONE,
        }),
        None if can_activate => {
            el.push_static_prop(Prop::AccessibilityActions(AccessibilityActions::PRESS))
        }
        None => {}
    }
    {
        // A theme or appearance change sends the new look (or none).
        let native = native.clone();
        native.look.set(first_look);
        effect(move || {
            let now = look();
            if native.look.get() != now {
                native.look.set(now);
                if let Some(id) = untrack(|| native.table()) {
                    native.handle.emit_all(vec![Mutation::SetProp {
                        id,
                        prop: Prop::TableLook(now.map(Box::new)),
                    }]);
                }
            }
        });
    }
    el.style.fills = crate::style::Fills::Rest;
    el.style.flex_shrink = 1.0;
    el.style.min_height = crate::style::Dim::Px(0.0);
    el.style.min_width = crate::style::Dim::Px(0.0);
    if let Some(h) = max_height {
        el.style.max_height = crate::style::Dim::Px(h);
    }
    if let Some(label) = label {
        el.push_static_prop(Prop::AccessibilityLabel(label));
    }
    if let Some(id) = test_id {
        el.props.push(Prop::AccessibilityIdentifier(id));
    }
    el.interaction.focus_handle = Some(handle);
    el.interaction.shown_width = shown_width;
    if let Some(menu) = context_menu {
        let native = native.clone();
        el.handlers.context_menu = Some(crate::view::presentation::ContextMenuSource {
            // What the row asked about acts on, or the selection (the Menu
            // key); an empty menu shows none.
            build: {
                let rows = native.clone();
                crate::view::presentation::menu_of_rows(
                    of.unwrap_or_else(|| Collection::new(None)),
                    move || match native.menu_target.take() {
                        Some(target) => target,
                        None => Some(native.targets()),
                    },
                    move |keys| rows.may_act_on(keys),
                    menu,
                )
            },
            owner: crate::reactive::current_scope(),
            mounted: None,
        });
        el.push_static_prop(Prop::ContextMenu(true));
    }
    let count = native.count;
    let has_empty = empty.is_some();
    el.interaction.hidden = Some(crate::view::Reactive::Dynamic(Rc::new(move || {
        has_empty && count.get() == 0
    })));
    // Keep the rows core alive with the view.
    {
        let keep = native;
        crate::reactive::on_cleanup(move || drop(keep));
    }
    let table = View {
        place: None,
        node: ViewNode::Element(el),
    };
    let table = match inset {
        None => table,
        Some(inset) => crate::view::Column::new()
            .padding(inset)
            .grow()
            .min_height(0.0)
            .hidden(move || has_empty && count.get() == 0)
            .child(table)
            .into(),
    };
    match empty {
        None => table,
        Some(empty) => crate::view::Column::new()
            .grow()
            .min_height(0.0)
            .child(table)
            .child(
                crate::view::Column::new()
                    .grow()
                    .hidden(move || count.get() != 0)
                    .child(slot::build(&empty)),
            )
            .into(),
    }
}

/// The row metrics of the theme in scope, for a list style's rows, whose
/// least height `height` reads from the theme (so it follows a switch).
pub(crate) fn row_metrics(
    height: impl Fn(&crate::theme::Theme) -> f32 + 'static,
    mode: RowHeight,
) -> Rc<dyn Fn() -> RowMetrics> {
    let theme = use_theme();
    // Kept from the mount: a theme change reads the metrics again outside
    // any core.
    let measurer = crate::runtime::current_measurer();
    let line_height =
        move |style: &crate::theme::TypeStyle| line_height(measurer.as_deref(), style);
    Rc::new(move || {
        let body = theme.type_style(TextRole::Body);
        let footnote = theme.type_style(TextRole::Footnote);
        theme.with(|t| {
            let height = match mode {
                RowHeight::Fixed(l) => l.resolve(t),
                _ => height(t),
            };
            let (inset, detail_inset) = (
                t.space(Space::Xxs),
                if t.idiom.platform == crate::theme::Platform::Windows {
                    t.space(Space::Md)
                } else {
                    t.space(Space::Xxs)
                },
            );
            RowMetrics {
                height,
                line: line_height(&body),
                detail_line: line_height(&footnote),
                inset,
                detail_inset,
                mode,
            }
        })
    })
}

/// One line of `style` as the backend measures it, which a native table
/// draws its text at (the type style's own line height is for themed
/// controls): the same as a composed row's text.
fn line_height(
    measurer: Option<&dyn crate::protocol::TextMeasurer>,
    style: &crate::theme::TypeStyle,
) -> f32 {
    let text = crate::protocol::TextStyle {
        size: style.size,
        weight: style.weight,
        family: style.family,
        line_height: None,
        figures: style.figures,
    };
    measurer.map_or(style.line_height, |m| m.measure("", &text, None).height)
}

/// A column's spec at mount: its id, title and width bounds.
pub(crate) fn column_spec(id: ColumnId, title: &str, width: f32) -> TableColumnSpec {
    TableColumnSpec::new(id, title, width)
}

/// The rows are a list to assistive technology, or a table.
pub(crate) fn semantics(table: bool) -> TableSemantics {
    if table {
        TableSemantics::Table
    } else {
        TableSemantics::List
    }
}

/// The sort mark of `order` among `columns` (by id).
pub(crate) fn table_sort(
    order: Option<&SortOrder>,
    columns: &[(String, ColumnId)],
) -> Option<TableSort> {
    let order = order?;
    let column = columns.iter().find(|(id, _)| *id == order.column)?.1;
    Some(TableSort::new(column, order.direction))
}

// ---------------------------------------------------------------------------
// Warnings (§3.3)

thread_local! {
    static WARNINGS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Print a list's or table's warning, in debug builds only, and keep it
/// for [`take_rows_warnings`].
pub(crate) fn warn(text: String) {
    if cfg!(debug_assertions) {
        eprintln!("{text}");
        WARNINGS.with(|w| w.borrow_mut().push(text));
    }
}

/// The warnings lists and tables printed on this thread since the last
/// call (debug builds only). For tests: no example or gallery page prints
/// one.
#[doc(hidden)]
pub fn take_rows_warnings() -> Vec<String> {
    WARNINGS.with(|w| std::mem::take(&mut *w.borrow_mut()))
}

/// How many rows a list that was not told how to build them holds before
/// it warns (§3.3: the documentation promises a few hundred, and the
/// tests pin 500).
pub const LONG_LIST: usize = 500;

/// A list's name for the warning.
pub(crate) fn list_name(label: &Option<String>) -> String {
    match label {
        Some(l) => format!("the list \"{l}\""),
        None => "a list".to_string(),
    }
}

/// Count with a thousands separator, as the warning prints it.
pub(crate) fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    let group = 3; // digits between separators
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(group) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The long-list warning of a list that builds every row because it was
/// not told otherwise (`why` is `None`), or because it cannot build only
/// the visible ones.
pub(crate) fn long_list_warning(name: &str, rows: usize, why: Option<&str>) -> String {
    match why {
        None => format!(
            "aluminium: {name} builds all of its {} rows, which is slow.\n\
             Add `.build_rows(BuildRows::Visible)` to build only the rows on screen, or\n\
             `.build_rows(BuildRows::All)` to keep this and silence the warning.",
            thousands(rows)
        ),
        Some(why) => format!(
            "aluminium: {name} builds all of its {} rows, which is slow: {why}.",
            thousands(rows)
        ),
    }
}

/// Warn once, the first time `rows()` passes [`LONG_LIST`].
/// The platform of the host mounting a table, read once: a theme change
/// later runs outside any host, where only the compiled platform is known.
pub(crate) fn mounting_platform() -> crate::theme::Platform {
    crate::runtime::with_current_host(|host, _, _| host.platform())
        .unwrap_or_else(crate::runtime::host_platform)
}

/// Whether the mounting backend has the platform's own look for a table.
/// Asked as the table mounts: the core may be busy with the change that a
/// look follows.
pub(crate) fn mounting_own_look() -> bool {
    crate::runtime::with_current_host(|host, _, _| host.metrics().own_table_look()).unwrap_or(false)
}

pub(crate) fn warn_when_long(name: String, why: Option<&'static str>, rows: Memo<usize>) {
    let warned = StdCell::new(false);
    effect(move || {
        let n = rows.get();
        if n > LONG_LIST && !warned.replace(true) {
            warn(long_list_warning(&name, n, why));
        }
    });
}

// ---------------------------------------------------------------------------
// Table

/// One row of a [`Table`] as data: its key and its cells, one per column.
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub struct TableItem<K> {
    pub key: K,
    pub cells: Vec<CellProps>,
    pub disabled: bool,
    pub test_id: Option<String>,
}

impl<K> TableItem<K> {
    pub fn new(key: K, cells: Vec<CellProps>) -> Self {
        Self {
            key,
            cells,
            disabled: false,
            test_id: None,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn test_id(mut self, id: impl Into<String>) -> Self {
        self.test_id = Some(id.into());
        self
    }
}

/// A column of a [`Table`] as data.
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub struct TableColumnProps {
    pub id: String,
    pub title: String,
    pub width: TableColumnWidth,
    pub resizable: bool,
    pub sortable: bool,
    /// `None`: leading, or trailing when the column's cells are numbers.
    pub align: Option<TextAlign>,
}

impl TableColumnProps {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            width: TableColumnWidth::default(),
            resizable: true,
            sortable: false,
            align: None,
        }
    }
}

/// The props of a [`Table`] of plain data (rule 10, `WAVE6.md` §3.2): its
/// columns and keyed items (a value, or a signal the app writes), and the
/// selection and sort signals it reads and writes. [`Table::from_props`]
/// mounts them; the builder methods set the rest.
#[non_exhaustive]
pub struct TableProps<K: 'static> {
    /// The table's accessible name ("Virtual machines").
    pub label: Option<String>,
    pub columns: Vec<TableColumnProps>,
    /// The rows, in order.
    pub items: super::slot::Bound<Vec<TableItem<K>>>,
    pub selection: Selection<K>,
    /// The sort (`None`: the table keeps one of its own).
    pub sort: Option<Signal<Option<SortOrder>>>,
    /// Which rows are built (`None`: the rows on screen; see
    /// [`Table::build_rows`]).
    pub build_rows: Option<BuildRows>,
}

impl<K: 'static> TableProps<K> {
    /// `columns` over `items`, with no label, selection or sort.
    pub fn new(
        columns: Vec<TableColumnProps>,
        items: impl Into<super::slot::Bound<Vec<TableItem<K>>>>,
    ) -> Self {
        Self {
            label: None,
            columns,
            items: items.into(),
            selection: Selection::None,
            sort: None,
            build_rows: None,
        }
    }
}

type RowInfoFn<T> = Rc<dyn for<'a> Fn(&'a T) -> RowInfo<'a>>;

/// Whether a popover is still open.
type IsOpen = Rc<dyn Fn() -> bool>;

/// A table: keyed rows of cells under column headers.
///
/// It builds only the rows on screen and a few around them unless told
/// otherwise ([`build_rows`](Self::build_rows)), sorts by a column with
/// `sort_by` when its header is clicked, and keeps its selection by key
/// across sorts and edits. See `WAVE6.md` §3.3 for every default and its
/// override.
///
/// ```
/// use aluminium_core::prelude::*;
/// use aluminium_core::components::content::{Cell, Table, TableColumn};
///
/// #[derive(Clone)]
/// struct Vm { id: u64, name: String, cpu: f32 }
///
/// let vms = signal(vec![Vm { id: 1, name: "build-01".into(), cpu: 0.25 }]);
/// let selected = signal(Vec::<u64>::new());
/// let table: View = Table::new(move || vms.get(), |vm| vm.id)
///     .label("Virtual machines")
///     .column(TableColumn::new("name", "Name", |vm: &Vm| Cell::text(vm.name.clone()))
///         .sort_by(|a, b| a.name.cmp(&b.name)))
///     .column(TableColumn::new("cpu", "CPU", |vm: &Vm| Cell::number(format!("{:.0}%", vm.cpu * 100.0)))
///         .sort_by(|a, b| a.cpu.total_cmp(&b.cpu)))
///     .multi_selection(selected)
///     .on_activate(|ids| println!("open {ids:?}"))
///     .into();
/// ```
pub struct Table<T: 'static, K: 'static> {
    items: Items<T>,
    key: Rc<dyn Fn(&T) -> K>,
    columns: Vec<TableColumn<T>>,
    label: Option<String>,
    sort: Option<Signal<Option<SortOrder>>>,
    sort_mode: SortMode,
    selection: Selection<K>,
    on_activate: Option<Rc<dyn Fn(Vec<K>)>>,
    /// [`super::list::List::activates_while`].
    activates: Option<Rc<dyn Fn() -> bool>>,
    context_menu: Option<Rc<dyn Fn(Vec<K>) -> Menu>>,
    empty: Option<Slot>,
    build_rows: Option<BuildRows>,
    row_info: Option<RowInfoFn<T>>,
    overscan: Overscan,
    row_height: RowHeight,
    activation: Activation,
    separators: Separators,
    header: bool,
    reorderable_columns: bool,
    layout: Option<Signal<TableLayout>>,
    after_reorder: AfterReorder,
    insertion: Insertion,
    type_select: bool,
    handle: Option<RowsHandle<K>>,
    style: super::list::ListStyle,
    strings: TableStrings,
    disabled: Option<RowPred<T>>,
    test_id: Option<RowText<T>>,
    /// The signal its rows come from ([`Table::from_items`]).
    signal: Option<Model>,
    /// The collection it shows, for its menu.
    of: Option<Collection>,
}

impl<T: 'static, K: Eq + Hash + Clone + 'static> Table<T, K> {
    /// A table of app values `items`, keyed by `key`. Add columns with
    /// [`column`](Self::column).
    ///
    /// Keys must be unique: two rows with one key are two rows, but a
    /// selection by that key picks only one (debug builds warn once).
    pub fn new(items: impl Fn() -> Vec<T> + 'static, key: impl Fn(&T) -> K + 'static) -> Self {
        Self::with_items(Items::Closure(Rc::new(items)), Rc::new(key))
    }

    /// A table of a [`RowStore`]: each edit of the store costs what it
    /// changed, not the length. Keys must be unique, as for
    /// [`Table::new`].
    pub fn from_store(store: &RowStore<T>, key: impl Fn(&T) -> K + 'static) -> Self {
        Self::with_items(Items::Store(store.clone()), Rc::new(key))
    }

    fn with_items(items: Items<T>, key: Rc<dyn Fn(&T) -> K>) -> Self {
        Self {
            items,
            key,
            columns: Vec::new(),
            label: None,
            sort: None,
            sort_mode: SortMode::Builtin,
            selection: Selection::None,
            on_activate: None,
            activates: None,
            context_menu: None,
            empty: None,
            build_rows: None,
            row_info: None,
            overscan: Overscan::Automatic,
            row_height: RowHeight::Automatic,
            activation: Activation::Automatic,
            separators: Separators::Automatic,
            header: true,
            reorderable_columns: false,
            layout: None,
            after_reorder: AfterReorder::KeepLead,
            insertion: Insertion::KeepVisible,
            type_select: true,
            handle: None,
            style: super::list::ListStyle::Plain,
            strings: TableStrings::default(),
            disabled: None,
            test_id: None,
            signal: None,
            of: None,
        }
    }

    pub fn column(mut self, column: TableColumn<T>) -> Self {
        self.columns.push(column);
        self
    }

    /// The table's accessible name.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// The sort the table shows and, with [`SortMode::Builtin`], applies.
    pub fn sort(mut self, sort: Signal<Option<SortOrder>>) -> Self {
        self.sort = Some(sort);
        self
    }

    pub fn sort_mode(mut self, mode: SortMode) -> Self {
        self.sort_mode = mode;
        self
    }

    pub fn selection(mut self, selection: Signal<Option<K>>) -> Self {
        self.selection = Selection::Single(selection);
        self
    }

    pub fn multi_selection(mut self, selection: Signal<Vec<K>>) -> Self {
        self.selection = Selection::Multiple(selection);
        self
    }

    /// Return, or the click [`activation`](Self::activation) names, on
    /// enabled rows: their keys in list order.
    pub fn on_activate(mut self, f: impl Fn(Vec<K>) + 'static) -> Self {
        self.on_activate = Some(Rc::new(f));
        self
    }

    /// [`super::list::List::activates_while`].
    pub(crate) fn activates_while(mut self, f: Rc<dyn Fn() -> bool>) -> Self {
        self.activates = Some(f);
        self
    }

    /// The menu of a context click, for the rows it acts on (the
    /// selection, after a click on an unselected row selects it). It also
    /// runs when a rebuild takes over an open menu, and a table that
    /// switches its source needs a key for each: see
    /// [`List::context_menu`](super::List::context_menu).
    pub fn context_menu(mut self, menu: impl Fn(Vec<K>) -> Menu + 'static) -> Self {
        self.context_menu = Some(Rc::new(menu));
        self
    }

    /// Shown instead of the rows while there are none.
    pub fn empty<V: Into<View>>(mut self, empty: impl Fn() -> V + 'static) -> Self {
        self.empty = Some(Rc::new(move || empty().into()));
        self
    }

    /// Which rows are built: [`BuildRows::Visible`] by default for a table.
    pub fn build_rows(mut self, build: BuildRows) -> Self {
        self.build_rows = Some(build);
        self
    }

    /// Whether a row is enabled, and its text for type-to-select and
    /// search, cheaply, for rows nobody has built. Without it every row
    /// is enabled and the search text is the first text column.
    pub fn row_info(mut self, info: impl for<'a> Fn(&'a T) -> RowInfo<'a> + 'static) -> Self {
        self.row_info = Some(Rc::new(info));
        self
    }

    pub fn overscan(mut self, overscan: Overscan) -> Self {
        self.overscan = overscan;
        self
    }

    pub fn row_height(mut self, height: RowHeight) -> Self {
        self.row_height = height;
        self
    }

    pub fn activation(mut self, activation: Activation) -> Self {
        self.activation = activation;
        self
    }

    pub fn separators(mut self, separators: Separators) -> Self {
        self.separators = separators;
        self
    }

    /// Show the column headers (yes by default).
    pub fn header(mut self, header: bool) -> Self {
        self.header = header;
        self
    }

    pub fn reorderable_columns(mut self, reorderable: bool) -> Self {
        self.reorderable_columns = reorderable;
        self
    }

    /// Keep the columns' widths and order in `layout`, which the app may
    /// store.
    pub fn layout(mut self, layout: Signal<TableLayout>) -> Self {
        self.layout = Some(layout);
        self
    }

    pub fn after_reorder(mut self, after: AfterReorder) -> Self {
        self.after_reorder = after;
        self
    }

    pub fn insertion(mut self, insertion: Insertion) -> Self {
        self.insertion = insertion;
        self
    }

    /// Type-to-select (on by default).
    pub fn type_select(mut self, on: bool) -> Self {
        self.type_select = on;
        self
    }

    pub fn handle(mut self, handle: &RowsHandle<K>) -> Self {
        self.handle = Some(handle.clone());
        self
    }

    pub fn style(mut self, style: super::list::ListStyle) -> Self {
        self.style = style;
        self
    }

    pub fn strings(mut self, strings: TableStrings) -> Self {
        self.strings = strings;
        self
    }

    /// Rows for which `f` is true are drawn but cannot be selected or
    /// activated.
    pub fn disabled(mut self, f: impl Fn(&T) -> bool + 'static) -> Self {
        self.disabled = Some(Rc::new(f));
        self
    }

    /// A stable identifier for UI tests on each row.
    pub fn row_test_id(mut self, f: impl Fn(&T) -> String + 'static) -> Self {
        self.test_id = Some(Rc::new(f));
        self
    }
}

impl<K: Eq + Hash + Clone + 'static> Table<TableItem<K>, K> {
    /// A table of plain data, all its props in one ([`TableProps`]).
    pub fn from_props(props: TableProps<K>) -> Self {
        let TableProps {
            label,
            columns,
            items,
            selection,
            sort,
            build_rows,
        } = props;
        let mut table = Self::from_items(columns, items);
        table.label = label;
        table.selection = selection;
        table.sort = sort;
        table.build_rows = build_rows;
        table
    }

    /// A table of plain data: column props and items (rule 10). The
    /// items' keys must be unique, as for [`Table::new`].
    pub fn from_items(
        columns: Vec<TableColumnProps>,
        items: impl Into<super::slot::Bound<Vec<TableItem<K>>>>,
    ) -> Self {
        let items: super::slot::Bound<Vec<TableItem<K>>> = items.into();
        let read = items.reader();
        let mut table = Self::new(move || read(), |item: &TableItem<K>| item.key.clone());
        if let super::slot::Bound::Signal(items) = &items {
            table.signal = Some(Model::Signal(items.key()));
        }
        for (i, c) in columns.into_iter().enumerate() {
            let mut column =
                TableColumn::new(c.id.clone(), c.title.clone(), move |item: &TableItem<K>| {
                    Cell {
                        props: item.cells.get(i).cloned().unwrap_or_default(),
                        view: None,
                    }
                })
                .width(c.width)
                .resizable(c.resizable);
            if let Some(align) = c.align {
                column = column.align(align);
            }
            if !c.sortable {
                column = column.unsortable();
            }
            table = table.column(column);
        }
        table
            .disabled(|item| item.disabled)
            .row_test_id(|item| item.test_id.clone().unwrap_or_default())
    }
}

impl<K: Eq + Hash + Clone + 'static> From<Vec<TableItem<K>>>
    for super::slot::Bound<Vec<TableItem<K>>>
{
    fn from(items: Vec<TableItem<K>>) -> Self {
        super::slot::Bound::Value(items)
    }
}

/// A column's id on the wire: its place, from 1.
fn column_id(index: usize) -> ColumnId {
    ColumnId(index as u32 + 1)
}

impl<T: 'static, K: Eq + Hash + Clone + 'static> From<Table<T, K>> for View {
    fn from(mut table: Table<T, K>) -> View {
        table.of = table.context_menu.is_some().then(|| {
            Collection::new(match &table.items {
                Items::Store(store) => Some(store.model()),
                Items::Closure(_) => table.signal,
            })
        });
        super::form::scoped_for(table.of.clone(), move || build_table(table))
    }
}

fn build_table<T: 'static, K: Eq + Hash + Clone + 'static>(table: Table<T, K>) -> View {
    let tables =
        crate::runtime::with_current_host(|host, _, _| host.capabilities().tables).unwrap_or(false);
    let rows = table.build_rows;
    let name = list_name(&table.label).replace("the list", "the table");
    if !tables {
        if rows != Some(BuildRows::All) {
            let count = table_count(&table.items);
            warn_when_long(name, Some("this backend has no native table"), count);
        }
        return fallback_table(table);
    }
    // A native table needs a column: one with none is composed, its
    // rows untitled.
    if table.columns.is_empty() {
        return fallback_table(table);
    }
    native_table(table)
}

/// The number of rows, tracked.
fn table_count<T: 'static>(items: &Items<T>) -> Memo<usize> {
    match items {
        Items::Closure(f) => {
            let f = f.clone();
            memo(move || f().len())
        }
        Items::Store(s) => {
            let s = s.clone();
            memo(move || {
                s.track();
                s.len()
            })
        }
    }
}

/// The columns' widths from the theme and their titles: (min, width, max).
fn column_widths<T>(
    columns: &[TableColumn<T>],
    sortable: &[bool],
    sidebar: bool,
) -> Vec<(f32, f32, Option<f32>)> {
    let theme = use_theme();
    let (pad, mark) = theme.with(|t| {
        let pad = crate::theme::row_inset(t, sidebar);
        (pad, t.layout.row_icon_size)
    });
    let style = theme.type_style(TextRole::Body).text_style();
    columns
        .iter()
        .zip(sortable)
        .map(|(c, sorts)| {
            let title =
                crate::runtime::with_current_host(|host, _, _| host.text_width(&c.title, &style))
                    .unwrap_or(c.title.chars().count() as f32 * style.size * 0.6); // an average glyph, headless only
            let least = (title + 2.0 * pad + if *sorts { mark } else { 0.0 }).ceil(); // padding each side
            theme.with(|t| match c.width {
                TableColumnWidth::Fixed(l) => {
                    let w = l.resolve(t);
                    (w, w, Some(w))
                }
                TableColumnWidth::Fit => (least, least, None),
                TableColumnWidth::Flexible { min, ideal, max } => {
                    let set = min.map(|l| l.resolve(t));
                    let ideal = ideal.map(|l| l.resolve(t));
                    let max = max.map(|l| l.resolve(t));
                    // What the title needs is a default: the app's own
                    // numbers win over it.
                    let own = max.into_iter().chain(ideal).fold(least, f32::min);
                    let min = set.unwrap_or(own);
                    // The least wins over the most.
                    let max = max.map(|max| max.max(min));
                    // No token names a column's ideal width: twice what
                    // the title needs, so a flexible column has room.
                    let ideal = ideal.unwrap_or(set.unwrap_or(least) * 2.0);
                    let ideal = super::columns::Column::bounded(min, ideal, max);
                    (min, ideal, max)
                }
            })
        })
        .collect()
}

fn native_table<T: 'static, K: Eq + Hash + Clone + 'static>(table: Table<T, K>) -> View {
    let Table {
        items,
        key,
        columns,
        label,
        sort,
        sort_mode,
        selection,
        on_activate,
        activates,
        context_menu,
        empty,
        build_rows,
        row_info,
        overscan,
        row_height,
        activation,
        separators,
        header,
        reorderable_columns,
        layout,
        after_reorder,
        insertion,
        type_select,
        handle,
        style,
        strings,
        disabled,
        test_id,
        signal: _,
        of,
    } = table;
    let theme = use_theme();
    let sort = sort.unwrap_or_else(|| signal(None));
    // The columns' widths and order live in a layout: the app's, or one
    // of the table's own, so hosted cells follow a resize either way.
    let layout = layout.unwrap_or_else(|| signal(TableLayout::default()));
    let sortable: Vec<bool> = columns
        .iter()
        .map(|c| c.sortable && (c.sort_by.is_some() || sort_mode == SortMode::App))
        .collect();
    let sidebar = style == super::list::ListStyle::Sidebar;
    let widths = column_widths(&columns, &sortable, sidebar);
    // The table's width as laid out, which the flexible columns share.
    let shown_width = signal(0.0f32);
    let flexible: Vec<bool> = columns
        .iter()
        .map(|c| matches!(c.width, TableColumnWidth::Flexible { .. }))
        .collect();
    // The columns whose least width is the app's, not the title's.
    let least_set: Vec<bool> = columns
        .iter()
        .map(|c| matches!(c.width, TableColumnWidth::Flexible { min: Some(_), .. }))
        .collect();
    let leasts = Rc::new(RefCell::new(
        widths.iter().map(|w| w.0).collect::<Vec<f32>>(),
    ));
    let shares: Rc<RefCell<super::columns::Widths>> = Rc::default();
    // `Fit` columns grow to the widest cell built so far: what the rows'
    // building measured (`grown`), then the model's widths (`fit`).
    let fits: Vec<usize> = columns
        .iter()
        .enumerate()
        .filter(|(_, c)| c.width == TableColumnWidth::Fit)
        .map(|(i, _)| i)
        .collect();
    let fit = signal(vec![0.0f32; columns.len()]);
    let grown: Rc<RefCell<Vec<f32>>> = Rc::new(RefCell::new(vec![0.0; columns.len()]));
    // A column with no alignment of its own is trailing once a built row
    // has a number in it (`seen`, then `numbers` for the model).
    let unaligned: Vec<usize> = columns
        .iter()
        .enumerate()
        .filter(|(_, c)| c.align.is_none())
        .map(|(i, _)| i)
        .collect();
    let numbers = signal(vec![false; columns.len()]);
    let seen: Rc<RefCell<Vec<bool>>> = Rc::new(RefCell::new(vec![false; columns.len()]));
    // A cell's width: the wider of its text and its detail.
    let measure_cell: Rc<dyn Fn(&Cell) -> f32> = {
        let measurer = crate::runtime::current_measurer();
        let body = theme.type_style(TextRole::Body).text_style();
        let footnote = theme.type_style(TextRole::Footnote).text_style();
        let pad = theme.with(|t| crate::theme::row_inset(t, sidebar));
        Rc::new(move |cell: &Cell| {
            let measure = |text: &str, style: &crate::protocol::TextStyle| {
                if text.is_empty() {
                    return 0.0;
                }
                match &measurer {
                    Some(m) => m.measure(text, style, None).width,
                    None => text.chars().count() as f32 * style.size * 0.6, // an average glyph
                }
            };
            let w = measure(&cell.props.text, &body).max(measure(&cell.props.detail, &footnote));
            (w + 2.0 * pad).ceil() // padding each side
        })
    };
    let after_rows: Rc<dyn Fn()> = {
        let grown = grown.clone();
        let seen = seen.clone();
        Rc::new(move || {
            let s = seen.borrow().clone();
            if untrack(|| numbers.with(|n| *n != s)) {
                numbers.set(s);
            }
            let g = grown.borrow().clone();
            let wider = untrack(|| fit.with(|f| g.iter().zip(f).any(|(a, b)| a > b)));
            if wider {
                fit.update(|f| {
                    for (a, b) in f.iter_mut().zip(&g) {
                        *a = a.max(*b);
                    }
                });
            }
        })
    };
    let ids: Vec<(String, ColumnId)> = columns
        .iter()
        .enumerate()
        .map(|(i, c)| (c.id.clone(), column_id(i)))
        .collect();
    let metrics = row_metrics(
        |t| t.layout.row_height(crate::protocol::ControlSize::Regular),
        row_height,
    );
    let platform = theme.with(|t| t.idiom.platform);
    let specs: Vec<TableColumnSpec> = columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let (min, width, max) = widths[i];
            let mut spec = column_spec(column_id(i), &c.title, width);
            spec.min = min;
            spec.max = max;
            spec.align = c.align.unwrap_or(TextAlign::Start);
            spec.resizable = c.resizable;
            spec.sortable = sortable[i];
            spec
        })
        .collect();
    let look: Rc<dyn Fn() -> Option<crate::protocol::TableLook>> = {
        let (theme, platform) = (theme.clone(), mounting_platform());
        let own = mounting_own_look();
        let style = super::list::ListStyle::Plain;
        Rc::new(move || super::list::table_look(&theme, style, platform, own))
    };
    let table_style = match style {
        super::list::ListStyle::Sidebar => crate::protocol::TableStyle::Sidebar,
        super::list::ListStyle::Pane => crate::protocol::TableStyle::Pane,
        _ => crate::protocol::TableStyle::Plain,
    };
    // What the backend keeps of the width: a native style's padding round
    // the rows, and a scroll bar that takes room.
    let kept = {
        let look = look.clone();
        let last = StdCell::new(0.0);
        let changes = crate::view::presentation::use_metrics_changes();
        move || {
            changes();
            let look = look();
            // The core may be busy with the change this follows.
            let now = crate::runtime::with_current_host(|host, _, _| host.metrics());
            last.set(now.map_or(last.get(), |m| m.table_inset(table_style, look.as_ref())));
            last.get()
        }
    };
    // The columns as the sharing takes them, now: a width in the layout is
    // the column's own.
    let sharing = {
        let (ids, specs) = (ids.clone(), specs.clone());
        move |layout: &TableLayout| -> Vec<super::columns::Column> {
            let own = |id: &String| layout.widths.iter().find(|(c, _)| c == id).map(|w| w.1);
            let column = |i: usize, spec: &TableColumnSpec| {
                let set = own(&ids[i].0);
                // A width kept from before is within the bounds the app gives
                // the column now. The title's own width is no such bound: the
                // layout says what the user chose. The user may go back to the
                // least the column has had since.
                let least = match set {
                    Some(width) if flexible[i] && !least_set[i] => leasts.borrow()[i].min(width),
                    _ => spec.min,
                };
                leasts.borrow_mut()[i] = least;
                let bounded = |w: f32| match flexible[i] {
                    true => super::columns::Column::bounded(least, w, spec.max),
                    false => w,
                };
                super::columns::Column {
                    min: least,
                    width: match set {
                        Some(width) => bounded(width),
                        None => spec.width.max(fit.with(|f| f[i])),
                    },
                    max: spec.max,
                    flexible: flexible[i] && set.is_none(),
                }
            };
            specs
                .iter()
                .enumerate()
                .map(|(i, s)| column(i, s))
                .collect()
        }
    };
    let model = {
        let ids = ids.clone();
        let metrics = metrics.clone();
        let mode = selection.mode();
        let (shares, sharing) = (shares.clone(), sharing.clone());
        Rc::new(move || {
            let order = sort.get();
            let m = metrics();
            let mut specs = specs.clone();
            numbers.with(|n| {
                for (spec, number) in specs.iter_mut().zip(n) {
                    if *number {
                        spec.align = TextAlign::End;
                    }
                }
            });
            let room = (shown_width.get() - kept()).max(0.0);
            layout.with(|l| {
                let columns = sharing(l);
                let widths = shares.borrow_mut().in_room(&columns, &l.widths, room);
                for ((spec, width), column) in specs.iter_mut().zip(widths).zip(columns) {
                    spec.width = width;
                    spec.min = column.min;
                }
                specs = in_layout_order(std::mem::take(&mut specs), &ids, &l.order);
            });
            let mut model = TableModel::new(specs, m.height);
            model.semantics = TableSemantics::Table;
            model.header = header;
            model.reorderable_columns = reorderable_columns;
            model.selection = match mode {
                SelectionMode::None => crate::protocol::TableSelection::None,
                SelectionMode::Single => crate::protocol::TableSelection::Single,
                _ => crate::protocol::TableSelection::Multiple,
            };
            model.activation = match activation {
                Activation::SingleClick => crate::protocol::RowActivation::SingleClick,
                _ => crate::protocol::RowActivation::DoubleClick,
            };
            model.style = table_style;
            model.separators = resolve_separators(separators, true, platform);
            model.sort = table_sort(order.as_ref(), &ids);
            model
        }) as Rc<dyn Fn() -> TableModel>
    };
    let cell_fns: Vec<CellFn<T>> = columns.iter().map(|c| c.cell.clone()).collect();
    let content: ContentFn<T> = {
        let ids = ids.clone();
        let cell_fns = cell_fns.clone();
        let disabled = disabled.clone();
        let test_id = test_id.clone();
        let row_info = row_info.clone();
        let fits = fits.clone();
        let grown = grown.clone();
        let measure_cell = measure_cell.clone();
        let unaligned = unaligned.clone();
        let seen = seen.clone();
        Rc::new(move |item: &T, m: &RowMetrics| {
            let cells: Vec<Cell> = cell_fns.iter().map(|f| f(item)).collect();
            if unaligned.iter().any(|&i| cells[i].props.digits) {
                let mut seen = seen.borrow_mut();
                for &i in &unaligned {
                    seen[i] |= cells[i].props.digits;
                }
            }
            if !fits.is_empty() {
                let mut grown = grown.borrow_mut();
                // A view's text is not drawn, and takes no width or lines.
                for &i in fits.iter().filter(|i| cells[**i].view.is_none()) {
                    let w = measure_cell(&cells[i]);
                    grown[i] = grown[i].max(w);
                }
            }
            let lines = cells
                .iter()
                .filter(|c| c.view.is_none())
                .map(|c| c.props.lines as u32)
                .max()
                .unwrap_or(1);
            let detail = cells
                .iter()
                .filter(|c| !c.props.detail.is_empty())
                .map(|c| c.props.detail_lines as u32)
                .max()
                .unwrap_or(0);
            let enabled = match &row_info {
                Some(info) => info(item).enabled,
                None => !disabled.as_ref().is_some_and(|d| d(item)),
            };
            let label = cells
                .iter()
                .find(|c| !c.props.text.is_empty())
                .map(|c| c.props.text.clone())
                .unwrap_or_default();
            // In the columns' order on screen (the layout's).
            let mut table_cells: Vec<Option<TableCell>> =
                cells.iter().map(|c| Some(c.table_cell())).collect();
            let order = untrack(|| layout.with(|l| layout_positions(&ids, &l.order)));
            RowContent {
                cells: order
                    .into_iter()
                    .filter_map(|i| table_cells[i].take())
                    .collect(),
                height: m.height_of(lines, detail),
                enabled,
                label,
                help: String::new(),
                identifier: test_id.as_ref().map(|f| f(item)).unwrap_or_default(),
            }
        })
    };
    let hosted: Option<HostedFn<T>> = {
        let cell_fns = cell_fns.clone();
        Some(Rc::new(move |item: &T| {
            cell_fns
                .iter()
                .enumerate()
                .filter_map(|(i, f)| f(item).view.map(|v| (column_id(i), v)))
                .collect()
        }))
    };
    let info: Rc<dyn Fn(&T) -> Info> = match row_info {
        Some(f) => Rc::new(move |item: &T| {
            let i = f(item);
            Info {
                enabled: i.enabled,
                search: i.search.into_owned(),
            }
        }),
        None => {
            let cell_fns = cell_fns.clone();
            Rc::new(move |item: &T| Info {
                enabled: !disabled.as_ref().is_some_and(|d| d(item)),
                search: cell_fns
                    .iter()
                    .map(|f| f(item).props.text)
                    .find(|t| !t.is_empty())
                    .unwrap_or_default(),
            })
        }
    };
    let identifier: Rc<dyn Fn(&T) -> String> = match test_id {
        Some(f) => f,
        None => Rc::new(|_| String::new()),
    };
    // A built-in sort orders the closure's items.
    let order: Option<OrderFn<T>> = match sort_mode {
        SortMode::App => None,
        SortMode::Builtin => {
            let compares: Vec<(String, Option<Compare<T>>)> = columns
                .iter()
                .map(|c| (c.id.clone(), c.sort_by.clone()))
                .collect();
            Some(Rc::new(move |items: &[T]| {
                sort_permutation(items, sort.get().as_ref(), &compares)
            }))
        }
    };
    let on_sort: Option<Rc<dyn Fn(ColumnId)>> = {
        let ids = ids.clone();
        let sortable = sortable.clone();
        let titles: Vec<String> = columns.iter().map(|c| c.title.clone()).collect();
        Some(Rc::new(move |column: ColumnId| {
            let Some(i) = ids.iter().position(|(_, c)| *c == column) else {
                return;
            };
            if !sortable[i] {
                return;
            }
            let id = ids[i].0.clone();
            let next = match untrack(|| sort.get()) {
                Some(o) if o.column == id && o.direction == SortDirection::Ascending => {
                    SortOrder::descending(id)
                }
                _ => SortOrder::ascending(id),
            };
            let said = strings.sorted(&titles[i], next.direction);
            sort.set(Some(next));
            crate::view::chrome::announce(said);
        }))
    };
    // Resizes and moves are kept in the layout.
    let on_columns: Option<ColumnsFn> = Some({
        let ids = ids.clone();
        Rc::new(move |event: &Event| {
            let name = |column: ColumnId| {
                ids.iter()
                    .find(|(_, c)| *c == column)
                    .map(|(id, _)| id.clone())
            };
            match *event {
                Event::ColumnResized { column, width, .. } => {
                    let Some(at) = ids.iter().position(|(_, c)| *c == column) else {
                        return;
                    };
                    let mut now = untrack(|| layout.get());
                    let id = &ids[at].0;
                    match now.widths.iter_mut().find(|(c, _)| c == id) {
                        Some(entry) => entry.1 = width,
                        None => now.widths.push((id.clone(), width)),
                    }
                    let order = layout_positions(&ids, &now.order);
                    let columns = untrack(|| sharing(&now));
                    let mut shares = shares.borrow_mut();
                    shares.resized(&columns, &order, at, columns[at].width, &now.widths);
                    drop(shares);
                    layout.set(now);
                }
                Event::ColumnMoved { column, to, .. } => {
                    let Some(id) = name(column) else { return };
                    layout.update(|l| {
                        let mut order: Vec<String> = if l.order.is_empty() {
                            ids.iter().map(|(c, _)| c.clone()).collect()
                        } else {
                            l.order.clone()
                        };
                        order.retain(|c| *c != id);
                        let to = (to as usize).min(order.len());
                        order.insert(to, id);
                        l.order = order;
                    });
                }
                _ => {}
            }
        }) as Rc<dyn Fn(&Event)>
    });
    let parts = NativeParts {
        label,
        items,
        key,
        content,
        hosted,
        info,
        identifier,
        model,
        metrics,
        selection,
        on_activate,
        context_menu,
        of,
        empty,
        overscan,
        build_all: build_rows == Some(BuildRows::All),
        after_reorder,
        insertion,
        type_select,
        handle,
        on_sort,
        on_columns,
        order,
        max_height: None,
        test_id: None,
        after_rows: Some(after_rows),
        activates,
        menu_selects: style != super::list::ListStyle::Sidebar,
        inset: None,
        look,
        shown_width: Some(shown_width),
    };
    mount_native(parts)
}

/// `specs` in the layout's `order` (column ids); columns it does not
/// name follow in their declared order.
fn in_layout_order(
    specs: Vec<TableColumnSpec>,
    ids: &[(String, ColumnId)],
    order: &[String],
) -> Vec<TableColumnSpec> {
    let mut specs: Vec<Option<TableColumnSpec>> = specs.into_iter().map(Some).collect();
    layout_positions(ids, order)
        .into_iter()
        .filter_map(|i| specs[i].take())
        .collect()
}

/// The declared index of each column in the layout's `order`; columns
/// it does not name follow in their declared order.
fn layout_positions(ids: &[(String, ColumnId)], order: &[String]) -> Vec<usize> {
    let mut seen = vec![false; ids.len()];
    let mut out = Vec::with_capacity(ids.len());
    for name in order {
        if let Some(i) = ids.iter().position(|(c, _)| c == name) {
            if !std::mem::replace(&mut seen[i], true) {
                out.push(i);
            }
        }
    }
    out.extend((0..ids.len()).filter(|i| !seen[*i]));
    out
}

/// What [`Separators::Automatic`] means: none on a list; on a table, none
/// on macOS and Windows and lines on GNOME.
pub(crate) fn resolve_separators(
    separators: Separators,
    table: bool,
    platform: crate::theme::Platform,
) -> crate::protocol::RowSeparators {
    use crate::protocol::RowSeparators as R;
    match separators {
        Separators::None => R::None,
        Separators::Lines => R::Lines,
        Separators::Alternating => R::Alternating,
        Separators::Automatic if table && platform == crate::theme::Platform::Linux => R::Lines,
        Separators::Automatic => R::None,
    }
}

// ---------------------------------------------------------------------------
// The fallback without `tables`: a composed grid on the composed list

/// One row of the fallback, as data: what the composed list shows.
struct FallbackRow<K> {
    key: K,
    row: super::list::ListRowProps,
    /// The cells after the title (and the first, if it hosts a view), by
    /// column index.
    cells: Vec<(usize, CellProps, Option<ViewFn>)>,
}

impl<K: Clone> Clone for FallbackRow<K> {
    fn clone(&self) -> Self {
        Self {
            key: self.key.clone(),
            row: self.row.clone(),
            cells: self.cells.clone(),
        }
    }
}

fn fallback_table<T: 'static, K: Eq + Hash + Clone + 'static>(table: Table<T, K>) -> View {
    let Table {
        items,
        key,
        columns,
        label,
        sort,
        sort_mode,
        selection,
        on_activate,
        activates,
        context_menu,
        empty,
        disabled,
        row_info,
        test_id,
        header,
        handle,
        activation,
        type_select,
        style,
        strings,
        of,
        ..
    } = table;
    let sort = sort.unwrap_or_else(|| signal(None));
    let sortable: Vec<bool> = columns
        .iter()
        .map(|c| c.sortable && (c.sort_by.is_some() || sort_mode == SortMode::App))
        .collect();
    let sidebar = style == super::list::ListStyle::Sidebar;
    let widths = column_widths(&columns, &sortable, sidebar);
    let cell_fns: Vec<CellFn<T>> = columns.iter().map(|c| c.cell.clone()).collect();
    let compares: Vec<(String, Option<Compare<T>>)> = columns
        .iter()
        .map(|c| (c.id.clone(), c.sort_by.clone()))
        .collect();
    // Each item as the composed list's data, in the sort's order.
    let to_row = move |item: &T| -> FallbackRow<K> {
        let cells: Vec<Cell> = cell_fns.iter().map(|f| f(item)).collect();
        let first = cells.first().cloned().unwrap_or_else(|| Cell::text(""));
        // The row's name, and what typing finds it by: its first text, as
        // of a native table.
        let name = cells.iter().map(|c| &c.props.text).find(|t| !t.is_empty());
        let mut row = super::list::ListRowProps::new(name.cloned().unwrap_or_default());
        // Drawn only where it is the first column's: a view there draws
        // itself.
        row.title_hidden = first.view.is_some() || first.props.text.is_empty();
        if first.view.is_none() {
            if !first.props.detail.is_empty() {
                row = row.subtitle(first.props.detail.clone());
            }
            row.icon = first.props.icon.clone();
            row.title_lines = first.props.lines as u32;
        }
        let enabled = match &row_info {
            Some(info) => info(item).enabled,
            None => !disabled.as_ref().is_some_and(|d| d(item)),
        };
        row = row.disabled(!enabled);
        if let Some(id) = test_id
            .as_ref()
            .map(|f| f(item))
            .filter(|id| !id.is_empty())
        {
            row = row.test_id(id);
        }
        // The first column is the row's title; a view there (a control)
        // goes before the other columns' cells.
        FallbackRow {
            key: key(item),
            row,
            cells: cells
                .into_iter()
                .enumerate()
                .filter(|(i, c)| *i > 0 || c.view.is_some())
                .map(|(i, c)| (i, c.props, c.view))
                .collect(),
        }
    };
    let read: Rc<dyn Fn() -> Vec<FallbackRow<K>>> = match items {
        Items::Closure(f) => Rc::new(move || {
            let items = f();
            in_order(&items, sort_mode, sort, &compares, &to_row)
        }),
        // The fallback builds every row anyway: a store is read whole.
        Items::Store(s) => Rc::new(move || {
            s.track();
            s.with(|rows| in_order(rows, sort_mode, sort, &compares, &to_row))
        }),
    };
    // A column with no alignment of its own is trailing when its cells are
    // numbers: its cells (each by its own) and its header title (once a
    // row has one). The first column is the rows' title, always leading.
    let aligns: Vec<Option<TextAlign>> = columns.iter().map(|c| c.align).collect();
    let numbers = signal(vec![false; columns.len()]);
    let read: Rc<dyn Fn() -> Vec<FallbackRow<K>>> = {
        let aligns = aligns.clone();
        Rc::new(move || {
            let rows = read();
            let mut seen = vec![false; aligns.len()];
            for r in &rows {
                for (i, props, _) in &r.cells {
                    seen[*i] |= *i > 0 && aligns[*i].is_none() && props.digits;
                }
            }
            if untrack(|| numbers.with(|n| *n != seen)) {
                numbers.set(seen);
            }
            rows
        })
    };
    let cell_aligns = aligns.clone();
    let all_widths: Vec<f32> = widths.iter().map(|w| w.1).collect();
    let row = move |r: &FallbackRow<K>| {
        let mut row = super::list::ListRow {
            props: r.row.clone(),
            accessory: None,
        };
        if !r.cells.is_empty() {
            let mut accessory = crate::view::Row::new();
            for (i, props, view) in &r.cells {
                let view: View = match view {
                    Some(build) => build(),
                    None => crate::view::Text::new(props.text.clone()).into(),
                };
                let width = all_widths.get(*i).copied().unwrap_or_default();
                let align = match cell_aligns.get(*i).copied().flatten() {
                    Some(align) => align,
                    None if props.digits && *i > 0 => TextAlign::End,
                    None => TextAlign::Start,
                };
                let mut cell = crate::view::Column::new().width(width);
                if let Some(align) = cross_align(align) {
                    cell = cell.align(align);
                }
                accessory = accessory.child(cell.child(view));
            }
            row = row.accessory(accessory);
        }
        row
    };
    let mut list = super::list::List::new(move || read(), |r: &FallbackRow<K>| r.key.clone(), row);
    if let Some(label) = label {
        list = list.label(label);
    }
    list = match selection {
        Selection::Single(s) => list.selection(s),
        Selection::Multiple(s) => list.multi_selection(s),
        Selection::None => list,
    };
    if let Some(f) = on_activate {
        list = list.on_activate(move |keys| f(keys));
    }
    if let Some(now) = activates {
        list = list.activates_while(now);
    }
    list = list
        .activation(activation)
        .type_select(type_select)
        .style(style);
    if let Some(menu) = context_menu {
        list = list.context_menu(move |keys| menu(keys)).part_of(of);
    }
    if let Some(empty) = empty {
        list = list.empty(move || empty());
    }
    // Every row is built (and the warning was the table's to give).
    list = list.build_rows(BuildRows::All);
    if let Some(h) = handle {
        list = list.handle(&h);
    }
    let mut column = crate::view::Column::new().min_height(0.0);
    crate::view::ElementBuilder::el_mut(&mut column).style.fills = crate::style::Fills::Rest;
    if header {
        let titles: Vec<(String, String)> = columns
            .iter()
            .map(|c| (c.id.clone(), c.title.clone()))
            .collect();
        let bar = move || {
            let mut bar = crate::view::Row::new();
            for (i, (id, title)) in titles.iter().enumerate() {
                let align = aligns[i].unwrap_or(if numbers.with(|n| n[i]) {
                    TextAlign::End
                } else {
                    TextAlign::Start
                });
                bar = bar.child(header_title(
                    id.clone(),
                    title.clone(),
                    widths[i].1,
                    sortable[i].then(|| (sort, strings.clone())),
                    align,
                ));
            }
            View::from(bar)
        };
        column = column.child(crate::view::Dyn::new(bar));
    }
    column.child(list).into()
}

/// A composed table's header title: a sort button and its mark when the
/// column sorts, plain text otherwise; `align` places it in its `width`.
fn header_title(
    id: String,
    title: String,
    width: f32,
    sorts: Option<(Signal<Option<SortOrder>>, TableStrings)>,
    align: TextAlign,
) -> View {
    let Some((sort, strings)) = sorts else {
        let mut cell = crate::view::Column::new().width(width);
        if let Some(align) = cross_align(align) {
            cell = cell.align(align);
        }
        return cell
            .child(crate::view::Text::new(title).color(crate::theme::ColorToken::SecondaryLabel))
            .into();
    };
    let said = (strings, title.clone());
    let clicked = id.clone();
    let button = crate::view::Button::new(title).on_click(move || {
        let id = &clicked;
        let next = match untrack(|| sort.get()) {
            Some(o) if o.column == *id && o.direction == SortDirection::Ascending => {
                SortOrder::descending(id.clone())
            }
            _ => SortOrder::ascending(id.clone()),
        };
        let message = said.0.sorted(&said.1, next.direction);
        sort.set(Some(next));
        crate::view::chrome::announce(message);
    });
    let mark = crate::view::Text::dynamic(move || match sort.get() {
        Some(o) if o.column == id => match o.direction {
            SortDirection::Descending => "▼".to_string(),
            _ => "▲".to_string(),
        },
        _ => String::new(),
    });
    let mut row = crate::view::Row::new().width(width);
    if let Some(justify) = main_justify(align) {
        row = row.justify(justify);
    }
    row.child(button).child(mark).into()
}

/// A column's text alignment as its cross-axis alignment (`None`: the
/// default, leading).
fn cross_align(align: TextAlign) -> Option<crate::style::Align> {
    match align {
        TextAlign::Start => None,
        TextAlign::Center => Some(crate::style::Align::Center),
        TextAlign::End => Some(crate::style::Align::End),
    }
}

/// A row's text alignment as its main-axis distribution.
fn main_justify(align: TextAlign) -> Option<crate::style::Justify> {
    match align {
        TextAlign::Start => None,
        TextAlign::Center => Some(crate::style::Justify::Center),
        TextAlign::End => Some(crate::style::Justify::End),
    }
}

/// The indexes of `items` in `order` by its column's comparator, stable;
/// `None` when nothing sorts (no order, or a column without one).
fn sort_permutation<T>(
    items: &[T],
    order: Option<&SortOrder>,
    compares: &[(String, Option<Compare<T>>)],
) -> Option<Vec<usize>> {
    let order = order?;
    let cmp = compares
        .iter()
        .find(|(id, _)| *id == order.column)
        .and_then(|(_, c)| c.clone())?;
    let mut perm: Vec<usize> = (0..items.len()).collect();
    match order.direction {
        SortDirection::Descending => perm.sort_by(|a, b| cmp(&items[*b], &items[*a])),
        _ => perm.sort_by(|a, b| cmp(&items[*a], &items[*b])),
    }
    Some(perm)
}

/// The fallback's rows of `items`, sorted by a built-in sort.
fn in_order<T, R>(
    items: &[T],
    sort_mode: SortMode,
    sort: Signal<Option<SortOrder>>,
    compares: &[(String, Option<Compare<T>>)],
    to_row: &dyn Fn(&T) -> R,
) -> Vec<R> {
    let perm = match sort_mode {
        SortMode::Builtin => sort_permutation(items, sort.get().as_ref(), compares),
        SortMode::App => None,
    };
    match perm {
        Some(perm) => perm.iter().map(|i| to_row(&items[*i])).collect(),
        None => items.iter().map(to_row).collect(),
    }
}

// ---------------------------------------------------------------------------
// The composite kind (tree ops)

use crate::tree::composite::build::{Bindable, CellFactory, HasViews};
use crate::tree::composite::{
    Composite, CompositeSpec, FieldSpec, PropDefault, PropSpec, PropType, Record, SlotSpec, Value,
};
use crate::tree::{ColumnLayout, NodeEventKind};

/// A `rows` stream write: a list of edits, applied in order. Each edit is
/// one of `{ at, remove, insert }`, `{ from, count, to }`, `{ at, set }`
/// or `{ order }` (the old index of each row, in its new order).
pub(crate) const fn row_edit_fields(rows: &'static [FieldSpec]) -> [FieldSpec; 8] {
    [
        FieldSpec::count("at"),
        FieldSpec::count("remove"),
        FieldSpec::new("insert", PropType::Records(rows)),
        FieldSpec::count("from"),
        FieldSpec::count("count"),
        FieldSpec::count("to"),
        FieldSpec::new("set", PropType::Records(rows)),
        FieldSpec::new("order", PropType::IntList),
    ]
}

/// The records of the field `name` of `edit`.
fn records_in(edit: &Record, name: &str) -> Vec<Record> {
    match edit.get(name) {
        Some(Value::List(items)) => items
            .iter()
            .filter_map(|v| match v {
                Value::Record(fields) => Some(Record(fields.clone())),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// One edit of a `rows` write, checked against the rows it is for.
enum Edit {
    Order(Vec<usize>),
    Move {
        from: usize,
        count: usize,
        to: usize,
    },
    Set {
        at: usize,
        rows: Vec<Record>,
    },
    Splice {
        at: usize,
        remove: usize,
        insert: Vec<Record>,
    },
}

impl Edit {
    /// `edit` for `len` rows, or `None` where it names rows that are not
    /// there, or gives a field a value that is no index. A field left out
    /// (or null) has its default. `len` is then the number of rows after it.
    fn read(edit: &Record, len: &mut usize) -> Option<Edit> {
        let given = |name: &str| edit.get(name).filter(|v| **v != Value::Null);
        let index = |v: &Value| match v {
            Value::Int(i) => Some(u32::try_from(*i).ok()? as usize),
            _ => None,
        };
        // `None` where it does not convert, `Some(None)` where left out.
        let n = |name: &str| match given(name) {
            Some(v) => index(v).map(Some),
            None => Some(None),
        };
        let (at, remove) = (n("at")?, n("remove")?);
        let (from, count, to) = (n("from")?, n("count")?, n("to")?);
        let fits = |at: usize, count: usize| at.checked_add(count).is_some_and(|end| end <= *len);
        if let Some(order) = given("order") {
            let Value::List(order) = order else {
                return None;
            };
            // Every row, once.
            let mut seen = vec![false; *len];
            let mut old = Vec::with_capacity(*len);
            for i in order {
                let i = index(i)?;
                if std::mem::replace(seen.get_mut(i)?, true) {
                    return None;
                }
                old.push(i);
            }
            return (old.len() == *len).then_some(Edit::Order(old));
        }
        if from.is_some() || count.is_some() || to.is_some() {
            // Where rows move from and to has no default.
            let (from, count, to) = (from?, count?, to?);
            let there = fits(from, count) && fits(to, count);
            return there.then_some(Edit::Move { from, count, to });
        }
        if given("set").is_some() {
            let at = at.unwrap_or(0);
            let rows = records_in(edit, "set");
            return fits(at, rows.len()).then_some(Edit::Set { at, rows });
        }
        let (at, remove) = (at.unwrap_or(*len), remove.unwrap_or(0));
        if !fits(at, remove) {
            return None;
        }
        let insert = records_in(edit, "insert");
        *len = *len - remove + insert.len();
        Some(Edit::Splice { at, remove, insert })
    }
}

/// Apply one write to `rows` to `store`, making each new row with
/// `make(index, record)`. A write with an edit [`Edit::read`] refuses is
/// refused whole (`false`): no row of it is made, so what its rows name stays the
/// client's.
pub(crate) fn apply_row_edits<T: HasViews + 'static>(
    store: &RowStore<T>,
    write: Value,
    make: &dyn Fn(usize, &Record) -> T,
) -> bool {
    let Value::List(edits) = write else {
        return false;
    };
    let mut len = store.len();
    let read = |edit| match edit {
        Value::Record(fields) => Edit::read(&Record(fields), &mut len),
        _ => None,
    };
    let Some(edits) = edits.into_iter().map(read).collect::<Option<Vec<_>>>() else {
        return false;
    };
    let made = |at: usize, rows: &[Record]| -> Vec<T> {
        let rows = rows.iter().enumerate();
        rows.map(|(i, r)| make(at + i, r)).collect()
    };
    for edit in edits {
        match edit {
            Edit::Order(order) => {
                let rows = store.with(|rows| order.iter().map(|&i| rows[i].clone()).collect());
                store.set_all(rows);
            }
            Edit::Move { from, count, to } => store.move_row(from, count, to),
            Edit::Set { at, rows } => {
                for (i, mut row) in made(at, &rows).into_iter().enumerate() {
                    store.update(at + i, |t| {
                        row.take_over(t);
                        *t = row;
                    });
                }
            }
            Edit::Splice { at, remove, insert } => {
                store.splice(at..at + remove, made(at, &insert));
            }
        }
    }
    true
}

/// A single selection kept in step with a list of selected keys (the
/// bound `selected` prop): the first key.
pub(crate) fn single_of(selected: Signal<Vec<String>>) -> Signal<Option<String>> {
    let one = signal(untrack(|| selected.with(|keys| keys.first().cloned())));
    effect(move || {
        let first = selected.with(|keys| keys.first().cloned());
        if untrack(|| one.with(|o| *o != first)) {
            one.set(first);
        }
    });
    effect(move || {
        let keys: Vec<String> = one.get().into_iter().collect();
        if untrack(|| selected.with(|s| *s != keys)) {
            selected.set(keys);
        }
    });
    one
}

/// `BuildRows` from a `buildRows` prop.
pub(crate) fn build_rows_of(c: &Composite) -> BuildRows {
    match c.choice("buildRows").as_str() {
        "All" => BuildRows::All,
        _ => BuildRows::Visible,
    }
}

/// What a table's row says of some of its cells beside their text.
const TABLE_CELL_FIELDS: &[FieldSpec] = &[
    FieldSpec::count("column"),
    FieldSpec::text("detail"),
    FieldSpec::text("icon"),
    FieldSpec::count("lines"),
    FieldSpec::count("detailLines"),
    FieldSpec::text("truncation"),
    FieldSpec::flag("number"),
    FieldSpec::flag("secondary"),
    FieldSpec::count("view"),
];

const TABLE_ROW_FIELDS: &[FieldSpec] = &[
    FieldSpec::text("key"),
    FieldSpec::new("cells", PropType::TextList),
    FieldSpec::flag("disabled"),
    FieldSpec::text("testId"),
    FieldSpec::new("cellOptions", PropType::Records(TABLE_CELL_FIELDS)),
];

const TABLE_EDIT_FIELDS: &[FieldSpec] = &row_edit_fields(TABLE_ROW_FIELDS);

const TABLE_COLUMN_FIELDS: &[FieldSpec] = &[
    FieldSpec::text("key"),
    FieldSpec::text("title"),
    FieldSpec::number("width"),
    FieldSpec::flag("fit"),
    FieldSpec::number("minWidth"),
    FieldSpec::number("idealWidth"),
    FieldSpec::number("maxWidth"),
    FieldSpec::text("align"),
    FieldSpec::flag("sortable"),
    FieldSpec::flag("resizable"),
];

const SORT_FIELDS: &[FieldSpec] = &[FieldSpec::text("column"), FieldSpec::text("direction")];

const LAYOUT_FIELDS: &[FieldSpec] = &[FieldSpec::text("key"), FieldSpec::number("width")];

const SCROLL_TO_FIELDS: &[FieldSpec] = &[FieldSpec::text("key"), FieldSpec::text("align")];

/// A row of a `Table` composite: its texts, and the cells that are more
/// than text (most tables have none, and most rows are never built).
#[derive(Clone)]
struct RecordRow {
    key: String,
    cells: Rc<[String]>,
    options: Option<Rc<[RecordCell]>>,
    disabled: bool,
    test_id: Option<String>,
}

#[derive(Clone)]
struct RecordCell {
    column: usize,
    /// All but the text.
    props: CellProps,
    view: Option<CellFactory>,
}

impl RecordRow {
    fn cell(&self, column: usize) -> Cell {
        let options = self.options.iter().flat_map(|o| o.iter());
        let options = options.into_iter().find(|o| o.column == column);
        let factory = options.and_then(|o| o.view.clone());
        let mut cell = match factory {
            Some(factory) => Cell::view(move || factory.view(column_id(column))),
            None => Cell::text(""),
        };
        cell.props = options.map(|o| o.props.clone()).unwrap_or_default();
        // The text is the cell's whatever draws it: for typing to a row,
        // and for assistive technology.
        cell.props.text = self.cells.get(column).cloned().unwrap_or_default();
        cell
    }
}

impl HasViews for RecordRow {
    fn renew(&mut self, c: &Composite) {
        let Some(cells) = &self.options else { return };
        let renewed = cells.iter().cloned().map(|mut cell| {
            cell.view = cell.view.and_then(|f| f.renewed(c));
            cell
        });
        self.options = Some(renewed.collect());
    }

    fn take_over(&mut self, old: &Self) {
        let (Some(cells), Some(before)) = (&self.options, &old.options) else {
            return;
        };
        if self.key != old.key {
            return;
        }
        let kept = cells.iter().cloned().map(|mut cell| {
            let there = before.iter().find(|b| b.column == cell.column);
            let there = there.and_then(|b| b.view.as_ref());
            cell.view = cell.view.map(|f| f.or_old(there));
            cell
        });
        self.options = Some(kept.collect());
    }
}

/// The callback the field `name` of `record` names, for a row to keep.
pub(crate) fn factory_in(c: &Composite, record: &Record, name: &str) -> Option<CellFactory> {
    match record.get(name) {
        Some(Value::Int(id)) => c.cell_factory(u64::try_from(*id).ok()?),
        _ => None,
    }
}

fn record_cell(c: &Composite, record: &Record) -> RecordCell {
    // As many as a cell can say: `lines` is a `u8`, and at least one.
    let lines = |name: &str| record.count(name).map_or(1, |n| n.clamp(1, 255) as u8);
    RecordCell {
        column: record.count("column").unwrap_or(0) as usize,
        props: CellProps {
            text: String::new(),
            detail: record.text("detail").unwrap_or_default(),
            icon: record.text("icon").map(RowIcon::from),
            lines: lines("lines"),
            detail_lines: lines("detailLines"),
            truncation: match record.text("truncation").as_deref() {
                Some("None") => Truncation::None,
                Some("Middle") => Truncation::Middle,
                _ => Truncation::End,
            },
            digits: record.flag("number").unwrap_or(false),
            secondary: record.flag("secondary").unwrap_or(false),
        },
        view: factory_in(c, record, "view"),
    }
}

fn record_row(c: &Composite, i: usize, record: &Record) -> RecordRow {
    let cells: Vec<String> = match record.get("cells") {
        Some(Value::List(items)) => items
            .iter()
            .map(|v| match v {
                Value::Text(t) => t.clone(),
                _ => String::new(),
            })
            .collect(),
        _ => Vec::new(),
    };
    let options = records_in(record, "cellOptions");
    RecordRow {
        key: record.text("key").unwrap_or_else(|| i.to_string()),
        cells: cells.into(),
        options: (!options.is_empty())
            .then(|| options.iter().map(|cell| record_cell(c, cell)).collect()),
        disabled: record.flag("disabled").unwrap_or(false),
        test_id: record.text("testId"),
    }
}

/// The options a `List` and a `Table` composite share, as the Rust builders
/// have them.
pub(crate) struct RowsProps {
    pub overscan: Option<Overscan>,
    pub row_height: RowHeight,
    pub activation: Activation,
    pub separators: Separators,
    pub after_reorder: Option<AfterReorder>,
    pub insertion: Option<Insertion>,
    pub type_select: bool,
    pub handle: RowsHandle<String>,
}

/// See [`RowsProps`]. Call it after `Composite::row_store`: a `scrollTo`
/// goes by the rows as the writes before it left them.
pub(crate) fn rows_props(c: &Composite) -> RowsProps {
    let handle: RowsHandle<String> = c.keep(RowsHandle::new);
    let rows = handle.clone();
    crate::tree::composite::host::on_another_subject(c.id(), Rc::new(move || rows.of_another()));
    let scrolled = handle.clone();
    c.stream("scrollTo", move |write| {
        let Value::Record(fields) = write else { return };
        let to = Record(fields);
        let align = match to.text("align").as_deref() {
            Some("Start") => RowAlign::Start,
            Some("Center") => RowAlign::Center,
            Some("End") => RowAlign::End,
            _ => RowAlign::Nearest,
        };
        let (Some(key), handle) = (to.text("key"), scrolled.clone()) else {
            return;
        };
        // Once this update has settled: the row may have come with it.
        let _ = crate::runtime::spawn_local(async move {
            handle.scroll_to(&key, align);
        });
    });
    RowsProps {
        overscan: match c.value("overscan") {
            Value::Int(n) => u32::try_from(n).ok().map(Overscan::Rows),
            _ => None,
        },
        row_height: match (c.length("rowHeight"), c.flag("uniformRowHeight")) {
            (Some(height), _) => RowHeight::Fixed(height),
            (None, true) => RowHeight::Uniform,
            (None, false) => RowHeight::Automatic,
        },
        activation: match c.choice("activation").as_str() {
            "SingleClick" => Activation::SingleClick,
            "DoubleClick" => Activation::DoubleClick,
            _ => Activation::Automatic,
        },
        separators: match c.choice("separators").as_str() {
            "None" => Separators::None,
            "Lines" => Separators::Lines,
            "Alternating" => Separators::Alternating,
            _ => Separators::Automatic,
        },
        after_reorder: c
            .written("afterReorder")
            .then(|| match c.choice("afterReorder").as_str() {
                "KeepOffset" => AfterReorder::KeepOffset,
                "ScrollToTop" => AfterReorder::ScrollToTop,
                _ => AfterReorder::KeepLead,
            }),
        insertion: c
            .written("insertion")
            .then(|| match c.choice("insertion").as_str() {
                "StayAtStart" => Insertion::StayAtStart,
                _ => Insertion::KeepVisible,
            }),
        type_select: c.flag("typeSelect"),
        handle,
    }
}

/// The specs of [`rows_props`]' props.
pub(crate) const OVERSCAN: PropSpec = PropSpec::new(
    "overscan",
    PropType::Int,
    PropDefault::Null,
    "How many rows are built beyond the ones on screen, on each side: half a screenful and at least 4 when unset.",
);
pub(crate) const ROW_HEIGHT: PropSpec = PropSpec::length(
    "rowHeight",
    "Every row's height; when unset, the platform's, or the row's text if that is taller.",
);
pub(crate) const UNIFORM_ROW_HEIGHT: PropSpec = PropSpec::flag(
    "uniformRowHeight",
    false,
    "Every row is as tall as the first.",
);
pub(crate) const ACTIVATION: PropSpec = PropSpec::choice(
    "activation",
    &["Automatic", "SingleClick", "DoubleClick"],
    "Automatic",
    "What activates a row with the pointer: a double click by default. Return always does.",
);
pub(crate) const SEPARATORS: PropSpec = PropSpec::choice(
    "separators",
    &["Automatic", "None", "Lines", "Alternating"],
    "Automatic",
    "How rows are told apart: the platform's way by default.",
);
pub(crate) const AFTER_REORDER: PropSpec = PropSpec::choice(
    "afterReorder",
    &["KeepLead", "KeepOffset", "ScrollToTop"],
    "KeepLead",
    "What stays in place after a sort or a filter: the lead row, the scroll offset, or nothing (back to the first row).",
);
pub(crate) const INSERTION: PropSpec = PropSpec::choice(
    "insertion",
    &["KeepVisible", "StayAtStart"],
    "KeepVisible",
    "What rows added above do: the rows on screen stay, or a list scrolled to its top stays there and shows them.",
);
pub(crate) const TYPE_SELECT: PropSpec = PropSpec::flag(
    "typeSelect",
    true,
    "Typing goes to the row whose text starts so.",
);
pub(crate) const SCROLL_TO: PropSpec = PropSpec::new(
    "scrollTo",
    PropType::Record(SCROLL_TO_FIELDS),
    PropDefault::Null,
    "Each write scrolls to the row with this `key`, to `align` (`Nearest`, `Start`, `Center` or `End`).",
)
.stream();

impl Bindable for Option<SortOrder> {
    fn from_value(value: &Value) -> Option<Self> {
        let Value::Record(fields) = value else {
            return Some(None);
        };
        let sort = Record(fields.clone());
        let direction = match sort.text("direction").as_deref() {
            Some("Descending") => SortDirection::Descending,
            _ => SortDirection::Ascending,
        };
        Some(sort.text("column").map(|c| SortOrder::new(c, direction)))
    }
    fn to_value(&self) -> Value {
        let Some(sort) = self else { return Value::Null };
        let direction = match sort.direction {
            SortDirection::Descending => "Descending",
            _ => "Ascending",
        };
        Value::Record(vec![
            ("column".into(), Value::Text(sort.column.clone())),
            ("direction".into(), Value::Text(direction.into())),
        ])
    }
    fn fallback() -> Self {
        None
    }
}

/// A table's columns in display order, each with its width: the `layout`
/// prop, and what `ColumnsChanged` reports. A width of 0 is the column's
/// own.
#[derive(Clone, PartialEq)]
struct ColumnsShown(Vec<(String, f32)>);

impl ColumnsShown {
    /// What `layout` shows of the declared `columns`.
    fn of(layout: &TableLayout, columns: &[(String, ColumnId)]) -> Self {
        let order = layout_positions(columns, &layout.order).into_iter();
        ColumnsShown(
            order
                .map(|i| {
                    let id = &columns[i].0;
                    let width = layout.widths.iter().find(|(c, _)| c == id);
                    (id.clone(), width.map_or(0.0, |(_, w)| *w))
                })
                .collect(),
        )
    }

    fn layout(&self) -> TableLayout {
        TableLayout {
            widths: self.0.iter().filter(|(_, w)| *w > 0.0).cloned().collect(),
            order: self.0.iter().map(|(id, _)| id.clone()).collect(),
        }
    }
}

impl Bindable for ColumnsShown {
    fn from_value(value: &Value) -> Option<Self> {
        let columns = Record::list(value.clone()).unwrap_or_default();
        let columns = columns.iter().filter_map(|c| {
            let width = c.number("width").unwrap_or(0.0) as f32;
            Some((c.text("key")?, width))
        });
        Some(ColumnsShown(columns.collect()))
    }
    fn to_value(&self) -> Value {
        let column = |(id, width): &(String, f32)| {
            Value::Record(vec![
                ("key".into(), Value::Text(id.clone())),
                ("width".into(), Value::Number(*width as f64)),
            ])
        };
        Value::List(self.0.iter().map(column).collect())
    }
    fn fallback() -> Self {
        ColumnsShown(Vec::new())
    }
}

/// The layout signal of a `Table` composite with these `columns`, kept in
/// step with its `layout` prop.
fn record_layout(c: &Composite, columns: Vec<(String, ColumnId)>) -> Signal<TableLayout> {
    let emit = c.emitter_with(|shown: ColumnsShown| {
        let columns = shown.0.into_iter();
        NodeEventKind::ColumnsChanged(columns.map(|(id, w)| ColumnLayout::new(id, w)).collect())
    });
    let shown = c.bound_reporting::<ColumnsShown>("layout", emit);
    let layout = signal(untrack(|| shown.with(ColumnsShown::layout)));
    effect(move || {
        let wanted = shown.with(ColumnsShown::layout);
        if untrack(|| layout.with(|l| *l != wanted)) {
            layout.set(wanted);
        }
    });
    let first = StdCell::new(true);
    effect(move || {
        let now = layout.with(|l| ColumnsShown::of(l, &columns));
        // As declared, or as the client set it: the user changed nothing.
        if first.replace(false) || untrack(|| shown.with(|s| s.layout() == layout.get())) {
            return;
        }
        shown.set(now);
    });
    layout
}

fn record_column(i: usize, column: &Record, mode: SortMode) -> TableColumn<RecordRow> {
    let key = column.text("key").unwrap_or_else(|| i.to_string());
    let title = column.text("title").unwrap_or_default();
    let mut col = TableColumn::new(key, title, move |r: &RecordRow| r.cell(i))
        .resizable(column.flag("resizable").unwrap_or(true));
    let points = |name: &str| {
        let width = column.number(name).filter(|w| *w > 0.0);
        width.map(|w| Length::Points(w as f32))
    };
    col = col.width(match points("width") {
        Some(width) => TableColumnWidth::Fixed(width),
        None if column.flag("fit") == Some(true) => TableColumnWidth::Fit,
        None => TableColumnWidth::Flexible {
            min: points("minWidth"),
            ideal: points("idealWidth"),
            max: points("maxWidth"),
        },
    });
    match column.text("align").as_deref() {
        Some("Center") => col = col.align(TextAlign::Center),
        Some("End") => col = col.align(TextAlign::End),
        Some("Start") => col = col.align(TextAlign::Start),
        _ => {}
    }
    if column.flag("sortable") == Some(false) {
        col.unsortable()
    } else if mode == SortMode::App {
        col
    } else {
        col.sort_by(move |a: &RecordRow, b: &RecordRow| {
            let text = |r: &RecordRow| r.cells.get(i).cloned().unwrap_or_default();
            natural_cmp(&text(a), &text(b))
        })
    }
}

fn record_table(c: &Composite) -> View {
    let store = c.row_store::<RecordRow>();
    let rows = rows_props(c);
    let mode = match c.choice("sortMode").as_str() {
        "App" => SortMode::App,
        _ => SortMode::Builtin,
    };
    let columns = c.records("columns");
    let columns = columns.iter().enumerate();
    let columns: Vec<TableColumn<RecordRow>> =
        columns.map(|(i, r)| record_column(i, r, mode)).collect();
    let ids = columns.iter().enumerate();
    let layout = record_layout(c, ids.map(|(i, c)| (c.id.clone(), column_id(i))).collect());
    let requested = c.emitter_with(|sort: SortOrder| NodeEventKind::SortRequested {
        column: sort.column,
        direction: sort.direction,
    });
    let sort = c.bound_reporting::<Option<SortOrder>>("sort", move |sort| {
        if let Some(sort) = sort {
            requested(sort);
        }
    });
    let mut strings = TableStrings::default();
    if let Some(text) = c.opt_text("sortedAscending") {
        strings.sorted_ascending = text;
    }
    if let Some(text) = c.opt_text("sortedDescending") {
        strings.sorted_descending = text;
    }
    let unavailable = c.is_unavailable();
    let mut table = Table::from_store(&store, |r: &RecordRow| r.key.clone())
        .disabled(move |r| unavailable || r.disabled)
        .row_test_id(|r| r.test_id.clone().unwrap_or_default())
        .build_rows(build_rows_of(c))
        .header(c.flag("header"))
        .sort(sort)
        .sort_mode(mode)
        .layout(layout)
        .reorderable_columns(c.flag("reorderableColumns"))
        .strings(strings)
        .style(list_style_of(c))
        .overscan(rows.overscan.unwrap_or_default())
        .row_height(rows.row_height)
        .activation(rows.activation)
        .separators(rows.separators)
        .after_reorder(rows.after_reorder.unwrap_or_default())
        .insertion(rows.insertion.unwrap_or_default())
        .type_select(rows.type_select)
        .handle(&rows.handle)
        .on_activate(c.emitter_with(NodeEventKind::Activated))
        .activates_while(c.hears_activation());
    for column in columns {
        table = table.column(column);
    }
    if let Some(menu) = c.row_menu() {
        table = table.context_menu(menu);
    }
    if let Some(label) = c.opt_text("label") {
        table = table.label(label);
    }
    let selected = |one| c.row_selection::<RecordRow>(one, |r| &r.key, |r| r.disabled);
    match c.choice("selection").as_str() {
        "Multiple" => table = table.multi_selection(selected(false)),
        "Single" => table = table.selection(single_of(selected(true))),
        _ => {}
    }
    if let Some(empty) = c.first("empty").map(Rc::new) {
        table = table.empty(move || empty.view());
    }
    table.into()
}

/// The `style` prop a `List` and a `Table` share.
pub(crate) const LIST_STYLE: PropSpec = PropSpec::choice(
    "style",
    &["Plain", "Sidebar", "Pane"],
    "Plain",
    "How it draws its rows: a content list, a sidebar's source list, or one that fills a split pane edge to edge.",
);

pub(crate) fn list_style_of(c: &Composite) -> super::list::ListStyle {
    use super::list::ListStyle;
    match c.choice("style").as_str() {
        "Sidebar" => ListStyle::Sidebar,
        "Pane" => ListStyle::Pane,
        _ => ListStyle::Plain,
    }
}

pub(crate) static TABLE: CompositeSpec =
    CompositeSpec::new("Table", "components::content::Table", record_table)
    .doc(
        "A table of rows from data, under column headers. Reports `Selected` with \
         the selected keys when the user changes the selection, and `Activated` on \
         a double click or Return. A header click sorts by that column, or with \
         `sortMode` `App` asks the client to; either reports `SortRequested`. \
         `ColumnsChanged` tells of a column the user resized or moved. A cell's or \
         row's `view` is a callback id: the core asks for its content with \
         `CellsWanted` when the row is built.",
    )
    .props(&[
        PropSpec::new(
            "columns",
            PropType::Records(TABLE_COLUMN_FIELDS),
            PropDefault::Null,
            "The columns: records with a `key`, `title`, `width` in points, or `fit` for the width of the widest cell built, or `minWidth`, `idealWidth` and `maxWidth` for one that shares the width left (what a column does when none is set); `align` (`Start`, `Center` or `End`; a column of numbers trails when unset), `sortable` and `resizable` (yes when unset).",
        ),
        PropSpec::new(
            "items",
            PropType::Records(TABLE_ROW_FIELDS),
            PropDefault::Null,
            "The rows: records with a `key` (its index when unset), `cells` (one text per column), `disabled`, a `testId` for UI tests, and `cellOptions` for the cells that are more than text: records with their `column` (its index) and `detail`, `icon`, `lines`, `detailLines`, `truncation` (`End`, `Middle` or `None`), `number` (tabular digits), `secondary`, or `view` (the callback that builds the cell's content).",
        ),
        PropSpec::new(
            "rows",
            PropType::Records(TABLE_EDIT_FIELDS),
            PropDefault::Null,
            "Each write edits the rows in order: `{ at, remove, insert }`, `{ from, count, to }`, `{ at, set }` or `{ order }` (old indexes in their new order). Rows keep their keys, so the selection survives.",
        )
        .stream_editing("items"),
        PropSpec::opt_text("label", "The table's accessible name."),
        PropSpec::choice(
            "selection",
            &["None", "Single", "Multiple"],
            "Single",
            "How many rows can be selected.",
        ),
        PropSpec::new(
            "selected",
            PropType::TextList,
            PropDefault::Null,
            "The selected rows' keys; the user's selection writes it back.",
        )
        .bound(),
        PropSpec::choice(
            "buildRows",
            &["All", "Visible"],
            "Visible",
            "Which rows exist as widgets: only those on screen (and a few beyond), or all.",
        ),
        PropSpec::flag("header", true, "Show the column headers."),
        PropSpec::choice(
            "sortMode",
            &["Builtin", "App"],
            "Builtin",
            "Who sorts after a header click: the table, by the cells' texts, or the client, which sends the rows' new order.",
        ),
        PropSpec::new(
            "sort",
            PropType::Record(SORT_FIELDS),
            PropDefault::Null,
            "The `column` the rows are sorted by (its key) and the `direction` (`Ascending` or `Descending`); a header click writes it back.",
        )
        .bound(),
        PropSpec::new(
            "layout",
            PropType::Records(LAYOUT_FIELDS),
            PropDefault::Null,
            "The columns in display order: records with a `key` and a `width` (0 for the column's own); the user's changes write it back.",
        )
        .bound(),
        PropSpec::flag(
            "reorderableColumns",
            false,
            "The user can move columns.",
        ),
        PropSpec::opt_text(
            "sortedAscending",
            "What a screen reader says after a sort: `{column}` is the column's title.",
        ),
        PropSpec::opt_text("sortedDescending", "See `sortedAscending`."),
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
    .slots(&[SlotSpec::one("empty", "Shown instead of the rows while there are none.").aside()])
    .events(&["Selected", "Activated", "SortRequested", "ColumnsChanged"])
    .rows(|c, write| c.write_rows(write, record_row))
    .record(&["columns", "items", "selected"])
    .takes_context_menu();
