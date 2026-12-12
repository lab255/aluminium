//! Native tests for the drawing and interaction primitives: images,
//! surfaces drawn with Direct2D, shapes, pointer events and cursors.

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    CursorKind, Event, Modifiers, PointerButton, PointerEvent, PointerMask, PointerPhase, Rect,
    WidgetKind, WindowId,
};

use super::tests::{nth, screen_rect, serial, start, window, SETTLE};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::GetCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursor, LoadCursorW, SendMessageW, HCURSOR, HTCLIENT, IDC_HAND, WM_MOUSEMOVE, WM_SETCURSOR,
};

/// A bitmap STATIC resizes itself to its bitmap unless told not to; an
/// image whose file is missing has none, and used to end up 0x0.
#[test]
fn an_image_that_fails_to_load_keeps_its_frame() {
    let _serial = serial();
    let driver = start(
        App::new().window(
            Window::new("Images", || {
                Column::new()
                    .padding(16.0)
                    .child(Image::new("does-not-exist.png").width(64.0).height(48.0))
                    .into()
            })
            .size(200.0, 120.0),
        ),
    );
    let image = nth(&driver, WidgetKind::Image, 0);
    let frame = driver
        .snapshot(image)
        .expect("the image has a control")
        .frame;
    assert_eq!(frame, Rect::new(16.0, 16.0, 64.0, 48.0));
    let rect = screen_rect(driver.hwnd(image).unwrap());
    assert!(rect.right > rect.left && rect.bottom > rect.top, "{rect:?}");
}

// ---- Pointer events ----------------------------------------------------------

/// The pointer events the backend reported, in order.
fn pointer_events(events: &[Event]) -> Vec<PointerEvent> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Pointer(p) => Some(*p),
            _ => None,
        })
        .collect()
}

/// `(phase, button, x, y, click_count)`, positions rounded to whole points
/// (the device-pixel round trip at a fractional scale is not exact).
type Summary = (PointerPhase, Option<PointerButton>, i32, i32, u32);

fn summary(events: &[PointerEvent]) -> Vec<Summary> {
    events
        .iter()
        .map(|p| {
            (
                p.phase,
                p.button,
                p.x.round() as i32,
                p.y.round() as i32,
                p.click_count,
            )
        })
        .collect()
}

const W: WindowId = WindowId(1);
const P: Option<PointerButton> = Some(PointerButton::Primary);

/// A 100x100 pressable surface at (20, 20) in the test window.
fn pad(mask: PointerMask) -> App {
    window(move || {
        Column::new()
            .padding(20.0)
            .child(
                Surface::new()
                    .width(100.0)
                    .height(100.0)
                    .on_pointer_events(mask, |_| {}),
            )
            .into()
    })
}

#[test]
fn a_press_captures_the_pointer_until_its_release_wherever_it_moves() {
    let _serial = serial();
    let mut driver = start(pad(PointerMask::PRESS | PointerMask::DRAG));
    driver
        .pointer_down(W, (60.0, 60.0), PointerButton::Primary, Modifiers::SHIFT)
        .unwrap();
    // Out of the surface, then out of the window: still the surface's.
    driver
        .pointer_move(W, (240.0, 160.0), Modifiers::NONE)
        .unwrap();
    driver
        .pointer_move(W, (-8.0, -8.0), Modifiers::NONE)
        .unwrap();
    driver
        .pointer_up(W, (-8.0, -8.0), PointerButton::Primary, Modifiers::NONE)
        .unwrap();
    let events = pointer_events(&driver.take_events());
    assert_eq!(
        summary(&events),
        vec![
            (PointerPhase::Down, P, 40, 40, 1),
            (PointerPhase::Move, P, 220, 140, 0),
            (PointerPhase::Move, P, -28, -28, 0),
            (PointerPhase::Up, P, -28, -28, 1),
        ]
    );
    assert_eq!(events[0].modifiers, Modifiers::SHIFT);
    // SAFETY: plain query.
    assert!(
        unsafe { GetCapture() }.0.is_null(),
        "the release left the capture held"
    );
}

#[test]
fn without_drag_a_capture_reports_no_moves_and_another_button_is_ignored() {
    let _serial = serial();
    let mut driver = start(pad(PointerMask::PRESS));
    driver
        .pointer_down(W, (40.0, 40.0), PointerButton::Primary, Modifiers::NONE)
        .unwrap();
    driver
        .pointer_move(W, (80.0, 80.0), Modifiers::NONE)
        .unwrap();
    driver
        .pointer_down(W, (80.0, 80.0), PointerButton::Secondary, Modifiers::NONE)
        .unwrap();
    driver
        .pointer_up(W, (80.0, 80.0), PointerButton::Secondary, Modifiers::NONE)
        .unwrap();
    driver
        .pointer_up(W, (80.0, 80.0), PointerButton::Primary, Modifiers::NONE)
        .unwrap();
    assert_eq!(
        summary(&pointer_events(&driver.take_events())),
        vec![
            (PointerPhase::Down, P, 20, 20, 1),
            (PointerPhase::Up, P, 60, 60, 1),
        ]
    );
}

