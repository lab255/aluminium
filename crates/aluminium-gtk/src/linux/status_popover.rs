//! A status item's popover without `status_item_popover`: a window
//! `CreateWindow` places at `WindowPlacement::StatusItem`, shown as a small
//! ordinary window near the item. See "Status item popovers" in
//! `docs/BACKEND_CONTRACT.md`.
//!
//! * **Where, on X11.** A tray host says where the user clicked
//!   (`Activate`'s `x, y`, root-window pixels): the window's top-left
//!   corner goes there (its bottom-left, for a click in the lower half of
//!   the monitor, a panel along the bottom), kept inside the monitor's
//!   work area, by moving its X window once it is mapped. A host that
//!   gives no position (0, 0) leaves it `Centered` in the work area.
//! * **Where, on Wayland.** A client cannot place its windows: it is
//!   `Centered`, which is to say where the compositor puts a new window.
//! * **Losing focus.** When the window stops being the active one (the
//!   user went to another window or app), `WindowCloseRequested` is sent
//!   once the current work is done, closable or not, and the core decides
//!   by the popover's dismissal.
//! * If the item goes away while the window is open, it stays where it
//!   opened.

use super::{dispatch, xtest, Shared};
use aluminium_core::protocol::{Event, StatusItemId, WindowId};
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

/// Where a status item's popover window went (for the test driver).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StatusPopoverPlacement {
    /// Its top-left corner at this root-window point, in device pixels.
    At(i32, i32),
    /// The middle of the work area, or the compositor's choice.
    Centered,
}

/// The window's top-left corner, in logical pixels, for a click at
/// `click` (logical) on a monitor of geometry `monitor` whose work area is
/// `area`, for a window of `size`.
pub(super) fn origin(
    click: (i32, i32),
    size: (i32, i32),
    area: gtk4::gdk::Rectangle,
    monitor: gtk4::gdk::Rectangle,
) -> (i32, i32) {
    let lower = click.1 > monitor.y() + monitor.height() / 2;
    let y = if lower { click.1 - size.1 } else { click.1 };
    let clamp = |v: i32, lo: i32, hi: i32| v.min(hi).max(lo);
    (
        clamp(click.0, area.x(), area.x() + area.width() - size.0),
        clamp(y, area.y(), area.y() + area.height() - size.1),
    )
}

/// Where a window of `size` is centred in `area`.
fn centred(size: (i32, i32), area: gtk4::gdk::Rectangle) -> (i32, i32) {
    (
        area.x() + (area.width() - size.0).max(0) / 2,
        area.y() + (area.height() - size.1).max(0) / 2,
    )
}

/// Make window `id` item `item`'s popover: place it as it maps, and ask
/// the core to close it when it stops being active.
pub(super) fn attach(
    shared: &Rc<Shared>,
    id: WindowId,
    window: &gtk4::ApplicationWindow,
    item: StatusItemId,
    size: (f32, f32),
) {
    let click = shared.status_clicks.borrow().get(&item).copied();
    let weak = Rc::downgrade(shared);
    window.connect_map(move |window| {
        let Some(shared) = weak.upgrade() else {
            return;
        };
        let placed = place(window, click, size);
        shared.status_popovers.borrow_mut().insert(id, placed);
    });
    // Active once, then not: the user went elsewhere.
    let was_active = Rc::new(Cell::new(false));
    let weak = Rc::downgrade(shared);
    window.connect_is_active_notify(move |window| {
        if window.is_active() {
            was_active.set(true);
            return;
        }
        if !was_active.get() {
            return;
        }
        let (weak, window) = (weak.clone(), window.downgrade());
        glib::idle_add_local_once(move || {
            let (Some(shared), Some(window)) = (weak.upgrade(), window.upgrade()) else {
                return;
            };
            let open = shared.state.borrow().windows.contains_key(&id);
            if open && !window.is_active() {
                dispatch(&shared, Event::WindowCloseRequested { window: id });
            }
        });
    });
}

/// Put a mapped popover window near the click on X11; `Centered` elsewhere
/// or without a click position.
fn place(
    window: &gtk4::ApplicationWindow,
    click: Option<(i32, i32)>,
    (width, height): (f32, f32),
) -> StatusPopoverPlacement {
    let Some(surface) = window.surface() else {
        return StatusPopoverPlacement::Centered;
    };
    let display = surface.display();
    if display.type_().name() != "GdkX11Display" {
        return StatusPopoverPlacement::Centered;
    }
    let scale = surface.scale_factor().max(1);
    let size = (width.round() as i32, height.round() as i32);
    let click = click
        .filter(|&(x, y)| (x, y) != (0, 0))
        .map(|(x, y)| (x / scale, y / scale));
    let monitor = match click {
        Some((x, y)) => monitor_at(&display, x, y),
        None => display.monitor_at_surface(&surface),
    };
    let Some(monitor) = monitor else {
        return StatusPopoverPlacement::Centered;
    };
    let geometry = monitor.geometry();
    let area = xtest::monitor_workarea(&monitor).unwrap_or(geometry);
    let (at, placed) = match click {
        Some(click) => {
            let (x, y) = origin(click, size, area, geometry);
            ((x, y), StatusPopoverPlacement::At(x * scale, y * scale))
        }
        None => (centred(size, area), StatusPopoverPlacement::Centered),
    };
    xtest::move_window(&surface, (at.0 * scale, at.1 * scale));
    placed
}

/// The monitor holding the logical point `(x, y)`.
fn monitor_at(display: &gtk4::gdk::Display, x: i32, y: i32) -> Option<gtk4::gdk::Monitor> {
    let monitors = display.monitors();
    (0..monitors.n_items())
        .filter_map(|i| monitors.item(i).and_downcast::<gtk4::gdk::Monitor>())
        .find(|m| {
            let g = m.geometry();
            x >= g.x() && x < g.x() + g.width() && y >= g.y() && y < g.y() + g.height()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, w: i32, h: i32) -> gtk4::gdk::Rectangle {
        gtk4::gdk::Rectangle::new(x, y, w, h)
    }

    #[test]
    fn a_window_opens_at_the_click_inside_the_work_area() {
        let monitor = rect(0, 0, 1920, 1080);
        let area = rect(0, 32, 1920, 1048); // a top panel
        assert_eq!(origin((600, 10), (280, 160), area, monitor), (600, 32));
        assert_eq!(
            origin((1900, 10), (280, 160), area, monitor),
            (1920 - 280, 32),
            "pulled back from the right edge"
        );
    }

    #[test]
    fn a_click_low_on_the_monitor_opens_the_window_above_it() {
        let monitor = rect(0, 0, 1920, 1080);
        let area = rect(0, 0, 1920, 1040); // a bottom panel
        assert_eq!(origin((600, 1060), (280, 160), area, monitor), (600, 880));
    }

    #[test]
    fn centred_is_the_middle_of_the_work_area() {
        assert_eq!(centred((280, 160), rect(0, 32, 1920, 1048)), (820, 476));
    }
}
