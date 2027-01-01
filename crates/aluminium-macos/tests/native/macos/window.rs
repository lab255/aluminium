//! Window placement: cascading and frame autosave.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::WindowId;
use aluminium_macos::MacosTestDriver;

use objc2::rc::Retained;
use objc2::{msg_send, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::NSWindow;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString, NSTimer};

use super::common::{driver, wait_for_closing_animations, Leftovers, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "window::a_window_left_on_screen_is_reported_once",
        a_window_left_on_screen_is_reported_once,
    ),
    (
        "window::the_leak_check_waits_for_a_closing_animation",
        the_leak_check_waits_for_a_closing_animation,
    ),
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
        "window::named_windows_keep_their_own_frames_whatever_order_they_open_in",
        named_windows_keep_their_own_frames_whatever_order_they_open_in,
    ),
    (
        "window::an_unnamed_window_ignores_stored_frames",
        an_unnamed_window_ignores_stored_frames,
    ),
    (
        "window::frames_land_on_the_backing_stores_pixel_grid",
        frames_land_on_the_backing_stores_pixel_grid,
    ),
    (
        "window::a_second_window_with_a_name_in_use_is_not_saved",
        a_second_window_with_a_name_in_use_is_not_saved,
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

/// Removes the frames saved under these autosave names from the user
/// defaults when created and again when dropped, also when the test fails.
pub struct SavedFrames(&'static [&'static str]);

impl SavedFrames {
    pub fn cleared(names: &'static [&'static str]) -> Self {
        let saved = Self(names);
        saved.clear();
        saved
    }

    fn clear(&self) {
        let mtm = MainThreadMarker::new().expect("main thread");
        for name in self.0 {
            NSWindow::removeFrameUsingName(&NSString::from_str(name), mtm);
        }
    }
}

impl Drop for SavedFrames {
    fn drop(&mut self) {
        self.clear();
    }
}

/// A window the app names with `Window::autosave` saves its frame under
/// that name when the user moves or resizes it, with frame autosave on (as
/// `MacosBackend::run` launches), and the next launch opens it there. The
/// window beside it, unnamed, saves nothing.
fn a_moved_window_reopens_at_its_saved_frame() {
    let _saved = SavedFrames::cleared(&["b2-test-moved"]);
    let app = || {
        App::new()
            .window(
                Window::new("One", || Text::new("One").into())
                    .size(360.0, 240.0)
                    .autosave("b2-test-moved"),
            )
            .window(Window::new("Two", || Text::new("Two").into()).size(360.0, 240.0))
    };

    let moved = {
        let mut first = MacosTestDriver::with_frame_autosave(app()).expect("driver");
        first.pump(SETTLE);
        let window = first.window(WindowId(1)).expect("window 1");
        assert_eq!(window.frameAutosaveName().to_string(), "b2-test-moved");
        let other = first.window(WindowId(2)).expect("window 2");
        assert_eq!(other.frameAutosaveName().to_string(), "");
        let screen = window.screen().expect("a screen").visibleFrame();
        let frame = NSRect::new(
            NSPoint::new(screen.origin.x + 40.0, screen.origin.y + 60.0),
            NSSize::new(420.0, 300.0),
        );
        window.setFrame_display(frame, true);
        first.pump(SETTLE);
        window.frame()
    };

    let mut second = MacosTestDriver::with_frame_autosave(app()).expect("driver");
    second.pump(SETTLE);
    let reopened = second.window(WindowId(1)).expect("window 1").frame();
    assert_eq!(
        reopened, moved,
        "window 1 did not reopen at its saved frame"
    );
    drop(second);
}

/// The app's open window titled `title` (ids are given in open order).
fn window_titled(driver: &MacosTestDriver, title: &str) -> objc2::rc::Retained<NSWindow> {
    (1..=8)
        .filter_map(|id| driver.window(WindowId(id)))
        .find(|w| w.title().to_string() == title)
        .unwrap_or_else(|| panic!("no window titled {title:?}"))
}

/// The content size of the window titled `title`.
fn content_size_of(driver: &MacosTestDriver, title: &str) -> (f64, f64) {
    let window = window_titled(driver, title);
    let content = window.contentRectForFrameRect(window.frame());
    (content.size.width, content.size.height)
}

