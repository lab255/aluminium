//! Native tests for the drawing and interaction primitives: images,
//! surfaces drawn with Direct2D, shapes, pointer events and cursors.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    CornerRadii, CursorKind, Event, Modifiers, PathCommand, PointerButton, PointerEvent,
    PointerMask, PointerPhase, Rect, Rgba, Shadow, ShapePath, Size, Stroke, WidgetId, WidgetKind,
    WindowId,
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

/// A press on a surface inside a draggable one goes through it, focusable
/// or not, unless it takes the pointer itself (BACKEND_CONTRACT.md, "Hit testing"), and
/// the focus it takes stays with it.
#[test]
fn a_press_goes_through_a_focusable_surface_that_takes_none() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let part = || Surface::new().width(60.0).height(60.0);
        Surface::new()
            .focusable(true)
            .on_pointer_events(PointerMask::PRESS | PointerMask::DRAG, |_| {})
            .child(
                Row::new()
                    .child(part())
                    .child(part().focusable(true))
                    .child(part().focusable(true).on_click(|| {}))
                    .child(part().on_pointer_events(PointerMask::HOVER, |_| {})),
            )
            .into()
    }));
    let [pad, _plain, focusable, clickable] =
        [0, 1, 2, 3].map(|n| nth(&driver, WidgetKind::Surface, n));
    let through = |x| {
        vec![
            (PointerPhase::Down, P, x, 30, 1),
            (PointerPhase::Move, P, x + 100, 90, 0),
            (PointerPhase::Up, P, x + 100, 90, 1),
        ]
    };
    for (x, expected, focus) in [
        (30, through(30), None),
        (90, through(90), Some(focusable)),
        (150, vec![], Some(clickable)),
        (210, vec![], None),
    ] {
        driver.take_events();
        let (at, to) = ((x as f32, 30.0), ((x + 100) as f32, 90.0));
        let (left, none) = (PointerButton::Primary, Modifiers::NONE);
        driver.pointer_down(W, at, left, none).unwrap();
        driver.pointer_move(W, to, none).unwrap();
        driver.pointer_up(W, to, left, none).unwrap();
        let events = pointer_events(&driver.take_events());
        assert_eq!(summary(&events), expected, "pressed at {x}");
        assert!(events.iter().all(|e| e.id == pad), "pressed at {x}");
        if focus.is_some() {
            assert_eq!(driver.focused(), focus, "pressed at {x}");
        }
        // SAFETY: plain query.
        assert!(unsafe { GetCapture() }.0.is_null(), "still captured: {x}");
    }
}

/// A surface that takes no press (only the focus, or no input at all with a
/// tooltip or a cursor) over a clickable sibling, in a surface that takes
/// presses: the press is the sibling's, which lies between them, and where
/// the sibling does not reach, the outer surface's. Checked against the
/// reference.
#[test]
fn a_press_goes_through_to_the_sibling_beneath_before_what_they_are_in() {
    goes_to_the_sibling_beneath("focus", |s| s.focusable(true).a11y_label("Over"), true);
}

#[test]
fn a_press_on_a_tooltip_or_cursor_reaches_the_sibling_beneath_first() {
    goes_to_the_sibling_beneath("tooltip", |s| s.tooltip("hint"), false);
    goes_to_the_sibling_beneath("cursor", |s| s.cursor(CursorKind::PointingHand), false);
}

fn goes_to_the_sibling_beneath(what: &str, top: fn(Surface) -> Surface, focuses: bool) {
    let app = move || {
        window(move || {
            let part = |width: f32| Surface::new().width(width).height(60.0);
            let up = Edges {
                top: -60.0,
                ..Edges::default()
            };
            Surface::new()
                .on_pointer_events(PointerMask::PRESS, |_| {})
                .child(part(60.0).on_click(|| {}))
                .child(top(part(120.0).margin(up)))
                .into()
        })
    };
    let _serial = serial();
    let mut driver = start(app());
    let [pad, sibling, over] = [0, 1, 2].map(|n| nth(&driver, WidgetKind::Surface, n));
    let reference = aluminium_core::headless::HeadlessUi::new(app());
    for (x, target) in [(30.0, sibling), (90.0, pad)] {
        assert_eq!(
            reference.hit_test(W, x, 30.0),
            Some(target),
            "{what} at {x}"
        );
        driver.take_events();
        let (left, none) = (PointerButton::Primary, Modifiers::NONE);
        driver.pointer_down(W, (x, 30.0), left, none).unwrap();
        driver.pointer_up(W, (x, 30.0), left, none).unwrap();
        let events = driver.take_events();
        let clicked = events
            .iter()
            .any(|e| matches!(e, Event::Clicked { id } if *id == sibling));
        assert_eq!(clicked, target == sibling, "{what} at {x}: {events:?}");
        let pressed = !pointer_events(&events).is_empty();
        assert_eq!(pressed, target == pad, "{what} at {x}: {events:?}");
        if focuses {
            assert_eq!(driver.focused(), Some(over), "{what} at {x}");
        }
    }
}

