//! Pointer events with capture, hit testing and cursors, through mouse
//! events delivered with `NSApplication::sendEvent`.

use std::cell::RefCell;
use std::rc::Rc;

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::{
    CursorKind, Modifiers, PointerButton, PointerEvent, PointerMask, PointerPhase, WidgetId,
    WidgetKind, WindowId,
};
use aluminium_macos::MacosTestDriver;

use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSCursor, NSWindow, NSWindowStyleMask};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::common::{driver, find_text, make_key, wait_for, QUIET, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "pointer::a_press_captures_drags_and_releases_outside_the_widget",
        a_press_captures_drags_and_releases_outside_the_widget,
    ),
    (
        "pointer::hover_moves_go_to_the_widget_under_the_pointer",
        hover_moves_go_to_the_widget_under_the_pointer,
    ),
    (
        "pointer::the_secondary_button_and_click_counts_are_reported",
        the_secondary_button_and_click_counts_are_reported,
    ),
    (
        "pointer::presses_go_through_labels_and_plain_surfaces_but_not_controls",
        presses_go_through_labels_and_plain_surfaces_but_not_controls,
    ),
    (
        "pointer::losing_key_status_cancels_the_capture",
        losing_key_status_cancels_the_capture,
    ),
    (
        "pointer::a_cancelled_press_names_its_button_and_nothing_else",
        a_cancelled_press_names_its_button_and_nothing_else,
    ),
    (
        "pointer::hiding_the_capturing_widget_cancels_and_drops_its_click",
        hiding_the_capturing_widget_cancels_and_drops_its_click,
    ),
    ("pointer::clicked_follows_the_up", clicked_follows_the_up),
    (
        "pointer::a_press_only_capture_cancels_at_its_last_reported_position",
        a_press_only_capture_cancels_at_its_last_reported_position,
    ),
    (
        "pointer::a_cursor_is_set_over_its_widget",
        a_cursor_is_set_over_its_widget,
    ),
    (
        "pointer::a_press_on_a_view_that_tracks_the_mouse_is_released_in_its_loop",
        a_press_on_a_view_that_tracks_the_mouse_is_released_in_its_loop,
    ),
    (
        "pointer::the_wheel_scrolls_the_view_under_the_pointer",
        the_wheel_scrolls_the_view_under_the_pointer,
    ),
];

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static HIDDEN: RefCell<Option<Signal<bool>>> = const { RefCell::new(None) };
    static CURSOR: RefCell<Option<Signal<CursorKind>>> = const { RefCell::new(None) };
}

fn log(entry: impl Into<String>) {
    let entry = entry.into();
    LOG.with(|l| l.borrow_mut().push(entry));
}

fn take_log() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

fn describe(name: &str, e: &PointerEvent) -> String {
    let phase = match e.phase {
        PointerPhase::Down => "down",
        PointerPhase::Move => "move",
        PointerPhase::Up => "up",
        PointerPhase::Cancel => "cancel",
        _ => "other",
    };
    let button = match e.button {
        Some(PointerButton::Primary) => " primary",
        Some(PointerButton::Secondary) => " secondary",
        Some(_) => " other",
        None => "",
    };
    let count = if e.click_count > 1 {
        format!(" x{}", e.click_count)
    } else {
        String::new()
    };
    format!("{name} {phase}{button} {:.0},{:.0}{count}", e.x, e.y)
}

/// A pad (a surface with every pointer event, 200 × 100 at 20, 20), a
/// label and a button inside it, and a clickable "Tap" surface below.
fn pad() -> App {
    take_log();
    App::new().window(
        Window::new("Pointer", || {
            let hidden = signal(false);
            HIDDEN.with(|h| *h.borrow_mut() = Some(hidden));
            Column::new()
                .padding(20.0)
                .gap(10.0)
                .child(
                    Surface::new()
                        .width(200.0)
                        .height(100.0)
                        .hidden(hidden)
                        .on_pointer_events(PointerMask::ALL, |e| log(describe("pad", &e)))
                        .child(
                            Row::new()
                                .padding(10.0)
                                .gap(10.0)
                                .child(Text::new("Inside"))
                                .child(Surface::new().width(30.0).height(30.0))
                                .child(Button::new("Act").on_click(|| log("act"))),
                        ),
                )
                .child(
                    Surface::new()
                        .width(100.0)
                        .height(40.0)
                        .on_click(|| log("tap clicked"))
                        .on_pointer_events(PointerMask::PRESS, |e| log(describe("tap", &e)))
                        .child(Text::new("Tap")),
                )
                .into()
        })
        .size(400.0, 300.0),
    )
}

