//! WS-6 Phase D: libadwaita and GNOME chrome, and the wave 4 backlog
//! (pointer exactness, Return ownership, accessibility states, palette
//! invalidation, modality), natively. Input goes through the X server
//! (XTEST) and the unified `BackendTestDriver` methods.

use crate::harness::Case;
use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction, PointerPress};
use aluminium_core::prelude::*;
use aluminium_core::theme::{ControlStyle, ThemeScope};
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
    (
        "themed_control_states_reach_at_spi",
        themed_control_states_reach_at_spi,
    ),
    (
        "selected_and_required_reach_at_spi",
        selected_and_required_reach_at_spi,
    ),
    (
        "scroll_to_visible_scrolls_the_least_distance",
        scroll_to_visible_scrolls_the_least_distance,
    ),
    (
        "scroll_to_visible_reaches_through_a_split_pane",
        scroll_to_visible_reaches_through_a_split_pane,
    ),
    (
        "accent_is_the_fill_and_link_the_text_variant_in_both_appearances",
        accent_is_the_fill_and_link_the_text_variant_in_both_appearances,
    ),
    (
        "an_accent_does_not_outlive_its_backend",
        an_accent_does_not_outlive_its_backend,
    ),
    (
        "text_on_accent_and_selected_text_are_the_themes_foregrounds",
        text_on_accent_and_selected_text_are_the_themes_foregrounds,
    ),
    (
        "an_accent_change_repaints_system_colours",
        an_accent_change_repaints_system_colours,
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
                                    .presentation(DialogPresentation::Modal)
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
    let modal = alerts.iter().find(|a| a.1 != Some(MAIN)).unwrap().0;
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
    let modal = driver
        .alerts()
        .iter()
        .find(|a| a.1 != Some(MAIN))
        .unwrap()
        .0;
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

// ---- accessibility -----------------------------------------------------------

/// Lines that differ, for a readable failure.
fn diff(ours: &str, theirs: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (ours.lines().collect(), theirs.lines().collect());
    let mut out = String::new();
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied(), b.get(i).copied());
        if x != y {
            out.push_str(&format!(
                "  line {i}:\n    gtk:      {x:?}\n    headless: {y:?}\n"
            ));
        }
    }
    out
}

fn assert_a11y_equal(app: impl Fn() -> App) {
    let driver = boot(app());
    let ours = driver.a11y_tree().expect("AT-SPI tree");
    let theirs = HeadlessUi::new(app()).a11y_tree();
    assert!(
        ours == theirs,
        "the AT-SPI tree differs from headless:\n{}\nfull GTK tree:\n{ours}",
        diff(&ours, &theirs)
    );
}

/// Themed controls (surfaces with a control's role) report the control's
/// state: enabled, checked, value within its range, the selected item.
fn themed_control_states_reach_at_spi() {
    if !crate::harness::accessibility_bus_available() {
        return;
    }
    assert_a11y_equal(|| {
        App::new().window(
            Window::new("Themed", || {
                ThemeScope::control_style(
                    ControlStyle::Themed,
                    Column::new()
                        .padding(12.0)
                        .gap(8.0)
                        .child(Checkbox::new("Agree").checked(|| true))
                        .child(Checkbox::new("Off").checked(|| false).enabled(false))
                        .child(Switch::new().checked(|| true))
                        .child(Slider::new(0.0, 10.0).value(|| 4.0))
                        .child(ProgressBar::new().range(0.0, 100.0).value(|| 25.0))
                        .child(Select::new(["One", "Two", "Three"]).selected(|| 1))
                        .child(Button::new("Disabled").enabled(false)),
                )
                .into()
            })
            .size(400.0, 500.0),
        )
    });
}

/// `AccessibilitySelected` and `AccessibilityRequired` on native widgets.
fn selected_and_required_reach_at_spi() {
    if !crate::harness::accessibility_bus_available() {
        return;
    }
    assert_a11y_equal(|| {
        App::new().window(
            Window::new("States", || {
                Column::new()
                    .padding(12.0)
                    .gap(8.0)
                    .child(Text::new("Row one").a11y_selected(true))
                    .child(Text::new("Row two").a11y_selected(false))
                    .child(TextInput::new().a11y_label("Name").a11y_required(true))
                    .into()
            })
            .size(300.0, 200.0),
        )
    });
}

// ---- scroll to visible -------------------------------------------------------

