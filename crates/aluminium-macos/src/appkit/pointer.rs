//! Pointer events (`Prop::PointerEvents`) with capture, and cursors
//! (`Prop::Cursor`).
//!
//! Every mouse event passes through `AluWindow::sendEvent`, which calls
//! [`Shared::route_pointer`] before AppKit handles it, so the routing
//! follows `HeadlessUi`'s exactly:
//!
//! * a press goes to the topmost widget under the pointer that takes it
//!   (`pointer_target`): native controls do; labels, images, dividers,
//!   progress bars and scroll views let it through to their ancestors;
//!   surfaces and shapes take it with a mask or `Clickable`. Surfaces and
//!   shapes that do not are also transparent to AppKit's `hitTest:`, so
//!   the press reaches what is beneath them natively too.
//! * a `Down` on a widget with `PRESS` captures the pointer until the `Up`
//!   of that button. AppKit sends the drags and the release to the window
//!   the press started in, wherever the pointer goes.
//! * a hover `Move` (an `NSEventTypeMouseMoved`, which AppKit sends only
//!   while no button is down) goes to the hit widget if it has `HOVER`.
//! * the capture is cancelled when its window resigns key, or when the
//!   capturing widget is hidden or a modal surface (`Prop::Modal`) comes
//!   over it (checked after each batch), and ends
//!   silently when it is destroyed. A clickable surface's press is dropped
//!   in the same cases, so it never reports `Clicked`.
//!
//! The pointer is reported before AppKit handles the event, so a clickable
//! surface's `Clicked` (from its `mouseUp:`) comes after the `Up`.
//!
//! Cursors: an `NSTrackingArea` with `CursorUpdate` on the widget's view,
//! owned by a [`CursorOwner`] that sets its `NSCursor`. Any view can carry
//! one, and the innermost area under the pointer wins, as for AppKit's own
//! cursors. AppKit sends no cursor updates during a drag, so the cursor
//! stays the pressed widget's while it holds the capture.

use std::cell::RefCell;
use std::rc::Rc;

use aluminium_core::protocol::{
    CursorKind, Event, Modifiers, PointerButton, PointerEvent, PointerMask, PointerPhase, WidgetId,
    WidgetKind,
};
use objc2::rc::Retained;
use objc2::{
    define_class, msg_send, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message,
};
use objc2_app_kit::{
    NSCursor, NSEvent, NSEventModifierFlags, NSEventType, NSTrackingArea, NSTrackingAreaOptions,
    NSView, NSWindow,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint, NSRect};

use super::app::Shared;
use super::context_menu::top_left_point;
use super::hover::Why;
use super::widget::{NativeWidget, WidgetEntry};

/// The pointer capture: the widget a `PRESS` press started on.
#[derive(Clone, Copy, Debug)]
pub(super) struct Capture {
    pub(super) id: WidgetId,
    button: PointerButton,
    /// The last reported position, for `Cancel`.
    last: (f32, f32),
    click_count: u32,
}

/// The protocol modifiers held in `flags`.
pub(super) fn modifiers_of(flags: NSEventModifierFlags) -> Modifiers {
    let mut modifiers = Modifiers::NONE;
    for (flag, modifier) in [
        (NSEventModifierFlags::Shift, Modifiers::SHIFT),
        (NSEventModifierFlags::Control, Modifiers::CONTROL),
        (NSEventModifierFlags::Option, Modifiers::ALT),
        (NSEventModifierFlags::Command, Modifiers::META),
    ] {
        if flags.contains(flag) {
            modifiers |= modifier;
        }
    }
    modifiers
}

/// The button of a mouse-button event; `None` for the fourth and later
/// buttons, which the protocol has no name for.
fn button_of(event: &NSEvent) -> Option<PointerButton> {
    use NSEventType as T;
    match event.r#type() {
        T::LeftMouseDown | T::LeftMouseDragged | T::LeftMouseUp => Some(PointerButton::Primary),
        T::RightMouseDown | T::RightMouseDragged | T::RightMouseUp => {
            Some(PointerButton::Secondary)
        }
        T::OtherMouseDown | T::OtherMouseDragged | T::OtherMouseUp => {
            (event.buttonNumber() == 2).then_some(PointerButton::Middle)
        }
        _ => None,
    }
}

/// Whether a widget of `kind` lets a press through to what is beneath it.
fn passes_through(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::Label
            | WidgetKind::Image
            | WidgetKind::Divider
            | WidgetKind::ProgressBar
            | WidgetKind::Scroll
    )
}