/// `id`'s top-left corner in its window's content, top-left origin.
fn origin(driver: &MacosTestDriver, id: WidgetId) -> (f32, f32) {
    let view = driver.view(id).expect("view");
    let root = view.window().and_then(|w| w.contentView()).expect("root");
    let corner = if view.isFlipped() {
        NSPoint::new(0.0, 0.0)
    } else {
        NSPoint::new(0.0, view.bounds().size.height)
    };
    let p = root.convertPoint_fromView(corner, Some(&view));
    let y = if root.isFlipped() {
        p.y
    } else {
        root.bounds().size.height - p.y
    };
    (p.x as f32, y as f32)
}

fn surfaces(driver: &MacosTestDriver) -> Vec<WidgetId> {
    driver
        .widget_ids()
        .into_iter()
        .filter(|id| {
            driver
                .snapshot(*id)
                .is_some_and(|s| s.kind == WidgetKind::Surface)
        })
        .collect()
}

/// The pad, the plain surface inside it, and Tap, by size.
fn pad_ids(driver: &MacosTestDriver) -> (WidgetId, WidgetId, WidgetId) {
    let mut pad = None;
    let mut plain = None;
    let mut tap = None;
    for id in surfaces(driver) {
        let width = driver.view(id).expect("view").frame().size.width;
        match width as i32 {
            200 => pad = Some(id),
            30 => plain = Some(id),
            100 => tap = Some(id),
            _ => {}
        }
    }
    (pad.expect("pad"), plain.expect("plain"), tap.expect("tap"))
}

fn a_press_captures_drags_and_releases_outside_the_widget() {
    let mut driver = driver(pad());
    make_key(&mut driver, WindowId(1));
    let (pad, _, _) = pad_ids(&driver);
    let (x, y) = origin(&driver, pad);
    let w = WindowId(1);
    driver
        .pointer_down(w, x + 150.0, y + 80.0, PointerButton::Primary)
        .unwrap();
    driver.pointer_move(w, x + 250.0, y + 90.0).unwrap();
    // Outside the window, above and to the left.
    driver.pointer_move(w, -30.0, -40.0).unwrap();
    driver
        .pointer_up(w, -30.0, -40.0, PointerButton::Primary)
        .unwrap();
    driver.pump(SETTLE);
    let (lx, ly) = (-30.0 - x, -40.0 - y);
    assert_eq!(
        take_log(),
        [
            "pad down primary 150,80".to_string(),
            "pad move primary 250,90".into(),
            format!("pad move primary {lx:.0},{ly:.0}"),
            format!("pad up primary {lx:.0},{ly:.0}"),
        ]
    );
}

/// A move with no button down reports `Move` without a button to the
/// widget under the pointer, if it has `HOVER`; Tap has only `PRESS`.
fn hover_moves_go_to_the_widget_under_the_pointer() {
    let mut driver = driver(pad());
    make_key(&mut driver, WindowId(1));
    let (pad, _, tap) = pad_ids(&driver);
    let (x, y) = origin(&driver, pad);
    let (tx, ty) = origin(&driver, tap);
    driver
        .pointer_move(WindowId(1), x + 150.0, y + 70.0)
        .unwrap();
    driver
        .pointer_move(WindowId(1), tx + 5.0, ty + 5.0)
        .unwrap();
    driver.run_for(QUIET);
    assert_eq!(take_log(), ["pad move 150,70"]);
}