#[test]
fn quick_presses_in_place_count_clicks_and_other_buttons_report_theirs() {
    let _serial = serial();
    let mut driver = start(pad(PointerMask::PRESS));
    for _ in 0..2 {
        driver
            .pointer_down(W, (40.0, 40.0), PointerButton::Primary, Modifiers::NONE)
            .unwrap();
        driver
            .pointer_up(W, (40.0, 40.0), PointerButton::Primary, Modifiers::NONE)
            .unwrap();
    }
    driver
        .pointer_down(W, (40.0, 40.0), PointerButton::Middle, Modifiers::NONE)
        .unwrap();
    driver
        .pointer_up(W, (40.0, 40.0), PointerButton::Middle, Modifiers::NONE)
        .unwrap();
    let m = Some(PointerButton::Middle);
    assert_eq!(
        summary(&pointer_events(&driver.take_events())),
        vec![
            (PointerPhase::Down, P, 20, 20, 1),
            (PointerPhase::Up, P, 20, 20, 1),
            (PointerPhase::Down, P, 20, 20, 2),
            (PointerPhase::Up, P, 20, 20, 2),
            (PointerPhase::Down, m, 20, 20, 1),
            (PointerPhase::Up, m, 20, 20, 1),
        ]
    );
}

#[test]
fn hover_reports_moves_only_while_no_button_is_down() {
    let _serial = serial();
    let mut driver = start(pad(PointerMask::HOVER));
    driver
        .pointer_move(W, (40.0, 48.0), Modifiers::NONE)
        .unwrap();
    // A press on the window's background, dragged over the surface.
    driver
        .pointer_down(W, (200.0, 200.0), PointerButton::Primary, Modifiers::NONE)
        .unwrap();
    driver
        .pointer_move(W, (60.0, 60.0), Modifiers::NONE)
        .unwrap();
    driver
        .pointer_up(W, (60.0, 60.0), PointerButton::Primary, Modifiers::NONE)
        .unwrap();
    driver
        .pointer_move(W, (64.0, 60.0), Modifiers::NONE)
        .unwrap();
    assert_eq!(
        summary(&pointer_events(&driver.take_events())),
        vec![
            (PointerPhase::Move, None, 20, 28, 0),
            (PointerPhase::Move, None, 44, 40, 0),
        ]
    );
}

#[test]
fn losing_the_capture_cancels_at_the_last_position_and_no_up_follows() {
    let _serial = serial();
    let mut driver = start(pad(PointerMask::PRESS | PointerMask::DRAG));
    driver
        .pointer_down(W, (40.0, 40.0), PointerButton::Primary, Modifiers::NONE)
        .unwrap();
    driver
        .pointer_move(W, (52.0, 44.0), Modifiers::NONE)
        .unwrap();
    driver.cancel_pointer();
    let _ = driver.pointer_up(W, (52.0, 44.0), PointerButton::Primary, Modifiers::NONE);
    assert_eq!(
        summary(&pointer_events(&driver.take_events())),
        vec![
            (PointerPhase::Down, P, 20, 20, 1),
            (PointerPhase::Move, P, 32, 24, 0),
            (PointerPhase::Cancel, P, 32, 24, 0),
        ]
    );
}

#[test]
fn hiding_the_pressed_surface_cancels_and_never_clicks() {
    let _serial = serial();
    let hidden = signal(false);
    let clicks = signal(0u32);
    let mut driver = start(window(move || {
        Column::new()
            .padding(20.0)
            .child(
                Surface::new()
                    .width(100.0)
                    .height(100.0)
                    .hidden(move || hidden.get())
                    .on_click(move || clicks.update(|n| *n += 1))
                    .on_pointer(move |e| {
                        if e.phase == PointerPhase::Down {
                            hidden.set(true);
                        }
                    }),
            )
            .into()
    }));
    driver
        .pointer_down(W, (40.0, 40.0), PointerButton::Primary, Modifiers::NONE)
        .unwrap();
    hidden.set(false);
    driver.pump(SETTLE);
    let _ = driver.pointer_up(W, (40.0, 40.0), PointerButton::Primary, Modifiers::NONE);
    let events = driver.take_events();
    assert_eq!(
        summary(&pointer_events(&events)),
        vec![
            (PointerPhase::Down, P, 20, 20, 1),
            (PointerPhase::Cancel, P, 20, 20, 0),
        ]
    );
    assert!(
        !events.iter().any(|e| matches!(e, Event::Clicked { .. })),
        "{events:?}"
    );
    assert_eq!(clicks.get(), 0);
}

