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
//! Only the first finger counts, until it lifts, whatever became of its press.
//! And there is one press at a time in a window (`pointer::Held::take`): while
//! the mouse has one, a finger does nothing, and the other way round.
//!
//! The window sees each event of a finger first and finds what the press is
//! for, as for a mouse's. GTK then settles which of the gestures on the way to
//! the widget under the finger has it: a scrolled window's, or a menu's long
//! press, claims it. So an event waits until GTK is done with it, and is
//! nothing if one of them did. (A gesture of our own there would be told of a
//! claim too. But GTK also ends one as a second finger comes beside the first,
//! and while a batch disables its widget.)

use super::cell_grid::CellView;
use super::native::Native;
use super::pointer::{around, beneath, modifiers, By, HandedOn, Input, PointerState, Taker};
use super::Shared;
use aluminium_core::protocol::{Modifiers, WidgetId};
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

    fn root(&self) -> &gtk4::Widget {
        match self {
            On::Pointer(on) => &on.root,
            On::Cells(view) => view.upcast_ref(),
        }
    }

    /// How often it was disabled while it stayed sensitive for GTK.
    fn times_disabled(&self) -> u32 {
        let canvas = self.root().downcast_ref::<super::canvas::Canvas>();
        canvas.map_or(0, |canvas| canvas.times_disabled())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    /// The press is not reported yet.
    Waiting,
    Pressed,
    /// Nothing more is reported of it. It is down still.
    Over,
}

/// The first finger on the content of a window.
pub(super) struct Finger {
    shared: Weak<Shared>,
    window: glib::WeakRef<gtk4::Widget>,
    on: On,
    id: WidgetId,
    /// All it does, from before the press is reported.
    input: Rc<Input>,
    step: Cell<Step>,
    /// Where it came down, when, and with which keys held.
    start: ((f64, f64), u32, Modifiers),
    /// Where it came down on the window's surface.
    origin: (f64, f64),
    /// How often what it is on had been disabled then.
    times_disabled: u32,
    /// Something it is on can scroll.
    scrolls: bool,
    /// It has moved far enough to be a drag.
    dragging: Cell<bool>,
    /// Until it has been held long enough.
    hold: Cell<Option<glib::SourceId>>,
    /// Its last event, until GTK is done with that.
    last: RefCell<Option<gdk::Event>>,
    /// What tells of a claim, and of the widget going.
    signals: RefCell<Vec<(glib::Object, glib::SignalHandlerId)>>,
}

impl Finger {
    /// The press it stands for, where it came down.
    fn press(&self) {
        self.stop_waiting();
        if !self.may_press() {
            self.step.set(Step::Over);
            return;
        }
        let (at, time, mods) = self.start;
        self.step.set(Step::Pressed);
        self.on.press(at, time, mods, self.input.clone());
    }

    /// Whether what it is on still takes the press. (That it was hidden or
    /// insensitive meanwhile has ended the finger: [`gone`](Self::gone).)
    fn may_press(&self) -> bool {
        let Some(shared) = self.shared.upgrade() else {
            return false;
        };
        let state = shared.state.borrow();
        let takes = state.widgets.get(&self.id).is_some_and(|entry| {
            let is_grid = matches!(entry.native, Native::CellGrid(_));
            is_grid || entry.state.clickable || !entry.state.pointer_mask.is_empty()
        });
        takes && !self.input.is_over() && self.on.times_disabled() == self.times_disabled
    }

