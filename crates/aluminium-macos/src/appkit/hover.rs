//! What surfaces the pointer hovers (`Prop::Hoverable`, `HoverChanged`).
//!
//! Each hoverable surface has an `NSTrackingArea`, which says whether the
//! pointer is in its rectangle, whatever lies over it there. So a surface is
//! hovered while the pointer is in its area ([`SurfaceView::set_inside`]) and
//! AppKit's hit test at that place finds the surface or something in it: not a
//! sibling raised over it, an overlay or a dialog. In that hit test a
//! hoverable surface is found itself, also one that lets a press through.
//!
//! AppKit sometimes never says that the pointer came into an area, whatever
//! moves follow. So a move in the area begins a hover too, where the window is
//! the topmost one under the pointer ([`Shared::is_over`]). AppKit may then not
//! say that the pointer left either: while a surface is hovered that AppKit has
//! not said the pointer is in, a timer looks where the pointer is
//! ([`Shared::watch_hovers`]), and ends the hover when it is elsewhere, also
//! over another window or the desktop.
//!
//! It is looked at as the pointer moves, enters an area or leaves one, and
//! after each batch, which may have put something over a still pointer, hidden
//! the surface or turned `Hoverable` off. After a batch hovers only end: one
//! comes back with the next move. Only changes are reported, the outermost
//! surface first.
//!
//! While a modal surface is up nothing behind it is hovered: the batch that
//! shows one ends the hovers there. Once the topmost one is another, or gone,
//! the same timer begins those that the pointer is over, in a turn of its own:
//! an app may show a modal surface as a hover begins and end it with that, and
//! the one would be told inside the other without end.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr::NonNull;
use std::rc::{Rc, Weak};

use aluminium_core::protocol::WidgetId;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::MainThreadOnly;
use objc2_app_kit::{NSEvent, NSView, NSWindow};
use objc2_foundation::{NSPoint, NSRunLoop, NSRunLoopCommonModes, NSTimer};

use super::app::Shared;
use super::surface::SurfaceView;
use super::widget::NativeWidget;

/// How often a hover is looked at that AppKit may not say the end of, and how
/// soon after a modal surface went what the pointer is over, in seconds.
const WATCH: f64 = 0.05;

