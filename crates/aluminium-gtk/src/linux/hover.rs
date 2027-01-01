//! What surfaces the pointer hovers (`Prop::Hoverable`, `HoverChanged`).
//!
//! A `GtkEventControllerMotion` on the surface says whether the pointer is over
//! it or over what is inside it, as GTK's own search finds it: a widget that
//! covers the surface at that place has the pointer, and the surface does not.
//! That is kept for every surface that ever was hoverable, also when GTK tells
//! it in the middle of a batch (a surface that hides, a cover that goes), and
//! what follows is reported after the batch ([`sync`]): only changes, the
//! outermost surface first. What an app does in its answer to a hover is looked
//! at a little later ([`ANSWERED`]): a dialog that one hover shows ends that
//! hover, and an app that closes it then has the hover again. Without a pause
//! the two would leave no time to draw.
//!
//! While a modal surface is up nothing behind it is hovered. GTK is not asked
//! about that: where the pointer is goes on being kept, so the hover is there
//! again with the batch that ends it.
//!
//! GTK searches again as the pointer moves, and after a layout, which may have
//! put something else under a still pointer ([`LookAgain`]).

use super::{behind, dispatch, Shared};
use aluminium_core::protocol::{Event, WidgetId};
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

/// How long after the app's answer to a hover what it changed is looked at.
const ANSWERED: Duration = Duration::from_millis(50);

/// The surfaces that are or were hoverable.
#[derive(Default)]
pub(super) struct Hovers {
    all: RefCell<HashMap<WidgetId, Rc<Hover>>>,
    /// The app is being told of a hover.
    telling: Cell<bool>,
    /// A batch of its answer is still to be looked at.
    again: Cell<bool>,
    /// The pointer crossed an edge, which the app is still to be told.
    crossed: Cell<bool>,
}

struct Hover {
    /// `Hoverable`.
    on: Cell<bool>,
    /// The pointer is over it, or over something in it.
    inside: Cell<bool>,
    /// What the app was told last.
    told: Cell<bool>,
    canvas: glib::WeakRef<gtk4::Widget>,
}

impl Hover {
    /// Whether the app is to hear of a change. Behind a modal surface nothing
    /// is hovered.
    fn changes(&self, shared: &Shared) -> bool {
        let in_reach = || {
            let canvas = self.canvas.upgrade();
            canvas.is_some_and(|canvas| !behind::is_covered(shared, &canvas))
        };
        let now = self.on.get() && self.inside.get() && in_reach();
        now != self.told.get()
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
    if let Some(hover) = shared.hovers.all.borrow().get(&id) {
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
                crossed(&shared);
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
    shared.hovers.all.borrow_mut().insert(id, hover);
    controller
}

/// The pointer crossed the edge of a surface. GTK says so in the middle of its
/// way through the widgets it left and came to, and the app's answer may
/// destroy some of them: it is told once GTK is through, before anything else.
fn crossed(shared: &Rc<Shared>) {
    if !shared.hovers.crossed.replace(true) {
        let shared = Rc::downgrade(shared);
        glib::idle_add_local_full(glib::Priority::HIGH, move || {
            if let Some(shared) = shared.upgrade() {
                shared.hovers.crossed.set(false);
                sync(&shared);
            }
            glib::ControlFlow::Break
        });
    }
}

fn report(shared: &Rc<Shared>, id: WidgetId) {
    let hover = shared.hovers.all.borrow().get(&id).cloned();
    if let Some(hover) = hover.filter(|hover| hover.changes(shared)) {
        let hovered = !hover.told.get();
        hover.told.set(hovered);
        let outer = shared.hovers.telling.replace(true);
        dispatch(shared, Event::HoverChanged { id, hovered });
        shared.hovers.telling.set(outer);
    }
}

/// After a batch: report what it changed.
pub(super) fn sync(shared: &Rc<Shared>) {
    if shared.hovers.telling.get() {
        if !shared.hovers.again.replace(true) {
            let shared = Rc::downgrade(shared);
            glib::timeout_add_local_once(ANSWERED, move || {
                if let Some(shared) = shared.upgrade() {
                    shared.hovers.again.set(false);
                    sync(&shared);
                }
            });
        }
        return;
    }
    let mut changed: Vec<(usize, WidgetId)> = {
        let all = shared.hovers.all.borrow();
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
    shared.hovers.all.borrow_mut().remove(&id);
}

/// Has GTK look again what the pointer is over when a layout of one window put
/// something else there.
///
/// GTK looks again at the start of a frame it is asked for, which only a
/// compositor does unasked. Each such request is a frame more, and one made
/// within a frame starts the next at once. So it is asked only if the layout
/// changed what is hovered: an animation may lay the window out in every frame.
pub(super) struct LookAgain {
    window: glib::WeakRef<gtk4::ApplicationWindow>,
    /// The frame is not over yet.
    waits: Cell<bool>,
    /// What was under the pointer when GTK was asked and said nothing new, as
    /// while a popover or a press has the pointer. It is not asked twice.
    asked: RefCell<Option<glib::WeakRef<gtk4::Widget>>>,
}

impl LookAgain {
    pub(super) fn new(window: &gtk4::ApplicationWindow) -> Rc<Self> {
        Rc::new(Self {
            window: window.downgrade(),
            waits: Cell::new(false),
            asked: RefCell::new(None),
        })
    }

    /// The window was laid out. It is looked at once the frame is over.
    pub(super) fn laid_out(self: &Rc<Self>, shared: &Rc<Shared>) {
        if shared.hovers.all.borrow().is_empty() || self.waits.replace(true) {
            return;
        }
        let (look, shared) = (self.clone(), Rc::downgrade(shared));
        // Not behind the drawing: a slow animation leaves that no time.
        glib::idle_add_local_full(glib::Priority::DEFAULT, move || {
            look.waits.set(false);
            if let Some(shared) = shared.upgrade() {
                look.look(&shared);
            }
            glib::ControlFlow::Break
        });
    }

    fn look(&self, shared: &Shared) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        // Elsewhere, GTK has told that it left.
        let Some(under) = under_pointer(&window) else {
            self.asked.take();
            return;
        };
        let differs = shared.hovers.all.borrow().values().any(|hover| {
            let canvas = hover.canvas.upgrade();
            canvas.is_some_and(|canvas| {
                let its = canvas.root().is_some_and(|root| root == window);
                let over = under == canvas || under.is_ancestor(&canvas);
                its && hover.inside.get() != over
            })
        });
        if !differs {
            self.asked.take();
            return;
        }
        let asked = self.asked.replace(Some(under.downgrade()));
        if asked.is_some_and(|asked| asked.upgrade() == Some(under)) {
            return;
        }
        if let Some(clock) = window.frame_clock() {
            clock.request_phase(gdk::FrameClockPhase::FLUSH_EVENTS);
        }
    }
}

/// The widget that the pointer is over, as GTK finds it, if the pointer is on
/// `window` or on a popover of it.
fn under_pointer(window: &gtk4::ApplicationWindow) -> Option<gtk4::Widget> {
    let pointer = WidgetExt::display(window).default_seat()?.pointer()?;
    let (surface, x, y) = pointer.surface_at_position();
    let native = gtk4::Native::for_surface(&surface?)?;
    let (dx, dy) = native.surface_transform();
    let its = native.root().is_some_and(|root| root == *window);
    let under = || native.pick(x - dx, y - dy, gtk4::PickFlags::DEFAULT);
    its.then(under).flatten()
}
