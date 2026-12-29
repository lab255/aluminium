//! Content components: the semantic components content is built from
//! (`DESIGN_SYSTEM.md` §5). Each states what a piece of UI *is*; an
//! idiom-aware presenter decides its structure on each platform from the
//! theme in scope (its [`Idiom`](crate::theme::Idiom) and
//! [`LayoutMetrics`](crate::theme::LayoutMetrics)).
//!
//! | Component | What it is |
//! |---|---|
//! | [`Form`], [`Section`], [`Field`], [`LabeledContent`] | Labelled controls in titled sections, presented as grouped rows or stacked labels by the idiom. |
//! | [`Group`] | A titled container on the theme's group surface. |
//! | [`List`], [`ListRow`] | Keyed rows with selection, keyboard navigation, activation and a context menu. |
//! | [`EmptyState`] | Icon, title, message and action, centred. |
//! | [`Banner`] | An inline message with a severity, an action and a dismiss button. |
//! | [`ProgressView`] | A progress bar, inline or with a label and value. |
//!
//! Every component is data-shaped (design review §4.0, rule 10): a props
//! struct, slots (builders for child content) and events. Spacing, sizes,
//! fonts and colours come from tokens and metrics (rule 11). Components
//! tag the widgets they create for the `polish` assertions ([`tags`]).
//! See `docs/COMPONENTS.md`.

mod columns;
mod feedback;
mod form;
mod group;
mod list;
mod slot;
mod style;
pub(crate) mod table;

#[cfg(test)]
mod tests;

pub use crate::rows::{Overscan, RowStore};
pub use feedback::{
    Banner, BannerProps, EmptyState, EmptyStateProps, ProgressView, ProgressViewProps, Severity,
};
pub(crate) use form::{scoped, scoped_for};
pub use form::{
    Field, FieldProps, Form, FormProps, FormRow, IconColumn, KeyedRows, LabeledContent,
    NavigableRow, Section, SectionProps,
};
pub use group::{Group, GroupProps};
#[cfg(test)]
pub(crate) use list::sidebar_row_height;
pub(crate) use list::DrawnState;
#[allow(deprecated)]
pub use list::ROW_ICON_SCALE;
pub use list::{
    Accessory, List, ListItem, ListProps, ListRow, ListRowProps, ListSizing, ListStyle, RowIcon,
    Selection, SelectionMode, SubtitleAccessibility, FALLBACK_ICON, TYPEAHEAD_TIMEOUT_MS,
};
pub(crate) use slot::{build as build_slot, tag as slot_tag, tagged as slot_tagged};
pub use slot::{slot, tags, Bound, Slot};
pub use style::{content_styles, ContentStyles};
pub(crate) use style::{paint_component, paint_component_in, paint_with};
pub use table::{
    natural_cmp, take_rows_warnings, Activation, AfterReorder, BuildRows, Cell, CellProps,
    Insertion, RowHeight, RowInfo, RowsHandle, Separators, SortMode, SortOrder, Table, TableColumn,
    TableColumnProps, TableColumnWidth, TableItem, TableLayout, TableProps, TableStrings,
    LONG_LIST,
};
