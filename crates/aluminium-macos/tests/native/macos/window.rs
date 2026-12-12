//! Window placement: cascading and frame autosave.

use std::cell::Cell;
use std::rc::Rc;

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::WindowId;
use aluminium_macos::MacosTestDriver;

use objc2::MainThreadMarker;
use objc2_app_kit::NSWindow;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use super::common::{driver, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "window::dropping_the_driver_closes_its_windows_through_the_core",
        dropping_the_driver_closes_its_windows_through_the_core,
    ),
    (
        "window::additional_windows_cascade_down_and_to_the_right",
        additional_windows_cascade_down_and_to_the_right,
    ),
    (
        "window::a_moved_window_reopens_at_its_saved_frame",
        a_moved_window_reopens_at_its_saved_frame,
    ),
    (
        "window::frames_land_on_the_backing_stores_pixel_grid",
        frames_land_on_the_backing_stores_pixel_grid,
    ),
];

fn two_windows() -> App {
    App::new()
        .window(Window::new("One", || Text::new("One").into()).size(360.0, 240.0))
        .window(Window::new("Two", || Text::new("Two").into()).size(360.0, 240.0))
}

/// The second window is offset from the first, as AppKit cascades document
/// windows, rather than stacked exactly on top of it. AppKit coordinates are
/// y-up, so "down" is a smaller `maxY`.
fn additional_windows_cascade_down_and_to_the_right() {
    let driver = driver(two_windows());
    let one = driver.window(WindowId(1)).expect("window 1").frame();
    let two = driver.window(WindowId(2)).expect("window 2").frame();
    assert!(
        two.origin.x > one.origin.x,
        "window 2 is not right of window 1: {one:?} / {two:?}"
    );
    assert!(
        two.origin.y + two.size.height < one.origin.y + one.size.height,
        "window 2's top is not below window 1's: {one:?} / {two:?}"
    );
    // The test drivers' windows never touch the user defaults.
    let name = driver.window(WindowId(1)).unwrap().frameAutosaveName();
    assert_eq!(name.to_string(), "");
}