/// What a hover is looked at for.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Why {
    /// The pointer moved, with no button down.
    Moved,
    /// AppKit says that it came into an area.
    Entered,
    /// AppKit says that it left one.
    Left,
}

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
    /// The topmost modal surface of each window that showed one after the last
    /// batch, by the window's number.
    modals: RefCell<HashMap<isize, WidgetId>>,
    /// The windows where it is no more, and hovers may begin again.
    uncovered: RefCell<Vec<Retained<NSWindow>>>,
    /// Runs while a surface is hovered that AppKit has not said the pointer is
    /// in, or a window is uncovered.
    watch: RefCell<Option<Retained<NSTimer>>>,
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
    /// The pointer is at `point` of `window`, as an event says.
    pub(super) fn hover_moved(self: &Rc<Self>, window: &NSWindow, point: NSPoint, why: Why) {
        self.hovers.set_place(window, point);
        if !self.state.borrow().applying {
            let under = self.hoverable_under(window, point);
            self.end_hovers(window, Some((point, &under)));
            self.start_hovers(window, point, &under, why);
        }
        self.watch_hovers();
    }

    fn start_hovers(
        &self,
        window: &NSWindow,
        point: NSPoint,
        under: &[Retained<SurfaceView>],
        why: Why,
    ) {
        let mut told = false;
        for surface in under.iter().rev() {
            if surface.is_hovered() || !surface.may_hover() {
                continue;
            }
            // The app's answer to the one before may have changed this one.
            if told && !is_among(surface, &self.hoverable_under(window, point)) {
                continue;
            }
            if self.is_behind(window, surface.id()) {
                continue;
            }
            // In the area of a surface is in those around it that have the
            // place too, which AppKit may say later: the outermost is first.
            let inside = surface.is_inside()
                || match why {
                    Why::Moved => {
                        NSEvent::pressedMouseButtons() == 0 && self.is_over(window, surface)
                    }
                    Why::Entered => surface.has(point),
                    Why::Left => false,
                };
            if inside {
                surface.dispatch_hover(true);
                told = true;
            }
        }
    }

    /// Whether the pointer is in the area of `surface` now, and no other window
    /// is over `window` there, of this app or another. Like an area, only in
    /// the key window.
    pub(super) fn is_over(&self, window: &NSWindow, surface: &SurfaceView) -> bool {
        let hovers = &self.hovers;
        let Some(point) = hovers.pointer(window).filter(|point| surface.has(*point)) else {
            return false;
        };
        if hovers.scripted.get().is_some() {
            return true;
        }
        let at = window.convertPointToScreen(point);
        window.isKeyWindow()
            && window.windowNumber()
                == NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(at, 0, window.mtm())
    }

    /// The hovered surfaces that AppKit has not said the pointer is in, the
    /// innermost first.
    fn unsaid_hovers(&self) -> Vec<Retained<SurfaceView>> {
        let hovered = self.hovers.hovered.borrow().clone();
        let surfaces = hovered.into_iter().rev().filter_map(|id| self.surface(id));
        surfaces.filter(|surface| !surface.is_inside()).collect()
    }

    /// Whether the timer has anything to look at.
    fn hovers_need_looks(&self) -> bool {
        self.hovers_may_begin() || !self.unsaid_hovers().is_empty()
    }

    /// Look at the hovers that AppKit may not say the end of, and at the
    /// uncovered windows, until there are none.
    pub(super) fn watch_hovers(self: &Rc<Self>) {
        if self.hovers.watch.borrow().is_some() || !self.hovers_need_looks() {
            return;
        }
        let shared: Weak<Self> = Rc::downgrade(self);
        let block = RcBlock::new(move |timer: NonNull<NSTimer>| {
            let shared = shared.upgrade();
            if !shared.is_some_and(|shared| shared.look_at_hovers()) {
                // SAFETY: the timer is alive while its block runs.
                unsafe { timer.as_ref() }.invalidate();
            }
        });
        // SAFETY: the block takes the timer, as the API requires; the mode is
        // Foundation's immutable common-modes constant.
        let timer = unsafe {
            let timer = NSTimer::timerWithTimeInterval_repeats_block(WATCH, true, &block);
            NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
            timer
        };
        *self.hovers.watch.borrow_mut() = Some(timer);
    }

    /// Whether a modal surface went, and what the pointer is over has not
    /// been looked at since.
    pub(super) fn hovers_may_begin(&self) -> bool {
        !self.hovers.uncovered.borrow().is_empty()
    }

    /// The timer's turn; whether there is to be another.
    fn look_at_hovers(&self) -> bool {
        // AppKit says nothing of areas while a button is down, but afterwards.
        if self.state.borrow().applying || NSEvent::pressedMouseButtons() != 0 {
            return true;
        }
        for surface in self.unsaid_hovers() {
            let over = surface.window().is_some_and(|window| {
                let point = self.hovers.pointer(&window);
                self.is_over(&window, &surface)
                    && point.is_some_and(|point| {
                        is_among(&surface, &self.hoverable_under(&window, point))
                    })
            });
            if !over && surface.is_hovered() && !surface.is_inside() {
                surface.dispatch_hover(false);
            }
        }
        for window in self.hovers.uncovered.take() {
            self.begin_hovers(&window);
        }
        let goes_on = self.hovers_need_looks();
        if !goes_on {
            *self.hovers.watch.borrow_mut() = None;
        }
        goes_on
    }

    /// Begin the hovers of what the pointer is over in `window`, where it is
    /// still.
    fn begin_hovers(&self, window: &NSWindow) {
        let Some(point) = self.hovers.pointer(window) else {
            return;
        };
        let under = self.hoverable_under(window, point);
        if under.iter().any(|surface| self.is_over(window, surface)) {
            self.hovers.set_place(window, point);
            self.start_hovers(window, point, &under, Why::Moved);
        }
    }

    /// Note the windows that showed a modal surface after the last batch, and
    /// have another on top now or none.
    fn note_uncovered(&self, windows: &[Retained<NSWindow>]) {
        let topmost = |window: &Retained<NSWindow>| {
            let modal = self.topmost_modal(window)?;
            Some((window.windowNumber(), self.widget_for_responder(&modal)?))
        };
        let now: HashMap<_, _> = match self.may_have_modal() {
            true => windows.iter().filter_map(topmost).collect(),
            false => HashMap::new(),
        };
        let mut uncovered = self.hovers.uncovered.borrow_mut();
        uncovered.retain(|window| windows.contains(window));
        let was = self.hovers.modals.borrow();
        for window in windows {
            let number = window.windowNumber();
            let went = was
                .get(&number)
                .is_some_and(|was| now.get(&number) != Some(was));
            if went && !uncovered.contains(window) {
                uncovered.push(window.clone());
            }
        }
        drop(was);
        *self.hovers.modals.borrow_mut() = now;
    }

    /// After a batch: end the hovers it left nothing of, or showed a modal
    /// surface over.
    pub(super) fn check_hovers(self: &Rc<Self>) {
        let hovers = &self.hovers;
        let none = hovers.hovered.borrow().is_empty();
        if none && !self.may_have_modal() && hovers.modals.borrow().is_empty() {
            return;
        }
        let windows: Vec<_> = {
            let st = self.state.borrow();
            st.windows.values().map(|w| w.window.clone()).collect()
        };
        self.note_uncovered(&windows);
        self.watch_hovers();
        if none {
            return;
        }
        let place = hovers.place.get();
        for window in windows {
            let here = place.filter(|(number, _)| *number == window.windowNumber());
            let under = here.map(|(_, point)| (point, self.hoverable_under(&window, point)));
            let under = under.as_ref().map(|(point, under)| (*point, &under[..]));
            self.end_hovers(&window, under);
        }
    }

    /// End the hovers in `window` of all surfaces but those `under` the
    /// pointer, where that is known, the innermost first.
    fn end_hovers(&self, window: &NSWindow, under: Option<(NSPoint, &[Retained<SurfaceView>])>) {
        let hovered = self.hovers.hovered.borrow().clone();
        for id in hovered.into_iter().rev() {
            let Some(surface) = self.surface(id) else {
                self.hovers.set(id, false);
                continue;
            };
            if surface.window().as_deref() != Some(window) {
                continue;
            }
            let found = under.is_none_or(|(point, under)| {
                is_among(&surface, under) && (surface.is_inside() || surface.has(point))
            });
            let behind = self.may_have_modal() && self.is_behind(window, id);
            let stays = found && surface.may_hover() && !behind;
            // The app's answer to the one before may have ended it.
            if surface.is_hovered() && !stays {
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
