//! A status item's popover: a window `CreateWindow` places at
//! `WindowPlacement::StatusItem` (`status_item_popover`). See "Status item
//! popovers" in `docs/BACKEND_CONTRACT.md`.
//!
//! * **The panel.** A borderless `AluWindow` that can become key, with a
//!   clear background and the window's shadow: the core fills it with a
//!   `SurfaceRole::Popover` surface, which paints NSPopover's material,
//!   outline and corners. It floats at the pop-up menu level, joins the
//!   active space and full-screen spaces, and stays out of the Window menu
//!   and the Cmd-` cycle.
//! * **Where.** Under the item's button, its leading edge at the button's,
//!   kept inside the work area of the button's display; above it if the
//!   button is in the lower half of its display. Without a button on
//!   screen (the item is gone, hidden with the menu bar, or never placed
//!   for want of room) it is centred.
//!   It is placed once: if the item moves or goes away later, the panel
//!   stays where it opened.
//! * **Losing key.** When the panel resigns key (a click in another window
//!   or app, Mission Control, a space change), `WindowCloseRequested` is
//!   sent on the next turn of the run loop, closable or not, and the core
//!   decides by the popover's dismissal.
//! * **The app the user was in.** Showing the panel activates the app;
//!   the app that was frontmost before is remembered and, when the panel
//!   closes while it is still key (Escape, the app closing it), activated
//!   again, as a menu-bar popover gives the keyboard back. A panel that
//!   closes after losing key leaves the keyboard where the user put it.
//! * **Accessibility.** The panel is a dialog (`AXDialog`) titled with the
//!   window's title, and the item's button links to it
//!   (`AXLinkedUIElements`), so VoiceOver reaches it from the item.

use super::app::Shared;
use aluminium_core::protocol::{Event, StatusItemId, WindowId};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityDialogSubrole, NSColor, NSRunningApplication, NSScreen,
    NSWindow, NSWindowCollectionBehavior,
};
use objc2_core_foundation::{kCFRunLoopCommonModes, CFRunLoop};
use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize};
use std::rc::Rc;

/// The gap between the item's button and the panel, in points.
pub(super) const GAP: f64 = 4.0;

/// `NSPopUpMenuWindowLevel`, where menus and menu-bar popovers float.
const POP_UP_MENU_LEVEL: isize = 101;

/// What a window entry keeps of a status item's popover.
pub(super) struct StatusPopover {
    pub(super) item: StatusItemId,
    /// The app that was frontmost when the panel showed, if not this one.
    pub(super) previous: Option<Retained<NSRunningApplication>>,
}

/// Make a new window the item's popover panel (before it shows).
pub(super) fn style(window: &NSWindow, title: &str) {
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setHasShadow(true);
    window.setLevel(POP_UP_MENU_LEVEL);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::MoveToActiveSpace
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Transient
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    window.setExcludedFromWindowsMenu(true);
    // SAFETY: a constant string of AppKit's.
    window.setAccessibilitySubrole(Some(unsafe { NSAccessibilityDialogSubrole }));
    window.setAccessibilityTitle(Some(&objc2_foundation::NSString::from_str(title)));
}

/// Where a panel of `size` goes for an item whose button is at `item`, in
/// a display whose work area is `area` (screen coordinates, y up): below
/// the button (above it in the lower half of the display), its leading
/// edge at the button's, kept inside `area`.
pub(super) fn origin(item: NSRect, size: NSSize, area: NSRect, display: NSRect) -> NSPoint {
    let below =
        item.origin.y + item.size.height / 2.0 >= display.origin.y + display.size.height / 2.0;
    let y = if below {
        item.origin.y - GAP - size.height
    } else {
        item.origin.y + item.size.height + GAP
    };
    let clamp = |v: f64, lo: f64, hi: f64| v.min(hi).max(lo);
    NSPoint::new(
        clamp(
            item.origin.x,
            area.origin.x,
            area.origin.x + area.size.width - size.width,
        ),
        clamp(
            y,
            area.origin.y,
            area.origin.y + area.size.height - size.height,
        ),
    )
}

/// Whether `rect` lies wholly on a display whose frame is `display`.
pub(super) fn on_display(rect: NSRect, display: NSRect) -> bool {
    rect.size.width > 0.0
        && rect.size.height > 0.0
        && rect.origin.x >= display.origin.x
        && rect.origin.y >= display.origin.y
        && rect.origin.x + rect.size.width <= display.origin.x + display.size.width
        && rect.origin.y + rect.size.height <= display.origin.y + display.size.height
}

impl Shared {
    /// The screen frame of status item `id`'s button, while it is on
    /// screen.
    pub(super) fn status_item_frame(
        &self,
        id: StatusItemId,
    ) -> Option<(NSRect, Retained<NSScreen>)> {
        let item = self.status_item(id)?;
        if !item.isVisible() {
            return None;
        }
        let mtm = self.state.borrow().mtm;
        let button = item.button(mtm)?;
        let window = button.window()?;
        if !window.isVisible() {
            return None;
        }
        let rect = window.convertRectToScreen(button.convertRect_toView(button.bounds(), None));
        let screen = window.screen()?;
        // An item the system has not put in the menu bar (no room, or a
        // process that never showed its menu bar) has a button off the
        // display's edge.
        on_display(rect, screen.frame()).then_some((rect, screen))
    }

    /// Put a popover panel that is about to show under its item, or in
    /// the middle of the display when the item is not on screen.
    pub(super) fn place_status_popover(
        &self,
        mtm: MainThreadMarker,
        window: &NSWindow,
        id: StatusItemId,
    ) {
        match self.status_item_frame(id) {
            Some((item, screen)) => {
                let at = origin(
                    item,
                    window.frame().size,
                    screen.visibleFrame(),
                    screen.frame(),
                );
                window.setFrameOrigin(at);
            }
            None => super::window_controls::place(
                mtm,
                window,
                aluminium_core::protocol::WindowPlacement::Centered,
            ),
        }
    }