/// Whether a surface or shape takes the pointer (see the module docs).
pub(super) fn takes_pointer(mask: PointerMask, clickable: bool) -> bool {
    !mask.is_empty() || clickable
}

impl Shared {
    /// Report a mouse event in `window` (see the module docs). AppKit
    /// handles the event afterwards either way.
    pub(super) fn route_pointer(self: &Rc<Self>, window: &NSWindow, event: &NSEvent) {
        use NSEventType as T;
        if self.state.borrow().applying {
            return;
        }
        // A slider dragged in a table's cell holds its row.
        self.table_pointer(window, event);
        match event.r#type() {
            T::LeftMouseDown | T::RightMouseDown | T::OtherMouseDown => {
                self.pointer_down(window, event)
            }
            T::LeftMouseDragged | T::RightMouseDragged | T::OtherMouseDragged => {
                self.pointer_dragged(event)
            }
            T::LeftMouseUp | T::RightMouseUp | T::OtherMouseUp => self.pointer_up(event),
            T::MouseMoved => {
                self.hover_moved(window, event.locationInWindow(), Why::Moved);
                self.pointer_hover(window, event)
            }
            _ => {}
        }
    }

    fn pointer_down(self: &Rc<Self>, window: &NSWindow, event: &NSEvent) {
        let Some(button) = button_of(event) else {
            return;
        };
        // Another button during a capture is not reported.
        if self.state.borrow().pointer_capture.is_some() {
            return;
        }
        let Some((id, view, mask)) = self.pointer_target(window, event) else {
            return;
        };
        if !mask.contains(PointerMask::PRESS) {
            return;
        }
        let at = local(&view, event);
        let click_count = u32::try_from(event.clickCount()).unwrap_or(1);
        self.state.borrow_mut().pointer_capture = Some(Capture {
            id,
            button,
            last: at,
            click_count,
        });
        self.dispatch_pointer(
            PointerEvent::new(id, PointerPhase::Down, at.0, at.1)
                .button(Some(button))
                .modifiers(modifiers_of(event.modifierFlags()))
                .click_count(click_count),
        );
    }

    fn pointer_dragged(self: &Rc<Self>, event: &NSEvent) {
        let Some(button) = button_of(event) else {
            return;
        };
        let Some((capture, view, mask)) = self.capture_for(button) else {
            return;
        };
        let at = local(&view, event);
        // Only a reported move moves the position `Cancel` reports (the
        // contract's "last reported position"): a press-only capture
        // cancels where it went down.
        if mask.contains(PointerMask::DRAG) {
            if let Some(c) = self.state.borrow_mut().pointer_capture.as_mut() {
                c.last = at;
            }
            self.dispatch_pointer(
                PointerEvent::new(capture.id, PointerPhase::Move, at.0, at.1)
                    .button(Some(button))
                    .modifiers(modifiers_of(event.modifierFlags()))
                    .click_count(capture.click_count),
            );
        }
    }

    fn pointer_up(self: &Rc<Self>, event: &NSEvent) {
        let Some(button) = button_of(event) else {
            return;
        };
        let Some((capture, view, _)) = self.capture_for(button) else {
            return;
        };
        self.state.borrow_mut().pointer_capture = None;
        let at = local(&view, event);
        self.dispatch_pointer(
            PointerEvent::new(capture.id, PointerPhase::Up, at.0, at.1)
                .button(Some(button))
                .modifiers(modifiers_of(event.modifierFlags()))
                .click_count(capture.click_count),
        );
    }

    fn pointer_hover(self: &Rc<Self>, window: &NSWindow, event: &NSEvent) {
        if self.state.borrow().pointer_capture.is_some() {
            return;
        }
        let Some((id, view, mask)) = self.pointer_target(window, event) else {
            return;
        };
        if mask.contains(PointerMask::HOVER) {
            let at = local(&view, event);
            self.dispatch_pointer(
                PointerEvent::new(id, PointerPhase::Move, at.0, at.1)
                    .modifiers(modifiers_of(event.modifierFlags())),
            );
        }
    }

    /// The capture, if `button` holds it, with the capturing widget's view
    /// and mask.
    fn capture_for(
        &self,
        button: PointerButton,
    ) -> Option<(Capture, Retained<NSView>, PointerMask)> {
        let st = self.state.borrow();
        let capture = st.pointer_capture.filter(|c| c.button == button)?;
        let entry = st.widgets.get(&capture.id)?;
        Some((capture, entry.view().retain(), entry.pointer_mask))
    }

    /// The widget a press at `event` goes to, if it is a surface or shape
    /// that takes the pointer: AppKit's hit test (which surfaces and shapes
    /// that do not take the pointer are transparent to), then up past the
    /// widgets that let a press through.
    fn pointer_target(
        &self,
        window: &NSWindow,
        event: &NSEvent,
    ) -> Option<(WidgetId, Retained<NSView>, PointerMask)> {
        let mut view = Some(self.hit_view(window, event)?);
        while let Some(current) = view {
            {
                let st = self.state.borrow();
                let key = Retained::as_ptr(&current) as usize;
                if let Some((id, entry)) = st
                    .widget_by_view
                    .get(&key)
                    .and_then(|id| st.widgets.get(id).map(|e| (*id, e)))
                {
                    match entry.kind {
                        WidgetKind::Surface | WidgetKind::Shape => {
                            if takes_pointer(entry.pointer_mask, entry_clickable(entry)) {
                                return Some((id, current, entry.pointer_mask));
                            }
                        }
                        kind if passes_through(kind) => {}
                        // A native control takes the press itself.
                        _ => return None,
                    }
                }
            }
            // SAFETY: `superview` is a plain property read on the main thread.
            view = unsafe { current.superview() };
        }
        None
    }

    /// The deepest view AppKit's hit test finds at `event`'s location.
    pub(super) fn hit_view(&self, window: &NSWindow, event: &NSEvent) -> Option<Retained<NSView>> {
        self.hit_view_at(window, event.locationInWindow())
    }

    /// The deepest view AppKit's hit test finds at `point` of `window`.
    pub(super) fn hit_view_at(
        &self,
        window: &NSWindow,
        point: NSPoint,
    ) -> Option<Retained<NSView>> {
        let root = window.contentView()?;
        // `hitTest:` takes a point in the receiver's superview.
        // SAFETY: `superview` is a plain property read on the main thread.
        let frame_view = unsafe { root.superview() }?;
        root.hitTest(frame_view.convertPoint_fromView(point, None))
    }

    fn dispatch_pointer(self: &Rc<Self>, event: PointerEvent) {
        self.dispatch(Event::Pointer(event));
    }

    /// End the capture with `Cancel`, and drop a clickable surface's
    /// press, so neither reports anything more.
    fn cancel_pointer(self: &Rc<Self>) {
        self.drop_press();
        let Some(capture) = self.state.borrow_mut().pointer_capture.take() else {
            return;
        };
        self.end_press(capture.button);
        let (x, y) = capture.last;
        self.dispatch_pointer(
            PointerEvent::new(capture.id, PointerPhase::Cancel, x, y)
                .button(Some(capture.button))
                .click_count(capture.click_count),
        );
    }

    /// Drop the press a clickable surface holds, so its release reports no
    /// `Clicked`.
    fn drop_press(&self) {
        let pressed = self.state.borrow_mut().pressed_surface.take();
        if let Some(surface) = pressed.and_then(|id| self.surface(id)) {
            surface.clear_press();
        }
    }

    /// After a batch: a destroyed capturing widget ends the capture
    /// silently; a hidden one cancels it, and so does a modal surface that
    /// has come over the press (`mark_covered_presses`). Such a pressed
    /// surface loses its press.
    pub(super) fn check_pointer(self: &Rc<Self>) {
        let (capture, pressed) = {
            let st = self.state.borrow();
            let state_of = |id: WidgetId, button| match st.widgets.get(&id) {
                None => Some(false),
                Some(entry) if entry.view().isHiddenOrHasHiddenAncestor() => Some(true),
                Some(_) => self.is_press_over(button).then_some(true),
            };
            (
                st.pointer_capture.and_then(|c| state_of(c.id, c.button)),
                st.pressed_surface
                    .and_then(|id| state_of(id, PointerButton::Primary)),
            )
        };
        if pressed.is_some() {
            self.drop_press();
        }
        match capture {
            Some(false) => self.state.borrow_mut().pointer_capture = None,
            Some(true) => self.cancel_pointer(),
            None => {}
        }
        self.end_lost_cells();
    }

    /// `window` resigned key: the system took the pointer away from it.
    pub(super) fn window_resigned_key(self: &Rc<Self>, window: &NSWindow) {
        let ours = |id: Option<WidgetId>| {
            id.and_then(|id| self.window_of(id))
                .is_some_and(|w| std::ptr::eq(&*w, window))
        };
        let (capture, pressed) = {
            let st = self.state.borrow();
            (st.pointer_capture.map(|c| c.id), st.pressed_surface)
        };
        if ours(capture) {
            self.cancel_pointer();
        } else if ours(pressed) {
            self.drop_press();
        }
        self.end_cells(|view, _| view.window().is_some_and(|w| std::ptr::eq(&*w, window)));
        self.forget_presses(window);
    }

    /// The widget `id` is being destroyed: its capture or press ends
    /// silently.
    pub(super) fn pointer_widget_destroyed(&self, id: WidgetId) {
        let mut st = self.state.borrow_mut();
        if st.pointer_capture.is_some_and(|c| c.id == id) {
            st.pointer_capture = None;
        }
        if st.pressed_surface == Some(id) {
            st.pressed_surface = None;
        }
    }
}

