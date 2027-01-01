//! Pointer events, capture and cursors ("Pointer events" in
//! `docs/BACKEND_CONTRACT.md`).
//!
//! A surface or shape with a non-empty `PointerEvents` mask gets one
//! `GtkEventControllerLegacy`, which sees the raw button and motion events
//! GTK delivers to the widget and its content:
//!
//! * **Press.** A button press (1 to 3) over the widget, with `PRESS` or
//!   `Clickable`, starts a capture and is consumed (unless a focusable
//!   native control inside the widget, a button or a field, or a clickable
//!   surface there is under the pointer: that owns the press), so it goes to
//!   the topmost widget that takes it and no further. GTK grabs the pointer
//!   implicitly for the pressed widget, so every motion and the release
//!   reach it wherever the pointer is, outside the window included.
//! * **Capture.** While captured, `DRAG` reports each motion; a press or
//!   release of another button is swallowed and changes nothing; the
//!   release of the capturing button reports `Up` and ends it. A clickable
//!   widget then reports `Clicked` when it was the primary button and the
//!   pointer is still over the widget.
//! * **Cancel.** A broken grab (another client or the system took the
//!   pointer), or the widget being hidden (itself or an ancestor: it is
//!   unmapped), disabled or taking no more presses, reports `Cancel` at the
//!   last reported position and ends the capture ([`end`], for whatever
//!   pressed it); no `Up` or `Clicked` follows. A destroyed widget's capture
//!   ends silently.
//! * **Hover.** With `HOVER`, motion over the widget while no button is
//!   down reports `Move` with no button.
//! * **Click count.** Counted here from GTK's double-click time and
//!   distance settings, as `GtkGestureClick` counts `n_press`; the `Up`
//!   repeats its press's count.
//!
//! A modal surface (`Prop::Modal`) that comes over what is pressed or dragged
//! ends that, whoever handles it ([`end_covered`]): the capture reports
//! `Cancel`, and GTK's own gestures (a button's, a slider's, a scroll bar's,
//! a column's edge) are over as on a broken grab.
//!
//! A widget with an empty mask has no controller; a clickable surface then
//! keeps its `GtkGestureClick` (see `props::set_clickable`). With a mask,
//! this controller reports its `Clicked` instead, under the same capture
//! rules.
//!
//! **Presses let through.** GTK sends a press to the topmost widget under the
//! pointer and then to what that is in, never to a sibling beneath. A surface
//! with no use for the pointer is therefore no target of its
//! (`Canvas::set_pass_through`). One that has another use for it (a hover
//! handler, a tooltip, the focus), and a label or an image, stays one: the
//! window finds the surface or shape beneath that a press is for
//! ([`watch_window`]) and handles the press for it, up to the release. A native
//! control there cannot be handed a press: nothing comes of it.
//!
//! **Touch.** A finger comes another way, `touch.rs`, and to the same
//! [`PointerState`]: a tap is the primary button's press and release.
//!
//! `Cursor` names a CSS cursor on the widget's native root, which GTK shows
//! while the pointer is over it and, through the implicit grab, while it
//! holds a capture.

use super::canvas::Canvas;
use super::native::Native;
use super::{dispatch, Shared};
use aluminium_core::protocol::{
    CursorKind, Event, Modifiers, PointerButton, PointerEvent, PointerMask, PointerPhase, WidgetId,
};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// The capture a press started. It is its input's: another moves, ends and
/// cancels nothing of it.
#[derive(Clone)]
struct Capture {
    /// The GDK button number.
    button: u32,
    /// The press's click count, repeated on its `Up`.
    clicks: u32,
    /// The last position reported (where a `Cancel` is reported).
    last: (f32, f32),
    /// `Down` was reported, so an end is.
    reported: bool,
    input: Rc<Input>,
}

/// The previous press, for click counting.
#[derive(Clone, Copy, Debug)]
struct LastPress {
    time: u32,
    x: f64,
    y: f64,
    button: u32,
    count: u32,
}

/// One widget's pointer handling.
pub(crate) struct PointerState {
    id: WidgetId,
    shared: Weak<Shared>,
    mask: Cell<PointerMask>,
    clickable: Cell<bool>,
    capture: RefCell<Option<Capture>>,
    last_press: Cell<Option<LastPress>>,
}

/// What a widget with pointer events holds.
pub(crate) struct Pointer {
    controller: gtk4::EventControllerLegacy,
    widget: gtk4::Widget,
    pub(crate) state: Rc<PointerState>,
}

impl Pointer {
    /// Install pointer handling on `widget` (the native root of `id`).
    pub(crate) fn install(
        shared: &Rc<Shared>,
        id: WidgetId,
        widget: &gtk4::Widget,
        mask: PointerMask,
        clickable: bool,
    ) -> Pointer {
        let state = PointerState::new(shared, id, mask, clickable);
        let controller = gtk4::EventControllerLegacy::new();
        let handler = state.clone();
        controller.connect_event(move |controller, event| match controller.widget() {
            Some(widget) => handler.on_event(&widget, event),
            None => glib::Propagation::Proceed,
        });
        widget.add_controller(controller.clone());
        Pointer {
            controller,
            widget: widget.clone(),
            state,
        }
    }

    pub(crate) fn set_mask(&self, mask: PointerMask) {
        self.state.mask.set(mask);
    }

    pub(crate) fn set_clickable(&self, clickable: bool) {
        self.state.clickable.set(clickable);
    }

    /// Remove the controller. A capture in progress ends after the batch
    /// ([`end_presses`]).
    pub(crate) fn remove(self) {
        self.widget.remove_controller(&self.controller);
    }

    /// Whether the widget holds a capture (for the test driver).
    pub(crate) fn captured(&self) -> bool {
        self.state.is_captured()
    }
}

fn protocol_button(button: u32) -> Option<PointerButton> {
    match button {
        gdk::BUTTON_PRIMARY => Some(PointerButton::Primary),
        gdk::BUTTON_SECONDARY => Some(PointerButton::Secondary),
        gdk::BUTTON_MIDDLE => Some(PointerButton::Middle),
        _ => None,
    }
}

pub(super) fn modifiers(state: gdk::ModifierType) -> Modifiers {
    let mut out = Modifiers::NONE;
    if state.contains(gdk::ModifierType::SHIFT_MASK) {
        out |= Modifiers::SHIFT;
    }
    if state.contains(gdk::ModifierType::CONTROL_MASK) {
        out |= Modifiers::CONTROL;
    }
    if state.contains(gdk::ModifierType::ALT_MASK) {
        out |= Modifiers::ALT;
    }
    if state.intersects(gdk::ModifierType::SUPER_MASK | gdk::ModifierType::META_MASK) {
        out |= Modifiers::META;
    }
    out
}

