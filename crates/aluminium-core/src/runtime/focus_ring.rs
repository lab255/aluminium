//! [`UiCore::focus_ring`]: where a backend that draws the focus ring itself
//! draws it (`docs/design/POLISH_CONTRACT.md`, rule 1).

use super::UiCore;
use crate::protocol::{CornerRadii, NativeParent, Rect, WidgetId};
use crate::theme::{
    ring_corners, ring_frame, table_header_height, FocusRingBands, MetricToken, TextRole,
    ThemeMetrics, ThemePlace,
};

/// Where a focus ring goes. The rectangles are in the control's own
/// coordinates, in logical points: its frame's top-left corner is (0, 0), so
/// a ring outside it starts at a negative one.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct RingPlace {
    /// The ring's outer edge: draw
    /// [`FocusRingBands::within`] in it.
    pub frame: Rect,
    /// Its corners.
    pub radii: CornerRadii,
    /// What every clip round the control leaves: cut the ring to it. Of a
    /// scroll view that is what its content shows in, without the lane of
    /// classic scroll bars; of a table its rows' part, without the header.
    pub room: Rect,
    /// The content the nearest of those clips cuts: a scroll view's, a split
    /// view's pane, a table's cell, that of a surface with an outline of its
    /// own, or the window. A ring drawn there, above what else is in it, is
    /// cut as it should be. Surfaces between it and the control paint
    /// nothing, and must not cut the ring.
    pub clip: NativeParent,
    /// Where the control's frame starts in `clip`'s content, as if the
    /// control were a child of it: add it to `frame`. Scrolling `clip` does
    /// not change it.
    pub origin: (f32, f32),
}

impl UiCore {
    /// Where the ring of the focused widget `id` goes, or of the row of a
    /// focused list that shows it. A checkbox, switch or radio group
    /// ([`rings_outside`](crate::theme::rings_outside)) has it outside what
    /// it shows, as far as there is room
    /// ([`ring_frame`]); any other widget, and one
    /// that paints a background or border of its own, in its own frame. `metrics` are those of the theme at the widget
    /// ([`UiCore::theme_at`]).
    ///
    /// Ask again after a batch, a move of the focus, and each step a scroll
    /// view with the control in it scrolls: `room` changes with every one,
    /// and `frame` while a side has less room than it wants. It reads the
    /// last layout and
    /// [`NativeGeometry::scroll_offset`](crate::protocol::NativeGeometry::scroll_offset),
    /// so do not hold a borrow that needs. `None` for a widget that is gone
    /// or has no frame yet, and while the core is borrowed: keep the ring
    /// there is until the batch that follows.
    pub fn focus_ring(&self, id: WidgetId, metrics: &ThemeMetrics) -> Option<RingPlace> {
        let tables = self.inner.try_borrow().ok()?.tree.headed_tables(id);
        let header = |table: WidgetId| {
            let theme = self.theme_at(ThemePlace::Widget(table))?;
            let body = theme.type_style(TextRole::Body);
            Some((table, table_header_height(theme.theme(), &body)))
        };
        let headers = tables.into_iter().map(header).collect::<Option<Vec<_>>>()?;
        let ground = self.inner.try_borrow().ok()?;
        let ground = ground.tree.ring_ground(id, &headers)?;
        let small = CornerRadii::all(metrics.get(MetricToken::RadiusSmall));
        let bands = FocusRingBands::within(metrics);
        let (frame, radii) = match ground.painted {
            Some((painted, radii)) if ground.outside => {
                let ring = ring_frame(ground.frame, painted, ground.room, &bands);
                (ring, ring_corners(ring, painted, radii.unwrap_or(small)))
            }
            // As with no room at all.
            Some((painted, _)) => (ring_frame(ground.frame, painted, painted, &bands), small),
            None => (ground.frame, ground.radii),
        };
        Some(RingPlace {
            frame,
            radii,
            room: ground.room,
            clip: ground.clip,
            origin: ground.origin,
        })
    }
}

/// How many dialogs and popovers the app has opened in its windows, and how
/// many of them that had the focus have closed ([`UiCore::surface_counts`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub struct SurfaceCounts {
    /// Dialogs and popovers opened.
    pub opened: u64,
    /// Those that closed with the focus in them, or on nothing.
    pub closed: u64,
}

impl UiCore {
    /// The dialogs and popovers opened and closed so far, for the rule of the
    /// focus ring ("The ring follows what was used last" in
    /// `docs/BACKEND_CONTRACT.md`): read it before a key is delivered and
    /// after it. A key that opened one shows the ring; one that only closed
    /// one leaves the ring as it was, though the focus moved.
    ///
    /// Safe to call at any time, also while the core handles an event.
    pub fn surface_counts(&self) -> SurfaceCounts {
        self.surfaces.get()
    }
}
