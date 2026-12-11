//! The allocation invariant: every widget's GTK allocation equals the last
//! frame the core sent it.
//!
//! [`allocation`] reads the allocation back from GTK, so the test driver
//! can assert the invariant. With `ALUMINIUM_GTK_CHECK_FRAMES=1` the backend
//! also checks it after every painted frame of a real run, and
//! [`GtkBackend::run`](crate::GtkBackend) fails if any widget was ever
//! allocated something other than its frame. Combined with the smoke hook,
//! that turns any app into an allocation test:
//!
//! ```text
//! ALUMINIUM_SMOKE_MS=1500 ALUMINIUM_GTK_CHECK_FRAMES=1 cargo run -p gallery-rs
//! ```

use super::{Shared, WidgetEntry};
use aluminium_core::protocol::{Rect, WidgetId, WidgetKind};
use aluminium_core::AluError;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

/// Set to `1` to check the allocation invariant on every painted frame.
pub const CHECK_FRAMES_ENV: &str = "ALUMINIUM_GTK_CHECK_FRAMES";

/// One widget whose allocation differed from its frame.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct AllocationMismatch {
    pub id: WidgetId,
    pub kind: WidgetKind,
    /// The last `SetFrame`.
    pub frame: Rect,
    /// What GTK allocated, in the same coordinate space.
    pub allocation: Rect,
}

/// Running totals of the per-frame check.
#[derive(Default)]
pub(crate) struct FrameCheck {
    enabled: bool,
    paints: Cell<u64>,
    allocations: Cell<u64>,
    /// The first mismatch seen per widget.
    mismatches: RefCell<BTreeMap<WidgetId, AllocationMismatch>>,
}

impl FrameCheck {
    pub(crate) fn from_env() -> Self {
        let enabled = std::env::var(CHECK_FRAMES_ENV).is_ok_and(|v| v.trim() == "1");
        FrameCheck {
            enabled,
            ..Self::default()
        }
    }

    /// Check `window`'s widgets after each of its painted frames.
    pub(super) fn watch(&self, shared: &Rc<Shared>, window: &gtk4::ApplicationWindow) {
        if !self.enabled {
            return;
        }
        let weak: Weak<Shared> = Rc::downgrade(shared);
        window.connect_realize(move |window| {
            let Some(clock) = window.frame_clock() else {
                return;
            };
            let weak = weak.clone();
            clock.connect_after_paint(move |_| {
                if let Some(shared) = weak.upgrade() {
                    shared.frame_check.after_paint(&shared);
                }
            });
        });
    }

    fn after_paint(&self, shared: &Shared) {
        let Ok(state) = shared.state.try_borrow() else {
            return;
        };
        self.paints.set(self.paints.get() + 1);
        let found = mismatches(state.widgets.iter());
        self.allocations.set(
            self.allocations.get()
                + state
                    .widgets
                    .values()
                    .filter(|e| checkable(e).is_some())
                    .count() as u64,
        );
        let mut seen = self.mismatches.borrow_mut();
        for mismatch in found {
            seen.entry(mismatch.id).or_insert(mismatch);
        }
    }

    /// The verdict at the end of a run: an error listing the mismatches,
    /// or if the check never saw a painted frame.
    pub(crate) fn finish(&self) -> Result<(), AluError> {
        if !self.enabled {
            return Ok(());
        }
        let mismatches = self.mismatches.borrow();
        eprintln!(
            "aluminium-gtk: frame check: {} painted frames, {} widget allocations checked, {} mismatched widgets",
            self.paints.get(),
            self.allocations.get(),
            mismatches.len()
        );
        for m in mismatches.values() {
            eprintln!(
                "  {} {:?}: frame {:?}, allocation {:?}",
                m.id, m.kind, m.frame, m.allocation
            );
        }
        if self.paints.get() == 0 {
            return Err(AluError::Backend(
                "frame check: no frame was painted".into(),
            ));
        }
        if !mismatches.is_empty() {
            return Err(AluError::Backend(format!(
                "frame check: {} widgets were allocated something other than their frame",
                mismatches.len()
            )));
        }
        Ok(())
    }
}

/// The allocation GTK gave a widget's root, in its canvas's coordinate
/// space (the space of its `SetFrame`). `None` until it is mapped.
pub(crate) fn allocation(entry: &WidgetEntry) -> Option<Rect> {
    let root = entry.native.root();
    if !root.is_mapped() {
        return None;
    }
    // GTK 4.12 deprecates this in favour of `compute_bounds`, which
    // returns the border box and so hides CSS margins and alignment
    // adjustments; the full allocation is exactly what this check is about.
    #[allow(deprecated)]
    let a = root.allocation();
    Some(Rect::new(
        a.x() as f32,
        a.y() as f32,
        a.width() as f32,
        a.height() as f32,
    ))
}

/// The frame and allocation of a widget that can be checked: it has a
/// frame and is mapped.
fn checkable(entry: &WidgetEntry) -> Option<(Rect, Rect)> {
    let frame = entry.frame?;
    let allocation = allocation(entry)?;
    // Frames are whole points in this protocol version; GTK allocations
    // are whole pixels.
    let frame = Rect::new(
        frame.x.round(),
        frame.y.round(),
        frame.width.round().max(0.0),
        frame.height.round().max(0.0),
    );
    Some((frame, allocation))
}

/// Every mapped widget whose allocation differs from its frame.
pub(crate) fn mismatches<'a>(
    widgets: impl Iterator<Item = (&'a WidgetId, &'a WidgetEntry)>,
) -> Vec<AllocationMismatch> {
    let mut found: Vec<AllocationMismatch> = widgets
        .filter_map(|(id, entry)| {
            let (frame, allocation) = checkable(entry)?;
            (frame != allocation).then_some(AllocationMismatch {
                id: *id,
                kind: entry.kind,
                frame,
                allocation,
            })
        })
        .collect();
    found.sort_by_key(|m| m.id);
    found
}
