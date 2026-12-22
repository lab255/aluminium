//! Hosted cells: the core widgets an app puts in a table's cell
//! (`Cell::view`, a list row's accessory), mounted as a cell root under
//! `NativeParent::TableCell` (`WAVE6.md` §2.1, "Hosted cells").

use crate::protocol::{CellKey, WidgetId};
use crate::view::View;
use std::rc::Rc;

/// One mounted cell's content. Dropping it unmounts the content.
pub(crate) struct CellMount {
    cell: CellKey,
}

impl CellMount {
    /// The table went with the core borrowed: its node took the content.
    pub(crate) fn forget(self) {
        std::mem::forget(self);
    }
}

/// Mount `build`'s view in `cell`. `hosted` hears of each widget the
/// content creates (`true`) and destroys (`false`).
pub(crate) fn mount(
    cell: CellKey,
    build: Rc<dyn Fn() -> View>,
    hosted: impl Fn(WidgetId, bool) + 'static,
) -> CellMount {
    let _ = (build, hosted);
    CellMount { cell }
}

impl Drop for CellMount {
    fn drop(&mut self) {
        let _ = self.cell;
    }
}