/// The Appliance repro: frames were kept by the order windows opened in,
/// so a menu-bar app's 380×150 confirm, opened first on the next launch,
/// came up at the console's 760×492. Named, each window keeps its own
/// frame whatever the order; the app opens them in `on_start`, the second
/// launch in reverse.
fn named_windows_keep_their_own_frames_whatever_order_they_open_in() {
    let _saved = SavedFrames::cleared(&["b2-test-console", "b2-test-confirm"]);
    let console = || {
        Window::new("Console", || Text::new("log").into())
            .size(520.0, 360.0)
            .autosave("b2-test-console")
    };
    let confirm = || {
        Window::new("Confirm", || Text::new("sure?").into())
            .size(380.0, 150.0)
            .autosave("b2-test-confirm")
    };
    let app = move |reverse: bool| {
        App::new()
            .quit_on_last_window_closed(false)
            .on_start(move |cx| {
                let (first, second) = if reverse {
                    (confirm(), console())
                } else {
                    (console(), confirm())
                };
                cx.open_window(first);
                cx.open_window(second);
            })
    };
    {
        let mut first = MacosTestDriver::with_frame_autosave(app(false)).expect("driver");
        first.pump(SETTLE);
        assert_eq!(content_size_of(&first, "Console"), (520.0, 360.0));
        // The user resizes the console (and so saves it); the confirm is
        // moved, which saves its size too.
        for (title, width, height) in [("Console", 600.0, 400.0), ("Confirm", 380.0, 150.0)] {
            let window = window_titled(&first, title);
            let screen = window.screen().expect("a screen").visibleFrame();
            let content = NSRect::new(
                NSPoint::new(screen.origin.x + 30.0, screen.origin.y + 50.0),
                NSSize::new(width, height),
            );
            window.setFrame_display(window.frameRectForContentRect(content), true);
        }
        first.pump(SETTLE);
        assert_eq!(content_size_of(&first, "Console"), (600.0, 400.0));
    }
    let mut second = MacosTestDriver::with_frame_autosave(app(true)).expect("driver");
    second.pump(SETTLE);
    assert_eq!(
        content_size_of(&second, "Confirm"),
        (380.0, 150.0),
        "opened first this time, the confirm kept its own frame"
    );
    assert_eq!(content_size_of(&second, "Console"), (600.0, 400.0));
    drop(second);
}