const BUTTONS_DOWN: gdk::ModifierType = gdk::ModifierType::BUTTON1_MASK
    .union(gdk::ModifierType::BUTTON2_MASK)
    .union(gdk::ModifierType::BUTTON3_MASK)
    .union(gdk::ModifierType::BUTTON4_MASK)
    .union(gdk::ModifierType::BUTTON5_MASK);

/// Whether `button`'s mask is in `state`.
fn button_held(state: gdk::ModifierType, button: u32) -> bool {
    let mask = match button {
        1 => gdk::ModifierType::BUTTON1_MASK,
        2 => gdk::ModifierType::BUTTON2_MASK,
        3 => gdk::ModifierType::BUTTON3_MASK,
        _ => return true,
    };
    state.contains(mask)
}

/// Whether the widget under `(x, y)` (in `widget`'s coordinates) is inside
/// something below `widget` that has the press to itself: a clickable surface,
/// or a native control. Such a control is focusable. Labels are not, so a press
/// on a surface's text stays the surface's; so does one on a surface inside it
/// that takes the focus and no press (one with a pointer mask has stopped the
/// event before it comes here).
fn owned_by_child(widget: &gtk4::Widget, x: f64, y: f64) -> bool {
    let mut current = widget.pick(x, y, gtk4::PickFlags::DEFAULT);
    while let Some(w) = current {
        if w == *widget {
            return false;
        }
        let takes_press = match w.downcast_ref::<super::canvas::Canvas>() {
            Some(canvas) => canvas.press_handler().is_some(),
            None => w.is_focusable(),
        };
        if w.is_sensitive() && takes_press {
            return true;
        }
        current = w.parent();
    }
    false
}

impl PointerState {
    fn new(shared: &Rc<Shared>, id: WidgetId, mask: PointerMask, clickable: bool) -> Rc<Self> {
        Rc::new(PointerState {
            id,
            shared: Rc::downgrade(shared),
            mask: Cell::new(mask),
            clickable: Cell::new(clickable),
            capture: RefCell::default(),
            last_press: Cell::new(None),
        })
    }

    /// The event's position in the widget's coordinates (its frame's).
    ///
    /// The event gives a position on its surface. The widget's origin on
    /// the native (a translation: canvases place children by offset) is
    /// subtracted in `f64`, so a whole-point position stays whole: going
    /// through `gtk_widget_compute_point`'s single-precision graphene
    /// transform would report 49.999996 for 50.
    pub(super) fn position(widget: &gtk4::Widget, event: &gdk::Event) -> Option<(f64, f64)> {
        let native = widget.native()?;
        let (x, y) = event.position()?;
        let (dx, dy) = native.surface_transform();
        let origin = widget.compute_point(&native, &gtk4::graphene::Point::zero())?;
        Some((
            x - dx - f64::from(origin.x()),
            y - dy - f64::from(origin.y()),
        ))
    }

    fn report(
        &self,
        phase: PointerPhase,
        (x, y): (f32, f32),
        button: Option<u32>,
        mods: Modifiers,
        clicks: u32,
    ) {
        let Some(shared) = self.shared.upgrade() else {
            return;
        };
        let event = PointerEvent::new(self.id, phase, x, y)
            .button(button.and_then(protocol_button))
            .modifiers(mods)
            .click_count(clicks);
        dispatch(&shared, Event::Pointer(event));
    }