/// Removes the frames saved for these windows from the user defaults when
/// created and again when dropped, also when the test fails.
pub struct SavedFrames(&'static [u64]);

impl SavedFrames {
    pub fn cleared(ids: &'static [u64]) -> Self {
        let saved = Self(ids);
        saved.clear();
        saved
    }

    fn clear(&self) {
        let mtm = MainThreadMarker::new().expect("main thread");
        for id in self.0 {
            let name = NSString::from_str(&format!("aluminium-window-{id}"));
            NSWindow::removeFrameUsingName(&name, mtm);
        }
    }
}

impl Drop for SavedFrames {
    fn drop(&mut self) {
        self.clear();
    }
}

/// With frame autosave on, as `MacosBackend::run` launches, each window
/// saves its frame under `aluminium-window-<id>` when the user moves or
/// resizes it, and the next launch opens it there.
fn a_moved_window_reopens_at_its_saved_frame() {
    let _saved = SavedFrames::cleared(&[1, 2]);

    let moved = {
        let mut first = MacosTestDriver::with_frame_autosave(two_windows()).expect("driver");
        first.pump(SETTLE);
        let window = first.window(WindowId(1)).expect("window 1");
        assert_eq!(window.frameAutosaveName().to_string(), "aluminium-window-1");
        let screen = window.screen().expect("a screen").visibleFrame();
        let frame = NSRect::new(
            NSPoint::new(screen.origin.x + 40.0, screen.origin.y + 60.0),
            NSSize::new(420.0, 300.0),
        );
        window.setFrame_display(frame, true);
        first.pump(SETTLE);
        window.frame()
    };

    let mut second = MacosTestDriver::with_frame_autosave(two_windows()).expect("driver");
    second.pump(SETTLE);
    let reopened = second.window(WindowId(1)).expect("window 1").frame();
    assert_eq!(
        reopened, moved,
        "window 1 did not reopen at its saved frame"
    );
    drop(second);
}

/// The end of a driver scenario closes its windows the way the user would,
/// through the core, while the native controller still exists: each
/// window's reactive scope is disposed, so `on_cleanup` runs once and
/// nothing the window captured is left alive. Repeated conformance runs in
/// one process would otherwise accumulate state.
fn dropping_the_driver_closes_its_windows_through_the_core() {
    let cleanups = Rc::new(Cell::new(0));
    let captured = Rc::new(());
    let app = {
        let (cleanups, captured) = (cleanups.clone(), captured.clone());
        App::new()
            .window(Window::new("Cleanup", move || {
                let (cleanups, captured) = (cleanups.clone(), captured.clone());
                on_cleanup(move || {
                    cleanups.set(cleanups.get() + 1);
                    drop(captured);
                });
                Text::new("Cleanup").into()
            }))
            .window(Window::new("Other", || Text::new("Other").into()))
    };
    let driver = driver(app);
    assert_eq!(cleanups.get(), 0);
    drop(driver);
    assert_eq!(cleanups.get(), 1, "the window's on_cleanup ran once");
    assert_eq!(
        Rc::strong_count(&captured),
        1,
        "the window's captured state was released"
    );
}

/// Whether every widget's frame edges, in window coordinates, are on the
/// `scale` pixel grid; and how many are on half points.
fn edges_on_grid(driver: &MacosTestDriver, scale: f32) -> usize {
    let mut half_points = 0;
    for id in driver.widget_ids() {
        let view = driver.view(id).expect("view");
        // In window coordinates: edges are snapped there.
        let frame = view.convertRect_toView(view.bounds(), None);
        let edges = [
            frame.origin.x,
            frame.origin.y,
            frame.origin.x + frame.size.width,
            frame.origin.y + frame.size.height,
        ];
        for edge in edges {
            let pixels = edge * f64::from(scale);
            assert!(
                (pixels - pixels.round()).abs() < 1e-3,
                "edge {edge} of {id} is off the {scale}x pixel grid"
            );
            if (edge - edge.round()).abs() > 0.25 {
                half_points += 1;
            }
        }
    }
    half_points
}

/// The window's backing scale reaches the core (`WindowScaleChanged`
/// after creation, unless it is 1, and when AppKit reports a backing
/// change), so every frame edge lands on a device pixel: on a 2x display
/// half points too, not just whole ones.
fn frames_land_on_the_backing_stores_pixel_grid() {
    let app = App::new().window(Window::new("Grid", || {
        let mut column = Column::new().gap(0.25);
        for _ in 0..8 {
            column = column.child(Surface::new().height(10.0).width(10.3));
        }
        column.into()
    }));
    let mut driver = driver(app);
    let window = driver.window(WindowId(1)).expect("window");
    let scale = window.backingScaleFactor() as f32;
    assert_eq!(driver.reported_scale(WindowId(1)), scale);
    let half_points = edges_on_grid(&driver, scale);
    if scale == 2.0 {
        assert!(half_points > 0, "no edge used the half-point grid");
    }

    // Stand in for a move to a display of another scale, then let AppKit's
    // backing-properties notification report the real one.
    let other = if scale == 2.0 { 1.0 } else { 2.0 };
    driver.simulate_scale_report(WindowId(1), other);
    driver.pump(SETTLE);
    let half_points = edges_on_grid(&driver, other);
    assert_eq!(half_points > 0, other == 2.0, "the {other}x grid is used");

    let root = window.contentView().expect("content view");
    // SAFETY: the NSView notification method AppKit sends when the
    // window's backing scale or colour space changes; no arguments.
    let _: () = unsafe { objc2::msg_send![&*root, viewDidChangeBackingProperties] };
    driver.pump(SETTLE);
    assert_eq!(driver.reported_scale(WindowId(1)), scale);
    let half_points = edges_on_grid(&driver, scale);
    assert_eq!(half_points > 0, scale == 2.0, "back on the {scale}x grid");
}