fn entry_clickable(entry: &WidgetEntry) -> bool {
    match &entry.widget {
        NativeWidget::Surface(view) => view.is_clickable(),
        _ => false,
    }
}

/// `event`'s location relative to `view`'s top-left corner.
fn local(view: &NSView, event: &NSEvent) -> (f32, f32) {
    top_left_point(
        view,
        view.convertPoint_fromView(event.locationInWindow(), None),
    )
}

/// The `NSCursor` for a protocol cursor. AppKit has no public all-way move
/// cursor, so `Move` shows the open hand, like `Grab`.
pub(super) fn ns_cursor(kind: CursorKind) -> Retained<NSCursor> {
    match kind {
        CursorKind::PointingHand => NSCursor::pointingHandCursor(),
        CursorKind::Text => NSCursor::IBeamCursor(),
        CursorKind::Crosshair => NSCursor::crosshairCursor(),
        CursorKind::Move | CursorKind::Grab => NSCursor::openHandCursor(),
        CursorKind::Grabbing => NSCursor::closedHandCursor(),
        #[allow(deprecated)]
        CursorKind::ResizeHorizontal => NSCursor::resizeLeftRightCursor(),
        #[allow(deprecated)]
        CursorKind::ResizeVertical => NSCursor::resizeUpDownCursor(),
        CursorKind::NotAllowed => NSCursor::operationNotAllowedCursor(),
        CursorKind::Default => NSCursor::arrowCursor(),
        other => {
            aluminium_core::unhandled!("appkit", "CursorKind", &other);
            NSCursor::arrowCursor()
        }
    }
}

