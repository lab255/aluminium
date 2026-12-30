//! What a click of a row is: one rule for the native tables
//! ([`TableState`](super::TableState)) and the composed list, whose rows
//! are widgets of their own.

use crate::protocol::{Modifiers, RowActivation};

/// Which press of a series on one row the platform's `count`th press is, if
/// the press before was on the `same_row`. The platform counts by place and
/// time, but a double click is two clicks of one row: 0 if it was not.
pub(crate) fn count_on_row(same_row: bool, count: u32) -> u32 {
    if count > 1 && !same_row {
        0
    } else {
        count
    }
}

/// Whether the `count`th click, pressed with `modifiers`, activates its row:
/// one with a modifier only selects.
pub(crate) fn activates(on: RowActivation, modifiers: Modifiers, count: u32) -> bool {
    modifiers.is_empty()
        && count
            == match on {
                RowActivation::SingleClick => 1,
                RowActivation::DoubleClick => 2,
            }
}

/// Whether a release on the row `on` (`None`: on none) ends a click of the
/// row `pressed` (`None`: it is gone). On another row it is no click; back
/// on the row pressed it is one, as with a button.
pub(crate) fn ends_click<R: PartialEq>(pressed: Option<R>, on: Option<R>) -> bool {
    on.is_some() && on == pressed
}
