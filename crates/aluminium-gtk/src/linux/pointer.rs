//! Pointer events, capture and cursors ("Pointer events" in
//! `docs/BACKEND_CONTRACT.md`).
//!
//! A surface or shape with a non-empty `PointerEvents` mask gets one
//! `GtkEventControllerLegacy`, which sees the raw button and motion events
//! GTK delivers to the widget and its content:
//!
//! * **Press.** A button press (1 to 3) over the widget, with `PRESS` or
//!   `Clickable`, starts a capture and is consumed (unless a focusable
//!   native control inside the widget, a button or a field, is under the
//!   pointer: that control owns the press), so it goes to the
//!   topmost widget that takes it and no further. GTK grabs the pointer
//!   implicitly for the pressed widget, so every motion and the release
//!   reach it wherever the pointer is, outside the window included.
//! * **Capture.** While captured, `DRAG` reports each motion; a press or
//!   release of another button is swallowed and changes nothing; the
//!   release of the capturing button reports `Up` and ends it. A clickable
//!   widget then reports `Clicked` when it was the primary button and the
//!   pointer is still over the widget.
//! * **Cancel.** A broken grab (another client or the system took the
//!   pointer), or the widget being hidden (itself or an ancestor: it is
//!   unmapped), reports `Cancel` at the last reported position and ends the
//!   capture; no `Up` or `Clicked` follows. A destroyed widget's capture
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

/// The capture a press started.
#[derive(Clone, Copy, Debug)]
struct Capture {
    /// The GDK button number.
    button: u32,
    /// The press's click count, repeated on its `Up`.
    clicks: u32,
    /// The last position reported (where a `Cancel` is reported).
    last: (f32, f32),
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
    capture: Cell<Option<Capture>>,
    last_press: Cell<Option<LastPress>>,
    /// The widget is being destroyed: end silently.
    gone: Cell<bool>,
}