    /// An event of `widget`, the native root.
    fn on_event(self: &Rc<Self>, widget: &gtk4::Widget, event: &gdk::Event) -> glib::Propagation {
        let mask = self.mask.get();
        let mods = modifiers(event.modifier_state());
        match event.event_type() {
            gdk::EventType::ButtonPress => {
                let Some(button) = event
                    .downcast_ref::<gdk::ButtonEvent>()
                    .map(|e| e.button())
                    .filter(|b| protocol_button(*b).is_some())
                else {
                    return glib::Propagation::Proceed;
                };
                if self.is_captured() {
                    // Another button during a capture: swallowed.
                    return glib::Propagation::Stop;
                }
                if !mask.contains(PointerMask::PRESS) && !self.clickable.get() {
                    return glib::Propagation::Proceed;
                }
                let Some((x, y)) = Self::position(widget, event) else {
                    return glib::Propagation::Proceed;
                };
                if owned_by_child(widget, x, y) {
                    // A control inside the surface (a button, a field), or a
                    // clickable one, owns the press; the surface does not
                    // capture it.
                    return glib::Propagation::Proceed;
                }
                let input = self
                    .shared
                    .upgrade()
                    .map(|s| s.held.input_of(widget, event));
                let Some(input) = input else {
                    return glib::Propagation::Proceed;
                };
                self.press(widget, (x, y), button, event.time(), mods, input);
                glib::Propagation::Stop
            }
            gdk::EventType::MotionNotify => {
                let capture = self.capture.borrow().clone();
                match capture {
                    // The finger's, not the mouse's.
                    Some(capture) if capture.input.is_a_finger() => glib::Propagation::Proceed,
                    Some(capture) if !button_held(event.modifier_state(), capture.button) => {
                        // The release went elsewhere (a control took the
                        // sequence): the capture cannot continue.
                        self.cancel(&capture.input);
                        glib::Propagation::Proceed
                    }
                    Some(capture) => {
                        if let Some(at) = Self::position(widget, event) {
                            self.moved(&capture.input, at, mods);
                        }
                        glib::Propagation::Stop
                    }
                    None => {
                        // Hover: only while no button is down, whatever
                        // the press landed on.
                        if mask.contains(PointerMask::HOVER)
                            && !event.modifier_state().intersects(BUTTONS_DOWN)
                        {
                            if let Some((x, y)) = Self::position(widget, event) {
                                self.report(
                                    PointerPhase::Move,
                                    (x as f32, y as f32),
                                    None,
                                    mods,
                                    0,
                                );
                            }
                        }
                        glib::Propagation::Proceed
                    }
                }
            }
            gdk::EventType::ButtonRelease => {
                let capture = self.capture.borrow().clone();
                let Some(capture) = capture else {
                    return glib::Propagation::Proceed;
                };
                // (Another button's, or the mouse's while a finger has it.)
                if capture.input.is_of(event) {
                    let at = Self::position(widget, event);
                    self.release(&capture.input, widget, at, mods);
                }
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        }
    }

    fn is_captured(&self) -> bool {
        self.capture.borrow().is_some()
    }

    /// Whether the capture there is, if there is one, is `input`'s.
    fn is_its(&self, input: &Rc<Input>) -> bool {
        let capture = self.capture.borrow();
        capture
            .as_ref()
            .is_some_and(|c| Rc::ptr_eq(&c.input, input))
    }

    /// A press by `button`, or by a finger, at `(x, y)` begins a capture.
    /// `false`: it does not, as there is another press in the window or this
    /// one is over.
    pub(super) fn press(
        self: &Rc<Self>,
        widget: &gtk4::Widget,
        (x, y): (f64, f64),
        button: u32,
        time: u32,
        mods: Modifiers,
        input: Rc<Input>,
    ) -> bool {
        let of = Of::Surface(self.clone());
        let free = |shared: Rc<Shared>| take(&shared, &input, self.id, widget, of);
        if !self.shared.upgrade().is_some_and(free) {
            return false;
        }
        let clicks = self.count_click(time, x, y, button);
        let at = (x as f32, y as f32);
        let reported = self.mask.get().contains(PointerMask::PRESS);
        self.capture.replace(Some(Capture {
            button,
            clicks,
            last: at,
            reported,
            input,
        }));
        if reported {
            self.report(PointerPhase::Down, at, Some(button), mods, clicks);
        }
        true
    }

    /// What `input` pressed moved to `(x, y)`.
    pub(super) fn moved(&self, input: &Rc<Input>, (x, y): (f64, f64), mods: Modifiers) {
        if !self.is_its(input) || !self.drags() {
            return;
        }
        let at = (x as f32, y as f32);
        let button = {
            let mut capture = self.capture.borrow_mut();
            // A motion where the pointer already was is no move. X delivers
            // one at the press position as the implicit grab begins (the
            // pointer's crossing into the grab), which would be reported as a
            // drag before any.
            let Some(capture) = capture.as_mut().filter(|c| c.last != at) else {
                return;
            };
            capture.last = at;
            capture.button
        };
        self.report(PointerPhase::Move, at, Some(button), mods, 0);
    }

    /// What `input` pressed was let go, at `at`: the capture ends, with a
    /// click where that was the primary button's over the widget.
    pub(super) fn release(
        &self,
        input: &Rc<Input>,
        widget: &gtk4::Widget,
        at: Option<(f64, f64)>,
        mods: Modifiers,
    ) {
        if !self.is_its(input) {
            return;
        }
        let Some(capture) = self.capture.take() else {
            return;
        };
        let at = at.map_or(capture.last, |(x, y)| (x as f32, y as f32));
        if capture.reported {
            let button = Some(capture.button);
            self.report(PointerPhase::Up, at, button, mods, capture.clicks);
        }
        // (It is the input's still: what the app does at the `Up` counts.)
        let inside = widget.contains(f64::from(at.0), f64::from(at.1));
        let Some(shared) = self.shared.upgrade() else {
            return;
        };
        let clicks = self.clickable.get() && input.may_click(self.id);
        shared.held.give(input, self.id);
        if clicks && capture.button == gdk::BUTTON_PRIMARY && inside {
            dispatch(&shared, Event::Clicked { id: self.id });
        }
    }

    /// Whether it reports the moves of what was pressed.
    pub(super) fn drags(&self) -> bool {
        self.mask.get().contains(PointerMask::DRAG)
    }

    /// The click count of a press at `(x, y)`: one more than the previous
    /// press's when it was the same button, within the double-click time
    /// and distance.
    fn count_click(&self, time: u32, x: f64, y: f64, button: u32) -> u32 {
        let (max_time, max_distance) = gtk4::Settings::default()
            .map(|s| (s.gtk_double_click_time(), s.gtk_double_click_distance()))
            .unwrap_or((400, 5));
        let count = match self.last_press.get() {
            Some(last)
                if last.button == button
                    && time.wrapping_sub(last.time) <= max_time.max(0) as u32
                    && (x - last.x).abs() <= f64::from(max_distance)
                    && (y - last.y).abs() <= f64::from(max_distance) =>
            {
                last.count + 1
            }
            _ => 1,
        };
        self.last_press.set(Some(LastPress {
            time,
            x,
            y,
            button,
            count,
        }));
        count
    }

    /// End the capture with `Cancel`, at once (outside batch application), if
    /// it is `input`'s.
    pub(super) fn cancel(&self, input: &Rc<Input>) {
        if !self.is_its(input) {
            return;
        }
        let Some(capture) = self.capture.take() else {
            return;
        };
        input.over.set(true);
        if let Some(shared) = self.shared.upgrade() {
            shared.held.give(input, self.id);
        }
        if capture.reported {
            let button = Some(capture.button);
            self.report(
                PointerPhase::Cancel,
                capture.last,
                button,
                Modifiers::NONE,
                0,
            );
        }
    }
}

/// Cancel the captures in `window` when the system takes the pointer
/// away. GTK delivers a broken grab (another surface's grab replaced the
/// implicit grab of a press: a popup, the window manager) to the window,
/// never to the pressed widget, so each window watches for it and cancels
/// every capture inside it.
pub(crate) fn watch_grab(shared: &Rc<Shared>, window: &gtk4::ApplicationWindow) {
    let controller = gtk4::EventControllerLegacy::new();
    let weak = Rc::downgrade(shared);
    let gtk_window = window.downgrade();
    controller.connect_event(move |_, event| {
        if event.event_type() == gdk::EventType::GrabBroken {
            if let (Some(shared), Some(window)) = (weak.upgrade(), gtk_window.upgrade()) {
                cancel_captures_in(&shared, window.upcast_ref());
            }
        }
        glib::Propagation::Proceed
    });
    window.add_controller(controller);
}

/// What a press is for ("Hit testing" in the contract).
pub(super) enum Taker {
    /// A surface or shape that takes presses.
    Ours(WidgetId, gtk4::Widget),
    /// A native control: it has the press, and no other widget gets it.
    Control(gtk4::Widget),
    /// A surface or shape that takes presses, disabled: nothing comes of it.
    Disabled(gtk4::Widget),
}

impl Taker {
    fn root(&self) -> &gtk4::Widget {
        match self {
            Taker::Ours(_, root) | Taker::Control(root) | Taker::Disabled(root) => root,
        }
    }
}

/// The topmost visible widget among `widgets` (in sibling order) and in them
/// that takes a press at `(x, y)` of `window`, as `HeadlessUi::hit_test`
/// finds it. GTK's own search leaves insensitive widgets out; here they have
/// their presses, and what lets a press through does so disabled too.
fn taker(
    state: &super::State,
    window: &gtk4::Widget,
    widgets: &[gtk4::Widget],
    (x, y): (f64, f64),
) -> Option<Taker> {
    let at = gtk4::graphene::Point::new(x as f32, y as f32);
    widgets.iter().rev().find_map(|widget| {
        if !widget.is_mapped() {
            return None;
        }
        let local = window.compute_point(widget, &at)?;
        let (lx, ly) = (f64::from(local.x()), f64::from(local.y()));
        let canvas = widget.downcast_ref::<Canvas>();
        if !canvas.map_or_else(|| widget.contains(lx, ly), |c| c.covers(lx, ly)) {
            return None;
        }
        let inside = |canvas: &Canvas| taker(state, window, &canvas.children(), (x, y));
        let Some(id) = state.roots.get(widget) else {
            // A pane of a split view.
            return canvas.and_then(inside);
        };
        let entry = state.widgets.get(id)?;
        let takes = entry.state.clickable || !entry.state.pointer_mask.is_empty();
        // (One the arrows reach stays sensitive.)
        let enabled = widget.is_sensitive() && !canvas.is_some_and(Canvas::is_disabled);
        let ours = || {
            takes.then(|| match enabled {
                true => Taker::Ours(*id, widget.clone()),
                false => Taker::Disabled(widget.clone()),
            })
        };
        match &entry.native {
            Native::Surface { canvas, .. } => inside(canvas).or_else(ours),
            Native::Shape { .. } => ours(),
            Native::Split(split) => inside(&split.canvas),
            Native::Scroll { content, .. } => inside(content),
            Native::Label(label) if !label.is_selectable() => None,
            Native::Picture(_) | Native::Separator(_) | Native::Progress { .. } => None,
            _ => Some(Taker::Control(widget.clone())),
        }
    })
}

/// The class GTK gives a button that a key, or assistive technology, has
/// pressed: it clicks when the key is let go, or a quarter of a second later.
const ACTIVATING: &str = "keyboard-activating";

/// How long a window is inactive before what it had of a key is let go.
const AWAY: std::time::Duration = std::time::Duration::from_millis(100);

/// What the user does with a button of the pointer, a finger or a key: from
/// its press, before anything hears of it, to the last event it can cause,
/// which may come once GTK is done with the release. Whoever has events of it
/// to tell holds it, and asks before each whether it is over. What a control
/// of GTK's has still to do by itself is not here: see [`end_pending`].
pub(super) struct Input {
    /// What it is on, and what that is in, up to the window.
    on: Vec<glib::WeakRef<gtk4::Widget>>,
    by: Option<By>,
    /// A modal surface has come over that, or it was cancelled. It stays
    /// over, also when the surface has gone again: only another press begins.
    over: Cell<bool>,
    /// The gestures at work on it were told, or are about to be.
    told: Cell<bool>,
    /// The widgets it pressed that were hidden, disabled or removed, or took no
    /// more presses, if only for a moment: nothing more comes of its press of
    /// those.
    ended: RefCell<Vec<WidgetId>>,
    /// Those that took no clicks, if only for a moment.
    unclicked: RefCell<Vec<WidgetId>>,
}

impl Input {
    pub(super) fn is_over(&self) -> bool {
        self.over.get()
    }

