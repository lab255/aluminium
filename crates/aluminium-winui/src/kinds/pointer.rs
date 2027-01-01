//! The pointer on a surface or a shape: `Clicked`, `HoverChanged` and the
//! `Pointer` events, by the rules of the contract's "Pointer events".
//!
//! XAML's events go to the topmost element under the pointer and from there up
//! through its parents. What lets a press through (a label, a surface that only
//! wants the hover) lets it through to what is behind it too, which is not
//! among them. So whose a press is, the host says, by the core's frames: it
//! gives a press that no control took to [`Pointer::pressed`], and the moves
//! that nobody saw to [`Pointer::hovered_at`].
//!
//! One press at a time: while one is held in a window the host gives no other to
//! anything there.
//!
//! **A click is decided late.** The app hears of the release first, and what it
//! does then may take the widget from under the pointer, or bring it there. So
//! the end of a press that can be a click is queued as a `Release`, with its
//! place on the screen, and the host looks when its turn comes.
//!
//! While one button is down XAML tells of another only as a move, and of the
//! first one's release too: what is down is read from every event.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{
    AccessibilityAction, Event, Modifiers, PointerButton, PointerEvent, PointerMask, PointerPhase,
    WidgetId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetDoubleClickTime, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXDOUBLECLK, SM_CYDOUBLECLK};
use windows_core::{EventRevoker, Interface};

use super::outline::{Clicks, Limits};
use super::{keys, Tell};
use crate::bindings::*;
use crate::handler;
use crate::xaml::Result;

pub struct Pointer {
    // Before the element they listen to. None while it wants nothing.
    events: RefCell<Vec<EventRevoker>>,
    element: UIElement,
    id: WidgetId,
    tell: Tell,
    /// Whether a point is on the widget, not only in its frame.
    is_on: IsOn,
    mask: Cell<PointerMask>,
    clickable: Cell<bool>,
    /// It can have the focus, which a press gives it.
    focusable: Cell<bool>,
    enabled: Cell<bool>,
    hoverable: Cell<bool>,
    /// Where a finger does something else with it: it scrolls.
    leaves_fingers: OnceCell<Leaves>,
    /// The keys that were down as the last such finger came.
    finger_keys: Cell<Modifiers>,
    held: Cell<Option<Held>>,
    hovered: Cell<bool>,
    clicks: Cell<Clicks>,
    /// Where it was last seen: XAML repeats a move that is none.
    seen: Cell<Option<(f32, f32)>>,
    /// When its last event over this element was, if a button was down.
    down_at: Cell<Option<u64>>,
    me: Weak<Pointer>,
}

/// A press that is not over.
#[derive(Clone, Copy)]
struct Held {
    /// The pointer that pressed: a second finger is another one.
    pointer: u32,
    button: PointerButton,
    /// It was told as `Down`.
    told: bool,
    /// Its release over the widget is a click.
    clicks: bool,
    count: u32,
    /// Where it was last told to be.
    at: (f32, f32),
}

/// The queue's word for the end of a press on widget `id` that may be a click, at a
/// place on the screen, in pixels. In the queue it is an `Up` of no button, which
/// nothing else is; it is never told.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Release {
    pub id: WidgetId,
    pub at: (i32, i32),
}

impl From<Release> for Event {
    fn from(Release { id, at: (x, y) }: Release) -> Self {
        Event::Pointer(PointerEvent::new(id, PointerPhase::Up, x as f32, y as f32))
    }
}

impl Release {
    pub(crate) fn from_event(event: &PointerEvent) -> Option<Self> {
        let is_one = event.phase == PointerPhase::Up && event.button.is_none();
        is_one.then_some(Self {
            id: event.id,
            at: (event.x as i32, event.y as i32),
        })
    }
}

/// Whether a point is on a widget of a size.
type IsOn = Box<dyn Fn((f32, f32), (f32, f32)) -> bool>;

/// Whether a point of it is one that it leaves to others.
type Leaves = Box<dyn Fn((f32, f32)) -> bool>;