/// What a widget with pointer events holds.
pub(crate) struct Pointer {
    controller: gtk4::EventControllerLegacy,
    unmap: Option<glib::SignalHandlerId>,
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
        // Hidden, itself or through an ancestor: the capture is cancelled.
        let weak = Rc::downgrade(&state);
        let unmap = widget.connect_unmap(move |_| {
            if let Some(state) = weak.upgrade() {
                state.cancel_later();
            }
        });
        Pointer {
            controller,
            unmap: Some(unmap),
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

    /// Remove the controller. A capture in progress ends silently (the
    /// widget is being destroyed, or no longer reports pointer events).
    pub(crate) fn remove(mut self) {
        self.state.gone.set(true);
        self.state.capture.set(None);
        if let Some(handler) = self.unmap.take() {
            self.widget.disconnect(handler);
        }
        self.widget.remove_controller(&self.controller);
    }

    /// Whether the widget holds a capture (for the test driver).
    pub(crate) fn captured(&self) -> bool {
        self.state.capture.get().is_some()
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

/// Whether the widget under `(x, y)` (in `widget`'s coordinates) is inside a
/// focusable native control below `widget`, or a clickable surface: that owns the press. Labels are not
/// focusable, so a press on a surface's text stays the surface's; so does
/// one on a surface inside it that takes the focus and no press (one with
/// a pointer mask has stopped the event before it comes here).
fn owned_by_native_child(widget: &gtk4::Widget, x: f64, y: f64) -> bool {
    let mut current = widget.pick(x, y, gtk4::PickFlags::DEFAULT);
    while let Some(w) = current {
        if w == *widget {
            return false;
        }
        let takes_press = w
            .downcast_ref::<super::canvas::Canvas>()
            .is_none_or(|canvas| canvas.press_handler().is_some());
        if w.is_focusable() && w.is_sensitive() && takes_press {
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
            capture: Cell::new(None),
            last_press: Cell::new(None),
            gone: Cell::new(false),
        })
    }

    /// The event's position in the widget's coordinates (its frame's).
    ///
    /// The event gives a position on its surface. The widget's origin on
    /// the native (a translation: canvases place children by offset) is
    /// subtracted in `f64`, so a whole-point position stays whole: going
    /// through `gtk_widget_compute_point`'s single-precision graphene
    /// transform would report 49.999996 for 50.
    fn position(widget: &gtk4::Widget, event: &gdk::Event) -> Option<(f64, f64)> {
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
    fn on_event(&self, widget: &gtk4::Widget, event: &gdk::Event) -> glib::Propagation {
        if self.gone.get() {
            return glib::Propagation::Proceed;
        }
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
                if self.capture.get().is_some() {
                    // Another button during a capture: swallowed.
                    return glib::Propagation::Stop;
                }
                if !mask.contains(PointerMask::PRESS) && !self.clickable.get() {
                    return glib::Propagation::Proceed;
                }
                let Some((x, y)) = Self::position(widget, event) else {
                    return glib::Propagation::Proceed;
                };
                if owned_by_native_child(widget, x, y) {
                    // A control inside the surface (a button, a field)
                    // owns the press; the surface does not capture it.
                    return glib::Propagation::Proceed;
                }
                let clicks = self.count_click(event.time(), x, y, button);
                let at = (x as f32, y as f32);
                self.capture.set(Some(Capture {
                    button,
                    clicks,
                    last: at,
                }));
                if mask.contains(PointerMask::PRESS) {
                    self.report(PointerPhase::Down, at, Some(button), mods, clicks);
                }
                glib::Propagation::Stop
            }
            gdk::EventType::MotionNotify => {
                match self.capture.get() {
                    Some(capture) if !button_held(event.modifier_state(), capture.button) => {
                        // The release went elsewhere (a control took the
                        // sequence): the capture cannot continue.
                        self.cancel_now();
                        glib::Propagation::Proceed
                    }
                    Some(mut capture) => {
                        if mask.contains(PointerMask::DRAG) {
                            if let Some((x, y)) = Self::position(widget, event) {
                                let at = (x as f32, y as f32);
                                // A motion where the pointer already was is
                                // no move. X delivers one at the press
                                // position as the implicit grab begins (the
                                // pointer's crossing into the grab), which
                                // would be reported as a drag before any.
                                if at == capture.last {
                                    return glib::Propagation::Stop;
                                }
                                capture.last = at;
                                self.capture.set(Some(capture));
                                self.report(
                                    PointerPhase::Move,
                                    capture.last,
                                    Some(capture.button),
                                    mods,
                                    0,
                                );
                            }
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
                let Some(capture) = self.capture.get() else {
                    return glib::Propagation::Proceed;
                };
                let button = event
                    .downcast_ref::<gdk::ButtonEvent>()
                    .map(|e| e.button())
                    .unwrap_or(0);
                if button != capture.button {
                    return glib::Propagation::Stop;
                }
                self.capture.set(None);
                let at = Self::position(widget, event)
                    .map(|(x, y)| (x as f32, y as f32))
                    .unwrap_or(capture.last);
                if mask.contains(PointerMask::PRESS) {
                    self.report(PointerPhase::Up, at, Some(button), mods, capture.clicks);
                }
                let inside = widget.contains(f64::from(at.0), f64::from(at.1));
                if self.clickable.get()
                    && button == gdk::BUTTON_PRIMARY
                    && inside
                    && !self.gone.get()
                {
                    if let Some(shared) = self.shared.upgrade() {
                        dispatch(&shared, Event::Clicked { id: self.id });
                    }
                }
                glib::Propagation::Stop
            }
            gdk::EventType::GrabBroken | gdk::EventType::TouchCancel => {
                self.cancel_now();
                glib::Propagation::Proceed
            }
            _ => glib::Propagation::Proceed,
        }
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

    /// End the capture with `Cancel`, at once (outside batch application).
    fn cancel_now(&self) {
        if let Some(capture) = self.capture.take() {
            if self.mask.get().contains(PointerMask::PRESS) && !self.gone.get() {
                self.report(
                    PointerPhase::Cancel,
                    capture.last,
                    Some(capture.button),
                    Modifiers::NONE,
                    0,
                );
            }
        }
    }

    /// End the capture with `Cancel` once the current batch is applied (the
    /// widget was hidden by it). A capture the batch destroyed ends
    /// silently instead.
    fn cancel_later(self: &Rc<Self>) {
        if self.capture.get().is_none() {
            return;
        }
        let Some(shared) = self.shared.upgrade() else {
            return;
        };
        let state = self.clone();
        shared
            .after_batch
            .borrow_mut()
            .push(Box::new(move |_| state.cancel_now()));
        if !shared.suppress.get() {
            super::run_after_batch(&shared);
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
        if matches!(
            event.event_type(),
            gdk::EventType::GrabBroken | gdk::EventType::TouchCancel
        ) {
            if let (Some(shared), Some(window)) = (weak.upgrade(), gtk_window.upgrade()) {
                cancel_captures_in(&shared, window.upcast_ref());
            }
        }
        glib::Propagation::Proceed
    });
    window.add_controller(controller);
}

/// What a press is for ("Hit testing" in the contract).
enum Taker {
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

/// What the pointer's buttons and the fingers hold down, whoever handles it.
#[derive(Default)]
pub(super) struct Held {
    pressed: RefCell<Vec<Pressed>>,
    /// The presses windows handle.
    handed: RefCell<Vec<HandedOn>>,
    /// The gestures of what a modal surface came over are being ended.
    ending: Cell<bool>,
}

/// A button, or a finger, that is down on something in a window.
struct Pressed {
    window: glib::WeakRef<gtk4::Widget>,
    /// The widget GTK sent the press to.
    on: glib::WeakRef<gtk4::Widget>,
    by: By,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum By {
    Button(u32),
    /// The address GTK knows its touches by.
    Finger(usize),
}

impl By {
    fn of(event: &gdk::Event) -> Self {
        use gtk4::glib::translate::ToGlibPtr;
        match event.downcast_ref::<gdk::ButtonEvent>() {
            Some(event) => By::Button(event.button()),
            None => {
                let sequence = event.event_sequence();
                let known: *mut gdk::ffi::GdkEventSequence = sequence.to_glib_none().0;
                By::Finger(known as usize)
            }
        }
    }
}

impl Held {
    /// `event` of `window`, before anything handles it.
    fn watch(&self, window: &gtk4::Widget, event: &gdk::Event) {
        let here = |pressed: &Pressed| pressed.window.upgrade().as_ref() == Some(window);
        match event.event_type() {
            gdk::EventType::ButtonPress | gdk::EventType::TouchBegin => {
                let by = By::of(event);
                let on = PointerState::position(window, event)
                    .and_then(|(x, y)| window.pick(x, y, gtk4::PickFlags::DEFAULT));
                let mut pressed = self.pressed.borrow_mut();
                // What is gone, or let go unseen, is held no more.
                pressed.retain(|p| {
                    let there = p.on.upgrade().is_some_and(|on| on.is_mapped());
                    there && !(here(p) && p.by == by)
                });
                if let Some(on) = on {
                    let (window, on) = (window.downgrade(), on.downgrade());
                    pressed.push(Pressed { window, on, by });
                }
            }
            gdk::EventType::ButtonRelease
            | gdk::EventType::TouchEnd
            | gdk::EventType::TouchCancel => {
                let by = By::of(event);
                let mut pressed = self.pressed.borrow_mut();
                pressed.retain(|p| !(here(p) && p.by == by));
            }
            gdk::EventType::GrabBroken => self.pressed.borrow_mut().retain(|p| !here(p)),
            _ => {}
        }
    }

    /// Whether the user's drags are being ended for them: what the gestures
    /// still say is refused.
    pub(super) fn ending(&self) -> bool {
        self.ending.get()
    }
}

/// A modal surface may have come over what is pressed or dragged: that ends
/// now, in the batch that shows the surface. Nothing asks later, when the
/// surface may have gone again.
pub(super) fn end_covered(shared: &Rc<Shared>) {
    let covered = |widget: &gtk4::Widget| super::behind::is_covered(shared, widget);
    let mut captured = captures(shared, covered);
    let handed = shared.held.handed.take();
    let (over, on): (Vec<_>, Vec<_>) = handed.into_iter().partition(|on| covered(&on.root));
    captured.extend(over.into_iter().map(|on| on.state));
    shared.held.handed.replace(on);
    for state in captured {
        state.cancel_now();
    }
    super::cell_grid::end_covered(shared);
    super::table::end_covered(shared);
    let pressed = shared.held.pressed.take();
    let (over, on): (Vec<_>, Vec<_>) = pressed
        .into_iter()
        .partition(|p| p.on.upgrade().is_some_and(|on| covered(&on)));
    shared.held.pressed.replace(on);
    if over.is_empty() {
        return;
    }
    // Before the next event, and not inside the signal of a gesture.
    let weak = Rc::downgrade(shared);
    glib::idle_add_local_full(glib::Priority::HIGH, move || {
        if let Some(shared) = weak.upgrade() {
            shared.held.ending.set(true);
            for on in over.iter().filter_map(|p| p.on.upgrade()) {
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
struct HandedOn {
    root: gtk4::Widget,
    state: Rc<PointerState>,
}

/// What the press `event` in `window` is for, if that is neither under the
/// pointer for GTK nor around what is: GTK would send it past it. Or if it is
/// disabled, wherever GTK would send it.
fn let_through(
    shared: &Rc<Shared>,
    window: &gtk4::Widget,
    event: &gdk::ButtonEvent,
) -> Option<Taker> {
    let (x, y) = PointerState::position(window, event.upcast_ref())?;
    let state = shared.state.borrow();
    let entry = state
        .windows
        .values()
        .find(|entry| entry.window.upcast_ref::<gtk4::Widget>() == window)?;
    let root = entry.root.upcast_ref::<gtk4::Widget>();
    let picked = window.pick(x, y, gtk4::PickFlags::DEFAULT)?;
    let chain = || std::iter::successors(Some(picked.clone()), |w| w.parent());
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
    // The menu under the pointer opens, whatever is beneath.
    if event.button() == gdk::BUTTON_SECONDARY
        && chain().any(|w| super::props::has_context_menu(&w))
    {
        return None;
    }
    let taker = taker(&state, window, std::slice::from_ref(root), (x, y))?;
    // One that is disabled and still sensitive (a cell the arrows reach) GTK
    // would send its press.
    let disabled = matches!(taker, Taker::Disabled(_));
    (disabled || !chain().any(|w| w == *taker.root())).then_some(taker)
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
        shared.held.watch(&window, event);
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
            if on.state.capture.get().is_some() {
                shared.held.handed.borrow_mut().push(on);
            }
        };
        // (Hidden or gone, its capture is over: `PointerState::cancel_later`.)
        if let Some(on) = current.filter(|on| on.state.capture.get().is_some()) {
            if !on.root.is_mapped() {
                on.state.capture.set(None);
                return glib::Propagation::Proceed;
            }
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
        // With no pointer events, it has a gesture for its clicks, which
        // this stands in for.
        let state = {
            let state = shared.state.borrow();
            let own = state.widgets.get(&id).and_then(|e| e.pointer.as_ref());
            own.map(|pointer| pointer.state.clone())
        };
        let clicks = || press.button() == gdk::BUTTON_PRIMARY;
        let Some(state) = state
            .or_else(|| clicks().then(|| PointerState::new(&shared, id, PointerMask::NONE, true)))
        else {
            return glib::Propagation::Proceed;
        };
        let on = HandedOn { root, state };
        let propagation = on.state.on_event(&on.root, event);
        keep(on);
        propagation
    });
    window.add_controller(controller);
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

/// End every capture held by a widget inside `window` with `Cancel`: what
/// a broken grab does, and the test driver's `pointer_cancel`.
pub(crate) fn cancel_captures_in(shared: &Shared, window: &gtk4::Widget) {
    let inside = |widget: &gtk4::Widget| widget.root().is_some_and(|root| root == *window);
    for state in captures(shared, inside) {
        state.cancel_now();
    }
}

/// The captures of the widgets that are `among` those asked for.
fn captures(shared: &Shared, among: impl Fn(&gtk4::Widget) -> bool) -> Vec<Rc<PointerState>> {
    let captured: Vec<_> = {
        let state = shared.state.borrow();
        let all = state.widgets.values().filter_map(|e| e.pointer.as_ref());
        let captured = all.filter(|pointer| pointer.captured());
        captured
            .map(|pointer| (pointer.widget.clone(), pointer.state.clone()))
            .collect()
    };
    let captured = captured.into_iter().filter(|(widget, _)| among(widget));
    captured.map(|(_, state)| state).collect()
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
