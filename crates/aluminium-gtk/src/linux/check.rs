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
    /// The last `SetFrame`, exactly as sent.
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
        let animating = |id: WidgetId| animating_frame(shared, id);
        let found = mismatches(state.widgets.iter(), animating);
        self.allocations.set(
            self.allocations.get()
                + state
                    .widgets
                    .iter()
                    .filter(|(id, e)| checkable(e, animating(**id)).is_some())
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
///
/// The origin is where GTK placed the widget, read as a point, so a
/// fractional frame origin (window scale above 1) is reported exactly. The
/// size is the allocation, whole logical pixels.
pub(crate) fn allocation(entry: &WidgetEntry) -> Option<Rect> {
    let root = entry.native.root();
    if !root.is_mapped() {
        return None;
    }
    let parent = root.parent()?;
    // A widget's own coordinates start at its content box, inside its CSS
    // margin, border and padding; step back out to the allocation's
    // origin. The transform keeps a fractional frame origin exact, which
    // the integer allocation cannot show. (`GtkStyleContext` is
    // deprecated, but it is the only way to read the computed boxes.)
    #[allow(deprecated)]
    let (dx, dy) = {
        let style = root.style_context();
        let (m, b, p) = (style.margin(), style.border(), style.padding());
        (
            f32::from(m.left() + b.left() + p.left()),
            f32::from(m.top() + b.top() + p.top()),
        )
    };
    let origin = root.compute_point(&parent, &gtk4::graphene::Point::new(-dx, -dy))?;
    // GTK 4.12 deprecates this in favour of `compute_bounds`, which
    // returns the border box and so hides CSS margins; the full allocated
    // size is exactly what this check is about.
    #[allow(deprecated)]
    let a = root.allocation();
    Some(Rect::new(
        origin.x(),
        origin.y(),
        a.width() as f32,
        a.height() as f32,
    ))
}

/// Whether `allocation` is what `frame` should produce at `scale` device
/// pixels per point: the exact origin (within a thousandth of a pixel: it
/// goes through a `f32` transform), and, in each direction, whole logical
/// pixels that cover every device pixel of the frame without a whole
/// spare logical pixel. Stated as that property, not with the canvas's
/// own rounding, so a rounding bug there shows up here.
pub(crate) fn allocation_matches(frame: Rect, allocation: Rect, scale: f32) -> bool {
    let covers = |extent: f32, allocated: f32| {
        let device_pixels = (extent * scale).round();
        allocated.fract() == 0.0
            && allocated * scale >= device_pixels - 1e-3
            && allocated < device_pixels / scale + 1.0 - 1e-3
    };
    (frame.x - allocation.x).abs() < 1e-3
        && (frame.y - allocation.y).abs() < 1e-3
        && covers(frame.width, allocation.width)
        && covers(frame.height, allocation.height)
}

/// Whether a transaction is animating `id`'s frame right now.
pub(crate) fn animating_frame(shared: &Shared, id: WidgetId) -> bool {
    shared.animations.try_borrow().map_or(true, |a| {
        a.contains_key(&(id, super::animate::Channel::Frame))
    })
}

/// The frame and allocation of a widget that can be checked (it has a
/// frame and is mapped), and its scale. A frame a transaction is animating
/// (`animating`) is presented between its old and new values: it is
/// checked once the animation ends, and only then.
fn checkable(entry: &WidgetEntry, animating: bool) -> Option<(Rect, Rect, f32)> {
    if animating {
        return None;
    }
    let root = entry.native.root();
    let window = root.root()?.downcast::<gtk4::Window>().ok()?;
    Some((
        entry.frame?,
        allocation(entry)?,
        window_surface_scale(&window),
    ))
}

/// The scale the window's surface renders at, read here rather than with
/// the canvas's helper: GDK's fractional surface `scale` where it has one
/// (the integer `scale_factor` rounds 1.25 up to 2), else the factor.
pub(crate) fn window_surface_scale(window: &gtk4::Window) -> f32 {
    window
        .surface()
        .filter(|s| s.find_property("scale").is_some())
        .map(|s| s.property::<f64>("scale") as f32)
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or_else(|| window.scale_factor().max(1) as f32)
}

/// Every mapped widget whose allocation differs from its frame.
pub(crate) fn mismatches<'a>(
    widgets: impl Iterator<Item = (&'a WidgetId, &'a WidgetEntry)>,
    animating: impl Fn(WidgetId) -> bool,
) -> Vec<AllocationMismatch> {
    let mut found: Vec<AllocationMismatch> = widgets
        .filter_map(|(id, entry)| {
            let (frame, allocation, scale) = checkable(entry, animating(*id))?;
            (!allocation_matches(frame, allocation, scale)).then_some(AllocationMismatch {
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

#[cfg(test)]
mod tests {
    use super::super::canvas::alloc_size;
    use super::*;

    fn frame(width: f32) -> Rect {
        Rect::new(0.0, 0.0, width, 20.0)
    }

    fn allocated(width: i32) -> Rect {
        Rect::new(0.0, 0.0, width as f32, 20.0)
    }

    /// 125 %: an 11.2-pt frame is 14 device pixels. 11 logical pixels
    /// (13.75 device pixels, what the integer factor 2 gives) leave one
    /// uncovered; 12 cover it; 13 add a spare logical pixel.
    #[test]
    fn fractional_scale_allocations_cover_the_device_pixels() {
        assert_eq!(alloc_size(11.2, 1.25), 12);
        assert_eq!(alloc_size(11.2, 2.0), 11);
        assert!(allocation_matches(frame(11.2), allocated(12), 1.25));
        assert!(!allocation_matches(frame(11.2), allocated(11), 1.25));
        assert!(!allocation_matches(frame(11.2), allocated(13), 1.25));
        // 150 %: 10 pt is 15 device pixels, exactly covered by 10.
        assert_eq!(alloc_size(10.0, 1.5), 10);
        assert!(allocation_matches(frame(10.0), allocated(10), 1.5));
    }

    #[test]
    fn integer_scales_cover_half_points() {
        assert_eq!(alloc_size(10.5, 2.0), 11);
        assert_eq!(alloc_size(10.5, 1.0), 11);
        assert_eq!(alloc_size(10.0, 1.0), 10);
        assert!(allocation_matches(frame(10.5), allocated(11), 2.0));
        assert!(!allocation_matches(frame(10.5), allocated(10), 2.0));
    }
}