/// The secondary button is reported as such; a second button pressed
/// during the capture is not reported and does not take the capture;
/// click counts come from the event, and the `Up` repeats the `Down`'s.
fn the_secondary_button_and_click_counts_are_reported() {
    let mut driver = driver(pad());
    make_key(&mut driver, WindowId(1));
    let (pad, _, _) = pad_ids(&driver);
    let (x, y) = origin(&driver, pad);
    let w = WindowId(1);
    driver
        .pointer_down(w, x + 150.0, y + 80.0, PointerButton::Secondary)
        .unwrap();
    driver
        .pointer_down(w, x + 150.0, y + 80.0, PointerButton::Primary)
        .unwrap();
    driver
        .pointer_up(w, x + 150.0, y + 80.0, PointerButton::Primary)
        .unwrap();
    driver
        .pointer_up(w, x + 160.0, y + 80.0, PointerButton::Secondary)
        .unwrap();
    driver.run_for(QUIET);
    assert_eq!(
        take_log(),
        ["pad down secondary 150,80", "pad up secondary 160,80"]
    );
    driver
        .pointer_down_with(
            w,
            x + 150.0,
            y + 80.0,
            PointerButton::Primary,
            Modifiers::SHIFT,
            2,
        )
        .unwrap();
    driver
        .pointer_up(w, x + 150.0, y + 80.0, PointerButton::Primary)
        .unwrap();
    driver.run_for(QUIET);
    assert_eq!(
        take_log(),
        ["pad down primary 150,80 x2", "pad up primary 150,80 x2"]
    );
}

/// A press on the label or on the plain surface inside the pad goes to the
/// pad; one on the button is the button's.
fn presses_go_through_labels_and_plain_surfaces_but_not_controls() {
    let mut driver = driver(pad());
    make_key(&mut driver, WindowId(1));
    let (pad, plain, _) = pad_ids(&driver);
    let (px, py) = origin(&driver, pad);
    let w = WindowId(1);
    for id in [find_text(&driver, "Inside"), plain] {
        let (x, y) = origin(&driver, id);
        driver
            .pointer_down(w, x + 2.0, y + 2.0, PointerButton::Primary)
            .unwrap();
        driver
            .pointer_up(w, x + 2.0, y + 2.0, PointerButton::Primary)
            .unwrap();
        driver.pump(SETTLE);
        let (lx, ly) = (x + 2.0 - px, y + 2.0 - py);
        assert_eq!(
            take_log(),
            [
                format!("pad down primary {lx:.0},{ly:.0}"),
                format!("pad up primary {lx:.0},{ly:.0}"),
            ],
            "through widget {id}"
        );
    }
    // AppKit's own hit test finds the pad's view, not the plain surface,
    // which is transparent to it.
    let plain_view = driver.view(plain).expect("plain view");
    let root = plain_view
        .window()
        .and_then(|w| w.contentView())
        .expect("root");
    // SAFETY: `superview` is a plain property read on the main thread.
    let frame_view = unsafe { root.superview() }.expect("frame view");
    let point = plain_view.convertPoint_toView(NSPoint::new(2.0, 2.0), Some(&frame_view));
    let hit = root.hitTest(point).expect("a hit");
    assert!(hit != plain_view, "the plain surface took the hit");
    let (bx, by) = origin(&driver, find_text(&driver, "Act"));
    driver
        .pointer_down(w, bx + 5.0, by + 5.0, PointerButton::Primary)
        .unwrap();
    driver
        .pointer_up(w, bx + 5.0, by + 5.0, PointerButton::Primary)
        .unwrap();
    driver.run_for(QUIET);
    assert!(
        take_log().iter().all(|e| !e.starts_with("pad")),
        "the button's press reached the pad"
    );
}

/// The window resigning key takes the pointer away: `Cancel` at the last
/// position, and no `Up` for the release.
fn losing_key_status_cancels_the_capture() {
    let mut driver = driver(pad());
    let window = make_key(&mut driver, WindowId(1));
    let (pad, _, _) = pad_ids(&driver);
    let (x, y) = origin(&driver, pad);
    let w = WindowId(1);
    driver
        .pointer_down(w, x + 50.0, y + 50.0, PointerButton::Primary)
        .unwrap();
    driver.pointer_move(w, x + 60.0, y + 55.0).unwrap();
    let mtm = MainThreadMarker::new().expect("main thread");
    // SAFETY: a plain titled window, initialised once.
    let other = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::new(600.0, 600.0), NSSize::new(100.0, 100.0)),
            NSWindowStyleMask::Titled,
            objc2_app_kit::NSBackingStoreType::Buffered,
            false,
        )
    };
    // SAFETY: the window is closed below, before it is released.
    unsafe { other.setReleasedWhenClosed(false) };
    other.makeKeyAndOrderFront(None);
    wait_for(&mut driver, "the window lost key status", |_| {
        !window.isKeyWindow()
    });
    assert!(!window.isKeyWindow());
    driver
        .pointer_up(w, x + 60.0, y + 55.0, PointerButton::Primary)
        .unwrap();
    driver.run_for(QUIET);
    other.close();
    assert_eq!(
        take_log(),
        [
            "pad down primary 50,50",
            "pad move primary 60,55",
            "pad cancel primary 60,55"
        ]
    );
}