    /// Whether its press of `id`, a surface, a shape or a cell grid, is over.
    pub(super) fn is_ended(&self, id: WidgetId) -> bool {
        self.is_over() || self.ended.borrow().contains(&id)
    }

    /// Whether that press may still be a click.
    pub(super) fn may_click(&self, id: WidgetId) -> bool {
        !self.is_ended(id) && !self.unclicked.borrow().contains(&id)
    }

    /// Whether `event` is of the button or the finger this is of.
    pub(super) fn is_of(&self, event: &gdk::Event) -> bool {
        self.by == Some(By::of(event))
    }

    pub(super) fn is_a_finger(&self) -> bool {
        matches!(self.by, Some(By::Finger { .. }))
    }

    pub(super) fn is_by(&self, by: By) -> bool {
        self.by == Some(by)
    }

    /// See [`By::is_gone`].
    pub(super) fn is_gone(&self, new: By, alone: bool) -> bool {
        self.by.is_some_and(|by| by.is_gone(new, alone))
    }

    pub(super) fn is_on(&self, widget: &gtk4::Widget) -> bool {
        self.around().any(|on| on == *widget)
    }

    /// The widgets it is on, those still there, innermost first.
    fn around(&self) -> impl Iterator<Item = gtk4::Widget> + '_ {
        let there = self.on.iter().filter_map(|on| on.upgrade());
        there.filter(|on| on.root().is_some())
    }
}

/// What the pointer's buttons and the fingers do, whoever handles it.
#[derive(Default)]
pub(super) struct Held {
    /// All that someone has an event to tell of.
    inputs: RefCell<Vec<Weak<Input>>>,
    /// What is down in a window.
    down: RefCell<Vec<(glib::WeakRef<gtk4::Widget>, Rc<Input>)>>,
    /// What the event GTK is delivering is of.
    current: RefCell<Option<Rc<Input>>>,
    /// That event, if there is one, is the press of a key.
    pressing: Cell<bool>,
    /// The buttons whose click by a key is still to come, and is over: each
    /// with the control it belongs to.
    clicking: RefCell<Vec<(gtk4::Widget, gtk4::Button)>>,
    /// The presses windows handle.
    handed: RefCell<Vec<HandedOn>>,
    /// What is pressed of the surfaces, shapes and cell grids. One input has a
    /// window.
    presses: RefCell<Vec<Press>>,
    /// The gestures of what a modal surface came over are being ended.
    ending: Cell<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum By {
    Button(u32),
    /// The hardware's code for it.
    Key(u32),
    /// The address GTK knows its touches by. Two seats may use the same.
    Finger {
        seat: usize,
        touch: usize,
    },
}

impl By {
    pub(super) fn of(event: &gdk::Event) -> Self {
        if let Some(event) = event.downcast_ref::<gdk::KeyEvent>() {
            return By::Key(event.keycode());
        }
        match event.downcast_ref::<gdk::ButtonEvent>() {
            Some(event) => By::Button(event.button()),
            None => {
                use gtk4::glib::translate::ToGlibPtr;
                let sequence = event.event_sequence();
                let known: *mut gdk::ffi::GdkEventSequence = sequence.to_glib_none().0;
                By::finger(event.seat().as_ref(), known as usize)
            }
        }
    }

    /// The finger of `seat` that GTK knows as `touch`.
    pub(super) fn finger(seat: Option<&gdk::Seat>, touch: usize) -> Self {
        let seat = seat.map_or(0, |seat| seat.as_ptr() as usize);
        By::Finger { seat, touch }
    }

    /// The finger, or the button, a gesture follows as `sequence`.
    pub(super) fn of_gesture(
        gesture: &impl IsA<gtk4::Gesture>,
        sequence: Option<&gdk::EventSequence>,
    ) -> Option<Self> {
        Some(By::of(&gesture.last_event(sequence)?))
    }