/// What an event says of its pointer.
struct Now {
    pointer: u32,
    at: (f32, f32),
    time: u64,
    down: Vec<PointerButton>,
    /// The button this event is about, if it went down.
    pressed: Option<PointerButton>,
    /// Any button, those the core has no name for among them.
    any_down: bool,
    is_finger: bool,
    /// The keys that were down at its time.
    modifiers: Modifiers,
}

impl Pointer {
    pub fn new(element: UIElement, id: WidgetId, tell: Tell, is_on: IsOn) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            events: RefCell::default(),
            element,
            id,
            tell,
            is_on,
            mask: Cell::new(PointerMask::NONE),
            clickable: Cell::default(),
            focusable: Cell::default(),
            enabled: Cell::new(true),
            hoverable: Cell::default(),
            leaves_fingers: OnceCell::new(),
            finger_keys: Cell::new(Modifiers::NONE),
            held: Cell::default(),
            hovered: Cell::default(),
            clicks: Cell::default(),
            seen: Cell::default(),
            down_at: Cell::default(),
            me: me.clone(),
        })
    }

    pub fn set_mask(&self, mask: PointerMask) -> Result<()> {
        self.mask.set(mask);
        self.listen()
    }

    pub fn set_clickable(&self, on: bool) -> Result<()> {
        self.clickable.set(on);
        self.listen()
    }

    pub fn set_hoverable(&self, on: bool) -> Result<()> {
        self.hoverable.set(on);
        if !on {
            self.hover(false);
        }
        self.listen()
    }

    pub fn set_focusable(&self, on: bool) -> Result<()> {
        self.focusable.set(on);
        self.listen()
    }

    /// The press of a finger is not told where `leaves` says so.
    pub fn leave_fingers(&self, leaves: Leaves) {
        let _ = self.leaves_fingers.set(leaves);
    }

    /// A disabled one takes a press as any other, and nothing comes of it.
    pub fn set_enabled(&self, on: bool) {
        self.enabled.set(on);
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.get()
    }

    pub fn is_clickable(&self) -> bool {
        self.clickable.get()
    }

    pub fn has_mask(&self) -> bool {
        !self.mask.get().is_empty()
    }

    /// It takes a press: nothing beneath it, and no parent, gets it.
    pub fn takes_press(&self) -> bool {
        self.clickable.get() || self.has_mask()
    }

    /// The same, or the press gives it the focus.
    pub fn receives_press(&self) -> bool {
        self.takes_press() || self.focusable.get()
    }

    /// Whether the point is on the widget, not only in its frame, which has
    /// this size now: XAML may not have laid it out yet.
    pub fn is_on(&self, at: (f32, f32), size: (f32, f32)) -> bool {
        (self.is_on)(at, size)
    }

    /// It has to be under the pointer, for a press or for the hover.
    pub fn is_wanted(&self) -> bool {
        self.receives_press() || self.hoverable.get()
    }

    /// As a click of the pointer.
    pub fn click(&self) {
        (self.tell)(Event::Clicked { id: self.id });
    }

    /// Assistive technology asks for the value `value`.
    pub fn adjust(&self, value: f64) {
        let id = self.id;
        (self.tell)(Event::AccessibilityAdjusted { id, value });
    }

    /// Assistive technology asks for `action`.
    pub fn act(&self, action: AccessibilityAction) {
        let id = self.id;
        (self.tell)(Event::AccessibilityAction { id, action });
    }

    /// As a press at `at`, and its end. `false`: not while the user holds
    /// another in the window.
    pub fn press_at(&self, at: (f32, f32)) -> bool {
        if self.tell.is_press_held() {
            return false;
        }
        if self.mask.get().contains(PointerMask::PRESS) {
            for phase in [PointerPhase::Down, PointerPhase::Up] {
                let button = Some(PointerButton::Primary);
                self.send(phase, at, button, Modifiers::NONE, 1);
            }
        }
        true
    }

    /// A press of it is not over.
    pub fn is_held(&self) -> bool {
        self.held.get().is_some()
    }

    /// The press of `args` is on it, whoever takes it: it has the focus now, if
    /// it can. A day of the calendar takes it also while it is disabled.
    pub fn focus(&self, args: &PointerRoutedEventArgs) -> Result<()> {
        if self.focusable.get() && self.now(args)?.pressed == Some(PointerButton::Primary) {
            (self.element.cast::<IUIElement>()?).Focus(FocusState::Pointer)?;
        }
        Ok(())
    }

    /// The keys that were down as a finger came that does something else with it.
    pub fn finger_keys(&self) -> Modifiers {
        self.finger_keys.get()
    }

    pub fn is_hovered(&self) -> bool {
        self.hovered.get()
    }

    pub fn is_hoverable(&self) -> bool {
        self.hoverable.get()
    }

    /// The pointer is over it, or over something that is in it or that lets
    /// it through.
    pub fn over(&self) {
        self.hover(self.hoverable.get());
    }

    /// The pointer left, and XAML does not say so.
    pub fn left(&self) {
        self.hover(false);
    }

    /// As `Control::cancel`.
    pub fn cancel(&self, hidden: bool) {
        self.end();
        if hidden {
            self.hover(false);
        }
    }

    /// Listen from the first time that something is wanted. Then for good: a
    /// surface that loses its handler in the middle of a press still ends it.
    fn listen(&self) -> Result<()> {
        if !self.is_wanted() || !self.events.borrow().is_empty() {
            return Ok(());
        }
        let ui = self.element.cast::<IUIElement>()?;
        // An event XAML cannot say anything about any more is no event.
        macro_rules! on {
            ($event:ident, $method:ident) => {{
                let me = self.me.clone();
                ui.$event(handler!(move |args: PointerRoutedEventArgs| {
                    if let Some(me) = me.upgrade() {
                        let _ = me.$method(args);
                    }
                }))?
            }};
        }
        let events = vec![
            on!(PointerMoved, moved),
            on!(PointerReleased, released),
            on!(PointerCanceled, lost),
            on!(PointerCaptureLost, lost),
            on!(PointerEntered, entered),
            on!(PointerExited, exited),
        ];
        *self.events.borrow_mut() = events;
        Ok(())
    }

    fn now(&self, args: &PointerRoutedEventArgs) -> Result<Now> {
        let events = args.cast::<IPointerRoutedEventArgs>()?;
        let point = events.GetCurrentPoint(&self.element)?;
        let point = point.cast::<IPointerPoint>()?;
        let props = point.Properties()?.cast::<IPointerPointProperties>()?;
        let mut down = Vec::new();
        for (is_down, button) in [
            (props.IsLeftButtonPressed()?, PointerButton::Primary),
            (props.IsRightButtonPressed()?, PointerButton::Secondary),
            (props.IsMiddleButtonPressed()?, PointerButton::Middle),
        ] {
            if is_down {
                down.push(button);
            }
        }
        let at = point.Position()?;
        Ok(Now {
            pointer: point.PointerId()?,
            at: (at.x, at.y),
            time: point.Timestamp()?,
            is_finger: point.PointerDeviceType()? == PointerDeviceType::Touch,
            modifiers: keys::at(&point, modifiers(&events)?)?,
            any_down: !down.is_empty()
                || props.IsXButton1Pressed()?
                || props.IsXButton2Pressed()?,
            down,
            pressed: match props.PointerUpdateKind()? {
                PointerUpdateKind::LeftButtonPressed => Some(PointerButton::Primary),
                PointerUpdateKind::RightButtonPressed => Some(PointerButton::Secondary),
                PointerUpdateKind::MiddleButtonPressed => Some(PointerButton::Middle),
                _ => None,
            },
        })
    }

    /// A press that is the widget's.
    pub fn pressed(&self, args: &PointerRoutedEventArgs) -> Result<()> {
        let now = self.now(args)?;
        self.saw(&now);
        self.press(args, &now)
    }

    fn saw(&self, now: &Now) -> Option<u64> {
        self.down_at.replace(now.any_down.then_some(now.time))
    }

    fn press(&self, args: &PointerRoutedEventArgs, now: &Now) -> Result<()> {
        let events = args.cast::<IPointerRoutedEventArgs>()?;
        events.SetHandled(true)?;
        let Some(button) = now.pressed.filter(|_| self.enabled.get()) else {
            return Ok(());
        };
        let leaves = |leaves: &Leaves| leaves(now.at);
        if now.is_finger && self.leaves_fingers.get().is_some_and(leaves) {
            self.finger_keys.set(now.modifiers);
            return Ok(());
        }
        let told = self.mask.get().contains(PointerMask::PRESS);
        let clicks = self.clickable.get() && button == PointerButton::Primary;
        if !told && !clicks {
            return Ok(());
        }
        // Nothing would tell of its end without the capture: no press then.
        let ui = self.element.cast::<IUIElement>()?;
        if !ui.CapturePointer(&events.Pointer()?)? {
            return Ok(());
        }
        let mut counted = self.clicks.get();
        let count = counted.press(now.time, now.at, button, limits());
        self.clicks.set(counted);
        self.seen.set(Some(now.at));
        self.held.set(Some(Held {
            pointer: now.pointer,
            button,
            told,
            clicks,
            count,
            at: now.at,
        }));
        if told {
            self.send(
                PointerPhase::Down,
                now.at,
                Some(button),
                now.modifiers,
                count,
            );
        }
        Ok(())
    }

    fn moved(&self, args: &PointerRoutedEventArgs) -> Result<()> {
        let events = args.cast::<IPointerRoutedEventArgs>()?;
        let now = self.now(args)?;
        let down_at = self.saw(&now);
        let Some(held) = self.held.get() else {
            // Another button than the one that is down. But not the press of
            // something else: XAML repeats its last event for what comes
            // under a pointer that rests, with the button in it.
            let pressed = now.pressed.is_some() && down_at.is_some_and(|time| time != now.time);
            if !self.takes_press() || !self.tell.is_in_front(args) {
                return Ok(());
            }
            return match pressed {
                true => self.focus(args).and_then(|()| self.press(args, &now)),
                false => self.hover_at(&events, &now),
            };
        };
        if held.pointer != now.pointer {
            return Ok(());
        }
        events.SetHandled(true)?;
        if !now.down.contains(&held.button) {
            self.release(args, held, &now)?;
            self.tell.let_go(args);
            return Ok(());
        }
        if self.is_elsewhere(now.at) && held.told && self.mask.get().contains(PointerMask::DRAG) {
            self.held.set(Some(Held { at: now.at, ..held }));
            let button = Some(held.button);
            self.send(PointerPhase::Move, now.at, button, now.modifiers, 0);
        }
        Ok(())
    }

    /// A move over the widget that XAML gave to something in front of it.
    pub fn hovered_at(&self, args: &PointerRoutedEventArgs) -> Result<()> {
        let events = args.cast::<IPointerRoutedEventArgs>()?;
        self.hover_at(&events, &self.now(args)?)
    }

    fn hover_at(&self, events: &IPointerRoutedEventArgs, now: &Now) -> Result<()> {
        events.SetHandled(true)?;
        let hovers = !now.any_down && self.tell.is_pointer_free();
        let told = hovers && self.mask.get().contains(PointerMask::HOVER);
        if self.is_elsewhere(now.at) && told {
            let modifiers = modifiers(events)?;
            self.send(PointerPhase::Move, now.at, None, modifiers, 0);
        }
        Ok(())
    }

    fn released(&self, args: &PointerRoutedEventArgs) -> Result<()> {
        let events = args.cast::<IPointerRoutedEventArgs>()?;
        let now = self.now(args)?;
        self.saw(&now);
        match self.held.get() {
            Some(held) if held.pointer == now.pointer => {
                events.SetHandled(true)?;
                self.release(args, held, &now)?;
                self.tell.let_go(args);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn release(&self, args: &PointerRoutedEventArgs, held: Held, now: &Now) -> Result<()> {
        // First: giving the pointer back tells that it was lost.
        self.held.set(None);
        self.element
            .cast::<IUIElement>()?
            .ReleasePointerCaptures()?;
        if held.told {
            let button = Some(held.button);
            self.send(PointerPhase::Up, now.at, button, now.modifiers, held.count);
        }
        if held.clicks {
            // Without a place nobody can say that it was on the widget.
            if let Some(at) = self.tell.on_screen(args) {
                (self.tell)(Release { id: self.id, at }.into());
            }
        }
        Ok(())
    }

    fn lost(&self, args: &PointerRoutedEventArgs) -> Result<()> {
        let pointer = args
            .cast::<IPointerRoutedEventArgs>()?
            .Pointer()?
            .cast::<IPointer>()?
            .PointerId()?;
        if self.held.get().is_some_and(|held| held.pointer == pointer) {
            self.end();
            self.tell.let_go(args);
        }
        Ok(())
    }

    /// The press ends without a release.
    fn end(&self) {
        let Some(held) = self.held.take() else {
            return;
        };
        if let Ok(ui) = self.element.cast::<IUIElement>() {
            let _ = ui.ReleasePointerCaptures();
        }
        if held.told {
            let button = Some(held.button);
            self.send(PointerPhase::Cancel, held.at, button, held_down(), 0);
        }
    }

    fn entered(&self, args: &PointerRoutedEventArgs) -> Result<()> {
        if !self.tell.came(args) {
            self.over();
        }
        Ok(())
    }

    fn exited(&self, args: &PointerRoutedEventArgs) -> Result<()> {
        self.seen.set(None);
        self.down_at.set(None);
        if !(self.hovered.get() && self.tell.is_covered(args)) {
            self.hover(false);
        }
        Ok(())
    }

    fn hover(&self, hovered: bool) {
        // The next move after the menu tells it (`content/hover.rs`).
        if hovered && !self.tell.is_pointer_free() {
            return;
        }
        if self.hovered.replace(hovered) != hovered {
            let id = self.id;
            (self.tell)(Event::HoverChanged { id, hovered });
        }
    }

    fn is_elsewhere(&self, at: (f32, f32)) -> bool {
        self.seen.replace(Some(at)) != Some(at)
    }

    fn send(
        &self,
        phase: PointerPhase,
        (x, y): (f32, f32),
        button: Option<PointerButton>,
        modifiers: Modifiers,
        click_count: u32,
    ) {
        let mut event = PointerEvent::new(self.id, phase, x, y);
        event.button = button;
        event.modifiers = modifiers;
        event.click_count = click_count;
        (self.tell)(Event::Pointer(event));
    }
}

pub(super) fn limits() -> Limits {
    // SAFETY: plain system queries. Without a scale they are the size at
    // 100 %, which is what a position in units is measured by.
    unsafe {
        Limits {
            time: u64::from(GetDoubleClickTime()) * 1000,
            size: (
                GetSystemMetrics(SM_CXDOUBLECLK) as f32,
                GetSystemMetrics(SM_CYDOUBLECLK) as f32,
            ),
        }
    }
}

/// The modifiers now, where there is no event of the pointer's to say.
fn held_down() -> Modifiers {
    let mut modifiers = Modifiers::NONE;
    for (key, modifier) in [
        (VK_SHIFT, Modifiers::SHIFT),
        (VK_CONTROL, Modifiers::CONTROL),
        (VK_MENU, Modifiers::ALT),
        (VK_LWIN, Modifiers::META),
        (VK_RWIN, Modifiers::META),
    ] {
        // SAFETY: a plain query.
        if unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0 {
            modifiers |= modifier;
        }
    }
    modifiers
}

/// The modifiers as XAML hands `events` out, which may be later ([`keys`]).
pub(super) fn modifiers(events: &IPointerRoutedEventArgs) -> Result<Modifiers> {
    let keys = events.KeyModifiers()?;
    let mut modifiers = Modifiers::NONE;
    for (key, modifier) in [
        (VirtualKeyModifiers::Shift, Modifiers::SHIFT),
        (VirtualKeyModifiers::Control, Modifiers::CONTROL),
        (VirtualKeyModifiers::Menu, Modifiers::ALT),
        (VirtualKeyModifiers::Windows, Modifiers::META),
    ] {
        if keys.0 & key.0 != 0 {
            modifiers |= modifier;
        }
    }
    Ok(modifiers)
}
