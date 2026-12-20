//! The rows core of lists and tables (`WAVE6.md` §3).
//!
//! W6-A2 lands [`selection`]: the core's [`SelectionModel`] and the
//! [`EditLog`] that maps a late event's positions through the edits made
//! since. W6-C adds the row store, the key index, the diff, heights and
//! hosted cells beside it.

pub mod selection;

pub use selection::{
    map_index, map_ranges, normalize, ActivationOutcome, EditLog, IntentOutcome, Mapped,
    SelectionModel, SelectionOutcome, EDIT_LOG_LEN,
};