define_class!(
    /// Owns a widget's cursor tracking area and sets its cursor on
    /// `cursorUpdate:`.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumCursorOwner"]
    #[ivars = RefCell<Retained<NSCursor>>]
    pub(super) struct CursorOwner;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for CursorOwner {}

    impl CursorOwner {
        // SAFETY: the tracking-area owner method, with its signature.
        #[unsafe(method(cursorUpdate:))]
        fn cursor_update(&self, _event: &NSEvent) {
            self.ivars().borrow().set();
        }
    }
);

impl CursorOwner {
    fn new(mtm: MainThreadMarker, cursor: Retained<NSCursor>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RefCell::new(cursor));
        // SAFETY: NSObject's designated initialiser.
        unsafe { msg_send![super(this), init] }
    }

    pub(super) fn cursor(&self) -> Retained<NSCursor> {
        self.ivars().borrow().clone()
    }
}

/// A widget's cursor: the tracking area on its view and the area's owner
/// (tracking areas do not retain their owner).
pub(super) struct CursorArea {
    pub(super) owner: Retained<CursorOwner>,
    pub(super) area: Retained<NSTrackingArea>,
}

/// Apply `Prop::Cursor` to the widget: create its tracking area, or change
/// the cursor it sets. The cursor shows at once if the pointer is already
/// over the widget.
pub(super) fn set_cursor(entry: &mut WidgetEntry, kind: CursorKind) {
    let cursor = ns_cursor(kind);
    if let Some(existing) = &entry.cursor {
        *existing.owner.ivars().borrow_mut() = cursor;
    } else {
        let view = entry.view().retain();
        let owner = CursorOwner::new(view.mtm(), cursor);
        let options = NSTrackingAreaOptions::CursorUpdate
            | NSTrackingAreaOptions::ActiveInKeyWindow
            | NSTrackingAreaOptions::InVisibleRect;
        // SAFETY: the owner implements `cursorUpdate:`, the only message
        // these options send, and outlives the area (both live in the
        // entry, and the area is removed with the widget).
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                options,
                Some(&owner),
                None,
            )
        };
        view.addTrackingArea(&area);
        entry.cursor = Some(CursorArea { owner, area });
    }
    if let Some(window) = entry.view().window() {
        window.invalidateCursorRectsForView(entry.view());
    }
}

/// Remove the widget's cursor tracking area (it is being destroyed).
pub(super) fn clear_cursor(entry: &mut WidgetEntry) {
    if let Some(cursor) = entry.cursor.take() {
        entry.view().removeTrackingArea(&cursor.area);
    }
}