/// `Cancel` has no modifiers and no click count, as on every backend; nor has
/// a `Move` a count.
fn a_cancelled_press_names_its_button_and_nothing_else() {
    thread_local! {
        static HEARD: RefCell<Vec<PointerEvent>> = const { RefCell::new(Vec::new()) };
    }
    let hidden = Rc::new(RefCell::new(None));
    let hide = hidden.clone();
    let mut driver = driver(App::new().window(Window::new("Pad", move || {
        let off = signal(false);
        *hide.borrow_mut() = Some(off);
        Surface::new()
            .width(200.0)
            .height(100.0)
            .hidden(off)
            .on_pointer_events(PointerMask::ALL, |e| HEARD.with(|h| h.borrow_mut().push(e)))
            .into()
    })));
    let w = WindowId(1);
    make_key(&mut driver, w);
    let button = PointerButton::Primary;
    driver.pointer_down(w, 50.0, 50.0, button).unwrap();
    driver.pointer_move(w, 60.0, 55.0).unwrap();
    hidden.borrow().expect("built").set(true);
    let batch = driver.core().flush();
    driver.apply(batch);
    let heard = HEARD.take();
    let ends: Vec<_> = heard.iter().map(|e| (e.phase, e.click_count)).collect();
    use PointerPhase::{Cancel, Down, Move};
    assert_eq!(ends, [(Down, 1), (Move, 0), (Cancel, 0)]);
    let cancel = heard[2];
    assert_eq!(cancel.button, Some(button));
    assert_eq!(cancel.modifiers, Modifiers::NONE);
}

/// Hiding the pad while it holds the capture cancels it; hiding Tap while
/// it is pressed drops its click, even when it is shown again before the
/// release.
fn hiding_the_capturing_widget_cancels_and_drops_its_click() {
    let mut driver = driver(pad());
    make_key(&mut driver, WindowId(1));
    let (pad, _, tap) = pad_ids(&driver);
    let (x, y) = origin(&driver, pad);
    let w = WindowId(1);
    let hidden = HIDDEN.with(|h| h.borrow().expect("built"));
    driver
        .pointer_down(w, x + 50.0, y + 50.0, PointerButton::Primary)
        .unwrap();
    hidden.set(true);
    let batch = driver.core().flush();
    driver.apply(batch);
    driver
        .pointer_up(w, x + 50.0, y + 50.0, PointerButton::Primary)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(
        take_log(),
        ["pad down primary 50,50", "pad cancel primary 50,50"]
    );

    // Tap moves up into the pad's place while the pad is hidden.
    let (tx, ty) = origin(&driver, tap);
    driver
        .pointer_down(w, tx + 5.0, ty + 5.0, PointerButton::Primary)
        .unwrap();
    driver.apply(vec![aluminium_core::Mutation::SetProp {
        id: tap,
        prop: aluminium_core::Prop::Hidden(true),
    }]);
    driver.apply(vec![aluminium_core::Mutation::SetProp {
        id: tap,
        prop: aluminium_core::Prop::Hidden(false),
    }]);
    driver
        .pointer_up(w, tx + 5.0, ty + 5.0, PointerButton::Primary)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(
        take_log(),
        ["tap down primary 5,5", "tap cancel primary 5,5"]
    );
}

