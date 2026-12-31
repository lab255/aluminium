//! A finger on what the backend takes presses for itself: surfaces, shapes
//! and cell grids. GTK's own controls handle theirs, and so does a native
//! table (`table/mod.rs`). One rule ("Touch" in `docs/BACKEND_CONTRACT.md`):
//!
//! * A **tap** is a press and a release of the primary button.
//! * A **pan** that scrolls is GTK's, and no press: inside something that
//!   scrolls, a press waits until the finger has shown what it does. It is
//!   reported when the finger lifts, when it moves in a direction nothing
//!   scrolls in (over a widget that takes drags), or once it has been held
//!   still for the time of a long press. A press reported before GTK takes
//!   the finger is cancelled.
//! * A **long press** opens the context menu where there is one
//!   (`props::set_context_menu`), and is no press.
//!
//! Only the first finger counts.
//!
//! GTK settles which of several gestures has a finger among the widgets from
//! the one it is on up to the window. So the window sees each finger first,
//! finds what the press is for as for a mouse's, and gives the widget the
//! finger is on a gesture of its own until the finger lifts. That gesture is
//! told when a scrolled window, or a menu's long press, takes the finger.

use super::cell_grid::CellView;
use super::native::Native;
use super::pointer::{around, beneath, modifiers, HandedOn, Input, PointerState, Taker};
use super::Shared;
use aluminium_core::protocol::Modifiers;
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

/// What the finger is on.
enum On {
    Pointer(HandedOn),
    Cells(CellView),
}

impl On {
    /// Where `event` is, in its own coordinates.
    fn position(&self, event: &gdk::Event) -> Option<(f64, f64)> {
        match self {
            On::Pointer(on) => PointerState::position(&on.root, event),
            On::Cells(view) => view.viewport_point(event),
        }
    }

    fn drags(&self) -> bool {
        match self {
            On::Pointer(on) => on.state.drags(),
            On::Cells(_) => true,
        }
    }

    fn press(&self, at: (f64, f64), time: u32, mods: Modifiers, input: Rc<Input>) {
        let button = gdk::BUTTON_PRIMARY;
        match self {
            On::Pointer(on) => on.state.press(at, button, time, mods, input),
            On::Cells(view) => view.press(at, button, time, mods, input),
        }
    }

    fn moved(&self, at: (f64, f64), mods: Modifiers) {
        match self {
            On::Pointer(on) => on.state.moved(at, mods),
            On::Cells(view) => view.moved(at, mods),
        }
    }

    fn release(&self, at: (f64, f64), mods: Modifiers) {
        match self {
            On::Pointer(on) => on.state.release(&on.root, Some(at), mods),
            On::Cells(view) => view.release(at, mods),
        }
    }