    /// Press once it has been held still for a while.
    fn wait(self: &Rc<Self>) {
        let time = gtk4::Settings::default().map_or(500, |s| s.gtk_long_press_time());
        let weak = Rc::downgrade(self);
        let held = move || {
            let Some(finger) = weak.upgrade() else { return };
            finger.hold.take();
            finger.settle();
            if finger.step.get() == Step::Waiting && !finger.dragging.get() {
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

    /// `event` is its next: what it does once GTK is done with it.
    fn came(self: &Rc<Self>, event: &gdk::Event) {
        self.last.replace(Some(event.clone()));
        let finger = self.clone();
        // Before the next event, and before anything is drawn.
        glib::idle_add_local_full(glib::Priority::HIGH, move || {
            finger.settle();
            glib::ControlFlow::Break
        });
    }

    /// Do what its last event does, unless something took the finger at that.
    fn settle(&self) {
        let Some(event) = self.last.take() else {
            return;
        };
        match event.event_type() {
            gdk::EventType::TouchBegin => {
                if self.step.get() == Step::Waiting && !self.scrolls {
                    self.press();
                }
            }
            gdk::EventType::TouchUpdate => self.moved(&event),
            _ => {
                self.lifted(&event);
                self.forget();
            }
        }
    }

    /// It moved, and nothing that scrolls took it for that.
    fn moved(&self, event: &gdk::Event) {
        if self.step.get() == Step::Over {
            return;
        }
        if !self.dragging.get() {
            let least = gtk4::Settings::default().map_or(8, |s| s.gtk_dnd_drag_threshold());
            let (x, y) = event.position().unwrap_or(self.origin);
            let far = (x - self.origin.0).abs().max((y - self.origin.1).abs());
            if far <= f64::from(least) {
                return;
            }
            // It is not held still.
            self.dragging.set(true);
        }
        if !self.on.drags() {
            return;
        }
        if self.step.get() == Step::Waiting {
            self.press();
        }
        if let Some(at) = self.on.position(event) {
            self.on.moved(at, modifiers(event.modifier_state()));
        }
    }

    fn lifted(&self, last: &gdk::Event) {
        if self.step.get() == Step::Waiting {
            self.press();
        }
        if self.step.replace(Step::Over) == Step::Pressed {
            let at = self.on.position(last).unwrap_or(self.start.0);
            self.on.release(at, modifiers(last.modifier_state()));
        }
    }

    /// Something else has it.
    fn taken(&self) {
        self.stop_waiting();
        if self.step.replace(Step::Over) == Step::Pressed {
            self.on.cancel();
        }
    }

    /// What it is on was hidden or disabled, or is being destroyed: nothing
    /// comes of it any more, also if that is back by the time it lifts. A
    /// press that was told of ends once the batch is applied, unless there is
    /// nothing left to tell.
    fn gone(self: &Rc<Self>) {
        self.stop_waiting();
        if self.step.replace(Step::Over) != Step::Pressed {
            return;
        }
        let Some(shared) = self.shared.upgrade() else {
            return;
        };
        let finger = self.clone();
        let cancel = move |shared: &Rc<Shared>| {
            let there = shared.state.borrow().widgets.contains_key(&finger.id);
            if there {
                finger.on.cancel();
            }
        };
        shared.after_batch.borrow_mut().push(Box::new(cancel));
        if !shared.suppress.get() {
            super::run_after_batch(&shared);
        }
    }

    /// Hear of what ends it before it lifts, where it is on `picked`.
    fn watch(self: &Rc<Self>, picked: &gtk4::Widget) {
        let mut signals = self.signals.borrow_mut();
        for widget in around(picked) {
            let controllers = widget.observe_controllers();
            let all = (0..controllers.n_items()).filter_map(|n| controllers.item(n));
            for gesture in all.filter_map(|c| c.downcast::<gtk4::Gesture>().ok()) {
                let weak = Rc::downgrade(self);
                let id = gesture.connect_sequence_state_changed(move |_, sequence, state| {
                    let its = |finger: &Rc<Finger>| {
                        sequence.is_some_and(|s| finger.input.is_by(By::finger(s)))
                    };
                    let claimed = state == gtk4::EventSequenceState::Claimed;
                    if let Some(finger) = weak.upgrade().filter(|f| claimed && its(f)) {
                        finger.taken();
                    }
                });
                signals.push((gesture.upcast(), id));
            }
        }
        let root = self.on.root();
        let weak = Rc::downgrade(self);
        let hidden = root.connect_unmap(move |_| {
            if let Some(finger) = weak.upgrade() {
                finger.gone();
            }
        });
        let weak = Rc::downgrade(self);
        let disabled = root.connect_state_flags_changed(move |root, _| {
            if let Some(finger) = weak.upgrade().filter(|_| !root.is_sensitive()) {
                finger.gone();
            }
        });
        for id in [hidden, disabled] {
            signals.push((root.clone().upcast(), id));
        }
    }

    /// It is down no more.
    fn forget(&self) {
        let Some(shared) = self.shared.upgrade() else {
            return;
        };
        let its = |finger: &Rc<Finger>| std::ptr::eq(Rc::as_ptr(finger), self);
        let gone: Vec<_> = {
            let mut fingers = shared.fingers.borrow_mut();
            fingers.extract_if(.., |finger| its(finger)).collect()
        };
        drop(gone);
    }
}

impl Drop for Finger {
    fn drop(&mut self) {
        self.stop_waiting();
        for (of, id) in self.signals.take() {
            of.disconnect(id);
        }
    }
}

/// Watch `window` for fingers.
pub(super) fn watch(shared: &Rc<Shared>, window: &gtk4::ApplicationWindow) {
    let controller = gtk4::EventControllerLegacy::new();
    controller.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = Rc::downgrade(shared);
    controller.connect_event(move |controller, event| {
        let (Some(shared), Some(window)) = (weak.upgrade(), controller.widget()) else {
            return glib::Propagation::Proceed;
        };
        let first = on_window(&shared, &window);
        // GTK is done with the event before.
        if let Some(finger) = &first {
            finger.settle();
        }
        use gdk::EventType as T;
        let kind = event.event_type();
        if !matches!(
            kind,
            T::TouchBegin | T::TouchUpdate | T::TouchEnd | T::TouchCancel
        ) {
            return glib::Propagation::Proceed;
        }
        let by = By::finger(&event.event_sequence());
        match kind {
            T::TouchBegin => {
                // None is down any more if this is the first there is. (One
                // whose window went away under it is not seen to lift.)
                let touch = event.downcast_ref::<gdk::TouchEvent>();
                let alone = touch.is_some_and(|touch| touch.is_emulating_pointer());
                let first = first.filter(|_| on_window(&shared, &window).is_some());
                if let Some(before) = first.as_ref().filter(|_| alone) {
                    before.taken();
                    before.forget();
                }
                let first = first.filter(|_| !alone);
                let mut unheard = shared.unheard.take();
                unheard.retain(|other| !alone && *other != by);
                if !begin(&shared, &window, event, first.is_some()) {
                    // GTK's gestures end as a second finger, or one beside the
                    // mouse, comes on their widget.
                    unheard.push(by);
                }
                shared.unheard.replace(unheard);
            }
            T::TouchUpdate | T::TouchEnd => {
                if let Some(finger) = first.filter(|finger| finger.input.is_by(by)) {
                    finger.came(event);
                }
            }
            _ => cancelled(&shared, &window, by),
        }
        // All of it or nothing: a finger that lifts and never came down has
        // GTK's long press forget where its own is.
        let unheard = shared.unheard.borrow().contains(&by);
        if matches!(kind, T::TouchEnd | T::TouchCancel) {
            shared.unheard.borrow_mut().retain(|other| *other != by);
        }
        match unheard {
            true => glib::Propagation::Stop,
            false => glib::Propagation::Proceed,
        }
    });
    window.add_controller(controller);
}

fn on_window(shared: &Shared, window: &gtk4::Widget) -> Option<Rc<Finger>> {
    let fingers = shared.fingers.borrow();
    let its = |finger: &&Rc<Finger>| finger.window.upgrade().as_ref() == Some(window);
    fingers.iter().find(its).cloned()
}

/// The system takes the finger `by` on `window` away: that one, and no other.
pub(super) fn cancelled(shared: &Rc<Shared>, window: &gtk4::Widget, by: By) {
    if let Some(finger) = on_window(shared, window).filter(|finger| finger.input.is_by(by)) {
        finger.taken();
        finger.forget();
    }
}

/// What the finger of `event` is on, and the widget GTK sends it to.
fn target(
    shared: &Rc<Shared>,
    window: &gtk4::Widget,
    event: &gdk::Event,
) -> Option<(On, WidgetId, gtk4::Widget)> {
    let at = PointerState::position(window, event)?;
    let (picked, taker) = beneath(shared, window, at)?;
    match taker {
        Some(Taker::Ours(id, root)) => {
            return Some((On::Pointer(HandedOn::new(shared, id, root)), id, picked));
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
    Some((on, id, picked))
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

/// A finger comes down on `window`, where another is already (`second`) or not.
/// `false`: it would press something, and does nothing.
fn begin(shared: &Rc<Shared>, window: &gtk4::Widget, event: &gdk::Event, second: bool) -> bool {
    let Some((on, id, picked)) = target(shared, window, event) else {
        return true;
    };
    let Some(at) = on.position(event) else {
        return true;
    };
    if second {
        return false;
    }
    let menu = around(&picked).any(|w| super::props::has_context_menu(&w));
    let input = shared.held.input(&picked);
    // One that comes while the mouse has pressed something is none, also if it
    // is there longer.
    let step = match shared.held.is_taken(&input) {
        true => Step::Over,
        false => Step::Waiting,
    };
    let finger = Rc::new(Finger {
        shared: Rc::downgrade(shared),
        window: window.downgrade(),
        id,
        input,
        step: Cell::new(step),
        start: (at, event.time(), modifiers(event.modifier_state())),
        origin: event.position().unwrap_or_default(),
        times_disabled: on.times_disabled(),
        scrolls: scrolls(&picked),
        on,
        dragging: Cell::new(false),
        hold: Cell::new(None),
        last: RefCell::default(),
        signals: RefCell::default(),
    });
    shared.fingers.borrow_mut().push(finger.clone());
    if step == Step::Over {
        return false;
    }
    finger.watch(&picked);
    finger.came(event);
    if finger.scrolls && !menu {
        finger.wait();
    }
    true
}