/// A `PRESS`-only capture is not told about drags, so its `Cancel` comes
/// at the last position it was told: where it went down, not where an
/// unreported drag took the pointer.
fn a_press_only_capture_cancels_at_its_last_reported_position() {
    let mut driver = driver(pad());
    make_key(&mut driver, WindowId(1));
    let (_, _, tap) = pad_ids(&driver);
    let (x, y) = origin(&driver, tap);
    let w = WindowId(1);
    driver
        .pointer_down(w, x + 5.0, y + 5.0, PointerButton::Primary)
        .unwrap();
    driver.pointer_move(w, x + 30.0, y + 20.0).unwrap();
    driver.apply(vec![aluminium_core::Mutation::SetProp {
        id: tap,
        prop: aluminium_core::Prop::Hidden(true),
    }]);
    driver
        .pointer_up(w, x + 30.0, y + 20.0, PointerButton::Primary)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(
        take_log(),
        ["tap down primary 5,5", "tap cancel primary 5,5"]
    );
}

/// A clickable surface with `PRESS` reports `Clicked` after the `Up`.
fn clicked_follows_the_up() {
    let mut driver = driver(pad());
    make_key(&mut driver, WindowId(1));
    let (_, _, tap) = pad_ids(&driver);
    let (x, y) = origin(&driver, tap);
    let w = WindowId(1);
    driver
        .pointer_down(w, x + 5.0, y + 5.0, PointerButton::Primary)
        .unwrap();
    driver
        .pointer_up(w, x + 6.0, y + 5.0, PointerButton::Primary)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(
        take_log(),
        ["tap down primary 5,5", "tap up primary 6,5", "tap clicked"]
    );
}

/// `Prop::Cursor` installs a cursor-update tracking area on the widget's
/// view (a native button here, any view can carry one); its update sets
/// the cursor, and a new cursor replaces it.
fn a_cursor_is_set_over_its_widget() {
    take_log();
    let mut driver = driver(App::new().window(Window::new("Cursor", || {
        let cursor = signal(CursorKind::PointingHand);
        CURSOR.with(|c| *c.borrow_mut() = Some(cursor));
        Column::new()
            .padding(20.0)
            .child(Button::new("Link").cursor(CursorKind::PointingHand))
            .child(
                Surface::new()
                    .width(50.0)
                    .height(50.0)
                    .cursor(CursorKind::Crosshair),
            )
            .into()
    })));
    let link = find_text(&driver, "Link");
    let surface = surfaces(&driver)[0];
    assert!(driver
        .cursor(link)
        .is_some_and(|c| c == NSCursor::pointingHandCursor()));
    assert!(driver
        .cursor(surface)
        .is_some_and(|c| c == NSCursor::crosshairCursor()));
    assert!(driver.update_cursor(link));
    assert_eq!(NSCursor::currentCursor(), NSCursor::pointingHandCursor());
    assert!(driver.update_cursor(surface));
    assert_eq!(NSCursor::currentCursor(), NSCursor::crosshairCursor());
    NSCursor::arrowCursor().set();
    driver.pump(SETTLE);
}

thread_local! {
    /// What the tracking view's loop saw: `Some(true)` for the release.
    static TRACKED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

objc2::define_class!(
    /// A native view that handles a press as `NSButton` and `NSSlider` do:
    /// by pulling events in its own loop until the release (here at most
    /// three seconds, so a missing release fails instead of hanging).
    #[unsafe(super(objc2_app_kit::NSView))]
    #[thread_kind = MainThreadOnly]
    struct TrackingView;

    impl TrackingView {
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &objc2_app_kit::NSEvent) {
            use objc2_app_kit::{NSEventMask, NSEventTrackingRunLoopMode, NSEventType};
            let window = self.window().expect("in a window");
            let deadline = objc2_foundation::NSDate::dateWithTimeIntervalSinceNow(3.0);
            loop {
                // SAFETY: the mode is an immutable NSString constant
                // exported by AppKit.
                let event = window.nextEventMatchingMask_untilDate_inMode_dequeue(
                    NSEventMask::LeftMouseUp | NSEventMask::LeftMouseDragged,
                    Some(&deadline),
                    unsafe { NSEventTrackingRunLoopMode },
                    true,
                );
                match event {
                    None => {
                        TRACKED.set(Some(false));
                        return;
                    }
                    Some(event) if event.r#type() == NSEventType::LeftMouseUp => {
                        TRACKED.set(Some(true));
                        return;
                    }
                    Some(_) => {}
                }
            }
        }
    }
);

