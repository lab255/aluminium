//! What surfaces the pointer hovers (`Prop::Hoverable`, `HoverChanged`).
//!
//! Each hoverable surface has an `NSTrackingArea`, which says whether the
//! pointer is in its rectangle, whatever lies over it there. So a surface is
//! hovered while the pointer is in its area ([`SurfaceView::set_inside`]) and
//! AppKit's hit test at that place finds the surface or something in it: not a
//! sibling raised over it, an overlay or a dialog. In that hit test a
//! hoverable surface is found itself, also one that lets a press through.
//!
//! It is looked at as the pointer moves, enters an area or leaves one, and
//! after each batch, which may have put something over a still pointer, hidden
//! the surface or turned `Hoverable` off. After a batch hovers only end: one
//! comes back with the next move. Behind a modal surface none starts. Only
//! changes are reported, the outermost surface first.

use std::cell::{Cell, RefCell};

use aluminium_core::protocol::WidgetId;
use objc2::rc::Retained;
use objc2_app_kit::{NSView, NSWindow};
use objc2_foundation::NSPoint;

use super::app::Shared;
use super::surface::SurfaceView;
use super::widget::NativeWidget;

#[derive(Default)]
pub(super) struct Hovers {
    /// The hovered surfaces, in the order they became it.
    hovered: RefCell<Vec<WidgetId>>,
    /// Where the pointer was last: the number of a window, and a point in its
    /// coordinates.
    place: Cell<Option<(isize, NSPoint)>>,
    /// Where a test says the pointer is, which then counts instead of the real
    /// one.
    scripted: Cell<Option<(isize, NSPoint)>>,
    /// Set while the hit test for a hover runs: a hoverable surface is hit.
    pub(super) hit: Cell<bool>,
}

impl Hovers {
    pub(super) fn set(&self, id: WidgetId, hovered: bool) {
        let mut all = self.hovered.borrow_mut();
        all.retain(|other| *other != id);
        if hovered {
            all.push(id);
        }
    }

    /// The pointer is at `point` of `window` now.
    pub(super) fn set_place(&self, window: &NSWindow, point: NSPoint) {
        self.place.set(Some((window.windowNumber(), point)));
    }

    pub(super) fn script_pointer(&self, window: &NSWindow, point: NSPoint) {
        self.scripted.set(Some((window.windowNumber(), point)));
    }

    /// Where the pointer is now, in `window`'s coordinates, whatever the events
    /// say that are still on their way.
    fn pointer(&self, window: &NSWindow) -> Option<NSPoint> {
        match self.scripted.get() {
            Some((number, point)) => (number == window.windowNumber()).then_some(point),
            None => Some(window.mouseLocationOutsideOfEventStream()),
        }
    }

    /// Where the pointer is that came into the area of `surface`, by an event
    /// that says `point`. That may be out of date, and the move that said the
    /// right place over: then the pointer itself is asked.
    pub(super) fn entered_at(
        &self,
        surface: &SurfaceView,
        window: &NSWindow,
        point: NSPoint,
    ) -> NSPoint {
        if surface.has(point) {
            return point;
        }
        let now = self.pointer(window).filter(|now| surface.has(*now));
        now.unwrap_or(point)
    }
}

impl Shared {
    /// The pointer moved in `window`, or came into an area there or left one.
    pub(super) fn hover_moved(&self, window: &NSWindow, point: NSPoint) {
        self.hovers.set_place(window, point);
        if self.state.borrow().applying {
            return;
        }
        let under = self.hoverable_under(window, point);
        self.end_hovers(window, Some(&under));
        let mut told = false;
        for surface in under.iter().rev() {
            // The app's answer to the one before may have changed this one.
            let still = || {
                let under = self.hoverable_under(window, point);
                is_among(surface, &under)
            };
            let starts = surface.may_hover() && !surface.is_hovered() && (!told || still());
            if starts && !self.is_behind(window, surface.id()) {
                surface.dispatch_hover(true);
                told = true;
            }
        }
    }

    /// After a batch: end the hovers it left nothing of.
    pub(super) fn check_hovers(&self) {
        if self.hovers.hovered.borrow().is_empty() {
            return;
        }
        let place = self.hovers.place.get();
        let windows: Vec<_> = {
            let st = self.state.borrow();
            st.windows.values().map(|w| w.window.clone()).collect()
        };
        for window in windows {
            let here = place.filter(|(number, _)| *number == window.windowNumber());
            let under = here.map(|(_, point)| self.hoverable_under(&window, point));
            self.end_hovers(&window, under.as_deref());
        }
    }

    /// End the hovers in `window` of all surfaces but those `under` the
    /// pointer, where that is known, the innermost first.
    fn end_hovers(&self, window: &NSWindow, under: Option<&[Retained<SurfaceView>]>) {
        let hovered = self.hovers.hovered.borrow().clone();
        for id in hovered.into_iter().rev() {
            let Some(surface) = self.surface(id) else {
                self.hovers.set(id, false);
                continue;
            };
            if surface.window().as_deref() != Some(window) {
                continue;
            }
            let found = under.is_none_or(|under| is_among(&surface, under));
            // The app's answer to the one before may have ended it.
            if surface.is_hovered() && !(found && surface.may_hover()) {
                surface.dispatch_hover(false);
            }
        }
    }

    /// The hoverable surfaces around what is at `point` of `window`, the
    /// innermost first.
    fn hoverable_under(&self, window: &NSWindow, point: NSPoint) -> Vec<Retained<SurfaceView>> {
        self.hovers.hit.set(true);
        let hit = self.hit_view_at(window, point);
        self.hovers.hit.set(false);
        // SAFETY: `superview` is a plain property read on the main thread.
        let around =
            std::iter::successors(hit, |view: &Retained<NSView>| unsafe { view.superview() });
        around
            .filter_map(|view| view.downcast::<SurfaceView>().ok())
            .filter(|surface| surface.is_hoverable())
            .collect()
    }

    /// The pointer came into the area of `surface`, at `point` of its window,
    /// and so into those around it that have that point.
    pub(super) fn enter_around(&self, surface: &SurfaceView, point: NSPoint) {
        // SAFETY: `superview` is a plain property read on the main thread.
        let around = std::iter::successors(unsafe { surface.superview() }, |view| unsafe {
            view.superview()
        });
        for surface in around.filter_map(|view| view.downcast::<SurfaceView>().ok()) {
            if surface.has(point) {
                surface.set_inside(true);
            }
        }
    }

    /// All surfaces.
    pub(super) fn surfaces(&self) -> Vec<Retained<SurfaceView>> {
        let st = self.state.borrow();
        let surfaces = st.widgets.values().filter_map(|entry| match &entry.widget {
            NativeWidget::Surface(view) => Some(view.clone()),
            _ => None,
        });
        surfaces.collect()
    }

    /// The pointer is in the areas of the surfaces of `window` that it is in
    /// the rectangles of, and in no other: what AppKit says of a real one.
    pub(super) fn simulate_areas(&self, window: &NSWindow, point: NSPoint) {
        for surface in self.surfaces() {
            if surface.window().as_deref() == Some(window) {
                surface.set_inside(surface.has(point));
            }
        }
    }
}

fn is_among(surface: &SurfaceView, all: &[Retained<SurfaceView>]) -> bool {
    all.iter().any(|other| std::ptr::eq(&**other, surface))
}
