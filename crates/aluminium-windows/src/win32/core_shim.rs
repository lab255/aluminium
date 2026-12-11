//! Local stand-ins for core hooks this backend has requested from WS-1
//! (`aluminium-core`). Each documents the hook it stands in for and when it
//! goes away.
//!
//! # Removal condition
//!
//! [`ScaleChange`] is removed once the protocol has a `WindowScaleChanged`
//! event (it has none yet) and the core handles it: it invalidates the
//! cached measurements of that window's tree and lays the window out at
//! its own DPI. That change is queued for WS-1/WS-3 in wave 2. When it
//! lands, `procs::invalidate_measurements` delivers a `WindowScaleChanged`
//! event through `dispatch::dispatch_event` instead of calling the shim (so
//! the busy-core queueing becomes the ordinary event queue),
//! `Shared::pending_scale` goes, and so does this module.

use aluminium_core::protocol::{Mutation, WindowId};
use aluminium_core::UiCore;

/// A display scale change for one window.
pub(super) trait ScaleChange {
    /// Invalidate every intrinsic (text-measured) size cached for `window`
    /// and lay it out again, returning the resulting batch; `None` when the
    /// core cannot do that yet.
    ///
    /// Stands in for the core handling `WindowScaleChanged` (see the module
    /// docs): mark each measured node of the window's tree dirty,
    /// lay the window out at its DPI, and return the batch. Without it a
    /// DPI change that keeps the window's logical size re-lays nothing out,
    /// so text keeps the extents measured at the old DPI (the backend still
    /// re-applies every frame and font at the new DPI).
    fn invalidate_measurements(&self, window: WindowId) -> Option<Vec<Mutation>>;
}

impl ScaleChange for UiCore {
    fn invalidate_measurements(&self, window: WindowId) -> Option<Vec<Mutation>> {
        #[cfg(test)]
        INVALIDATED.with(|calls| calls.borrow_mut().push(window));
        let _ = window;
        None
    }
}

#[cfg(test)]
thread_local! {
    /// Every window the shim was asked to invalidate on this thread.
    static INVALIDATED: std::cell::RefCell<Vec<WindowId>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Take the windows the shim was asked to invalidate since the last call.
#[cfg(test)]
pub(super) fn take_invalidated() -> Vec<WindowId> {
    INVALIDATED.with(|calls| std::mem::take(&mut *calls.borrow_mut()))
}