    /// Whether this is down no more as `new` comes down: it is that finger, or
    /// that is the first there is on their seat (`alone`).
    pub(super) fn is_gone(self, new: By, alone: bool) -> bool {
        let seat = |by| match by {
            By::Finger { seat, .. } => Some(seat),
            _ => None,
        };
        self == new || alone && seat(self).is_some() && seat(self) == seat(new)
    }
}

/// `event` of `window` comes, before anything handles it.
fn begin_event(shared: &Rc<Shared>, window: &gtk4::Widget, event: &gdk::Event) {
    use gdk::EventType as T;
    let held = &shared.held;
    let kind = event.event_type();
    let here = |of: &glib::WeakRef<gtk4::Widget>| of.upgrade().as_ref() == Some(window);
    let current = match kind {
        T::ButtonPress | T::TouchBegin => {
            let by = By::of(event);
            let on = PointerState::position(window, event)
                .and_then(|(x, y)| window.pick(x, y, gtk4::PickFlags::DEFAULT));
            // What is gone, or let go unseen, is held no more.
            held.down.borrow_mut().retain(|(of, input)| {
                let there = input.around().next().is_some_and(|on| on.is_mapped());
                there && !(here(of) && input.by == Some(by))
            });
            on.map(|on| {
                let input = held.begin(&on, Some(by));
                let mut down = held.down.borrow_mut();
                down.push((window.downgrade(), input.clone()));
                input
            })
        }
        T::KeyRelease => {
            // All that its presses began, wherever the focus was, is let go,
            // in the app's other windows too.
            let focus = window.root().and_then(|root| root.focus());
            let mut down = held.down.borrow_mut();
            let (of_it, others): (Vec<_>, Vec<_>) =
                down.drain(..).partition(|(_, input)| input.is_of(event));
            *down = others;
            let mut its: Vec<_> = of_it.into_iter().filter(|(of, _)| here(of)).collect();
            let focused = its
                .iter()
                .position(|(_, input)| input.around().next() == focus);
            (!its.is_empty()).then(|| its.swap_remove(focused.unwrap_or(0)).1)
        }
        T::ButtonRelease | T::TouchEnd | T::TouchCancel | T::TouchUpdate => {
            let mut down = held.down.borrow_mut();
            let at = down
                .iter()
                .position(|(of, input)| here(of) && input.is_of(event));
            at.map(|at| match kind {
                T::TouchUpdate => down[at].1.clone(),
                _ => down.remove(at).1,
            })
        }
        // A drag with the button that went down first.
        T::MotionNotify => {
            let down = held.down.borrow();
            let button = |input: &Input| matches!(input.by, Some(By::Button(_)));
            let mut down = down.iter().filter(|(of, input)| here(of) && button(input));
            down.next().map(|(_, input)| input.clone())
        }
        T::KeyPress => {
            // On what has the focus. A key that is held presses again and
            // again, which begins nothing new there.
            let focus = window.root().and_then(|root| root.focus());
            let by = By::of(event);
            let mut down = held.down.borrow_mut();
            // (One for each key is enough: what had the focus before it is
            // out of its reach.)
            let first = down.iter().position(|(of, input)| {
                here(of) && input.by == Some(by) && input.around().next() == focus
            });
            focus.map(|focus| match first {
                Some(first) => down[first].1.clone(),
                None => {
                    let input = held.begin(&focus, Some(by));
                    down.push((window.downgrade(), input.clone()));
                    input
                }
            })
        }
        T::GrabBroken => {
            held.down.borrow_mut().retain(|(of, _)| !here(of));
            None
        }
        _ => None,
    };
    let clear = current.is_some();
    held.current.replace(current);
    held.pressing.set(kind == T::KeyPress);
    if clear {
        // Before anything else has its turn: assistive technology is not the
        // user's finger.
        let weak = Rc::downgrade(shared);
        glib::idle_add_local_full(glib::Priority::HIGH, move || {
            if let Some(shared) = weak.upgrade() {
                let was = shared.held.current.take();
                // A held key has pressed its button again.
                if let Some(over) = was.filter(|input| input.is_over()) {
                    end_clicks(&shared, |of| over.around().any(|on| on == *of));
                }
            }
            glib::ControlFlow::Break
        });
    }
}

impl Held {
    fn begin(&self, on: &gtk4::Widget, by: Option<By>) -> Rc<Input> {
        let around = std::iter::successors(Some(on.clone()), |w| w.parent());
        let input = Rc::new(Input {
            on: around.map(|w| w.downgrade()).collect(),
            by,
            over: Cell::new(false),
            told: Cell::new(false),
            ended: RefCell::default(),
            unclicked: RefCell::default(),
        });
        let mut inputs = self.inputs.borrow_mut();
        inputs.retain(|input| input.strong_count() > 0);
        inputs.push(Rc::downgrade(&input));
        input
    }

    /// What the event being delivered is of; or something that begins now, on
    /// `widget`.
    pub(super) fn input(&self, widget: &gtk4::Widget) -> Rc<Input> {
        let current = self.current.borrow().clone();
        current.unwrap_or_else(|| self.begin(widget, None))
    }

    /// What `event`, which is being delivered, is of; or something that begins
    /// with it, on `widget`.
    pub(super) fn input_of(&self, widget: &gtk4::Widget, event: &gdk::Event) -> Rc<Input> {
        let current = self.current.borrow().clone();
        let current = current.filter(|input| input.is_of(event));
        current.unwrap_or_else(|| self.begin(widget, Some(By::of(event))))
    }

    /// How many inputs are down (for the test driver).
    pub(super) fn down_count(&self) -> usize {
        self.down.borrow().len() + self.handed.borrow().len()
    }

    /// How many presses there are (for the test driver).
    pub(super) fn pressed_count(&self) -> usize {
        self.presses.borrow().len()
    }

    /// `input` presses widget `id` no more. What that is in may have the press
    /// too and gives back its own: the window is free when all have.
    pub(super) fn give(&self, input: &Rc<Input>, id: WidgetId) {
        self.remove(|press| Rc::ptr_eq(&press.input, input) && press.id == id);
    }

    /// Forget the presses that `are` so.
    fn remove(&self, are: impl Fn(&Press) -> bool) {
        let gone: Vec<Press> = {
            let mut presses = self.presses.borrow_mut();
            presses.extract_if(.., |press| are(press)).collect()
        };
        drop(gone);
    }

    /// The presses that `are` so: whose, and of what.
    fn pressing(&self, are: impl Fn(&Press) -> bool) -> Vec<(Rc<Input>, WidgetId)> {
        let presses = self.presses.borrow();
        let its = presses.iter().filter(|press| are(press));
        its.map(|press| (press.input.clone(), press.id)).collect()
    }

    /// Whether what `widget` reports now is the rest of an input that is
    /// over.
    pub(super) fn is_over(&self, widget: &gtk4::Widget) -> bool {
        let current = self.current.borrow();
        let current = current.as_ref().filter(|input| input.is_on(widget));
        // A click that is still to come is not the one another key causes at
        // once. (As that key is let go, GTK may give the first its click.)
        let anew = self.pressing.get() && current.is_some_and(|input| !input.is_over());
        self.ending.get()
            || current.is_some_and(|input| input.is_over())
            || !anew && self.clicking.borrow().iter().any(|(of, _)| of == widget)
    }

