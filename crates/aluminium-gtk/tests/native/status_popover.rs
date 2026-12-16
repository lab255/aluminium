//! Phase 5b-7: a status item's popover on GTK, which has no popover panel
//! for it (`status_item_popover` off): a small ordinary window, at the
//! tray host's click position on X11, centred without one, closed when it
//! stops being active as its dismissal says. Driven over D-Bus as a tray
//! host drives the item (see `tray.rs`), on Xvfb. (Wayland: see
//! `native_wayland.rs`.)

use crate::harness::Case;
use crate::tray::Watcher;
use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Mutation, StatusItemId};
use aluminium_core::view::{OverlayHandle, Popover, StatusItem};
use aluminium_core::{Dismissal, Key, Modifiers, WindowId};
use aluminium_gtk::{GtkTestDriver, StatusPopoverPlacement};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const CASES: &[Case] = &[
    (
        "status_popover_a_window_opens_at_the_tray_click_on_x11",
        status_popover_a_window_opens_at_the_tray_click_on_x11,
    ),
    (
        "status_popover_without_a_click_position_the_window_is_centred",
        status_popover_without_a_click_position_the_window_is_centred,
    ),
    (
        "status_popover_it_closes_when_another_window_is_activated",
        status_popover_it_closes_when_another_window_is_activated,
    ),
    (
        "status_popover_escape_only_keeps_it_open_when_it_loses_focus",
        status_popover_escape_only_keeps_it_open_when_it_loses_focus,
    ),
    (
        "status_popover_it_stays_where_it_opened_when_its_item_goes_away",
        status_popover_it_stays_where_it_opened_when_its_item_goes_away,
    ),
];

const ITEM: StatusItemId = StatusItemId(1);
const HOST: WindowId = WindowId(1);
const PANEL: WindowId = WindowId(2);
const SETTLE: Duration = Duration::from_millis(300);

struct Shown {
    handle: Rc<RefCell<Option<OverlayHandle>>>,
    dismissed: Rc<Cell<u32>>,
}

fn boot(dismissal: Dismissal) -> (GtkTestDriver, Shown) {
    let handle: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    let dismissed = Rc::new(Cell::new(0));
    let (h, d) = (handle.clone(), dismissed.clone());
    let app = App::new()
        .quit_on_last_window_closed(false)
        .window(Window::new("Host", || Text::new("host").into()).size(240.0, 120.0))
        .status_item(move || {
            let (h, d) = (h.clone(), d.clone());
            StatusItem::new("Panel")
                .tooltip("Panel status")
                .on_click(move |_| {
                    let d = d.clone();
                    let shown = Popover::new(|| Text::new("Details").into())
                        .dismissal(dismissal)
                        .size(240.0, 120.0)
                        .on_dismiss(move || d.set(d.get() + 1))
                        .show();
                    *h.borrow_mut() = Some(shown);
                })
        });
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.pump(SETTLE);
    (driver, Shown { handle, dismissed })
}

fn pump_until(
    driver: &mut GtkTestDriver,
    max: Duration,
    mut done: impl FnMut(&GtkTestDriver) -> bool,
) -> bool {
    let start = Instant::now();
    loop {
        if done(driver) {
            return true;
        }
        if start.elapsed() > max {
            return false;
        }
        driver.pump(Duration::from_millis(20));
    }
}

/// Click the item at `at` and wait for its window to map.
fn open(driver: &mut GtkTestDriver, at: (i32, i32)) -> gtk4::ApplicationWindow {
    driver.click_status_item_at(ITEM, at).expect("click");
    let mapped = pump_until(driver, Duration::from_secs(5), |d| {
        d.status_popover_placement(PANEL).is_some()
    });
    assert!(mapped, "the popover's window mapped");
    driver.window(PANEL).expect("the popover's window")
}

fn status_popover_a_window_opens_at_the_tray_click_on_x11() {
    let _watcher = Watcher::start();
    let (mut driver, shown) = boot(Dismissal::OutsideOrEscape);
    let window = open(&mut driver, (600, 10));
    assert_eq!(
        driver.status_popover_placement(PANEL),
        Some(StatusPopoverPlacement::At(600, 10))
    );
    driver.pump(SETTLE);
    assert_eq!(driver.window_origin(PANEL), Some((600, 10)), "the X window");
    assert!(window.is_deletable(), "a click outside dismisses: closable");
    assert!(!window.is_resizable());
    assert_eq!(window.title().as_deref(), Some("Panel status"));
    assert!(shown.handle.borrow().as_ref().unwrap().is_open());
    // Escape closes it.
    driver.activate_window(PANEL);
    driver.pump(SETTLE);
    driver.key_press(PANEL, Key::Escape, Modifiers::NONE);
    let closed = pump_until(&mut driver, Duration::from_secs(5), |d| {
        d.window(PANEL).is_none()
    });
    assert!(closed, "Escape closed it");
    assert_eq!(shown.dismissed.get(), 1);
}