/// A disabled widget beneath takes the press that goes through to it, as
/// the reference's hit test names it, and nothing comes of it: no `Down`,
/// no capture, and nothing further down hears it. So does one inside a
/// disabled surface. Enabled again, it has its presses.
#[test]
fn a_press_that_goes_through_ends_at_a_disabled_widget() {
    use aluminium_core::protocol::{Mutation, Prop};
    type Top = (&'static str, fn(Surface) -> Surface);
    let tops: [Top; 2] = [
        ("focus", |s| s.focusable(true)),
        ("tooltip", |s| s.tooltip("hint")),
    ];
    let _serial = serial();
    for (what, top) in tops {
        let app = move || {
            window(move || {
                let part = || Surface::new().width(60.0).height(60.0);
                let up = Edges {
                    top: -60.0,
                    ..Edges::default()
                };
                let target = part()
                    .on_pointer_events(PointerMask::PRESS, |_| {})
                    .on_click(|| {});
                Surface::new()
                    .on_pointer_events(PointerMask::PRESS, |_| {})
                    .child(part().child(target))
                    .child(top(part().margin(up)))
                    .into()
            })
        };
        let mut driver = start(app());
        let [holder, target] = [1, 2].map(|n| nth(&driver, WidgetKind::Surface, n));
        let reference = aluminium_core::headless::HeadlessUi::new(app());
        assert_eq!(reference.hit_test(W, 30.0, 30.0), Some(target), "{what}");
        for (disabled, on) in [(target, false), (target, true), (holder, false)] {
            driver
                .apply_mutations(vec![Mutation::SetProp {
                    id: disabled,
                    prop: Prop::Enabled(on),
                }])
                .unwrap();
            driver.pump(SETTLE);
            driver.take_events();
            let (left, none) = (PointerButton::Primary, Modifiers::NONE);
            driver.pointer_down(W, (30.0, 30.0), left, none).unwrap();
            // SAFETY: plain query.
            let captured = !unsafe { GetCapture() }.0.is_null();
            driver.pointer_up(W, (30.0, 30.0), left, none).unwrap();
            let events = driver.take_events();
            let heard: Vec<WidgetId> = events
                .iter()
                .filter_map(|e| match e {
                    Event::Pointer(p) => Some(p.id),
                    Event::Clicked { id } => Some(*id),
                    _ => None,
                })
                .collect();
            let expected = if on { vec![target; 3] } else { vec![] };
            let case = format!("{what}, {disabled:?} enabled: {on}: {events:?}");
            assert_eq!(heard, expected, "{case}");
            assert_eq!(captured, on, "{case}");
        }
    }
}

/// What the `Up`'s handler does to the surface it was on decides whether
/// there is a click, as in the reference: only on a surface that is still
/// under the pointer.
#[test]
fn a_surface_that_goes_away_on_the_up_is_not_clicked() {
    use std::{cell::Cell, rc::Rc};
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Then {
        Stays,
        Moves,
        Hides,
        Ends,
    }
    let _serial = serial();
    for then in [Then::Stays, Then::Moves, Then::Hides, Then::Ends] {
        let app = |clicks: Rc<Cell<u32>>| {
            window(move || {
                let up = signal(false);
                let now = move |what: Then| up.get() && then == what;
                let clicks = clicks.clone();
                let pad = move || {
                    let clicks = clicks.clone();
                    Surface::new()
                        .width(60.0)
                        .height(60.0)
                        .on_pointer_events(PointerMask::PRESS, move |e| {
                            if e.phase == PointerPhase::Up {
                                up.set(true);
                            }
                        })
                        .on_click(move || clicks.set(clicks.get() + 1))
                        .hidden(move || now(Then::Hides))
                        .into()
                };
                Column::new()
                    .child(
                        Surface::new()
                            .width(20.0)
                            .height(100.0)
                            .hidden(move || !now(Then::Moves)),
                    )
                    .child(show(move || !now(Then::Ends), pad))
                    .into()
            })
        };
        let expected = u32::from(then == Then::Stays);
        let clicks = Rc::new(Cell::new(0));
        let mut reference = aluminium_core::headless::HeadlessUi::new(app(clicks.clone()));
        let left = PointerButton::Primary;
        assert!(reference.pointer_down(W, 30.0, 30.0, left).is_some());
        reference.pointer_up(W, 30.0, 30.0, left);
        assert_eq!(clicks.get(), expected, "{then:?} in the reference");

        let clicks = Rc::new(Cell::new(0));
        let mut driver = start(app(clicks.clone()));
        let none = Modifiers::NONE;
        driver.pointer_down(W, (30.0, 30.0), left, none).unwrap();
        driver.pointer_up(W, (30.0, 30.0), left, none).unwrap();
        let events = driver.take_events();
        let phases: Vec<_> = pointer_events(&events).iter().map(|e| e.phase).collect();
        assert_eq!(phases, [PointerPhase::Down, PointerPhase::Up], "{then:?}");
        assert_eq!(clicks.get(), expected, "{then:?}: {events:?}");
    }
}

/// A right click inside a surface that takes presses opens the nearest
/// context menu under the pointer: the pressed surface's own, or that of one
/// between it and the surface the press goes to, which hears it as well.
#[test]
fn a_right_press_that_goes_through_still_opens_the_nearest_context_menu() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let part = || Surface::new().width(60.0).height(60.0);
        let menu = || Menu::new("").item(MenuItem::new("Open", || {}));
        Surface::new()
            .on_pointer_events(PointerMask::PRESS, |_| {})
            .context_menu(menu)
            .child(
                Row::new()
                    .child(part().focusable(true).context_menu(menu))
                    .child(
                        part()
                            .context_menu(menu)
                            .child(part().focusable(true).a11y_label("Inner")),
                    )
                    .child(part().focusable(true)),
            )
            .into()
    }));
    let [pad, own, between, inner, bare] =
        [0, 1, 2, 3, 4].map(|n| nth(&driver, WidgetKind::Surface, n));
    for (pressed, owner) in [(own, own), (inner, between), (bare, pad)] {
        driver.take_events();
        driver.respond_to_next_context_menu(None);
        BackendTestDriver::secondary_click(&mut driver, pressed, 30.0, 30.0).unwrap();
        driver.pump(SETTLE * 4);
        let events = driver.take_events();
        let menus: Vec<WidgetId> = events
            .iter()
            .filter_map(|e| match e {
                Event::ContextMenuRequested { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
        assert_eq!(menus, [owner], "{events:?}");
        let phases: Vec<_> = pointer_events(&events)
            .iter()
            .map(|e| (e.id, e.phase))
            .collect();
        assert_eq!(
            phases,
            [(pad, PointerPhase::Down), (pad, PointerPhase::Up)],
            "{events:?}"
        );
        // SAFETY: plain query.
        assert!(unsafe { GetCapture() }.0.is_null(), "still captured");
    }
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

/// The hosted runner's real cursor moving under the window, or the move
/// Windows generates itself for `SetCursorPos`, used to add a `Move` the
/// scripted sequence never made (6 events for 4, Moves at (-6, -6)). The
/// driver delivers only the moves it posted once it drives the pointer.
#[test]
fn a_real_cursor_move_during_a_scripted_press_is_not_reported() {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;
    let _serial = serial();
    let mut driver = start(pad(PointerMask::PRESS
        | PointerMask::DRAG
        | PointerMask::HOVER));
    driver
        .pointer_down(W, (40.0, 40.0), PointerButton::Primary, Modifiers::NONE)
        .unwrap();
    // The real cursor moves elsewhere over the surface, outside the
    // driver's sequence, as a person or the runner's desktop would move it.
    let root = driver.window_hwnd(W).unwrap();
    let scale = driver.window_scale(W);
    let mut real = POINT {
        x: (90.0 * scale) as i32,
        y: (90.0 * scale) as i32,
    };
    // SAFETY: plain coordinate conversion and cursor call.
    unsafe {
        let _ = ClientToScreen(root, &mut real);
        let _ = SetCursorPos(real.x, real.y);
    }
    driver.pump(SETTLE);
    driver
        .pointer_up(W, (40.0, 40.0), PointerButton::Primary, Modifiers::NONE)
        .unwrap();
    // And with no button down (hover), likewise.
    // SAFETY: as above.
    unsafe {
        let _ = SetCursorPos(real.x - 10, real.y - 10);
    }
    driver.pump(SETTLE);
    assert_eq!(
        summary(&pointer_events(&driver.take_events())),
        vec![
            (PointerPhase::Down, P, 20, 20, 1),
            (PointerPhase::Up, P, 20, 20, 1),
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
    presses_reach_the_parent_through(|s| s);
}

/// A tooltip or a cursor is no pointer handler: the child still hands
/// presses to its parent.
#[test]
fn a_surface_with_only_a_tooltip_or_cursor_lets_presses_through() {
    presses_reach_the_parent_through(|s| s.tooltip("help"));
    presses_reach_the_parent_through(|s| s.cursor(CursorKind::PointingHand));
}

fn presses_reach_the_parent_through(inner: fn(Surface) -> Surface) {
    let _serial = serial();
    let mut driver = start(window(move || {
        Column::new()
            .padding(20.0)
            .child(
                Surface::new()
                    .width(160.0)
                    .height(120.0)
                    .padding(20.0)
                    .on_pointer(|_| {})
                    .child(inner(Surface::new().width(80.0).height(60.0))),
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

// ---- Drawing ---------------------------------------------------------------------

/// The client area of `hwnd` as the compositor shows it (`PrintWindow`
/// with `PW_RENDERFULLCONTENT`, which includes layered children), as
/// `(width, pixels)` of 0x00RRGGBB, rows top-down.
pub(super) fn capture(hwnd: HWND) -> (i32, i32, Vec<u32>) {
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
    let mut rect = Default::default();
    // SAFETY: GDI objects created here are released here; bits points into
    // the DIB, alive until it is deleted, and is read before that.
    unsafe {
        let _ = GetClientRect(hwnd, &mut rect);
        let (w, h) = (rect.right, rect.bottom);
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let dib = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        let old = SelectObject(dc, dib.into());
        // PW_CLIENTONLY | PW_RENDERFULLCONTENT
        let _ = PrintWindow(hwnd, dc, PRINT_WINDOW_FLAGS(0x1 | 0x2));
        let pixels = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize)
            .iter()
            .map(|p| p & 0x00FF_FFFF)
            .collect();
        SelectObject(dc, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        (w, h, pixels)
    }
}

/// The pixel at logical point `(x, y)` of `window`'s client area.
fn pixel(driver: &super::driver::Win32TestDriver, (x, y): (f32, f32)) -> u32 {
    let hwnd = driver.window_hwnd(W).unwrap();
    let scale = driver.window_scale(W);
    let (w, h, pixels) = capture(hwnd);
    let (px, py) = ((x * scale) as i32, (y * scale) as i32);
    assert!(
        px >= 0 && py >= 0 && px < w && py < h,
        "({x}, {y}) is outside"
    );
    pixels[(py * w + px) as usize]
}

fn rgb(c: u32) -> (u8, u8, u8) {
    ((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// Whether `c` is within 24 per channel of `(r, g, b)`.
fn near(c: u32, (r, g, b): (u8, u8, u8)) -> bool {
    let (cr, cg, cb) = rgb(c);
    [(cr, r), (cg, g), (cb, b)]
        .iter()
        .all(|(a, b)| a.abs_diff(*b) <= 24)
}

const RED: (u8, u8, u8) = (220, 30, 30);

fn red() -> Rgba {
    Rgba::rgb(RED.0, RED.1, RED.2)
}

/// A rounded surface paints its fill inside the corners and its parent's
/// colour outside them (antialiased by Direct2D).
#[test]
fn a_rounded_surface_shows_its_parent_in_the_corners() {
    let _serial = serial();
    let driver = start(window(|| {
        Column::new()
            .padding(20.0)
            .child(
                Surface::new()
                    .width(120.0)
                    .height(80.0)
                    .background(red())
                    .corner_radius(24.0),
            )
            .into()
    }));
    let face = pixel(&driver, (4.0, 4.0));
    assert!(
        near(pixel(&driver, (80.0, 60.0)), RED),
        "the middle is not red"
    );
    // Just inside the top-left corner's bounding square: outside the arc.
    let corner = pixel(&driver, (21.0, 21.0));
    assert!(
        !near(corner, RED),
        "the corner is filled: {:?}",
        rgb(corner)
    );
    assert_eq!(corner, face, "the corner is not the window's colour");
    // On the straight top edge, past the radius: filled.
    assert!(near(pixel(&driver, (80.0, 21.0)), RED));
    // Antialiased: in the corner's bounding square, where the arc runs,
    // some pixel is partly covered (strictly between the window's colour
    // and the fill), which an aliased edge never shows. The window's
    // colour and the fill differ most in green.
    let hwnd = driver.window_hwnd(W).unwrap();
    let scale = driver.window_scale(W);
    let (w, _, pixels) = capture(hwnd);
    let (_, face_g, _) = rgb(face);
    let (lo, hi) = (face_g.min(RED.1), face_g.max(RED.1));
    let span = (20.0 * scale) as i32..(44.0 * scale) as i32;
    let partial = span
        .clone()
        .flat_map(|y| span.clone().map(move |x| (x, y)))
        .map(|(x, y)| rgb(pixels[(y * w + x) as usize]))
        .find(|&(_, g, _)| i32::from(g) > i32::from(lo) + 24 && i32::from(g) + 24 < i32::from(hi));
    assert!(
        partial.is_some(),
        "no partly covered pixel on the corner's edge"
    );
}

/// Per-corner radii: only the rounded corners show the parent.
#[test]
fn corner_radii_round_only_their_corners() {
    let _serial = serial();
    let driver = start(window(|| {
        Column::new()
            .padding(20.0)
            .child(
                Surface::new()
                    .width(120.0)
                    .height(80.0)
                    .background(red())
                    .corner_radii(CornerRadii::new(0.0, 30.0, 0.0, 30.0)),
            )
            .into()
    }));
    assert!(
        near(pixel(&driver, (21.0, 21.0)), RED),
        "top-left is square"
    );
    assert!(
        !near(pixel(&driver, (138.0, 21.0)), RED),
        "top-right is round"
    );
    assert!(
        near(pixel(&driver, (138.0, 98.0)), RED),
        "bottom-right is square"
    );
    assert!(
        !near(pixel(&driver, (21.0, 98.0)), RED),
        "bottom-left is round"
    );
}

/// The parent draws a child surface's shadow outside the child's bounds,
/// offset as asked; hiding the surface takes the shadow away.
#[test]
fn a_surface_shadow_is_drawn_outside_it_and_goes_when_it_hides() {
    let _serial = serial();
    let hidden = signal(false);
    let mut driver = start(window(move || {
        Column::new()
            .padding(20.0)
            // Room below the surface for its shadow, clear of the button.
            .gap(40.0)
            .child(
                Surface::new()
                    .width(120.0)
                    .height(60.0)
                    .background(Rgba::rgb(255, 255, 255))
                    .hidden(move || hidden.get())
                    .shadow(Shadow::new(Rgba::rgb(0, 0, 0), 0.0, 12.0, 0.0)),
            )
            .child(Button::new("Toggle").on_click(move || hidden.update(|h| *h = !*h)))
            .into()
    }));
    let face = pixel(&driver, (4.0, 4.0));
    // Below the surface (which ends at y = 80), inside the 12 pt offset.
    assert!(
        near(pixel(&driver, (80.0, 86.0)), (0, 0, 0)),
        "no shadow below: {:?}",
        rgb(pixel(&driver, (80.0, 86.0)))
    );
    // Above it: the offset moves the shadow down, so nothing there.
    assert_eq!(pixel(&driver, (80.0, 16.0)), face);
    driver.perform(
        nth(&driver, WidgetKind::Button, 0),
        aluminium_core::inspect::NativeAction::Click,
    );
    driver.pump(SETTLE);
    assert_eq!(pixel(&driver, (80.0, 86.0)), face, "the shadow stayed");
}

/// A shape fills its path, scaled from the view box to its frame, and
/// shows its parent outside it.
#[test]
fn a_shape_fills_its_path_scaled_to_its_frame() {
    let _serial = serial();
    let driver = start(window(|| {
        // A right triangle in a 10x10 view box: the lower-left half.
        let triangle = ShapePath::new(
            Size::new(10.0, 10.0),
            vec![
                PathCommand::MoveTo { x: 0.0, y: 0.0 },
                PathCommand::LineTo { x: 0.0, y: 10.0 },
                PathCommand::LineTo { x: 10.0, y: 10.0 },
                PathCommand::Close,
            ],
        );
        Column::new()
            .padding(20.0)
            .child(Shape::new(triangle).fill(red()).width(100.0).height(100.0))
            .into()
    }));
    let face = pixel(&driver, (4.0, 4.0));
    assert!(
        near(pixel(&driver, (30.0, 100.0)), RED),
        "inside is not filled"
    );
    assert_eq!(pixel(&driver, (100.0, 30.0)), face, "outside is filled");
}

/// A shape's stroke is drawn in points, centred on the path; with no fill
/// the inside shows the parent.
#[test]
fn a_shape_strokes_its_outline_without_a_fill() {
    let _serial = serial();
    let driver = start(window(|| {
        let square = ShapePath::new(
            Size::new(100.0, 100.0),
            vec![
                PathCommand::MoveTo { x: 10.0, y: 10.0 },
                PathCommand::LineTo { x: 90.0, y: 10.0 },
                PathCommand::LineTo { x: 90.0, y: 90.0 },
                PathCommand::LineTo { x: 10.0, y: 90.0 },
                PathCommand::Close,
            ],
        );
        Column::new()
            .padding(20.0)
            .child(
                Shape::new(square)
                    .no_fill()
                    .stroke(Stroke::new(red(), 6.0))
                    .width(100.0)
                    .height(100.0),
            )
            .into()
    }));
    let face = pixel(&driver, (4.0, 4.0));
    assert!(
        near(pixel(&driver, (70.0, 30.0)), RED),
        "no stroke on the top edge"
    );
    assert_eq!(pixel(&driver, (70.0, 70.0)), face, "the inside is filled");
}

/// Surface opacity makes the surface a layered child window at that alpha
/// when the system has layered children, and reports the capability to
/// match; full opacity stops layering it.
#[test]
fn surface_opacity_layers_the_surface_when_supported() {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetLayeredWindowAttributes, GetWindowLongPtrW, GWL_EXSTYLE,
        LAYERED_WINDOW_ATTRIBUTES_FLAGS, WS_EX_LAYERED,
    };
    let _serial = serial();
    let faded = signal(true);
    let mut driver = start(window(move || {
        Column::new()
            .padding(20.0)
            .child(
                Surface::new()
                    .width(100.0)
                    .height(60.0)
                    .background(red())
                    .opacity(move || if faded.get() { 0.5 } else { 1.0 }),
            )
            .child(Button::new("Solid").on_click(move || faded.set(false)))
            .into()
    }));
    let supported = driver.core().capabilities().surface_opacity;
    assert_eq!(supported, super::draw::layered_children_supported());
    let surface = driver.hwnd(nth(&driver, WidgetKind::Surface, 0)).unwrap();
    let layered = || {
        // SAFETY: plain query.
        let ex = unsafe { GetWindowLongPtrW(surface, GWL_EXSTYLE) };
        ex & WS_EX_LAYERED.0 as isize != 0
    };
    if !supported {
        assert!(!layered());
        return;
    }
    assert!(layered(), "a half-opaque surface is not layered");
    let mut alpha = 0u8;
    let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
    // SAFETY: out-pointers valid for writes.
    unsafe { GetLayeredWindowAttributes(surface, None, Some(&mut alpha), Some(&mut flags)) }
        .unwrap();
    assert_eq!(alpha, 128);
    driver.perform(
        nth(&driver, WidgetKind::Button, 0),
        aluminium_core::inspect::NativeAction::Click,
    );
    driver.pump(SETTLE);
    assert!(!layered(), "an opaque surface stayed layered");
}

fn square_path() -> ShapePath {
    ShapePath::new(
        Size::new(10.0, 10.0),
        vec![
            PathCommand::MoveTo { x: 0.0, y: 0.0 },
            PathCommand::LineTo { x: 10.0, y: 0.0 },
            PathCommand::LineTo { x: 10.0, y: 10.0 },
            PathCommand::LineTo { x: 0.0, y: 10.0 },
            PathCommand::Close,
        ],
    )
}

/// A labelled shape is an image to UI Automation; an unlabelled one is
/// decoration and not exposed.
#[test]
fn a_labelled_shape_is_an_image_and_an_unlabelled_one_is_hidden() {
    let _serial = serial();
    let driver = start(window(|| {
        Column::new()
            .padding(20.0)
            .child(
                Shape::new(square_path())
                    .fill(red())
                    .width(40.0)
                    .height(40.0)
                    .a11y_label("Logo"),
            )
            .child(
                Shape::new(square_path())
                    .fill(red())
                    .width(40.0)
                    .height(40.0),
            )
            .into()
    }));
    let tree = driver.a11y_tree().expect("UI Automation dump");
    assert!(tree.contains("image \"Logo\""), "{tree}");
    assert_eq!(tree.matches("image").count(), 1, "{tree}");
}

/// A shape with pointer events takes presses like a surface; one without
/// lets them through to what is beneath.
#[test]
fn a_shape_reports_pointer_events_when_asked() {
    let _serial = serial();
    let mut driver = start(window(|| {
        Column::new()
            .padding(20.0)
            .child(
                Shape::new(square_path())
                    .fill(red())
                    .width(60.0)
                    .height(60.0)
                    .on_pointer(|_| {}),
            )
            .into()
    }));
    let shape = nth(&driver, WidgetKind::Shape, 0);
    driver
        .pointer_down(W, (30.0, 40.0), PointerButton::Primary, Modifiers::NONE)
        .unwrap();
    driver
        .pointer_up(W, (30.0, 40.0), PointerButton::Primary, Modifiers::NONE)
        .unwrap();
    let events = pointer_events(&driver.take_events());
    assert_eq!(
        summary(&events),
        vec![
            (PointerPhase::Down, P, 10, 20, 1),
            (PointerPhase::Up, P, 10, 20, 1),
        ]
    );
    assert!(events.iter().all(|e| e.id == shape));
}

// ---- Transactions ----------------------------------------------------------------

/// The y of `id`'s native window in its window's client area, points.
fn native_y(
    driver: &super::driver::Win32TestDriver,
    id: aluminium_core::protocol::WidgetId,
) -> f32 {
    driver.snapshot(id).unwrap().frame.y
}

/// An app whose surface moves up by the spacer's height when the button
/// collapses the spacer, inside `with_animation(animation)` (no animation:
/// at once).
fn mover(animation: Option<Animation>) -> App {
    window(move || {
        let collapsed = signal(false);
        Column::new()
            .padding(20.0)
            .child(
                Surface::new()
                    .width(10.0)
                    .height(100.0)
                    .hidden(move || collapsed.get()),
            )
            .child(
                Surface::new()
                    .width(60.0)
                    .height(40.0)
                    .background(red())
                    .test_id("mover"),
            )
            .child(Button::new("Go").on_click(move || match animation {
                Some(a) => with_animation(a, || collapsed.update(|c| *c = !*c)),
                None => collapsed.update(|c| *c = !*c),
            }))
            .into()
    })
}

fn mover_id(driver: &super::driver::Win32TestDriver) -> aluminium_core::protocol::WidgetId {
    nth(driver, WidgetKind::Surface, 1)
}

/// Full motion, whatever the machine's setting (the core sends no
/// transactions while the environment asks for reduced motion, and test
/// machines often have animation effects off).
fn full_motion(driver: &mut super::driver::Win32TestDriver) {
    driver.simulate_environment(Some(aluminium_core::protocol::Environment::default()));
    driver.take_events();
}

/// Pump for `ms` of wall-clock time (`pump` returns once the queue is
/// idle, which a running animation's timer need not prevent).
fn pump_for(driver: &mut super::driver::Win32TestDriver, ms: u64) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    while std::time::Instant::now() < deadline {
        driver.pump(std::time::Duration::from_millis(10));
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

fn press_go(driver: &mut super::driver::Win32TestDriver) {
    let go = nth(driver, WidgetKind::Button, 0);
    driver.perform(go, aluminium_core::inspect::NativeAction::Click);
}

/// Inside a transaction a moved widget travels from its old frame to its
/// new one over the duration, through frames in between, and ends exactly
/// at the new one; the core's layout has the new frame at once.
#[test]
fn a_transaction_moves_a_widget_through_its_frames_over_the_duration() {
    let _serial = serial();
    let mut driver = start(mover(Some(Animation::linear(600))));
    full_motion(&mut driver);
    let id = mover_id(&driver);
    let before = native_y(&driver, id);
    assert_eq!(before, 120.0);
    press_go(&mut driver);
    pump_for(&mut driver, 250);
    let during = native_y(&driver, id);
    assert!(
        during < before - 5.0 && during > 25.0,
        "not in between at 250 ms of 600: {during}"
    );
    pump_for(&mut driver, 700);
    assert_eq!(native_y(&driver, id), 20.0);
}

/// Without a transaction the same change applies at once.
#[test]
fn without_a_transaction_a_frame_change_applies_at_once() {
    let _serial = serial();
    let mut driver = start(mover(None));
    let id = mover_id(&driver);
    press_go(&mut driver);
    pump_for(&mut driver, 60);
    assert_eq!(native_y(&driver, id), 20.0);
}

/// Changing an animating frame again starts from where it is on screen,
/// not from either end.
#[test]
fn interrupting_an_animation_continues_from_the_frame_on_screen() {
    let _serial = serial();
    let mut driver = start(mover(Some(Animation::linear(800))));
    full_motion(&mut driver);
    let id = mover_id(&driver);
    press_go(&mut driver);
    pump_for(&mut driver, 300);
    let at_toggle = native_y(&driver, id);
    assert!(at_toggle > 25.0 && at_toggle < 115.0, "{at_toggle}");
    // Back down, while still moving up.
    press_go(&mut driver);
    pump_for(&mut driver, 60);
    let after = native_y(&driver, id);
    assert!(
        (after - at_toggle).abs() < 30.0,
        "jumped from {at_toggle} to {after}"
    );
    pump_for(&mut driver, 1000);
    assert_eq!(native_y(&driver, id), 120.0);
}

/// A background change inside a transaction shows blended colours on the
/// way, and the end colour exactly at the end.
#[test]
fn a_transaction_blends_a_background_colour() {
    let _serial = serial();
    let blue = signal(false);
    let mut driver = start(window(move || {
        Column::new()
            .padding(20.0)
            .child(
                Surface::new()
                    .width(100.0)
                    .height(60.0)
                    .dynamic_background(move || {
                        if blue.get() {
                            Rgba::rgb(30, 30, 220)
                        } else {
                            red()
                        }
                    }),
            )
            .child(
                Button::new("Go")
                    .on_click(move || with_animation(Animation::linear(800), || blue.set(true))),
            )
            .into()
    }));
    full_motion(&mut driver);
    assert!(near(pixel(&driver, (70.0, 50.0)), RED));
    press_go(&mut driver);
    pump_for(&mut driver, 350);
    let (r, _, b) = rgb(pixel(&driver, (70.0, 50.0)));
    assert!(
        r > 40 && r < 210 && b > 40 && b < 210,
        "not blended at 350 ms of 800: {:?}",
        (r, b)
    );
    pump_for(&mut driver, 900);
    assert!(near(pixel(&driver, (70.0, 50.0)), (30, 30, 220)));
}

/// Every curve finishes once its duration has passed: the exact final
/// frame and colour show, and the animation and its timer retire (the
/// ease-in curve gives 0.99999994 at its end, not 1.0).
#[test]
fn every_curve_finishes_at_the_end_of_its_duration() {
    let _serial = serial();
    for animation in [
        Animation::linear(300),
        Animation::ease_in(300),
        Animation::ease_out(300),
        Animation::ease_in_out(300),
    ] {
        let blue = signal(false);
        let mut driver = start(window(move || {
            Column::new()
                .padding(20.0)
                .child(
                    Surface::new()
                        .width(10.0)
                        .height(100.0)
                        .hidden(move || blue.get()),
                )
                .child(
                    Surface::new()
                        .width(100.0)
                        .height(60.0)
                        .dynamic_background(move || {
                            if blue.get() {
                                Rgba::rgb(30, 30, 220)
                            } else {
                                red()
                            }
                        }),
                )
                .child(
                    Button::new("Go")
                        .on_click(move || with_animation(animation, || blue.set(true))),
                )
                .into()
        }));
        full_motion(&mut driver);
        let id = nth(&driver, WidgetKind::Surface, 1);
        press_go(&mut driver);
        pump_for(&mut driver, 60);
        assert!(driver.animating().0 > 0, "{animation:?} did not start");
        pump_for(&mut driver, 600);
        assert_eq!(
            driver.animating(),
            (0, false),
            "{animation:?} still running"
        );
        assert_eq!(native_y(&driver, id), 20.0, "{animation:?}");
        assert_eq!(
            rgb(pixel(&driver, (70.0, 50.0))),
            (30, 30, 220),
            "{animation:?}"
        );
    }
}

/// Activating another window ends a drag in the deactivated one: the
/// capture is released and the widget gets `Cancel`, no `Up`.
#[test]
fn deactivating_the_window_cancels_a_captured_drag() {
    let _serial = serial();
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow};
    let app = App::new()
        .window(
            Window::new("Main", || {
                Column::new()
                    .padding(20.0)
                    .child(
                        Surface::new()
                            .width(100.0)
                            .height(100.0)
                            .on_pointer_events(PointerMask::PRESS | PointerMask::DRAG, |_| {}),
                    )
                    .into()
            })
            .size(200.0, 200.0),
        )
        .window(Window::new("Other", || Text::new("other").into()).size(200.0, 100.0));
    let mut driver = start(app);
    let main = driver.window_hwnd(W).unwrap();
    let other = driver.window_hwnd(WindowId(2)).unwrap();
    // SAFETY: plain calls on this thread's windows.
    unsafe {
        let _ = SetForegroundWindow(main);
    }
    driver.pump(SETTLE);
    driver.take_events();
    driver
        .pointer_down(W, (40.0, 40.0), PointerButton::Primary, Modifiers::NONE)
        .unwrap();
    // SAFETY: as above.
    assert!(
        !unsafe { GetCapture() }.0.is_null(),
        "the press did not capture"
    );
    unsafe {
        let _ = SetForegroundWindow(other);
    }
    driver.pump(SETTLE);
    assert_eq!(
        unsafe { GetForegroundWindow() },
        other,
        "the other window was not activated"
    );
    assert!(
        unsafe { GetCapture() }.0.is_null(),
        "the capture outlived the deactivation"
    );
    assert_eq!(
        summary(&pointer_events(&driver.take_events())),
        vec![
            (PointerPhase::Down, P, 20, 20, 1),
            (PointerPhase::Cancel, P, 20, 20, 0),
        ]
    );
}

/// `pointer_cancel` ends only that window's capture: cancelling another
/// window leaves the drag going; cancelling its own ends it.
#[test]
fn a_pointer_cancel_for_another_window_leaves_the_drag() {
    let _serial = serial();
    let app = App::new()
        .window(
            Window::new("Main", || {
                Column::new()
                    .padding(20.0)
                    .child(
                        Surface::new()
                            .width(100.0)
                            .height(100.0)
                            .on_pointer_events(PointerMask::PRESS | PointerMask::DRAG, |_| {}),
                    )
                    .into()
            })
            .size(200.0, 200.0),
        )
        .window(Window::new("Other", || Text::new("other").into()).size(200.0, 100.0));
    let mut driver = start(app);
    driver.take_events();
    driver
        .pointer_down(W, (40.0, 40.0), PointerButton::Primary, Modifiers::NONE)
        .unwrap();
    // SAFETY: plain capture query.
    assert!(
        !unsafe { GetCapture() }.0.is_null(),
        "the press did not capture"
    );
    BackendTestDriver::pointer_cancel(&mut driver, WindowId(2)).unwrap();
    driver.pump(SETTLE);
    // SAFETY: as above.
    assert!(
        !unsafe { GetCapture() }.0.is_null(),
        "another window's cancel ended the drag"
    );
    BackendTestDriver::pointer_cancel(&mut driver, W).unwrap();
    driver.pump(SETTLE);
    // SAFETY: as above.
    assert!(
        unsafe { GetCapture() }.0.is_null(),
        "its own cancel left the capture"
    );
    assert_eq!(
        summary(&pointer_events(&driver.take_events())),
        vec![
            (PointerPhase::Down, P, 20, 20, 1),
            (PointerPhase::Cancel, P, 20, 20, 0),
        ]
    );
}

/// A closed window reads back closed; an id that never named a window
/// does not read back at all.
#[test]
fn a_window_snapshot_tells_closed_from_never_existed() {
    let _serial = serial();
    let mut driver = start(
        App::new()
            .quit_on_last_window_closed(false)
            .window(Window::new("Main", || Text::new("main").into()).size(200.0, 100.0))
            .window(Window::new("Other", || Text::new("other").into()).size(200.0, 100.0)),
    );
    assert!(driver.window_snapshot(WindowId(2)).is_some_and(|s| s.open));
    driver.request_window_close(WindowId(2)).unwrap();
    driver.pump(SETTLE);
    assert!(
        driver.window_snapshot(WindowId(2)).is_some_and(|s| !s.open),
        "a closed window"
    );
    assert!(
        driver.window_snapshot(WindowId(99)).is_none(),
        "an unknown id"
    );
}

// ---- Fluent polish --------------------------------------------------------------

/// `hwnd`'s client origin in `window`'s client pixels.
fn origin_in_window(driver: &super::driver::Win32TestDriver, hwnd: HWND) -> (i32, i32) {
    let top = driver.window_hwnd(W).unwrap();
    let mut origin = windows::Win32::Foundation::POINT::default();
    // SAFETY: plain coordinate query on a live window.
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(top, &mut origin);
    }
    let r = screen_rect(hwnd);
    (r.left - origin.x, r.top - origin.y)
}

/// Rec. 601 luma of a 0x00RRGGBB pixel.
fn luma(p: u32) -> i32 {
    let (r, g, b) = ((p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff);
    ((299 * r + 587 * g + 114 * b) / 1000) as i32
}

/// Show or hide `window`'s keyboard focus cues, as Tab or a click would.
pub(super) fn focus_cues(driver: &mut super::driver::Win32TestDriver, shown: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_CHANGEUISTATE};
    const UIS_SET: usize = 1;
    const UIS_CLEAR: usize = 2;
    const UISF_HIDEFOCUS: usize = 1;
    let top = driver.window_hwnd(W).unwrap();
    let action = if shown { UIS_CLEAR } else { UIS_SET };
    // SAFETY: a plain notification to a live window of this thread.
    unsafe {
        SendMessageW(
            top,
            WM_CHANGEUISTATE,
            Some(WPARAM(action | (UISF_HIDEFOCUS << 16))),
            None,
        );
    }
    driver.pump(SETTLE);
}

/// A focused surface shows Fluent's focus visual, not GDI's dotted
/// rectangle: a solid 2-point outer stroke and a 1-point inner stroke of
/// the opposite tone along its edge, square or rounded, for keyboard focus
/// only (hidden with the window's focus cues).
#[test]
fn a_focused_surface_shows_the_fluent_focus_visual_for_keyboard_focus() {
    let _serial = serial();
    let grey = Rgba::rgb(128, 128, 128);
    let mut driver = start(window(move || {
        Column::new()
            .padding(20.0)
            .gap(20.0)
            .child(
                Surface::new()
                    .focusable(true)
                    .background(grey)
                    .width(120.0)
                    .height(40.0),
            )
            .child(
                Surface::new()
                    .focusable(true)
                    .background(grey)
                    .corner_radius(8.0)
                    .width(120.0)
                    .height(40.0),
            )
            .into()
    }));
    let top = driver.window_hwnd(W).unwrap();
    for n in 0..2 {
        let surface = nth(&driver, WidgetKind::Surface, n);
        let hwnd = driver.hwnd(surface).unwrap();
        let (x0, y0) = origin_in_window(&driver, hwnd);
        let r = screen_rect(hwnd);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        driver.perform(surface, NativeAction::Focus);
        driver.pump(SETTLE);
        let read = |dx: i32, dy: i32| {
            let (cw, _, pixels) = capture(top);
            pixels[((y0 + dy) * cw + x0 + dx) as usize]
        };
        // Along the left edge, halfway down: the outer stroke covers the
        // first two pixels (at 100%), the inner one the third.
        let scale = driver.window_scale(W);
        let outer_px = (2.0 * scale).round() as i32;
        let (mid, centre) = (h / 2, read(w / 2, h / 2));
        focus_cues(&mut driver, true);
        let (outer, inner) = (read(0, mid), read(outer_px, mid));
        assert!(
            (luma(outer) - luma(inner)).abs() > 128,
            "surface {n}: strokes of opposite tone: outer {outer:06x}, inner {inner:06x}"
        );
        assert!(
            (luma(outer) - luma(centre)).abs() > 64,
            "surface {n}: the outer stroke {outer:06x} stands out from the fill {centre:06x}"
        );
        // Solid, not dotted: the outer stroke is one tone along the edge.
        let along: Vec<u32> = (h / 4..3 * h / 4).map(|y| read(0, y)).collect();
        assert!(
            along.iter().all(|p| (luma(*p) - luma(outer)).abs() < 16),
            "surface {n}: a dotted edge: {along:06x?}"
        );
        focus_cues(&mut driver, false);
        let hidden = read(0, mid);
        assert!(
            (luma(hidden) - luma(centre)).abs() < 16,
            "surface {n}: no focus visual without keyboard cues: {hidden:06x} vs {centre:06x}"
        );
    }
}

/// A Switch is a Fluent toggle switch: a 40 by 20 track (plus room for
/// the focus visual) filled with the accent colour when on, an outlined
/// track with the thumb at the left when off; toggling moves between them.
#[test]
fn a_switch_draws_as_a_fluent_toggle_switch() {
    use super::palette::{Palette, ACCENT_OVERRIDE};
    let _serial = serial();
    let accent = Rgba::rgb(200, 30, 30);
    ACCENT_OVERRIDE.with(|a| a.set(Some(accent)));
    let mut driver = start(window(|| {
        Column::new()
            .padding(20.0)
            .gap(20.0)
            .child(Switch::new().checked(|| true).a11y_label("On"))
            .child(Switch::new().a11y_label("Off"))
            .into()
    }));
    let palette = {
        let st = driver.session().shared.state.borrow();
        Palette::of(&st, W)
    };
    let on_fill = if palette == Palette::Dark {
        super::palette::composite(Rgba::new(255, 255, 255, 102), accent)
    } else {
        accent
    };
    let near = |p: u32, c: Rgba| {
        let (r, g, b) = ((p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff);
        (r as i32 - c.r as i32).abs() < 24
            && (g as i32 - c.g as i32).abs() < 24
            && (b as i32 - c.b as i32).abs() < 24
    };
    let top = driver.window_hwnd(W).unwrap();
    let scale = driver.window_scale(W);
    // A point `(x, y)` in points from the track's top-left corner.
    let probe = |driver: &super::driver::Win32TestDriver, n: usize, x: f32, y: f32| {
        let hwnd = driver.hwnd(nth(driver, WidgetKind::Switch, n)).unwrap();
        let (x0, y0) = origin_in_window(driver, hwnd);
        let (cw, _, pixels) = capture(top);
        let px = x0 + ((3.0 + x) * scale) as i32;
        let py = y0 + ((3.0 + y) * scale) as i32;
        pixels[(py * cw + px) as usize]
    };
    for n in 0..2 {
        let frame = driver
            .snapshot(nth(&driver, WidgetKind::Switch, n))
            .unwrap()
            .frame;
        assert_eq!((frame.width, frame.height), (48.0, 26.0), "switch {n}");
    }
    if palette == Palette::HighContrast {
        // System colours: the shape checks below assume the Fluent ones.
        ACCENT_OVERRIDE.with(|a| a.set(None));
        return;
    }
    let behind = probe(&driver, 1, -2.0, 10.0);
    // On: accent at the track's left, under no thumb; the thumb at the right.
    let on_left = probe(&driver, 0, 6.0, 10.0);
    assert!(
        near(on_left, on_fill),
        "on: the track is the accent: {on_left:06x}"
    );
    let on_thumb = probe(&driver, 0, 30.0, 10.0);
    assert!(
        !near(on_thumb, on_fill),
        "on: the thumb at the right: {on_thumb:06x}"
    );
    // Off: the thumb at the left, the track's right nearly the background.
    let off_thumb = probe(&driver, 1, 9.0, 10.0);
    assert!(
        (luma(off_thumb) - luma(behind)).abs() > 64,
        "off: the thumb at the left: {off_thumb:06x} on {behind:06x}"
    );
    let off_right = probe(&driver, 1, 30.0, 10.0);
    assert!(
        (luma(off_right) - luma(behind)).abs() < 24 && !near(off_right, on_fill),
        "off: an empty track at the right: {off_right:06x} on {behind:06x}"
    );
    // Toggling the off switch draws it on.
    driver.perform(nth(&driver, WidgetKind::Switch, 1), NativeAction::Toggle);
    driver.pump(SETTLE);
    let toggled = probe(&driver, 1, 6.0, 10.0);
    assert!(near(toggled, on_fill), "toggled on: {toggled:06x}");
    ACCENT_OVERRIDE.with(|a| a.set(None));
}

// ---- Gradients ---------------------------------------------------------------

#[path = "../../../../tests/native/gradients.rs"]
mod gradients;

/// Interpolation, straight alpha, hard edges, the colours that run on, the
/// outline over the gradient, stacked gradients, and the changes: none (the
/// fill again), other colours, another size.
#[test]
fn gradients_have_the_contracts_pixels() {
    let _serial = serial();
    // A background app: its window never activates or takes the foreground.
    let mut driver = start(gradients::app().activation_policy(ActivationPolicy::Prohibited));
    let shot = driver.capture(W).expect("a capture");
    gradients::check(&shot, false).unwrap_or_else(|e| panic!("before:\n{e}"));
    // Reported, not clicked: a click would activate the window.
    let id = nth(&driver, WidgetKind::Button, 0);
    let shared = driver.session().shared.clone();
    super::dispatch::dispatch_event(&shared.shell.shared, Event::Clicked { id });
    driver.pump(SETTLE);
    let shot = driver.capture(W).expect("a capture");
    gradients::check(&shot, true).unwrap_or_else(|e| panic!("after:\n{e}"));
}