/// A window without a name opens at its `size`, even when frames are
/// stored in the defaults, including under the names earlier releases
/// derived from the open order.
fn an_unnamed_window_ignores_stored_frames() {
    let _saved = SavedFrames::cleared(&["aluminium-window-1", "b2-test-unnamed"]);
    // Store a frame under the old order-based name, as 0.1's autosave did.
    {
        let mut other = MacosTestDriver::with_frame_autosave(
            App::new().window(
                Window::new("Old", || Text::new("old").into())
                    .size(640.0, 420.0)
                    .autosave("b2-test-unnamed"),
            ),
        )
        .expect("driver");
        other.pump(SETTLE);
        let window = other.window(WindowId(1)).expect("window 1");
        window.saveFrameUsingName(&NSString::from_str("aluminium-window-1"));
    }
    // It is stored: a window that asks for it by name gets it.
    {
        let mut named = MacosTestDriver::with_frame_autosave(
            App::new().window(
                Window::new("Named", || Text::new("named").into())
                    .size(300.0, 200.0)
                    .autosave("aluminium-window-1"),
            ),
        )
        .expect("driver");
        named.pump(SETTLE);
        assert_eq!(content_size_of(&named, "Named"), (640.0, 420.0));
    }
    let mut driver = MacosTestDriver::with_frame_autosave(
        App::new().window(Window::new("Confirm", || Text::new("sure?").into()).size(380.0, 150.0)),
    )
    .expect("driver");
    driver.pump(SETTLE);
    let window = driver.window(WindowId(1)).expect("window 1");
    assert_eq!(window.frameAutosaveName().to_string(), "");
    assert_eq!(content_size_of(&driver, "Confirm"), (380.0, 150.0));
    drop(driver);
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

/// Two open windows with one name: it is the first one's. The second opens
/// at its own size and saves nothing; the name is free again once the
/// first has closed.
fn a_second_window_with_a_name_in_use_is_not_saved() {
    let _saved = SavedFrames::cleared(&["b2-test-shared"]);
    let app = |titles: &'static [(&'static str, f32)]| {
        App::new()
            .quit_on_last_window_closed(false)
            .on_start(move |start| {
                for &(title, width) in titles {
                    start.open_window(
                        Window::new(title, || Text::new("hi").into())
                            .size(width, 200.0)
                            .autosave("b2-test-shared"),
                    );
                }
            })
    };
    let resize = |driver: &MacosTestDriver, title: &str, width: f64| {
        let window = window_titled(driver, title);
        let screen = window.screen().expect("a screen").visibleFrame();
        let content = NSRect::new(
            NSPoint::new(screen.origin.x + 30.0, screen.origin.y + 50.0),
            NSSize::new(width, 200.0),
        );
        window.setFrame_display(window.frameRectForContentRect(content), true);
    };
    {
        let mut first = MacosTestDriver::with_frame_autosave(app(&[("A", 400.0), ("B", 380.0)]))
            .expect("driver");
        first.pump(SETTLE);
        resize(&first, "A", 510.0);
        resize(&first, "B", 666.0);
        first.pump(SETTLE);
        assert_eq!(
            window_titled(&first, "B").frameAutosaveName().to_string(),
            ""
        );
    }
    let mut second =
        MacosTestDriver::with_frame_autosave(app(&[("A", 400.0), ("B", 380.0)])).expect("driver");
    second.pump(SETTLE);
    assert_eq!(content_size_of(&second, "A").0, 510.0, "A's own frame");
    assert_eq!(content_size_of(&second, "B").0, 380.0, "B's size");
    drop(second);
}

/// The runner's leak check names each window a test left behind once, after
/// that test, not after every later one too.
fn a_window_left_on_screen_is_reported_once() {
    let mut leftovers = super::common::Leftovers::default();
    leftovers.new_ones();
    let open = |title| driver(App::new().window(Window::new(title, || Text::new("x").into())));
    let first = open("Left");
    let left = leftovers.new_ones();
    assert!(left.len() == 1 && left[0].starts_with("Left "), "{left:?}");
    assert!(leftovers.new_ones().is_empty(), "reported already");
    let second = open("Later");
    let left = leftovers.new_ones();
    assert!(left.len() == 1 && left[0].starts_with("Later "), "{left:?}");
    drop((first, second));
    assert!(leftovers.new_ones().is_empty());
}

objc2::define_class!(
    // SAFETY: `NSWindow` has no subclassing requirements for a class that
    // changes nothing.
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluTestOrderOutAnimationProxyWindow"]
    struct Fading;
);

/// macOS 15 leaves the picture a closed panel fades out in on screen for a
/// moment. The runner waits for one that goes, and reports one that stays.
fn the_leak_check_waits_for_a_closing_animation() {
    let mtm = MainThreadMarker::new().expect("main thread");
    let mut leftovers = Leftovers::default();
    leftovers.new_ones();
    // SAFETY: a plain `init` of an `NSWindow` subclass on the main thread.
    let window: Retained<Fading> = unsafe { msg_send![Fading::alloc(mtm), init] };
    // SAFETY: `window` is retained here, so closing must not release it.
    unsafe { window.setReleasedWhenClosed(false) };
    window.orderFront(None);
    wait_for_closing_animations(Duration::from_millis(50));
    assert!(window.isVisible(), "it stays, and the wait has a limit");
    let left = leftovers.new_ones();
    assert!(left.len() == 1 && left[0].contains("Proxy"), "{left:?}");

    let fading = window.clone();
    let block = block2::RcBlock::new(move |_: std::ptr::NonNull<NSTimer>| fading.orderOut(None));
    // SAFETY: the block takes the timer, as the API requires, and runs on
    // the main run loop.
    unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.1, false, &block) };
    wait_for_closing_animations(Duration::from_secs(5));
    assert!(!window.isVisible(), "the wait outlasts the animation");
}
