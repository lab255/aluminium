//! The rows core of lists and tables (`WAVE6.md` §3).
//!
//! - [`keys`]: the keys in order, one [`RowId`](crate::protocol::RowId)
//!   per key, and the diff that turns a new order into edits.
//! - [`store`]: [`RowStore`], data that changes in place.
//! - [`core`]: [`RowsCore`], the state machine of one table: what the
//!   backend holds, heights, pins, the selection, lookups.
//! - [`selection`] (from W6-A2): the core's [`SelectionModel`] and the
//!   [`EditLog`] that maps a late event's positions through the edits made
//!   since.
//! - [`table`]: [`TableState`], what a backend's native table holds: one
//!   model for every backend, with a [`TablePolicy`] for each.
//! - `click`: what a click of a row is, for those tables and the composed
//!   list alike.
//! - `heights`: the heights measured, by position, for both.
//! - [`step`] (from W6-A2): the native backends' row-step dispatcher.

pub(crate) mod click;
pub mod core;
mod heights;
pub(crate) mod hosted;
pub mod keys;
pub mod selection;
pub mod step;
pub mod store;
pub mod table;

/// Which of its row's own texts a label in a table's hosted cell is drawn as
/// ([`UiCore::row_text`](crate::UiCore::row_text)).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum RowText {
    /// As the row's title.
    Title,
    /// As the row's second line.
    Detail,
}

pub use self::core::{Effects, Info, Out, Overscan, Pin, RowContent, RowSource, RowsCore, Stats};
pub use keys::RowKeys;
pub use selection::{
    map_index, map_ranges, normalize, ActivationOutcome, EditLog, IntentOutcome, Mapped,
    SelectionModel, SelectionOutcome, EDIT_LOG_LEN,
};
pub use step::{RowStep, ROW_STEP_ROUNDS};
pub use store::RowStore;
pub use table::{DueClick, KeyOutcome, TablePolicy, TableState};