    fn cancel(&self) {
        match self {
            On::Pointer(on) => on.state.cancel_now(),
            On::Cells(view) => view.cancel_press(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    /// The press is not reported yet.
    Waiting,
    Pressed,
    Over,
}

/// The finger on the window's content.
struct Finger {
    on: On,
    /// All it does, from before the press is reported.
    input: Rc<Input>,
    step: Cell<Step>,
    /// Where it came down, when, and with which keys held.
    start: ((f64, f64), u32, Modifiers),
    gesture: gtk4::GestureDrag,
    /// It has moved far enough to be a drag.
    dragging: Cell<bool>,
    /// Until it has been held long enough.
    hold: Cell<Option<glib::SourceId>>,
    current: Weak<RefCell<Option<Rc<Finger>>>>,
}

/// The finger on a window's content, if there is one.
type Current = Rc<RefCell<Option<Rc<Finger>>>>;

impl Finger {
    /// The press it stands for, where it came down.
    fn press(&self) {
        self.stop_waiting();
        let (at, time, mods) = self.start;
        self.step.set(Step::Pressed);
        self.on.press(at, time, mods, self.input.clone());
    }

    /// Press once it has been held still for a while.
    fn wait(self: &Rc<Self>) {
        let time = gtk4::Settings::default().map_or(500, |s| s.gtk_long_press_time());
        let weak = Rc::downgrade(self);
        let held = move || {
            let Some(finger) = weak.upgrade() else { return };
            finger.hold.take();
            if finger.step.get() == Step::Waiting {
                // (GTK scrolls with no finger that has been held this long.)
                finger.press();
            }
        };
        let time = Duration::from_millis(time.into());
        self.hold
            .set(Some(glib::timeout_add_local_once(time, held)));
    }

    fn stop_waiting(&self) {
        if let Some(hold) = self.hold.take() {
            hold.remove();
        }
    }

    /// It moved, and nothing that scrolls took it for that.
    fn moved(&self, event: &gdk::Event) {
        if self.step.get() == Step::Over || !self.on.drags() {
            return;
        }
        if !self.dragging.get() {
            let least = gtk4::Settings::default().map_or(8, |s| s.gtk_dnd_drag_threshold());
            let (dx, dy) = self.gesture.offset().unwrap_or_default();
            if dx.abs().max(dy.abs()) <= f64::from(least) {
                return;
            }
            self.dragging.set(true);
        }
        if self.step.get() == Step::Waiting {
            self.press();
        }
        if let Some(at) = self.on.position(event) {
            self.on.moved(at, modifiers(event.modifier_state()));
        }
    }

    /// The gesture ended, with `last` for its last event.
    fn lifted(&self, last: Option<&gdk::Event>) {
        let last = last.filter(|e| e.event_type() == gdk::EventType::TouchEnd);
        let Some(last) = last else {
            return self.taken();
        };
        if self.step.get() == Step::Waiting {
            self.press();
        }
        if self.step.replace(Step::Over) == Step::Pressed {
            let at = self.on.position(last).unwrap_or(self.start.0);
            self.on.release(at, modifiers(last.modifier_state()));
        }
        self.over();
    }

    /// Something else has it, or what it was on is gone.
    fn taken(&self) {
        if self.step.replace(Step::Over) == Step::Pressed {
            self.on.cancel();
        }
        self.over();
    }

    /// Forget it, once GTK is done with its gesture.
    fn over(&self) {
        self.stop_waiting();
        let (current, gesture) = (self.current.clone(), self.gesture.clone());
        glib::idle_add_local_once(move || {
            if let Some(widget) = gesture.widget() {
                widget.remove_controller(&gesture);
            }
            let Some(current) = current.upgrade() else {
                return;
            };
            let its = current
                .borrow()
                .as_ref()
                .is_some_and(|f| f.gesture == gesture);
            let forgotten = if its { current.take() } else { None };
            drop(forgotten);
        });
    }
}

impl Drop for Finger {
    fn drop(&mut self) {
        self.stop_waiting();
    }
}

/// Watch `window` for fingers.
pub(super) fn watch(shared: &Rc<Shared>, window: &gtk4::ApplicationWindow) {
    let controller = gtk4::EventControllerLegacy::new();
    controller.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = Rc::downgrade(shared);
    let current = Current::default();
    controller.connect_event(move |controller, event| {
        if event.event_type() == gdk::EventType::TouchBegin {
            // One whose widget went away under it is not told that it ended.
            let before = current.borrow().clone();
            if let Some(before) = before {
                if before.step.get() != Step::Over && before.gesture.is_active() {
                    return glib::Propagation::Proceed;
                }
                before.taken();
            }
            if let (Some(shared), Some(window)) = (weak.upgrade(), controller.widget()) {
                begin(&shared, &window, event, &current);
            }
        }
        glib::Propagation::Proceed
    });
    window.add_controller(controller);
}

/// What the finger of `event` is on, and the widget GTK sends it to.
fn target(
    shared: &Rc<Shared>,
    window: &gtk4::Widget,
    event: &gdk::Event,
) -> Option<(On, gtk4::Widget)> {
    let at = PointerState::position(window, event)?;
    let (picked, taker) = beneath(shared, window, at)?;
    match taker {
        Some(Taker::Ours(id, root)) => {
            return Some((On::Pointer(HandedOn::new(shared, id, root)), picked));
        }
        Some(Taker::Control(_) | Taker::Disabled(_)) => return None,
        None => {}
    }
    let found = {
        let state = shared.state.borrow();
        around(&picked).find_map(|widget| {
            let id = *state.roots.get(&widget)?;
            let entry = state.widgets.get(&id)?;
            match &entry.native {
                Native::Surface { .. } | Native::Shape { .. } => {
                    let takes = entry.state.clickable || !entry.state.pointer_mask.is_empty();
                    takes.then_some(Some((id, widget, None)))
                }
                Native::CellGrid(grid) => {
                    let view = grid.view.clone();
                    Some(view.takes_presses().then_some((id, widget, Some(view))))
                }
                // These let a press through to what they are in.
                Native::Split(_) | Native::Scroll { .. } => None,
                Native::Label(label) if !label.is_selectable() => None,
                Native::Picture(_) | Native::Separator(_) | Native::Progress { .. } => None,
                // A control has it.
                _ => Some(None),
            }
        })
    };
    let (id, root, cells) = found.flatten()?;
    let on = match cells {
        Some(view) => On::Cells(view),
        None => On::Pointer(HandedOn::new(shared, id, root)),
    };
    Some((on, picked))
}

/// Whether a finger on `widget` can scroll something it is in.
fn scrolls(widget: &gtk4::Widget) -> bool {
    let more = |a: gtk4::Adjustment| a.upper() - a.lower() > a.page_size();
    around(widget)
        .filter_map(|w| w.downcast::<gtk4::ScrolledWindow>().ok())
        .any(|w| {
            let (across, down) = w.policy();
            let on = |policy| policy != gtk4::PolicyType::Never;
            on(across) && more(w.hadjustment()) || on(down) && more(w.vadjustment())
        })
}

fn begin(shared: &Rc<Shared>, window: &gtk4::Widget, event: &gdk::Event, current: &Current) {
    let Some((on, picked)) = target(shared, window, event) else {
        return;
    };
    let Some(at) = on.position(event) else {
        return;
    };
    let gesture = gtk4::GestureDrag::new();
    // (A mouse's button would end the finger's.)
    gesture.set_touch_only(true);
    let finger = Rc::new(Finger {
        on,
        input: shared.held.input(&picked),
        step: Cell::new(Step::Waiting),
        start: (at, event.time(), modifiers(event.modifier_state())),
        gesture: gesture.clone(),
        dragging: Cell::new(false),
        hold: Cell::new(None),
        current: Rc::downgrade(current),
    });
    let weak = Rc::downgrade(&finger);
    gesture.connect_update(move |gesture, sequence| {
        let event = gesture.last_event(sequence);
        if let (Some(finger), Some(event)) = (weak.upgrade(), event) {
            finger.moved(&event);
        }
    });
    let weak = Rc::downgrade(&finger);
    gesture.connect_end(move |gesture, sequence| {
        if let Some(finger) = weak.upgrade() {
            finger.lifted(gesture.last_event(sequence).as_ref());
        }
    });
    let weak = Rc::downgrade(&finger);
    gesture.connect_cancel(move |_, _| {
        if let Some(finger) = weak.upgrade() {
            finger.taken();
        }
    });
    picked.add_controller(gesture);
    let scrolls = scrolls(&picked);
    let menu = around(&picked).any(|w| super::props::has_context_menu(&w));
    current.replace(Some(finger.clone()));
    if !scrolls {
        finger.press();
    } else if !menu {
        finger.wait();
    }
}
