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
//! - [`step`] (from W6-A2): the native backends' row-step dispatcher.

pub mod core;
pub(crate) mod hosted;
pub mod keys;
pub mod selection;
pub mod step;
pub mod store;

pub use self::core::{Effects, Info, Out, Overscan, Pin, RowContent, RowSource, RowsCore, Stats};
pub use keys::RowKeys;
pub use selection::{
    map_index, map_ranges, normalize, ActivationOutcome, EditLog, IntentOutcome, Mapped,
    SelectionModel, SelectionOutcome, EDIT_LOG_LEN,
};
pub use step::RowStep;
pub use store::RowStore;