#[test]
fn a_clickable_pressable_surface_reports_the_up_then_the_click() {
    let _serial = serial();
    let mut driver = start(window(|| {
        Column::new()
            .padding(20.0)
            .child(
                Surface::new()
                    .width(100.0)
                    .height(100.0)
                    .on_click(|| {})
                    .on_pointer(|_| {}),
            )
            .into()
    }));
    let surface = nth(&driver, WidgetKind::Surface, 0);
    driver
        .pointer_down(W, (40.0, 40.0), PointerButton::Primary, Modifiers::NONE)
        .unwrap();
    driver
        .pointer_up(W, (44.0, 40.0), PointerButton::Primary, Modifiers::NONE)
        .unwrap();
    let order: Vec<&str> = driver
        .take_events()
        .iter()
        .filter_map(|e| match e {
            Event::Pointer(p) if p.phase == PointerPhase::Down => Some("down"),
            Event::Pointer(p) if p.phase == PointerPhase::Up => Some("up"),
            Event::Clicked { id } if *id == surface => Some("clicked"),
            _ => None,
        })
        .collect();
    assert_eq!(order, ["down", "up", "clicked"]);
}

/// A surface that takes no pointer input lets a press through to the
/// pressable surface beneath it.
#[test]
fn an_inert_surface_lets_presses_through_to_what_is_beneath() {
    let _serial = serial();
    let mut driver = start(window(|| {
        Column::new()
            .padding(20.0)
            .child(
                Surface::new()
                    .width(160.0)
                    .height(120.0)
                    .padding(20.0)
                    .on_pointer(|_| {})
                    .child(Surface::new().width(80.0).height(60.0)),
            )
            .into()
    }));
    let outer = nth(&driver, WidgetKind::Surface, 0);
    // Inside the inner surface, 10 points into it.
    driver
        .pointer_down(W, (50.0, 50.0), PointerButton::Primary, Modifiers::NONE)
        .unwrap();
    driver
        .pointer_up(W, (50.0, 50.0), PointerButton::Primary, Modifiers::NONE)
        .unwrap();
    let events = pointer_events(&driver.take_events());
    assert_eq!(
        summary(&events),
        vec![
            (PointerPhase::Down, P, 30, 30, 1),
            (PointerPhase::Up, P, 30, 30, 1),
        ]
    );
    assert!(events.iter().all(|e| e.id == outer), "{events:?}");
}

/// `WM_SETCURSOR` for a label inside a surface with a cursor travels up
/// the default procedures to the top-level window, which shows the
/// surface's cursor; a button with `Default` keeps its own.
#[test]
fn the_nearest_widget_cursor_shows_over_it_and_its_content() {
    let _serial = serial();
    let mut driver = start(window(|| {
        Column::new()
            .padding(20.0)
            .gap(10.0)
            .child(
                Surface::new()
                    .padding(10.0)
                    .cursor(CursorKind::PointingHand)
                    .child(Text::new("Link")),
            )
            .child(Button::new("Plain").cursor(CursorKind::Default))
            .child(Text::new("Nothing set"))
            .into()
    }));
    let label = nth(&driver, WidgetKind::Label, 0);
    let button = nth(&driver, WidgetKind::Button, 0);
    let plain = nth(&driver, WidgetKind::Label, 1);
    let set_cursor_on = |hwnd: HWND| -> (bool, HCURSOR) {
        // SAFETY: a message to a live window of this thread; plain query.
        unsafe {
            let handled = SendMessageW(
                hwnd,
                WM_SETCURSOR,
                Some(WPARAM(hwnd.0 as usize)),
                Some(LPARAM((WM_MOUSEMOVE << 16 | HTCLIENT) as isize)),
            );
            (handled.0 != 0, GetCursor())
        }
    };
    // SAFETY: stock cursor id.
    let hand = unsafe { LoadCursorW(None, IDC_HAND) }.unwrap();
    let (handled, cursor) = set_cursor_on(driver.hwnd(label).unwrap());
    assert!(handled, "the label's WM_SETCURSOR went unanswered");
    assert_eq!(cursor, hand);
    let (_, cursor) = set_cursor_on(driver.hwnd(button).unwrap());
    assert_ne!(cursor, hand, "the button showed the surface's cursor");
    let (handled, _) = set_cursor_on(driver.hwnd(plain).unwrap());
    assert!(!handled, "a label with no cursor set changed it");

    // The same, found by hit testing at points in the surface (its frame
    // is the window's coordinates) and beside it.
    let surface = nth(&driver, WidgetKind::Surface, 0);
    let frame = driver.snapshot(surface).unwrap().frame;
    let at = (frame.x + frame.width / 2.0, frame.y + frame.height / 2.0);
    assert_eq!(driver.cursor_at(W, at), Some(CursorKind::PointingHand));
    assert_eq!(driver.cursor_at(W, (4.0, 4.0)), None);
}
