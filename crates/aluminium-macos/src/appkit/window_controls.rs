//! What the user may do to a window (`CreateWindow`'s `controls`) and
//! where it opens (`placement`). See "Window controls" and "Window
//! placement" in `docs/BACKEND_CONTRACT.md`.
//!
//! The style mask says most of it: without `Resizable`, `Miniaturizable` or
//! `Closable` AppKit disables the title-bar button, the menu item and its
//! key equivalent, and refuses the matching `perform…:`. It has no word for
//! a window that resizes but does not zoom, so [`AluWindow`] refuses `zoom:`
//! and `performZoom:`, and its menu item, and full screen goes with
//! `FullScreenNone`. What an assistive app sets on the window itself (its
//! size, minimised, full screen) passes by the buttons; `AluWindow` refuses
//! that too.
//!
//! [`AluWindow`]: super::window

use aluminium_core::protocol::{WindowControls, WindowPlacement};
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSApplication, NSScreen, NSWindow, NSWindowButton, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect};

/// The style mask bits for `controls`.
pub(super) fn style_mask(controls: WindowControls) -> NSWindowStyleMask {
    let mut mask = NSWindowStyleMask::Titled;
    for (on, bit) in [
        (controls.resizable, NSWindowStyleMask::Resizable),
        (controls.minimizable, NSWindowStyleMask::Miniaturizable),
        (controls.closable, NSWindowStyleMask::Closable),
    ] {
        if on {
            mask |= bit;
        }
    }
    mask
}

/// What the style mask cannot say, on a new window.
pub(super) fn apply(window: &NSWindow, controls: WindowControls) {
    if controls.zoomable {
        return;
    }
    window.setCollectionBehavior(
        window.collectionBehavior() | NSWindowCollectionBehavior::FullScreenNone,
    );
    if let Some(zoom) = window.standardWindowButton(NSWindowButton::ZoomButton) {
        zoom.setEnabled(false);
    }
}

/// Put a window that is about to show for the first time where the app
/// asked. Its size is final then: a toolbar that came in the same batch is
/// part of its frame. `Auto` leaves it where it is (`create_window`
/// cascades).
pub(super) fn place(mtm: MainThreadMarker, window: &NSWindow, placement: WindowPlacement) {
    match placement {
        WindowPlacement::Auto => {}
        // AppKit's centre: a little above the middle, as Mac windows open.
        WindowPlacement::Centered => {
            if let Some(screen) = display(mtm, window) {
                // Onto the display first: `center` keeps to the window's.
                let area = screen.visibleFrame();
                window.setFrameOrigin(origin_at(window.frame(), area, 0.0, 0.0));
            }
            window.center();
        }
        WindowPlacement::At { x, y } => {
            let Some(screen) = display(mtm, window) else {
                return; // no display: nowhere to put it
            };
            let origin = origin_at(window.frame(), screen.visibleFrame(), x, y);
            window.setFrameOrigin(origin);
        }
        // Placed under its item by `status_popover`, which falls back to
        // `Centered`.
        WindowPlacement::StatusItem { .. } => {}
        other => aluminium_core::unhandled!("appkit", "WindowPlacement", &other),
    }
}

/// The origin (bottom-left, y up) of a window with `frame`'s size whose
/// top-left corner is `(x, y)` points right of and below the top-left
/// corner of `area`, moved back inside `area` if it would leave it. One
/// too large for `area` keeps its top-left corner inside.
/// The display a placed window opens on, the same rule on every backend:
/// the one holding the app's key window, or, with none, the primary display
/// (the one with the menu bar).
fn display(mtm: MainThreadMarker, window: &NSWindow) -> Option<Retained<NSScreen>> {
    let app = NSApplication::sharedApplication(mtm);
    let key = app.keyWindow().filter(|key| !std::ptr::eq(&**key, window));
    key.and_then(|key| key.screen())
        .or_else(|| NSScreen::screens(mtm).firstObject())
}

fn origin_at(frame: NSRect, area: NSRect, x: f32, y: f32) -> NSPoint {
    let clamp = |v: f32, room: f64| {
        let v = if v.is_finite() { f64::from(v) } else { 0.0 };
        v.min(room).max(0.0)
    };
    let dx = clamp(x, area.size.width - frame.size.width);
    let dy = clamp(y, area.size.height - frame.size.height);
    NSPoint::new(
        area.origin.x + dx,
        area.origin.y + area.size.height - dy - frame.size.height,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_foundation::NSSize;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
    }

    #[test]
    fn a_place_is_measured_from_the_work_areas_top_left_and_kept_inside() {
        let area = rect(0.0, 80.0, 1000.0, 700.0); // a Dock below
        let frame = rect(5.0, 5.0, 300.0, 200.0);
        let at = |x, y| {
            let o = origin_at(frame, area, x, y);
            (o.x, o.y)
        };
        assert_eq!(at(0.0, 0.0), (0.0, 580.0));
        assert_eq!(at(40.0, 60.0), (40.0, 520.0));
        assert_eq!(at(5000.0, 5000.0), (700.0, 80.0), "the far corner");
        assert_eq!(at(-50.0, f32::NAN), (0.0, 580.0));
        let huge = origin_at(rect(0.0, 0.0, 2000.0, 900.0), area, 30.0, 30.0);
        assert_eq!((huge.x, huge.y), (0.0, -120.0), "its title bar stays in");
    }
}
