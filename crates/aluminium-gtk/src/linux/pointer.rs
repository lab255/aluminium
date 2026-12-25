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
//! A widget with an empty mask has no controller; a clickable surface then
//! keeps its `GtkGestureClick` (see `props::set_clickable`). With a mask,
//! this controller reports its `Clicked` instead, under the same capture
//! rules.
//!
//! `Cursor` names a CSS cursor on the widget's native root, which GTK shows
//! while the pointer is over it and, through the implicit grab, while it
//! holds a capture.

use super::{dispatch, Shared};
use aluminium_core::protocol::{
    CursorKind, Event, Modifiers, PointerButton, PointerEvent, PointerMask, PointerPhase, WidgetId,
};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::Cell;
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
        let state = Rc::new(PointerState {
            id,
            shared: Rc::downgrade(shared),
            mask: Cell::new(mask),
            clickable: Cell::new(clickable),
            capture: Cell::new(None),
            last_press: Cell::new(None),
            gone: Cell::new(false),
        });
        let controller = gtk4::EventControllerLegacy::new();
        let handler = state.clone();
        controller.connect_event(move |controller, event| handler.on_event(controller, event));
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

/// Whether the widget under `(x, y)` (in the controller widget's
/// coordinates) is inside a focusable native control below the controller
/// widget, or a clickable surface: that owns the press. Labels are not
/// focusable, so a press on a surface's text stays the surface's; so does
/// one on a surface inside it that takes the focus and no press (one with
/// a pointer mask has stopped the event before it comes here).
fn owned_by_native_child(controller: &gtk4::EventControllerLegacy, x: f64, y: f64) -> bool {
    let Some(widget) = controller.widget() else {
        return false;
    };
    let mut current = widget.pick(x, y, gtk4::PickFlags::DEFAULT);
    while let Some(w) = current {
        if w == widget {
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
    /// The event's position in the widget's coordinates (its frame's).
    ///
    /// The event gives a position on its surface. The widget's origin on
    /// the native (a translation: canvases place children by offset) is
    /// subtracted in `f64`, so a whole-point position stays whole: going
    /// through `gtk_widget_compute_point`'s single-precision graphene
    /// transform would report 49.999996 for 50.
    fn position(
        controller: &gtk4::EventControllerLegacy,
        event: &gdk::Event,
    ) -> Option<(f64, f64)> {
        let widget = controller.widget()?;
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

    fn on_event(
        &self,
        controller: &gtk4::EventControllerLegacy,
        event: &gdk::Event,
    ) -> glib::Propagation {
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
                let Some((x, y)) = Self::position(controller, event) else {
                    return glib::Propagation::Proceed;
                };
                if owned_by_native_child(controller, x, y) {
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
                            if let Some((x, y)) = Self::position(controller, event) {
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
                            if let Some((x, y)) = Self::position(controller, event) {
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
                let at = Self::position(controller, event)
                    .map(|(x, y)| (x as f32, y as f32))
                    .unwrap_or(capture.last);
                if mask.contains(PointerMask::PRESS) {
                    self.report(PointerPhase::Up, at, Some(button), mods, capture.clicks);
                }
                let inside = controller
                    .widget()
                    .is_some_and(|w| w.contains(f64::from(at.0), f64::from(at.1)));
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

/// End every capture held by a widget inside `window` with `Cancel`: what
/// a broken grab does, and the test driver's `pointer_cancel`.
pub(crate) fn cancel_captures_in(shared: &Shared, window: &gtk4::Widget) {
    let captured: Vec<Rc<PointerState>> = shared
        .state
        .borrow()
        .widgets
        .values()
        .filter_map(|entry| entry.pointer.as_ref())
        .filter(|pointer| {
            pointer.captured()
                && pointer
                    .widget
                    .root()
                    .as_ref()
                    .map(|r| r.upcast_ref::<gtk4::Widget>())
                    == Some(window)
        })
        .map(|pointer| pointer.state.clone())
        .collect();
    for state in captured {
        state.cancel_now();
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
