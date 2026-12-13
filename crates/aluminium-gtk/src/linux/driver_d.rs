//! [`GtkTestDriver`]'s WS-1D unified hooks (`BackendTestDriver` in
//! `aluminium_core::inspect`) and the WS-6D chrome hooks.
//!
//! Window-coordinate pointer input goes through the X server (XTEST), as in
//! [`driver_c`](super::driver_c): `(x, y)` is a point in the window's
//! content area (its root canvas), which the real pointer is moved to.
//! Modifiers are held with real key presses around the button.

use super::driver::{deliver, move_pointer_to_point, real_pointer};
use super::{xtest, GtkTestDriver};
use aluminium_core::inspect::{DriverResult, PointerPress, WindowCapture};
use aluminium_core::protocol::{Environment, Modifiers, PointerButton, WidgetId, WindowId};
use gtk4::prelude::*;

/// X keysyms of the modifier keys, in the order they are pressed.
const MODIFIER_KEYS: [(Modifiers, u32); 4] = [
    (Modifiers::SHIFT, 0xffe1),
    (Modifiers::CONTROL, 0xffe3),
    (Modifiers::ALT, 0xffe9),
    (Modifiers::META, 0xffeb),
];

/// Press `modifiers` with real keys; returns the keycodes to release.
fn hold(pointer: &xtest::Pointer, modifiers: Modifiers) -> DriverResult<Vec<u8>> {
    let mut held = Vec::new();
    for (flag, keysym) in MODIFIER_KEYS {
        if modifiers.contains(flag) {
            let code = pointer
                .keycode(keysym)
                .ok_or_else(|| format!("no keycode for {flag:?}"))?;
            pointer.key(code, true);
            held.push(code);
        }
    }
    Ok(held)
}

fn release(pointer: &xtest::Pointer, held: Vec<u8>) {
    for code in held.into_iter().rev() {
        pointer.key(code, false);
    }
}

/// The X button number of a protocol button.
fn x_button(button: PointerButton) -> DriverResult<u8> {
    Ok(match button {
        PointerButton::Primary => 1,
        PointerButton::Middle => 2,
        PointerButton::Secondary => 3,
        other => return Err(format!("cannot synthesize {other:?} presses")),
    })
}

impl GtkTestDriver {
    /// `window`'s root canvas and the XTEST pointer of its display.
    fn content_pointer(&self, window: WindowId) -> DriverResult<(gtk4::Widget, xtest::Pointer)> {
        let root = self
            .shared
            .state
            .borrow()
            .windows
            .get(&window)
            .map(|entry| entry.root.clone().upcast::<gtk4::Widget>())
            .ok_or_else(|| format!("no window {}", window.0))?;
        let pointer = real_pointer(&root)
            .ok_or("the display takes no injected input (needs X11 with XTEST)")?;
        Ok((root, pointer))
    }

    /// Press or release `press` at `(x, y)` in `window`, with its modifiers
    /// held.
    pub(super) fn button_in_window(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        press: PointerPress,
        down: bool,
    ) -> DriverResult {
        let button = x_button(press.button)?;
        let (root, pointer) = self.content_pointer(window)?;
        move_pointer_to_point(&pointer, &root, (x, y));
        let held = hold(&pointer, press.modifiers)?;
        pointer.button(button, down);
        release(&pointer, held);
        deliver(&root.display());
        Ok(())
    }

    /// Move to `(x, y)` in `window` with `modifiers` held.
    pub(super) fn move_with(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        modifiers: Modifiers,
    ) -> DriverResult {
        let (root, pointer) = self.content_pointer(window)?;
        let held = hold(&pointer, modifiers)?;
        move_pointer_to_point(&pointer, &root, (x, y));
        release(&pointer, held);
        deliver(&root.display());
        Ok(())
    }

    /// Take the pointer away from `window` as the system does when it
    /// takes over a gesture: every capture in the window ends with
    /// `Cancel`, through the same path as GDK's grab-broken event
    /// ([`pointer::watch_grab`](super::pointer::watch_grab)).
    ///
    /// Simulated, not real input: on X11 only a grab by this same client
    /// can break the implicit grab of a press, and neither XTEST nor
    /// GTK 4's public API can start one (a GTK popover's grab was tried:
    /// GDK 4.14 under Xvfb sends no grab-broken event for it).
    pub(super) fn take_pointer(&mut self, window: WindowId) -> DriverResult {
        let gtk_window = self
            .shared
            .state
            .borrow()
            .windows
            .get(&window)
            .map(|entry| entry.window.clone())
            .ok_or_else(|| format!("no window {}", window.0))?;
        super::pointer::cancel_captures_in(&self.shared, gtk_window.upcast_ref());
        Ok(())
    }

    /// A secondary click at `(x, y)` in widget `id`'s frame.
    pub(super) fn secondary_click_at(&mut self, id: WidgetId, x: f32, y: f32) -> DriverResult {
        let root = self.native_widget(id).ok_or("unknown widget")?;
        let pointer = real_pointer(&root)
            .ok_or("the display takes no injected input (needs X11 with XTEST)")?;
        move_pointer_to_point(&pointer, &root, (x, y));
        pointer.button(3, true);
        pointer.button(3, false);
        deliver(&root.display());
        Ok(())
    }

    /// Hold `environment` as the platform's (`None`: the real one again),
    /// and report it.
    pub(super) fn hold_environment(&mut self, environment: Option<Environment>) -> DriverResult {
        self.shared
            .system_appearance
            .simulate_environment(environment);
        super::sync_environment(&self.shared);
        Ok(())
    }

    /// The window's content in device pixels, as the trait's capture wants
    /// it (see [`capture`](Self::capture)).
    pub(super) fn window_capture(&self, window: WindowId) -> Option<WindowCapture> {
        let capture = self.capture(window)?;
        Some(WindowCapture::new(
            capture.width as u32,
            capture.height as u32,
            capture.pixels,
        ))
    }
}