fn status_popover_without_a_click_position_the_window_is_centred() {
    let _watcher = Watcher::start();
    let (mut driver, _shown) = boot(Dismissal::OutsideOrEscape);
    let window = open(&mut driver, (0, 0));
    assert_eq!(
        driver.status_popover_placement(PANEL),
        Some(StatusPopoverPlacement::Centered)
    );
    driver.pump(SETTLE);
    let display = WidgetExt::display(&window);
    let monitor = display
        .monitor_at_surface(&window.surface().expect("mapped"))
        .expect("a monitor");
    let g = monitor.geometry();
    let (x, y) = driver.window_origin(PANEL).expect("an X11 window");
    let (w, h) = (window.width(), window.height());
    // Centred by the window's asked size, which its frame may round.
    assert!(
        (x - (g.x() + (g.width() - 240) / 2)).abs() <= 2
            && (y - (g.y() + (g.height() - 120) / 2)).abs() <= 2,
        "centred: {x}, {y} for {w}x{h} on {g:?}"
    );
}

fn status_popover_it_closes_when_another_window_is_activated() {
    let _watcher = Watcher::start();
    let (mut driver, shown) = boot(Dismissal::OutsideOrEscape);
    open(&mut driver, (600, 10));
    driver.activate_window(PANEL);
    let active = pump_until(&mut driver, Duration::from_secs(5), |d| {
        d.window(PANEL).is_some_and(|w| w.is_active())
    });
    assert!(active, "the popover's window is active");
    driver.activate_window(HOST);
    let closed = pump_until(&mut driver, Duration::from_secs(5), |d| {
        d.window(PANEL).is_none()
    });
    assert!(closed, "losing focus closed it");
    assert_eq!(shown.dismissed.get(), 1, "on_dismiss ran once");
    assert!(!shown.handle.borrow().as_ref().unwrap().is_open());
    assert!(driver.window(HOST).is_some(), "the app runs on");
}

fn status_popover_escape_only_keeps_it_open_when_it_loses_focus() {
    let _watcher = Watcher::start();
    let (mut driver, shown) = boot(Dismissal::EscapeOnly);
    let window = open(&mut driver, (600, 10));
    assert!(!window.is_deletable(), "no close button to dismiss it by");
    driver.activate_window(PANEL);
    pump_until(&mut driver, Duration::from_secs(5), |d| {
        d.window(PANEL).is_some_and(|w| w.is_active())
    });
    driver.activate_window(HOST);
    pump_until(&mut driver, Duration::from_millis(500), |_| false);
    assert!(driver.window(PANEL).is_some(), "still open");
    assert_eq!(shown.dismissed.get(), 0);
    driver.activate_window(PANEL);
    driver.pump(SETTLE);
    driver.key_press(PANEL, Key::Escape, Modifiers::NONE);
    let closed = pump_until(&mut driver, Duration::from_secs(5), |d| {
        d.window(PANEL).is_none()
    });
    assert!(closed, "Escape closes it");
    assert_eq!(shown.dismissed.get(), 1);
}

fn status_popover_it_stays_where_it_opened_when_its_item_goes_away() {
    let _watcher = Watcher::start();
    let (mut driver, shown) = boot(Dismissal::OutsideOrEscape);
    open(&mut driver, (600, 10));
    driver.pump(SETTLE);
    let before = driver.window_origin(PANEL);
    driver.apply_mutations(vec![Mutation::SetStatusItem {
        id: ITEM,
        item: None,
    }]);
    pump_until(&mut driver, Duration::from_millis(500), |_| false);
    assert!(
        driver.status_item_bus_name(ITEM).is_none(),
        "the item is gone"
    );
    assert!(driver.window(PANEL).is_some(), "the window stays open");
    assert_eq!(driver.window_origin(PANEL), before, "where it opened");
    assert_eq!(shown.dismissed.get(), 0);
}
