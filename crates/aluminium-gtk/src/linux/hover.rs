//! What surfaces the pointer hovers (`Prop::Hoverable`, `HoverChanged`).
//!
//! A `GtkEventControllerMotion` on the surface says whether the pointer is over
//! it or over what is inside it, as GTK's own search finds it: a widget that
//! covers the surface at that place has the pointer, and the surface does not.
//! That is kept for every surface that ever was hoverable, also when GTK tells
//! it in the middle of a batch (a surface that hides, a cover that goes), and
//! what follows is reported after the batch ([`sync`]): only changes, the
//! outermost surface first.
//!
//! GTK searches again as the pointer moves, and after a layout, which may have
//! put something else under a still pointer ([`laid_out`]).

use super::{behind, dispatch, Shared};
use aluminium_core::protocol::{Event, WidgetId};
use gtk4::gdk;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// The surfaces that are or were hoverable.
#[derive(Default)]
pub(super) struct Hovers(RefCell<HashMap<WidgetId, Rc<Hover>>>);

struct Hover {
    /// `Hoverable`.
    on: Cell<bool>,
    /// The pointer is over it, or over something in it.
    inside: Cell<bool>,
    /// What the app was told last.
    told: Cell<bool>,
    canvas: gtk4::glib::WeakRef<gtk4::Widget>,
}

impl Hover {
    /// Whether the app is to hear of a change. Behind a modal surface a hover
    /// goes on and ends, but does not start.
    fn changes(&self, shared: &Shared) -> bool {
        let now = self.on.get() && self.inside.get();
        let starts = || {
            let canvas = self.canvas.upgrade();
            canvas.is_some_and(|canvas| !behind::is_covered(shared, &canvas))
        };
        now != self.told.get() && (!now || starts())
    }
}

/// Apply `Hoverable` to surface `id`. Its controller stays: the pointer may be
/// over the surface when it is hoverable again.
pub(super) fn set_hoverable(
    shared: &Rc<Shared>,
    id: WidgetId,
    canvas: &gtk4::Widget,
    motion: &mut Option<gtk4::EventControllerMotion>,
    on: bool,
) {
    if motion.is_none() && on {
        *motion = Some(watch(shared, id, canvas));
    }
    if let Some(hover) = shared.hovers.0.borrow().get(&id) {
        hover.on.set(on);
    }
}

fn watch(shared: &Rc<Shared>, id: WidgetId, canvas: &gtk4::Widget) -> gtk4::EventControllerMotion {
    let hover = Rc::new(Hover {
        on: Cell::new(false),
        inside: Cell::new(false),
        told: Cell::new(false),
        canvas: canvas.downgrade(),
    });
    let controller = gtk4::EventControllerMotion::new();
    // Whatever in it takes the moves.
    controller.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let is = |inside: bool| {
        let (shared, hover) = (Rc::downgrade(shared), Rc::downgrade(&hover));
        move || {
            let (Some(shared), Some(hover)) = (shared.upgrade(), hover.upgrade()) else {
                return;
            };
            if hover.inside.replace(inside) != inside && !shared.suppress.get() {
                report(&shared, id);
            }
        }
    };
    // A controller put on a surface that the pointer is over already hears
    // of no crossing, only of moves.
    let (enter, moved) = (is(true), is(true));
    controller.connect_enter(move |_, _, _| enter());
    controller.connect_motion(move |_, _, _| moved());
    let leave = is(false);
    controller.connect_leave(move |_| leave());
    canvas.add_controller(controller.clone());
    shared.hovers.0.borrow_mut().insert(id, hover);
    controller
}

fn report(shared: &Rc<Shared>, id: WidgetId) {
    let hover = shared.hovers.0.borrow().get(&id).cloned();
    if let Some(hover) = hover.filter(|hover| hover.changes(shared)) {
        let hovered = !hover.told.get();
        hover.told.set(hovered);
        dispatch(shared, Event::HoverChanged { id, hovered });
    }
}

/// After a batch: report what it changed.
pub(super) fn sync(shared: &Rc<Shared>) {
    let mut changed: Vec<(usize, WidgetId)> = {
        let all = shared.hovers.0.borrow();
        let changed = all.iter().filter(|(_, hover)| hover.changes(shared));
        let depth = |hover: &Hover| {
            let canvas = hover.canvas.upgrade();
            std::iter::successors(canvas, |w| w.parent()).count()
        };
        changed.map(|(id, hover)| (depth(hover), *id)).collect()
    };
    changed.sort();
    for (_, id) in changed {
        // The app's answer to the one before may have changed this one.
        report(shared, id);
    }
}

/// Surface `id` is destroyed: nothing is reported.
pub(super) fn forget(shared: &Shared, id: WidgetId) {
    shared.hovers.0.borrow_mut().remove(&id);
}

/// A window of `clock`'s was laid out. GTK looks again what the pointer is over
/// at the start of its next frame, which only a compositor gives it unasked.
pub(super) fn laid_out(shared: &Shared, clock: &gdk::FrameClock) {
    if !shared.hovers.0.borrow().is_empty() {
        clock.request_phase(gdk::FrameClockPhase::FLUSH_EVENTS);
    }
}