thread_local! {
    static ROW_HANDLES: RefCell<Vec<FocusHandle>> = const { RefCell::new(Vec::new()) };
    static TARGET_ROW: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// 40 rows of 20 points in a 100-point scroll view; row `i`'s handle
/// scrolls it into view.
fn rows_app() -> App {
    App::new().window(
        Window::new("Rows", || {
            let handles: Vec<FocusHandle> = (0..40).map(|_| FocusHandle::new()).collect();
            ROW_HANDLES.with(|h| *h.borrow_mut() = handles.clone());
            let mut column = Column::new();
            for (i, handle) in handles.iter().enumerate() {
                column = column.child(
                    Surface::new()
                        .height(20.0)
                        .focus_handle(handle)
                        .child(Text::new(format!("Row {i}"))),
                );
            }
            Column::new()
                .padding(10.0)
                .child(Scroll::new(column).height(100.0).test_id("scroll"))
                .child(Button::new("Show").on_click(|| {
                    let row = TARGET_ROW.with(|t| t.get());
                    ROW_HANDLES.with(|h| h.borrow()[row].scroll_to_visible());
                }))
                .into()
        })
        .size(300.0, 200.0),
    )
}

fn scroll_value(driver: &GtkTestDriver, scroll: WidgetId) -> f64 {
    driver
        .native_widget(scroll)
        .and_downcast::<gtk4::ScrolledWindow>()
        .expect("a scrolled window")
        .vadjustment()
        .value()
}

/// `ScrollToVisible` scrolls by the least distance: a row below the view
/// ends at its bottom, a row above starts at its top, and a visible row
/// moves nothing.
fn scroll_to_visible_scrolls_the_least_distance() {
    // The headless build first: building the app again replaces the
    // thread's handles with that build's.
    let scroll = by_test_id(rows_app(), "scroll");
    let mut driver = boot(rows_app());
    let button = find_text(&driver, "Show").unwrap();
    let show = |driver: &mut GtkTestDriver, row: usize| {
        TARGET_ROW.with(|t| t.set(row));
        driver.perform(button, NativeAction::Click);
        driver.pump(SETTLE);
    };
    assert_eq!(scroll_value(&driver, scroll), 0.0);
    let page = driver
        .native_widget(scroll)
        .and_downcast::<gtk4::ScrolledWindow>()
        .unwrap()
        .vadjustment()
        .page_size();
    assert!(page < 200.0, "the view shows fewer than ten rows ({page})");
    // Row 10 spans 200..220: its bottom at the view's bottom.
    show(&mut driver, 10);
    assert_eq!(scroll_value(&driver, scroll), 220.0 - page);
    // Row 9 (180..200) is in view: nothing moves.
    show(&mut driver, 9);
    assert_eq!(scroll_value(&driver, scroll), 220.0 - page);
    // Row 2 (40..60) is above: its top at the view's top.
    show(&mut driver, 2);
    assert_eq!(scroll_value(&driver, scroll), 40.0);
}

thread_local! {
    static PANE_TARGET: RefCell<Option<FocusHandle>> = const { RefCell::new(None) };
}

/// A target inside a split view's pane, the split view below the fold of a
/// scroll view: `ScrollToVisible` walks up through the pane (offset by
/// its place in the split view) to the scroll view and scrolls it.
fn scroll_to_visible_reaches_through_a_split_pane() {
    use aluminium_core::view::{Pane, SplitView};
    let app = || {
        App::new().window(
            Window::new("Panes", || {
                let target = FocusHandle::new();
                PANE_TARGET.with(|t| *t.borrow_mut() = Some(target.clone()));
                let split = SplitView::new()
                    .pane(Pane::new(Text::new("Side")).size(80.0))
                    .pane(Pane::new(
                        Column::new().child(
                            Surface::new()
                                .height(20.0)
                                .focus_handle(&target)
                                .child(Text::new("Target")),
                        ),
                    ));
                let document = Column::new()
                    .child(Surface::new().height(300.0))
                    .child(Surface::new().height(120.0).child(split));
                Column::new()
                    .padding(10.0)
                    .child(Scroll::new(document).height(100.0).test_id("scroll"))
                    .child(Button::new("Show").on_click(|| {
                        PANE_TARGET.with(|t| t.borrow().as_ref().unwrap().scroll_to_visible());
                    }))
                    .into()
            })
            .size(300.0, 200.0),
        )
    };
    let scroll = by_test_id(app(), "scroll");
    let mut driver = boot(app());
    assert_eq!(scroll_value(&driver, scroll), 0.0);
    driver.perform(find_text(&driver, "Show").unwrap(), NativeAction::Click);
    driver.pump(SETTLE);
    let value = scroll_value(&driver, scroll);
    let page = driver
        .native_widget(scroll)
        .and_downcast::<gtk4::ScrolledWindow>()
        .unwrap()
        .vadjustment()
        .page_size();
    // The target spans 300..320 in the document (the split view's pane
    // starts at its top): its bottom at the view's bottom.
    assert_eq!(value, 320.0 - page, "scrolled to the target in the pane");
}

// ---- accent ------------------------------------------------------------------

fn swatch_app() -> App {
    App::new().window(
        Window::new("Accent", || {
            Row::new()
                .padding(12.0)
                .gap(8.0)
                .child(
                    Surface::new()
                        .width(40.0)
                        .height(40.0)
                        .background(SystemColor::Accent)
                        .test_id("accent"),
                )
                .child(
                    Surface::new()
                        .width(40.0)
                        .height(40.0)
                        .background(SystemColor::Link)
                        .test_id("link"),
                )
                .into()
        })
        .size(200.0, 100.0),
    )
}

/// A named colour of the theme as GTK resolves it now.
fn theme_color(name: &str) -> Option<Rgba> {
    let label = gtk4::Label::new(None);
    #[allow(deprecated)]
    let color = label.style_context().lookup_color(name)?;
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(Rgba::new(
        byte(color.red()),
        byte(color.green()),
        byte(color.blue()),
        byte(color.alpha()),
    ))
}

/// The theme's accent as a fill: `accent_bg_color` (libadwaita), else the
/// classic selection colour.
fn theme_accent() -> Option<Rgba> {
    theme_color("accent_bg_color").or_else(|| theme_color("theme_selected_bg_color"))
}

/// The theme's accent as text: `accent_color` (libadwaita), else the
/// classic link colour.
fn theme_link() -> Option<Rgba> {
    theme_color("accent_color")
        .or_else(|| theme_color("link_color"))
        .or_else(|| theme_color("theme_selected_bg_color"))
}

fn paints(driver: &GtkTestDriver, id: WidgetId) -> Option<Rgba> {
    driver.surface_paint(id).unwrap().background
}

/// `SystemColor::Accent` is Adwaita's `accent_bg_color` (the accent as a
/// fill) and `SystemColor::Link` its `accent_color` (the accent as text on
/// the window, lighter in dark so it stays legible): pinned, in both
/// appearances. A theme without libadwaita's names (GTK's built-in
/// Adwaita before libadwaita loads its own) falls back to the classic
/// selection and link colours; the dark text check needs the former.
fn accent_is_the_fill_and_link_the_text_variant_in_both_appearances() {
    let mut driver = boot(swatch_app());
    let accent = by_test_id(swatch_app(), "accent");
    let link = by_test_id(swatch_app(), "link");
    let mut seen = Vec::new();
    for appearance in [Appearance::Light, Appearance::Dark] {
        driver.simulate_system_appearance(Some(appearance));
        driver.pump(SETTLE);
        let (fill, text) = (theme_accent(), theme_link());
        assert!(fill.is_some() && text.is_some(), "the theme names both");
        assert_eq!(paints(&driver, accent), fill, "Accent in {appearance:?}");
        assert_eq!(paints(&driver, link), text, "Link in {appearance:?}");
        seen.push((fill, text));
    }
    driver.simulate_system_appearance(None);
    driver.pump(SETTLE);
    if theme_color("accent_color").is_some() {
        let (_, light_text) = seen[0];
        let (dark_fill, dark_text) = seen[1];
        assert_ne!(dark_text, dark_fill, "dark accent text is not the fill");
        assert_ne!(dark_text, light_text, "the text follows the appearance");
    }
}

/// `SystemColor::TextOnAccent` is the theme's text on an accent fill
/// (`accent_fg_color`) and `SelectedContentText` its text on a selection
/// (`theme_selected_fg_color`), each falling back to the other's name, in
/// both appearances.
fn text_on_accent_and_selected_text_are_the_themes_foregrounds() {
    let app = || {
        App::new().window(
            Window::new("Foregrounds", || {
                Row::new()
                    .padding(12.0)
                    .gap(8.0)
                    .child(
                        Surface::new()
                            .width(40.0)
                            .height(40.0)
                            .background(SystemColor::TextOnAccent)
                            .test_id("on-accent"),
                    )
                    .child(
                        Surface::new()
                            .width(40.0)
                            .height(40.0)
                            .background(SystemColor::SelectedContentText)
                            .test_id("selected"),
                    )
                    .into()
            })
            .size(200.0, 100.0),
        )
    };
    let mut driver = boot(app());
    let on_accent = by_test_id(app(), "on-accent");
    let selected = by_test_id(app(), "selected");
    for appearance in [Appearance::Light, Appearance::Dark] {
        driver.simulate_system_appearance(Some(appearance));
        driver.pump(SETTLE);
        let fg = theme_color("accent_fg_color").or_else(|| theme_color("theme_selected_fg_color"));
        let sel = theme_color("theme_selected_fg_color").or_else(|| theme_color("accent_fg_color"));
        assert!(fg.is_some() && sel.is_some(), "the theme names them");
        assert_eq!(
            paints(&driver, on_accent),
            fg,
            "TextOnAccent in {appearance:?}"
        );
        assert_eq!(
            paints(&driver, selected),
            sel,
            "SelectedContentText in {appearance:?}"
        );
    }
    driver.simulate_system_appearance(None);
    driver.pump(SETTLE);
}

/// The accent a backend defines goes with it: a backend created after it
/// in the same process paints the theme's own accent, not the red the
/// first one was left with.
fn an_accent_does_not_outlive_its_backend() {
    let red = Rgba::rgb(0xd3, 0x04, 0x03);
    let theirs = theme_accent();
    assert_ne!(theirs, Some(red));
    {
        let mut driver = boot(swatch_app());
        let mut environment = Environment::default();
        environment.accent = Some(red);
        driver.simulate_environment(Some(environment)).unwrap();
        driver.pump(SETTLE);
        assert_eq!(theme_color("accent_bg_color"), Some(red), "defined");
        // Dropped with the accent still set.
    }
    let mut driver = boot(swatch_app());
    driver.pump(SETTLE);
    let accent = by_test_id(swatch_app(), "accent");
    assert_eq!(theme_accent(), theirs, "the theme's accent is back");
    assert_eq!(paints(&driver, accent), theirs);
}

/// The desktop's accent changing (the portal's `accent-color`, simulated)
/// repaints every system colour that comes from it, before the app hears
/// of it, in the variant the window renders; and native widgets see the
/// same named colours. Without the accent in the palette's key the
/// palette would not be re-read and the swatches would keep the theme's.
fn an_accent_change_repaints_system_colours() {
    let mut driver = boot(swatch_app());
    let accent = by_test_id(swatch_app(), "accent");
    let link = by_test_id(swatch_app(), "link");
    let red = Rgba::rgb(0xe0, 0x1b, 0x24);
    assert_ne!(theme_accent(), Some(red));
    for appearance in [Appearance::Dark, Appearance::Light] {
        driver.simulate_system_appearance(Some(appearance));
        driver.pump(SETTLE);
        let mut environment = Environment::default();
        environment.accent = Some(red);
        driver.simulate_environment(Some(environment)).unwrap();
        driver.pump(SETTLE);
        assert_eq!(
            paints(&driver, accent),
            Some(red),
            "Accent in {appearance:?}"
        );
        assert_eq!(theme_color("accent_bg_color"), Some(red), "native fill");
        let text = paints(&driver, link).unwrap();
        assert_eq!(Some(text), theme_color("accent_color"), "native text");
        assert_ne!(text, red, "Link is the text variant");
        let lum = |c: Rgba| u32::from(c.r) * 3 + u32::from(c.g) * 6 + u32::from(c.b);
        if appearance == Appearance::Dark {
            assert!(lum(text) > lum(red), "lighter on dark: {text:?}");
        } else {
            assert!(lum(text) < lum(red), "darker on light: {text:?}");
        }
        driver.simulate_environment(None).unwrap();
        driver.pump(SETTLE);
        let restored = theme_accent();
        assert_ne!(restored, Some(red), "the theme's accent is back");
        assert_eq!(
            paints(&driver, accent),
            restored,
            "repainted with the theme's"
        );
    }
    driver.simulate_system_appearance(None);
    driver.pump(SETTLE);
}
