//! For backends: whether a dialog came or went while the app answered a key.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::protocol::{WidgetId, WindowId};

/// How often the topmost modal surface (`Prop::Modal`) of each window has
/// changed.
///
/// One key has one owner: a control's answer to it that shows a dialog, closes
/// one, or both, has taken it, and the key does nothing more. A dialog that is
/// gone again by then cannot be seen in what is shown, so the backend
/// [`note`](Self::note)s it after each batch, before the app is told anything,
/// and compares [`count`](Self::count) with what it was as the key came.
#[derive(Default, Debug)]
pub struct ModalChanges(RefCell<HashMap<WindowId, (Option<WidgetId>, u64)>>);

impl ModalChanges {
    /// Each window there is, with the topmost modal surface it shows now.
    pub fn note(&self, windows: impl IntoIterator<Item = (WindowId, Option<WidgetId>)>) {
        let mut noted = self.0.borrow_mut();
        let now = windows.into_iter().map(|(window, topmost)| {
            let (was, count) = noted.get(&window).copied().unwrap_or_default();
            (window, (topmost, count + u64::from(topmost != was)))
        });
        *noted = now.collect();
    }

    /// Whether none was shown when they were last noted: until one is, there
    /// is nothing to note.
    pub fn none_shown(&self) -> bool {
        self.0
            .borrow()
            .values()
            .all(|(topmost, _)| topmost.is_none())
    }

    /// How often it has changed in `window`.
    pub fn count(&self, window: WindowId) -> u64 {
        self.0.borrow().get(&window).map_or(0, |(_, count)| *count)
    }
}