/// A press on a native view that tracks the mouse in its own loop (as a
/// button does) ends: the driver releases it inside that loop, rather than
/// waiting there forever for the release it sends after the press, and the
/// pointer is free for the next press.
fn a_press_on_a_view_that_tracks_the_mouse_is_released_in_its_loop() {
    let mut driver = driver(pad());
    let window = make_key(&mut driver, WindowId(1));
    let mtm = MainThreadMarker::new().expect("main thread");
    let content = window.contentView().expect("content view");
    let size = content.frame().size;
    // SAFETY: `init` on a freshly allocated plain NSView subclass.
    let tracker: objc2::rc::Retained<TrackingView> = unsafe {
        objc2::msg_send![
            TrackingView::alloc(mtm),
            initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), size)
        ]
    };
    content.addSubview(&tracker);
    // The tracker covers the content, above the app's views.
    let y = 10.0;
    TRACKED.set(None);
    driver
        .pointer_down(WindowId(1), 10.0, y, PointerButton::Primary)
        .unwrap();
    assert_eq!(
        TRACKED.get(),
        Some(true),
        "the tracking loop never saw the release"
    );
    driver
        .pointer_up(WindowId(1), 10.0, y, PointerButton::Primary)
        .unwrap();
    tracker.removeFromSuperview();
    driver.pump(SETTLE);
    take_log();
    let (pad, _, _) = pad_ids(&driver);
    let (x, py) = origin(&driver, pad);
    driver
        .pointer_down(WindowId(1), x + 5.0, py + 5.0, PointerButton::Primary)
        .unwrap();
    driver
        .pointer_up(WindowId(1), x + 5.0, py + 5.0, PointerButton::Primary)
        .unwrap();
    driver.pump(SETTLE);
    let log = take_log();
    assert!(
        log.iter().any(|e| e.starts_with("pad down"))
            && log.iter().any(|e| e.starts_with("pad up")),
        "the next press: {log:?}"
    );
}

/// `MacosTestDriver::wheel`: the scroll view under the pointer scrolls, by
/// its own handling of the event, down and back up, and no other does.
fn the_wheel_scrolls_the_view_under_the_pointer() {
    let rows = || {
        (0..40).fold(Column::new(), |column, n| {
            column.child(Text::new(format!("Row {n}")))
        })
    };
    let app = App::new().window(
        Window::new("Wheel", move || {
            Column::new()
                .child(Scroll::new(rows()).height(120.0))
                .child(Scroll::new(rows()).height(120.0))
                .child(Text::new("Below"))
                .into()
        })
        .size(300.0, 300.0),
    );
    let mut driver = driver(app);
    let window = WindowId(1);
    driver.window(window).unwrap().orderFront(None);
    driver.pump(SETTLE);
    let scrolls: Vec<WidgetId> = driver
        .widget_ids()
        .into_iter()
        .filter(|&id| {
            driver
                .snapshot(id)
                .is_some_and(|s| s.kind == WidgetKind::Scroll)
        })
        .collect();
    let offsets = |driver: &MacosTestDriver| -> Vec<f64> {
        scrolls
            .iter()
            .map(|&id| {
                let view = driver.view(id).unwrap();
                let scroll = view.downcast::<objc2_app_kit::NSScrollView>().unwrap();
                scroll.documentVisibleRect().origin.y
            })
            .collect()
    };
    assert_eq!(offsets(&driver), [0.0, 0.0]);
    let (x, y) = origin(&driver, scrolls[1]);
    let over = (x + 50.0, y + 60.0);
    driver.wheel(window, over, -3).unwrap();
    let down = offsets(&driver);
    assert_eq!(down[0], 0.0, "not the other one");
    assert!(down[1] > 20.0, "scrolled down: {down:?}");
    driver.wheel(window, over, 1).unwrap();
    let up = offsets(&driver);
    assert!(
        0.0 < up[1] && up[1] < down[1],
        "back up: {up:?} from {down:?}"
    );
    driver.wheel(window, over, 20).unwrap();
    assert_eq!(offsets(&driver), [0.0, 0.0], "to the start and no further");
    let (x, y) = origin(&driver, find_text(&driver, "Below"));
    driver.wheel(window, (x + 5.0, y + 5.0), -3).unwrap();
    assert_eq!(offsets(&driver), [0.0, 0.0], "over neither");
    assert!(
        driver.wheel(WindowId(9), over, 1).is_err(),
        "no such window"
    );
}
