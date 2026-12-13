//! WS-6 Phase D: libadwaita and GNOME chrome, and the wave 4 backlog
//! (pointer exactness, Return ownership, accessibility states, palette
//! invalidation, modality), natively. Input goes through the X server
//! (XTEST) and the unified `BackendTestDriver` methods.

use crate::harness::Case;
use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction, PointerPress};
use aluminium_core::prelude::*;
use aluminium_core::{Event, HeuristicMeasurer, WidgetId, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const CASES: &[Case] = &[
    (
        "pointer_positions_are_exact_and_a_press_is_not_followed_by_a_move",
        pointer_positions_are_exact_and_a_press_is_not_followed_by_a_move,
    ),
    ("a_hover_position_is_exact", a_hover_position_is_exact),
    (
        "pointer_cancel_breaks_the_capture_with_cancel",
        pointer_cancel_breaks_the_capture_with_cancel,
    ),
    (
        "an_app_modal_alert_gives_back_a_windows_own_insensitivity",
        an_app_modal_alert_gives_back_a_windows_own_insensitivity,
    ),
    (
        "return_clicks_the_focused_push_button_not_the_default",
        return_clicks_the_focused_push_button_not_the_default,
    ),
    (
        "return_clicks_the_focused_clickable_surface_not_the_default",
        return_clicks_the_focused_clickable_surface_not_the_default,
    ),
    (
        "return_in_a_field_submits_then_fires_the_default",
        return_in_a_field_submits_then_fires_the_default,
    ),
    (
        "under_the_macos_idiom_return_goes_to_the_default_button",
        under_the_macos_idiom_return_goes_to_the_default_button,
    ),
];

const MAIN: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(400);

fn boot(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::with_measurer(app, HeuristicMeasurer).expect("GTK driver");
    driver.pump(SETTLE);
    driver
}

/// The widget with `test_id`, by the same ids the headless reference
/// assigns (both build the same app).
fn by_test_id(app: App, test_id: &str) -> WidgetId {
    HeadlessUi::new(app)
        .find_by_test_id(test_id)
        .unwrap_or_else(|| panic!("no widget {test_id:?}"))
}

fn find_text(driver: &GtkTestDriver, text: &str) -> Option<WidgetId> {
    driver
        .widgets()
        .into_iter()
        .find(|(id, _)| driver.snapshot(*id).and_then(|s| s.text).as_deref() == Some(text))
        .map(|(id, _)| id)
}

fn pump_until(
    driver: &mut GtkTestDriver,
    max: Duration,
    mut done: impl FnMut(&GtkTestDriver) -> bool,
) -> bool {
    let start = Instant::now();
    while !done(driver) {
        if start.elapsed() >= max {
            return false;
        }
        driver.pump(Duration::from_millis(10));
    }
    true
}

fn pointer_events(driver: &GtkTestDriver) -> Vec<PointerEvent> {
    driver
        .events()
        .into_iter()
        .filter_map(|e| match e {
            Event::Pointer(p) => Some(p),
            _ => None,
        })
        .collect()
}

// ---- pointer ---------------------------------------------------------------

/// A 100-point pad at (16, 16) in its window, reporting presses and
/// drags (not hovers: the driver's move to a press point is one).
fn pad_app() -> App {
    pad_app_with(PointerMask::PRESS | PointerMask::DRAG)
}

fn pad_app_with(mask: PointerMask) -> App {
    App::new().window(
        Window::new("Pad", move || {
            Column::new()
                .padding(16.0)
                .child(
                    Surface::new()
                        .width(100.0)
                        .height(100.0)
                        .background(Rgba::rgb(220, 220, 220))
                        .test_id("pad")
                        .on_pointer_events(mask, |_| {}),
                )
                .into()
        })
        .size(400.0, 400.0),
    )
}

/// Positions are reported exactly (50, not GTK's single-precision
/// 49.999996), and the motion X delivers at the press position as the
/// implicit grab begins is not reported: the press's `Down` is followed by
/// the drag's first real `Move`.
fn pointer_positions_are_exact_and_a_press_is_not_followed_by_a_move() {
    let mut driver = boot(pad_app());
    let pad = by_test_id(pad_app(), "pad");
    let primary = PointerPress::new(PointerButton::Primary);
    BackendTestDriver::pointer_move(&mut driver, MAIN, 66.0, 66.0, Modifiers::NONE).unwrap();
    driver.pump(SETTLE);
    driver.clear_events();
    driver.pointer_down(MAIN, 26.0, 36.0, primary).unwrap();
    driver.pump(SETTLE);
    BackendTestDriver::pointer_move(&mut driver, MAIN, 216.0, 316.0, Modifiers::NONE).unwrap();
    driver.pump(SETTLE);
    driver.pointer_up(MAIN, 216.0, 316.0, primary).unwrap();
    driver.pump(SETTLE);
    let events: Vec<(PointerPhase, f32, f32)> = pointer_events(&driver)
        .iter()
        .inspect(|e| assert_eq!(e.id, pad))
        .map(|e| (e.phase, e.x, e.y))
        .collect();
    assert_eq!(
        events,
        [
            (PointerPhase::Down, 10.0, 20.0),
            (PointerPhase::Move, 200.0, 300.0),
            (PointerPhase::Up, 200.0, 300.0),
        ]
    );
}

/// A hover at a whole point is reported at that point exactly (GTK's
/// single-precision transform gave 49.999996 for 50).
fn a_hover_position_is_exact() {
    let app = || pad_app_with(PointerMask::HOVER);
    let mut driver = boot(app());
    let pad = by_test_id(app(), "pad");
    for (x, y) in [(66.0, 66.0), (17.0, 99.0), (115.0, 16.0)] {
        driver.clear_events();
        BackendTestDriver::pointer_move(&mut driver, MAIN, x, y, Modifiers::NONE).unwrap();
        driver.pump(SETTLE);
        let last = pointer_events(&driver).pop().expect("a hover move");
        assert_eq!(last.id, pad);
        assert_eq!((last.x, last.y), (x - 16.0, y - 16.0));
    }
}

/// `pointer_cancel` takes the pointer away as the system does: the
/// capturing pad gets `Cancel` at its last position, and nothing after.
fn pointer_cancel_breaks_the_capture_with_cancel() {
    let mut driver = boot(pad_app());
    let pad = by_test_id(pad_app(), "pad");
    let primary = PointerPress::new(PointerButton::Primary);
    driver.pointer_down(MAIN, 26.0, 36.0, primary).unwrap();
    driver.pump(SETTLE);
    assert!(driver.captured(pad));
    driver.clear_events();
    driver.pointer_cancel(MAIN).unwrap();
    driver.pump(SETTLE);
    assert!(!driver.captured(pad), "the capture ended");
    let events: Vec<(PointerPhase, f32, f32)> = pointer_events(&driver)
        .iter()
        .map(|e| (e.phase, e.x, e.y))
        .collect();
    assert_eq!(events, [(PointerPhase::Cancel, 10.0, 20.0)]);
    // Releasing the button afterwards reports nothing more.
    driver.clear_events();
    driver.pointer_up(MAIN, 26.0, 36.0, primary).unwrap();
    driver.pump(SETTLE);
    assert!(pointer_events(&driver).is_empty(), "{:?}", driver.events());
}

// ---- modality --------------------------------------------------------------

/// An app-modal alert makes the windows it must block insensitive, and
/// gives each its own sensitivity back when it ends: a window that was
/// already insensitive stays so (it was set to `true` before the fix).
fn an_app_modal_alert_gives_back_a_windows_own_insensitivity() {
    let mut driver = boot(
        App::new()
            .window(
                Window::new("Sheet owner", || {
                    Button::new("Show sheet")
                        .on_click(|| {
                            show_alert(
                                AlertOptions::new("Existing sheet")
                                    .button(AlertButton::new("Sheet choice"))
                                    .presentation(DialogPresentation::Sheet),
                                |_| {},
                            );
                        })
                        .into()
                })
                .size(200.0, 80.0),
            )
            .window(
                Window::new("Modal owner", || {
                    Button::new("Show modal")
                        .on_click(|| {
                            show_alert(
                                AlertOptions::new("Global alert")
                                    .button(AlertButton::new("Modal choice")),
                                |_| {},
                            );
                        })
                        .into()
                })
                .size(200.0, 80.0),
            ),
    );
    let button = find_text(&driver, "Show sheet").unwrap();
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
    // The owner is made insensitive by someone other than the modal block.
    let owner = driver.window(MAIN).unwrap();
    owner.set_sensitive(false);
    let button = find_text(&driver, "Show modal").unwrap();
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
    let alerts = driver.alerts();
    assert_eq!(alerts.len(), 2, "{alerts:?}");
    let modal = alerts.iter().find(|a| a.1 != MAIN).unwrap().0;
    assert!(!owner.is_sensitive());
    driver.respond_to_alert(modal, Some(0)).unwrap();
    assert!(
        pump_until(&mut driver, Duration::from_secs(2), |d| d.alerts().len()
            == 1),
        "the modal alert ended"
    );
    assert!(
        !owner.is_sensitive(),
        "the owner's own insensitivity was given back, not replaced"
    );
    // And a window that was sensitive gets that back.
    owner.set_sensitive(true);
    let button = find_text(&driver, "Show modal").unwrap();
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
    let modal = driver.alerts().iter().find(|a| a.1 != MAIN).unwrap().0;
    assert!(!owner.is_sensitive(), "blocked while the modal alert is up");
    driver.respond_to_alert(modal, Some(0)).unwrap();
    assert!(pump_until(&mut driver, Duration::from_secs(2), |d| d
        .alerts()
        .len()
        == 1));
    assert!(owner.is_sensitive());
}

// ---- Return ownership ------------------------------------------------------

type Log = Rc<RefCell<Vec<String>>>;

/// A field, a focusable clickable surface, an "Other" button and the
/// default "OK" button, each logging what it does.
fn return_app(log: &Log) -> App {
    let log = log.clone();
    App::new().window(
        Window::new("Return", move || {
            let (a, b, c, d) = (log.clone(), log.clone(), log.clone(), log.clone());
            Column::new()
                .padding(12.0)
                .gap(8.0)
                .child(
                    TextInput::new()
                        .test_id("field")
                        .on_submit(move || a.borrow_mut().push("submitted".into())),
                )
                .child(
                    Surface::new()
                        .width(80.0)
                        .height(30.0)
                        .test_id("surface")
                        .focusable(true)
                        .on_click(move || b.borrow_mut().push("surface".into())),
                )
                .child(
                    Button::new("Other")
                        .test_id("other")
                        .on_click(move || c.borrow_mut().push("other".into())),
                )
                .child(
                    Button::new("OK")
                        .role(ButtonRole::Default)
                        .on_click(move || d.borrow_mut().push("default".into())),
                )
                .into()
        })
        .size(320.0, 240.0),
    )
}

/// Focus `test_id` with the production driver (GNOME's `FocusedControl`
/// idiom), press plain Return, and return what was logged.
fn press_return_on(test_id: &str, production: bool) -> Vec<String> {
    let log = Log::default();
    let mut driver = if production {
        let mut driver = GtkTestDriver::new(return_app(&log)).expect("GTK driver");
        driver.pump(SETTLE);
        driver
    } else {
        boot(return_app(&log))
    };
    let target = by_test_id(return_app(&Log::default()), test_id);
    driver.perform(target, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(target), "{test_id} took focus");
    driver.key_press(MAIN, Key::Enter, Modifiers::NONE);
    driver.pump(SETTLE);
    let logged = log.borrow().clone();
    logged
}

/// GNOME: a focused push button takes plain Return (one owner per
/// keypress); the default button does not fire.
fn return_clicks_the_focused_push_button_not_the_default() {
    assert_eq!(press_return_on("other", true), ["other"]);
}

/// GNOME: a focused clickable surface takes plain Return once its
/// `KeyDown` goes unconsumed; the default button does not fire.
fn return_clicks_the_focused_clickable_surface_not_the_default() {
    assert_eq!(press_return_on("surface", true), ["surface"]);
}

/// A text field does not handle Return itself: it submits and the key
/// goes on to the default button, on every platform.
fn return_in_a_field_submits_then_fires_the_default() {
    assert_eq!(press_return_on("field", true), ["submitted", "default"]);
}

/// The test driver's heuristic mode keeps the core's default metrics,
/// which report macOS (`ReturnKey::DefaultButton`): there Return goes to
/// the default button even with a push button focused.
fn under_the_macos_idiom_return_goes_to_the_default_button() {
    assert_eq!(press_return_on("other", false), ["default"]);
    assert_eq!(press_return_on("surface", false), ["default"]);
}
