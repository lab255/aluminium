//! Local stand-ins for core hooks this backend has requested from WS-1
//! (`aluminium-core`). Each documents the hook it stands in for; when the
//! core grows it, the shim forwards to it and this module shrinks.

use aluminium_core::protocol::{Mutation, WindowId};
use aluminium_core::UiCore;

/// A display scale change for one window.
pub(super) trait ScaleChange {
    /// Invalidate every intrinsic (text-measured) size cached for `window`
    /// and lay it out again, returning the resulting batch; `None` when the
    /// core cannot do that yet.
    ///
    /// Stands in for the requested `UiCore::scale_changed(window) ->
    /// Vec<Mutation>`: mark each measured node of the window's tree dirty in
    /// taffy, set `layout_dirty`, and `finish()`. Without it a DPI change
    /// that keeps the window's logical size re-lays nothing out, so text
    /// keeps the extents measured at the old DPI (the backend still
    /// re-applies every frame and font at the new DPI).
    fn invalidate_measurements(&self, window: WindowId) -> Option<Vec<Mutation>>;
}

impl ScaleChange for UiCore {
    fn invalidate_measurements(&self, window: WindowId) -> Option<Vec<Mutation>> {
        let _ = window;
        None
    }
}