    /// What is over and may still change its control, which `refuse.rs` then
    /// gives its value back.
    pub(super) fn over(&self) -> Vec<Rc<Input>> {
        let inputs = self.inputs.borrow();
        let inputs = inputs.iter().filter_map(Weak::upgrade);
        inputs.filter(|input| input.is_over()).collect()
    }
}

/// What a press is of.
pub(super) enum Of {
    /// A surface or a shape.
    Surface(Rc<PointerState>),
    Cells(super::cell_grid::CellView),
    /// A surface with a gesture for its clicks: nothing is told of a press
    /// that ends.
    Clicks,
}

/// What an input has pressed, or a finger that waits is to press, from the
/// moment it comes down to its end.
struct Press {
    input: Rc<Input>,
    id: WidgetId,
    of: Of,
    window: Option<glib::WeakRef<gtk4::Widget>>,
    root: gtk4::Widget,
    /// That it is hidden, itself or with what it is in, or insensitive.
    signals: Vec<glib::SignalHandlerId>,
}

impl Drop for Press {
    fn drop(&mut self) {
        for id in self.signals.drain(..) {
            self.root.disconnect(id);
        }
    }
}

/// `input` is to press widget `id` at `root`. `false`: it may not, as another
/// has the window, or its press is over. The first has the window until it
/// lets go ([`Held::give`]) or its press ends ([`end`]).
pub(super) fn take(
    shared: &Rc<Shared>,
    input: &Rc<Input>,
    id: WidgetId,
    root: &gtk4::Widget,
    of: Of,
) -> bool {
    if input.is_ended(id) {
        return false;
    }
    let window = input.around().last();
    {
        let presses = shared.held.presses.borrow();
        let here = |press: &&Press| {
            let of = press.window.as_ref().and_then(|w| w.upgrade());
            of.is_some() && of == window
        };
        let mut here = presses.iter().filter(here);
        if here.clone().any(|press| !Rc::ptr_eq(&press.input, input)) {
            return false;
        }
        if here.any(|press| press.id == id) {
            return true;
        }
    }
    let ends = || {
        let (shared, input) = (Rc::downgrade(shared), Rc::downgrade(input));
        move || {
            if let (Some(shared), Some(input)) = (shared.upgrade(), input.upgrade()) {
                end(&shared, &input, id);
            }
        }
    };
    let (hidden, disabled) = (ends(), ends());
    let signals = vec![
        root.connect_unmap(move |_| hidden()),
        root.connect_state_flags_changed(move |root, _| {
            if !root.is_sensitive() {
                disabled();
            }
        }),
    ];
    shared.held.presses.borrow_mut().push(Press {
        input: input.clone(),
        id,
        of,
        window: window.map(|w| w.downgrade()),
        root: root.clone(),
        signals,
    });
    true
}

/// The press of `id` by `input` is over, also if what ended it is undone in
/// the same batch. The app is told once that is applied. A press of what `id`
/// is in goes on.
fn end(shared: &Rc<Shared>, input: &Rc<Input>, id: WidgetId) {
    if input.ended.borrow().contains(&id) {
        return;
    }
    input.ended.borrow_mut().push(id);
    shared.after_batch.borrow_mut().push(Box::new(end_presses));
    if !shared.suppress.get() {
        super::run_after_batch(shared);
    }
}

/// Widget `id` is disabled, takes no more presses, or goes: whatever has
/// pressed it.
pub(super) fn end_on(shared: &Rc<Shared>, id: WidgetId) {
    for (input, id) in shared.held.pressing(|press| press.id == id) {
        end(shared, &input, id);
    }
}

/// Widget `id` takes no more clicks. Its press goes on where it reports that.
pub(super) fn unclick(shared: &Shared, id: WidgetId) {
    for (input, id) in shared.held.pressing(|press| press.id == id) {
        input.unclicked.borrow_mut().push(id);
    }
}

/// Tell of the end of every press that is over, unless its widget is gone.
fn end_presses(shared: &Rc<Shared>) {
    loop {
        let press = {
            let mut presses = shared.held.presses.borrow_mut();
            let over = presses
                .iter()
                .position(|press| press.input.is_ended(press.id));
            over.map(|at| presses.remove(at))
        };
        let Some(press) = press else { return };
        let there = shared.state.borrow().widgets.contains_key(&press.id);
        match (&press.of, there) {
            (Of::Surface(state), true) => state.cancel(&press.input),
            (Of::Surface(state), false) => drop(state.capture.take()),
            (Of::Cells(view), true) => view.cancel_press(&press.input),
            (Of::Cells(view), false) => {
                view.let_go(&press.input);
            }
            (Of::Clicks, _) => {}
        }
    }
}

/// `window` goes, and what is down in it. (Its presses have, with their
/// widgets.)
pub(super) fn forget_window(shared: &Shared, window: &gtk4::Widget) {
    let held = &shared.held;
    let here = |of: &glib::WeakRef<gtk4::Widget>| of.upgrade().is_none_or(|of| of == *window);
    held.down.borrow_mut().retain(|(of, _)| !here(of));
    let handed: Vec<HandedOn> = {
        let mut handed = held.handed.borrow_mut();
        let its = |on: &HandedOn| on.root.root().is_none_or(|root| root == *window);
        handed.extract_if(.., |on| its(on)).collect()
    };
    drop(handed);
}

/// A batch was applied: a modal surface may have come over something the user
/// is doing, and that is over then. First of all, before the app hears
/// anything, which may have it take the surface away again: nothing asks
/// later whether one is there.
pub(super) fn mark_covered(shared: &Rc<Shared>) {
    let inputs = shared.held.inputs.borrow().clone();
    for input in inputs.iter().filter_map(Weak::upgrade) {
        let on = input.around().next();
        if on.is_some_and(|on| super::behind::is_ended(shared, &on)) {
            input.over.set(true);
        }
    }
    end_pending(shared);
}

/// End what the controls a modal surface covers have still to do by
/// themselves, with nothing held any more. The control knows of it, whatever
/// is pressed meanwhile: a switch turns once it has moved there, a button
/// clicks a while after its key went down.
fn end_pending(shared: &Rc<Shared>) {
    let switches: Vec<_> = {
        let state = shared.state.borrow();
        let all = state
            .widgets
            .values()
            .filter_map(|entry| match &entry.native {
                Native::Switch { switch, .. } => Some(switch.clone()),
                _ => None,
            });
        all.collect()
    };
    for switch in switches {
        if super::behind::is_ended(shared, switch.upcast_ref()) {
            let was = shared.suppress.replace(true);
            stop_turning(&switch);
            shared.suppress.set(was);
        }
    }
    end_clicks(shared, |of| super::behind::is_ended(shared, of));
}

/// Leave `switch` as it is, if it was about to turn.
fn stop_turning(switch: &gtk4::Switch) {
    let on = switch.is_active();
    // Setting it stops the move, also to what it is.
    switch.set_active(on);
    // But leaves the handle where it was.
    let handle = {
        let mut children = siblings(switch.first_child());
        children.find(|child| child.css_name() == "slider")
    };
    let Some(at) = handle.and_then(|handle| handle.compute_bounds(switch)) else {
        return;
    };
    let right = on != (switch.direction() == gtk4::TextDirection::Rtl);
    let off = match right {
        true => switch.width() as f32 - at.x() - at.width(),
        false => at.x(),
    };
    if off.abs() > 2.0 {
        switch.set_active(!on);
        switch.set_active(on);
    }
}

/// `first` and its siblings after it.
fn siblings(first: Option<gtk4::Widget>) -> impl Iterator<Item = gtk4::Widget> {
    std::iter::successors(first, |w| w.next_sibling())
}

/// Of the controls that `end`, refuse the click a key has still to cause.
fn end_clicks(shared: &Rc<Shared>, end: impl Fn(&gtk4::Widget) -> bool) {
    let buttons: Vec<(gtk4::Widget, gtk4::Button)> = {
        let state = shared.state.borrow();
        let content = state.widgets.values().filter_map(|entry| {
            let button = match &entry.native {
                Native::Button { button, .. } => Some(button.clone()),
                Native::ColorWell(well) => well.button().downcast().ok(),
                Native::Select { drop_down, .. } => drop_down.first_child().and_downcast(),
                _ => None,
            };
            Some((entry.native.root(), button?))
        });
        let chrome = state
            .windows
            .values()
            .flat_map(|entry| entry.chrome.buttons());
        let all = content.chain(chrome);
        all.filter(|(_, button)| button.has_css_class(ACTIVATING))
            .collect()
    };
    for (of, button) in buttons {
        let known = shared
            .held
            .clicking
            .borrow()
            .iter()
            .any(|(_, b)| *b == button);
        if known || !end(&of) {
            continue;
        }
        shared.held.clicking.borrow_mut().push((of, button.clone()));
        let weak = Rc::downgrade(shared);
        let watch: Rc<Cell<Option<glib::SignalHandlerId>>> = Rc::default();
        let its = watch.clone();
        let id = button.connect_css_classes_notify(move |button| {
            if button.has_css_class(ACTIVATING) {
                return;
            }
            if let Some(id) = its.take() {
                button.disconnect(id);
            }
            // The click comes now, before anything else.
            let (weak, button) = (weak.clone(), button.clone());
            glib::idle_add_local_full(glib::Priority::HIGH, move || {
                if let Some(shared) = weak.upgrade() {
                    let mut clicking = shared.held.clicking.borrow_mut();
                    clicking.retain(|(_, b)| *b != button);
                }
                glib::ControlFlow::Break
            });
        });
        watch.set(Some(id));
    }
}

/// End what [`mark_covered`] found.
pub(super) fn end_covered(shared: &Rc<Shared>) {
    end_presses(shared);
    let inputs = shared.held.inputs.borrow().clone();
    let over: Vec<_> = inputs
        .iter()
        .filter_map(Weak::upgrade)
        .filter(|input| input.is_over() && !input.told.replace(true))
        .collect();
    if over.is_empty() {
        return;
    }
    // Before the next event, and not inside the signal of a gesture.
    let weak = Rc::downgrade(shared);
    glib::idle_add_local_full(glib::Priority::HIGH, move || {
        if let Some(shared) = weak.upgrade() {
            shared.held.ending.set(true);
            for on in over.iter().filter_map(|input| input.around().next()) {
                end_gestures(&on);
            }
            shared.held.ending.set(false);
        }
        glib::ControlFlow::Break
    });
}

/// End the gestures at work on `widget` and on what it is in.
fn end_gestures(widget: &gtk4::Widget) {
    let around = std::iter::successors(Some(widget.clone()), |w| w.parent());
    for widget in around.take_while(|w| !w.is::<gtk4::Window>()) {
        let controllers = widget.observe_controllers();
        let all = (0..controllers.n_items()).filter_map(|n| controllers.item(n));
        let gestures: Vec<_> = all
            .filter_map(|c| c.downcast::<gtk4::Gesture>().ok())
            .collect();
        for gesture in gestures.iter().filter(|gesture| gesture.is_active()) {
            gesture.reset();
        }
    }
}

/// A press the window handles for a surface or shape GTK did not send it to.
pub(super) struct HandedOn {
    pub(super) root: gtk4::Widget,
    pub(super) state: Rc<PointerState>,
}

impl HandedOn {
    /// For the surface or shape `id` at `root`. With no pointer events, it
    /// has a gesture for its clicks, which this stands in for.
    pub(super) fn new(shared: &Rc<Shared>, id: WidgetId, root: gtk4::Widget) -> Self {
        let own = {
            let state = shared.state.borrow();
            let own = state.widgets.get(&id).and_then(|e| e.pointer.as_ref());
            own.map(|pointer| pointer.state.clone())
        };
        let clicks = || PointerState::new(shared, id, PointerMask::NONE, true);
        let state = own.unwrap_or_else(clicks);
        Self { root, state }
    }
}

/// What the press `event` in `window` is for, if that is neither under the
/// pointer for GTK nor around what is: GTK would send it past it. Or if it is
/// disabled, wherever GTK would send it.
fn let_through(shared: &Shared, window: &gtk4::Widget, event: &gdk::ButtonEvent) -> Option<Taker> {
    let at = PointerState::position(window, event.upcast_ref())?;
    let (picked, taker) = beneath(shared, window, at)?;
    // The menu under the pointer opens, whatever is beneath.
    let menu = |w: gtk4::Widget| super::props::has_context_menu(&w);
    if event.button() == gdk::BUTTON_SECONDARY && around(&picked).any(menu) {
        return None;
    }
    taker
}

/// `widget` and what it is in, from the inside out.
pub(super) fn around(widget: &gtk4::Widget) -> impl Iterator<Item = gtk4::Widget> {
    std::iter::successors(Some(widget.clone()), |w| w.parent())
}

/// What GTK sends a press at `(x, y)` of `window` to, and what the press is
/// for if GTK would send it past that ([`let_through`]). `None` outside the
/// app's content.
pub(super) fn beneath(
    shared: &Shared,
    window: &gtk4::Widget,
    (x, y): (f64, f64),
) -> Option<(gtk4::Widget, Option<Taker>)> {
    let state = shared.state.borrow();
    let entry = state
        .windows
        .values()
        .find(|entry| entry.window.upcast_ref::<gtk4::Widget>() == window)?;
    let root = entry.root.upcast_ref::<gtk4::Widget>();
    let picked = window.pick(x, y, gtk4::PickFlags::DEFAULT)?;
    let chain = || around(&picked);
    // Outside the content (a header bar, an alert), or on a widget the
    // backend put into a control: GTK's own.
    if !chain().any(|w| w == *root) {
        return None;
    }
    // A scroll bar and a split view's divider take their presses, which are
    // no widgets of the app's.
    let divider = |w: &gtk4::Widget| {
        let of = w.parent().and_then(|p| state.roots.get(&p).copied());
        let native = of.and_then(|id| state.widgets.get(&id)).map(|e| &e.native);
        matches!(native, Some(Native::Split(split)) if split.is_divider(w))
    };
    if chain().any(|w| w.is::<gtk4::Scrollbar>() || divider(&w)) {
        return None;
    }
    let taker = taker(&state, window, std::slice::from_ref(root), (x, y)).filter(|taker| {
        // One that is disabled and still sensitive (a cell the arrows
        // reach) GTK would send its press.
        matches!(taker, Taker::Disabled(_)) || !chain().any(|w| w == *taker.root())
    });
    Some((picked, taker))
}

/// Handle the presses of `window` that GTK sends to a widget which lets them
/// through, past the sibling beneath they are for (see the module docs).
pub(crate) fn watch_window(shared: &Rc<Shared>, window: &gtk4::ApplicationWindow) {
    let controller = gtk4::EventControllerLegacy::new();
    controller.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = Rc::downgrade(shared);
    controller.connect_event(move |controller, event| {
        let (Some(shared), Some(window)) = (weak.upgrade(), controller.widget()) else {
            return glib::Propagation::Proceed;
        };
        begin_event(&shared, &window, event);
        let current = {
            let mut handed = shared.held.handed.borrow_mut();
            let of = |on: &HandedOn| on.root.root().is_some_and(|root| root == window);
            let at = handed.iter().position(of);
            // (Out of every window, it is gone.)
            let current = at.map(|at| handed.remove(at));
            handed.retain(|on| on.root.root().is_some());
            current
        };
        let keep = |on: HandedOn| {
            if on.state.is_captured() {
                shared.held.handed.borrow_mut().push(on);
            }
        };
        // (Hidden or gone, its capture is over: `end`.)
        if let Some(on) = current.filter(|on| on.state.is_captured() && on.root.is_mapped()) {
            let propagation = on.state.on_event(&on.root, event);
            keep(on);
            return propagation;
        }
        let Some(press) = event
            .downcast_ref::<gdk::ButtonEvent>()
            .filter(|e| e.event_type() == gdk::EventType::ButtonPress)
        else {
            return glib::Propagation::Proceed;
        };
        let (id, root) = match let_through(&shared, &window, press) {
            None => return glib::Propagation::Proceed,
            Some(Taker::Control(_) | Taker::Disabled(_)) => return glib::Propagation::Stop,
            Some(Taker::Ours(id, root)) => (id, root),
        };
        let on = HandedOn::new(&shared, id, root);
        let listens = on.state.mask.get() != PointerMask::NONE;
        if !listens && press.button() != gdk::BUTTON_PRIMARY {
            return glib::Propagation::Proceed;
        }
        let propagation = on.state.on_event(&on.root, event);
        keep(on);
        propagation
    });
    window.add_controller(controller);
    // The release of a key goes to the window that is active then. (One is not
    // for a moment, as a list it opens is closed again.)
    let weak = Rc::downgrade(shared);
    window.connect_is_active_notify(move |window| {
        if window.is_active() {
            return;
        }
        let (weak, window) = (weak.clone(), window.downgrade());
        glib::timeout_add_local_once(AWAY, move || {
            let (Some(shared), Some(window)) = (weak.upgrade(), window.upgrade()) else {
                return;
            };
            if window.is_active() {
                return;
            }
            let mut down = shared.held.down.borrow_mut();
            down.retain(|(of, input)| {
                let here = of.upgrade().is_some_and(|of| of == window);
                !(here && matches!(input.by, Some(By::Key(_))))
            });
        });
    });
}

/// `gtk_widget_set_sensitive`, and once the widget is sensitive again the
/// pointer resting on it is on it for GTK too.
///
/// GTK moves the pointer off a widget that becomes insensitive, and looks
/// again only when the pointer moves: a press before that would go past the
/// widget. After a layout it looks again by itself, with a motion event of its
/// own at the start of the next frame. So this asks for the one, and then for
/// the other (which only a window under a compositor gets unasked).
pub(crate) fn set_sensitive(widget: &impl IsA<gtk4::Widget>, sensitive: bool) {
    let again = sensitive && !widget.get_sensitive();
    widget.set_sensitive(sensitive);
    let Some(window) = widget.root().filter(|_| again) else {
        return;
    };
    let laid_out = Cell::new(false);
    window.add_tick_callback(move |window, clock| {
        if !laid_out.replace(true) {
            window.queue_allocate();
            return glib::ControlFlow::Continue;
        }
        clock.request_phase(gdk::FrameClockPhase::FLUSH_EVENTS);
        glib::ControlFlow::Break
    });
}

/// End every press of the mouse in `window` with `Cancel`: what a broken grab
/// does, and the test driver's `pointer_cancel`.
pub(crate) fn cancel_captures_in(shared: &Rc<Shared>, window: &gtk4::Widget) {
    let its = |press: &Press| {
        let of = press.window.as_ref().and_then(|w| w.upgrade());
        !press.input.is_a_finger() && of.as_ref() == Some(window)
    };
    for (input, id) in shared.held.pressing(its) {
        end(shared, &input, id);
    }
}

/// The CSS cursor name for `kind`; `None` is the platform's default.
pub(crate) fn cursor_name(kind: CursorKind) -> Option<&'static str> {
    Some(match kind {
        CursorKind::Default => return None,
        CursorKind::PointingHand => "pointer",
        CursorKind::Text => "text",
        CursorKind::Crosshair => "crosshair",
        CursorKind::Move => "move",
        CursorKind::Grab => "grab",
        CursorKind::Grabbing => "grabbing",
        CursorKind::ResizeHorizontal => "ew-resize",
        CursorKind::ResizeVertical => "ns-resize",
        CursorKind::NotAllowed => "not-allowed",
        other => {
            aluminium_core::unhandled!("gtk", "CursorKind", &other);
            return None;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::By;

    /// The first finger on a touch screen says that no other of its seat is
    /// down, and nothing of another seat's, which may use the same numbers.
    #[test]
    fn a_first_finger_speaks_for_its_seat_only() {
        let finger = |seat, touch| By::Finger { seat, touch };
        let new = finger(1, 7);
        assert!(finger(1, 6).is_gone(new, true), "its seat's, not seen to");
        assert!(!finger(1, 6).is_gone(new, false), "beside it");
        assert!(!finger(2, 6).is_gone(new, true), "another seat's");
        assert!(!finger(2, 7).is_gone(new, true), "with the same number");
        assert!(finger(1, 7).is_gone(new, false), "the same finger again");
        for other in [By::Button(1), By::Key(7)] {
            assert!(!other.is_gone(new, true), "{other:?}");
        }
    }
}