    /// As popover `id` shows: link the item's button to the panel for
    /// assistive apps. (The app the user was in was taken as the window
    /// was made, before showing it activated this one.)
    pub(super) fn status_popover_showing(&self, id: WindowId) {
        let mtm = self.state.borrow().mtm;
        let found = {
            let st = self.state.borrow();
            st.windows.get(&id).and_then(|e| {
                e.status_popover
                    .as_ref()
                    .map(|p| (p.item, e.window.clone()))
            })
        };
        let Some((item, window)) = found else {
            return;
        };
        if let Some(button) = self.status_item(item).and_then(|item| item.button(mtm)) {
            let window: Retained<objc2::runtime::AnyObject> =
                Retained::into_super(Retained::into_super(Retained::into_super(window)));
            let linked = NSArray::from_retained_slice(&[window]);
            // SAFETY: an array of accessibility elements (a window).
            unsafe { button.setAccessibilityLinkedUIElements(Some(&linked)) };
        }
    }

    /// A popover panel resigned key: ask the core to close it, once the
    /// current work is done (resigning can happen mid-batch).
    pub(super) fn status_popover_resigned_key(self: &Rc<Self>, window: &NSWindow) {
        let id = {
            let st = self.state.borrow();
            let id = st
                .window_by_ptr
                .get(&(window as *const NSWindow as usize))
                .copied();
            id.filter(|id| {
                st.windows
                    .get(id)
                    .is_some_and(|e| e.status_popover.is_some())
            })
        };
        let Some(id) = id else {
            return;
        };
        let Some(main) = CFRunLoop::main() else {
            return;
        };
        let weak = Rc::downgrade(self);
        let block = RcBlock::new(move || {
            let Some(shared) = weak.upgrade() else {
                return;
            };
            let still = {
                let st = shared.state.borrow();
                st.windows.get(&id).is_some_and(|e| !e.window.isKeyWindow())
            };
            if still {
                shared.dispatch(Event::WindowCloseRequested { window: id });
            }
        });
        // SAFETY: on the main thread, with CoreFoundation's immutable
        // common-modes constant; the run loop copies the block.
        unsafe {
            main.perform_block(kCFRunLoopCommonModes.map(|m| m.as_ref()), Some(&block));
        }
        main.wake_up();
    }

    /// A popover panel is closing: unlink it from its item, and give the
    /// keyboard back to the app the user was in if the panel still has it.
    pub(super) fn status_popover_closed(&self, window: &NSWindow, popover: StatusPopover) {
        let mtm = self.state.borrow().mtm;
        if let Some(button) = self
            .status_item(popover.item)
            .and_then(|item| item.button(mtm))
        {
            // Only this panel's link: a newer panel from the same item may
            // have replaced it already.
            let this = (window as *const NSWindow).cast::<objc2::runtime::AnyObject>();
            let ours = button
                .accessibilityLinkedUIElements()
                .is_some_and(|linked| {
                    linked
                        .iter()
                        .any(|e| std::ptr::eq(Retained::as_ptr(&e), this))
                });
            if ours {
                // SAFETY: clearing the linked elements.
                unsafe { button.setAccessibilityLinkedUIElements(None) };
            }
        }
        if window.isKeyWindow() {
            if let Some(previous) = popover.previous {
                #[allow(deprecated)]
                previous
                    .activateWithOptions(objc2_app_kit::NSApplicationActivationOptions::empty());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
    }

    const DISPLAY: NSRect = NSRect {
        origin: NSPoint { x: 0.0, y: 0.0 },
        size: NSSize {
            width: 1440.0,
            height: 900.0,
        },
    };

    #[test]
    fn a_panel_hangs_below_its_item_at_the_items_leading_edge() {
        let area = rect(0.0, 80.0, 1440.0, 795.0); // menu bar 25, Dock 80
        let item = rect(1000.0, 876.0, 30.0, 24.0);
        let at = origin(item, NSSize::new(280.0, 160.0), area, DISPLAY);
        assert_eq!((at.x, at.y), (1000.0, 876.0 - GAP - 160.0));
    }

    #[test]
    fn a_panel_stays_inside_the_work_area() {
        let area = rect(0.0, 0.0, 1440.0, 875.0);
        let item = rect(1400.0, 876.0, 30.0, 24.0);
        let at = origin(item, NSSize::new(280.0, 160.0), area, DISPLAY);
        assert_eq!(at.x, 1440.0 - 280.0, "pulled back from the right edge");
        // A panel too tall for the room below keeps its top inside.
        let at = origin(item, NSSize::new(280.0, 2000.0), area, DISPLAY);
        assert_eq!(at.y, 0.0);
    }

    #[test]
    fn a_button_off_its_displays_edge_is_not_on_screen() {
        assert!(on_display(rect(1000.0, 876.0, 30.0, 24.0), DISPLAY));
        // An item the system never placed: its button straddles y = 0.
        assert!(!on_display(rect(0.0, -11.0, 54.0, 22.0), DISPLAY));
        assert!(!on_display(rect(10.0, 10.0, 0.0, 0.0), DISPLAY));
    }

    #[test]
    fn a_panel_opens_above_an_item_low_on_its_display() {
        let area = rect(0.0, 0.0, 1440.0, 875.0);
        let item = rect(600.0, 8.0, 30.0, 24.0); // a bar along the bottom
        let at = origin(item, NSSize::new(280.0, 160.0), area, DISPLAY);
        assert_eq!(at.y, 8.0 + 24.0 + GAP);
    }
}
