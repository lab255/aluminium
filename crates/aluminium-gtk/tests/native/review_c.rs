//! WS-6 Phase C review fixes, each through real X input (XTEST) and each
//! failing without its fix.

use crate::harness::Case;
use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{Event, HeuristicMeasurer, WidgetId, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const CASES: &[Case] = &[
    (
        "a_native_child_owns_its_press_inside_a_pointer_surface",
        a_native_child_owns_its_press_inside_a_pointer_surface,
    ),
    (
        "edit_roles_act_on_the_field_focused_before_the_menu",
        edit_roles_act_on_the_field_focused_before_the_menu,
    ),
    (
        "the_innermost_context_menu_wins",
        the_innermost_context_menu_wins,
    ),
    (
        "a_shape_with_only_a_context_menu_gets_it",
        a_shape_with_only_a_context_menu_gets_it,
    ),
    (
        "a_new_window_gets_the_current_menu_item_state",
        a_new_window_gets_the_current_menu_item_state,
    ),
    (
        "an_alert_asked_for_by_a_completion_waits_its_turn",
        an_alert_asked_for_by_a_completion_waits_its_turn,
    ),
    (
        "a_sheet_blocks_only_its_window",
        a_sheet_blocks_only_its_window,
    ),
    (
        "a_modal_alert_blocks_every_window",
        a_modal_alert_blocks_every_window,
    ),
    (
        "the_frame_check_catches_a_displaced_widget",
        the_frame_check_catches_a_displaced_widget,
    ),
    (
        "system_colors_follow_a_live_theme_change",
        system_colors_follow_a_live_theme_change,
    ),
    (
        "a_window_opened_and_closed_in_one_handler_is_never_shown",
        a_window_opened_and_closed_in_one_handler_is_never_shown,
    ),
];

const MAIN: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(400);

type Log = Rc<RefCell<Vec<String>>>;

fn push(log: &Log, entry: &str) -> impl Fn() + 'static {
    let log = log.clone();
    let entry = entry.to_string();
    move || log.borrow_mut().push(entry.clone())
}

fn boot(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::with_measurer(app, HeuristicMeasurer).expect("GTK driver");
    driver.pump(SETTLE);
    driver
}

fn by_test_id(app: App, test_id: &str) -> WidgetId {
    HeadlessUi::new(app)
        .find_by_test_id(test_id)
        .unwrap_or_else(|| panic!("no widget {test_id:?}"))
}

fn find_text(driver: &GtkTestDriver, text: &str) -> WidgetId {
    driver
        .widgets()
        .into_iter()
        .find(|(id, _)| driver.snapshot(*id).and_then(|s| s.text).as_deref() == Some(text))
        .map(|(id, _)| id)
        .unwrap_or_else(|| panic!("no widget {text:?}"))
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

/// A real primary click at the centre of `id`.
fn real_click(driver: &mut GtkTestDriver, id: WidgetId) {
    let frame = driver.frame(id).expect("frame");
    driver
        .pointer_move(id, frame.width / 2.0, frame.height / 2.0)
        .unwrap();
    driver.pointer_button(1, true).unwrap();
    driver.pointer_button(1, false).unwrap();
    driver.pump(SETTLE);
}

fn clicked(driver: &GtkTestDriver, id: WidgetId) -> bool {
    driver
        .events()
        .iter()
        .any(|e| matches!(e, Event::Clicked { id: i } if *i == id))
}

// ---- pointer ---------------------------------------------------------------

/// A press on a button inside a surface with pointer events is the
/// button's: the surface reports nothing and holds no capture afterwards.
fn a_native_child_owns_its_press_inside_a_pointer_surface() {
    let app = || {
        App::new().window(
            Window::new("Composite", || {
                Column::new()
                    .padding(20.0)
                    .child(
                        Surface::new()
                            .padding(20.0)
                            .test_id("pane")
                            .on_pointer(|_| {})
                            .child(Button::new("Inner").on_click(|| {})),
                    )
                    .into()
            })
            .size(300.0, 160.0),
        )
    };
    let mut driver = boot(app());
    let pane = by_test_id(app(), "pane");
    let button = find_text(&driver, "Inner");
    driver.clear_events();
    real_click(&mut driver, button);
    assert!(clicked(&driver, button), "{:?}", driver.events());
    let pointer: Vec<_> = driver
        .events()
        .into_iter()
        .filter(|e| matches!(e, Event::Pointer(_)))
        .collect();
    assert!(
        pointer.is_empty(),
        "the surface took the press: {pointer:?}"
    );
    assert!(!driver.captured(pane), "the surface holds a capture");
}

// ---- menus -----------------------------------------------------------------

/// Edit → Select All, chosen with real clicks, selects the text of the field
/// that was focused before the menu took GTK's focus.
fn edit_roles_act_on_the_field_focused_before_the_menu() {
    let app = || {
        App::new()
            .window(
                Window::new("Edit", || {
                    Column::new()
                        .padding(12.0)
                        .child(TextInput::new().text(|| "abc".to_string()).test_id("field"))
                        .into()
                })
                .size(300.0, 160.0),
            )
            .menu_bar(|| MenuBar::new().menu(Menu::standard_edit()))
    };
    let mut driver = boot(app());
    let field = by_test_id(app(), "field");
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    let editable = driver
        .native_widget(field)
        .and_then(|w| w.dynamic_cast::<gtk4::Editable>().ok())
        .expect("an editable");
    editable.select_region(3, 3);
    driver.pump(SETTLE);
    assert_eq!(editable.selection_bounds(), None, "no selection to start");
    driver
        .choose_menu_item(MAIN, &["Edit", "Select All"])
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(editable.selection_bounds(), Some((0, 3)));
}

fn context_log_app(log: &Log) -> App {
    let (l1, l2) = (log.clone(), log.clone());
    App::new().window(
        Window::new("Nested", move || {
            let (l1, l2) = (l1.clone(), l2.clone());
            Column::new()
                .padding(20.0)
                .child(
                    Surface::new()
                        .padding(20.0)
                        .background(Rgba::rgb(220, 220, 240))
                        .test_id("pane")
                        .context_menu(move || {
                            Menu::new("").item(MenuItem::new("Pane action", push(&l1, "pane")))
                        })
                        .child(Button::new("Row").context_menu(move || {
                            Menu::new("").item(MenuItem::new("Row action", push(&l2, "row")))
                        })),
                )
                .into()
        })
        .size(300.0, 200.0),
    )
}

/// A secondary click on a button with its own menu, inside a surface with
/// another, opens the button's.
fn the_innermost_context_menu_wins() {
    let log: Log = Rc::default();
    let mut driver = boot(context_log_app(&log));
    let row = find_text(&driver, "Row");
    driver.secondary_click(row).unwrap();
    driver.pump(SETTLE);
    assert_eq!(driver.context_menu().map(|c| c.0), Some(row));
    assert_eq!(driver.context_menu_lines(), ["Row action"]);
    driver.choose_context_menu_item(&["Row action"]).unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["row"]);
    // Outside the button, the pane's own menu.
    let pane = by_test_id(context_log_app(&log), "pane");
    driver.pointer_move(pane, 5.0, 5.0).unwrap();
    driver.pointer_button(3, true).unwrap();
    driver.pointer_button(3, false).unwrap();
    driver.pump(SETTLE);
    assert_eq!(driver.context_menu().map(|c| c.0), Some(pane));
    driver.dismiss_context_menu().unwrap();
    driver.pump(SETTLE);
}

/// A filled shape with a context menu and no pointer events is a target
/// for the secondary click.
fn a_shape_with_only_a_context_menu_gets_it() {
    let app = || {
        App::new().window(
            Window::new("Shape menu", || {
                Column::new()
                    .padding(20.0)
                    .child(
                        Shape::new(PathBuilder::ellipse(10.0, 10.0))
                            .width(60.0)
                            .height(60.0)
                            .fill(Rgba::rgb(200, 40, 40))
                            .test_id("dot")
                            .context_menu(|| Menu::new("").item(MenuItem::new("Recolour", || {}))),
                    )
                    .into()
            })
            .size(200.0, 140.0),
        )
    };
    let mut driver = boot(app());
    let dot = by_test_id(app(), "dot");
    driver.secondary_click(dot).unwrap();
    driver.pump(SETTLE);
    assert_eq!(driver.context_menu().map(|c| c.0), Some(dot));
    driver.dismiss_context_menu().unwrap();
    driver.pump(SETTLE);
}

/// After the app changes an item's check and enabled state, a window opened
/// later shows the current state, not the bar's first.
fn a_new_window_gets_the_current_menu_item_state() {
    let flag = signal(false);
    let app = App::new()
        .window(
            Window::new("First", move || {
                Column::new()
                    .child(Button::new("Flip").on_click(move || flag.set(!flag.get())))
                    .child(Button::new("Open").on_click(|| {
                        open_window(Window::new("Later", || Text::new("later").into()));
                    }))
                    .into()
            })
            .size(300.0, 120.0),
        )
        .menu_bar(move || {
            MenuBar::new().menu(
                Menu::new("View")
                    .item(MenuItem::new("Sidebar", || {}).checked(move || !flag.get()))
                    .item(MenuItem::new("Export", || {}).enabled(move || flag.get())),
            )
        });
    let mut driver = boot(app);
    assert_eq!(
        driver.menu_item_state(MAIN, &["View", "Sidebar"]),
        Some((true, Some(true)))
    );
    assert_eq!(
        driver.menu_item_state(MAIN, &["View", "Export"]),
        Some((false, None))
    );
    let flip = find_text(&driver, "Flip");
    driver.perform(flip, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(
        driver.menu_item_state(MAIN, &["View", "Sidebar"]),
        Some((true, Some(false)))
    );
    let open = find_text(&driver, "Open");
    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    let later = WindowId(2);
    assert_eq!(
        driver.menu_item_state(later, &["View", "Sidebar"]),
        Some((true, Some(false))),
        "checked state in the new window"
    );
    assert_eq!(
        driver.menu_item_state(later, &["View", "Export"]),
        Some((true, None)),
        "enabled state in the new window"
    );
}

// ---- alerts ----------------------------------------------------------------

/// Alerts A and B are asked for together; A's completion asks for C. After
/// A, only B shows; after B, C.
fn an_alert_asked_for_by_a_completion_waits_its_turn() {
    let answers: Log = Rc::default();
    let a = answers.clone();
    let mut driver = boot(
        App::new().window(
            Window::new("Queue", move || {
                let a = a.clone();
                Button::new("Ask")
                    .on_click(move || {
                        let (a1, a2) = (a.clone(), a.clone());
                        show_alert(AlertOptions::new("A"), move |_| {
                            a1.borrow_mut().push("A".into());
                            let a3 = a1.clone();
                            show_alert(AlertOptions::new("C"), move |_| {
                                a3.borrow_mut().push("C".into())
                            });
                        });
                        show_alert(AlertOptions::new("B"), move |_| {
                            a2.borrow_mut().push("B".into())
                        });
                    })
                    .into()
            })
            .size(300.0, 120.0),
        ),
    );
    let ask = find_text(&driver, "Ask");
    driver.perform(ask, NativeAction::Click);
    driver.pump(SETTLE);
    let shown = driver.alerts();
    assert_eq!(shown.len(), 1, "{shown:?}");
    driver.respond_to_alert(shown[0].0, Some(0)).unwrap();
    driver.pump(SETTLE);
    let shown = driver.alerts();
    assert_eq!(shown.len(), 1, "one alert at a time: {shown:?}");
    let b = shown[0].0;
    driver.respond_to_alert(b, Some(0)).unwrap();
    driver.pump(SETTLE);
    let shown = driver.alerts();
    assert_eq!(shown.len(), 1, "{shown:?}");
    driver.respond_to_alert(shown[0].0, Some(0)).unwrap();
    driver.pump(SETTLE);
    assert_eq!(*answers.borrow(), ["A", "B", "C"]);
}

/// Two windows; the first shows an alert. The second window's button is
/// clicked with a real click while it is up.
fn two_windows_with_alert(presentation: DialogPresentation) -> (GtkTestDriver, WidgetId) {
    let mut driver = boot(
        App::new()
            .window(
                Window::new("Owner", move || {
                    Button::new("Ask")
                        .on_click(move || {
                            show_alert(
                                AlertOptions::new("Sure?").presentation(presentation),
                                |_| {},
                            );
                        })
                        .into()
                })
                .size(200.0, 80.0),
            )
            .window(
                // Larger, and its button far from the origin, where the
                // owner and the alert sit without a window manager.
                Window::new("Other", || {
                    Column::new()
                        .padding((300.0, 260.0))
                        .child(Button::new("Elsewhere").on_click(|| {}))
                        .into()
                })
                .size(760.0, 660.0),
            ),
    );
    let ask = find_text(&driver, "Ask");
    driver.perform(ask, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(driver.alerts().len(), 1);
    let elsewhere = find_text(&driver, "Elsewhere");
    driver.clear_events();
    real_click(&mut driver, elsewhere);
    (driver, elsewhere)
}

fn a_sheet_blocks_only_its_window() {
    let (mut driver, elsewhere) = two_windows_with_alert(DialogPresentation::Sheet);
    assert!(
        clicked(&driver, elsewhere),
        "the other window took the click: {:?}",
        driver.events()
    );
    let id = driver.alerts()[0].0;
    driver.respond_to_alert(id, Some(0)).unwrap();
    driver.pump(SETTLE);
}

fn a_modal_alert_blocks_every_window() {
    let (mut driver, elsewhere) = two_windows_with_alert(DialogPresentation::Modal);
    assert!(
        !clicked(&driver, elsewhere),
        "an app-modal alert blocks the other window"
    );
    let id = driver.alerts()[0].0;
    driver.respond_to_alert(id, Some(0)).unwrap();
    driver.pump(SETTLE);
}

// ---- frame check -----------------------------------------------------------

/// A widget presented a point away from its frame (as a canvas bug would
/// place it) is reported: the check does not skip it.
fn the_frame_check_catches_a_displaced_widget() {
    let mut driver = boot(
        App::new().window(
            Window::new("Check", || {
                Column::new()
                    .padding(12.0)
                    .child(Button::new("Placed"))
                    .into()
            })
            .size(300.0, 120.0),
        ),
    );
    assert!(driver.allocation_mismatches().is_empty());
    let button = find_text(&driver, "Placed");
    driver.displace(button, 1.0);
    driver.pump(SETTLE);
    let found = driver.allocation_mismatches();
    assert!(
        found.iter().any(|m| m.id == button),
        "the displaced button is a mismatch: {found:?}"
    );
}

// ---- system colours --------------------------------------------------------

fn theme_label_color() -> Rgba {
    let probe = gtk4::Label::new(None);
    #[allow(deprecated)]
    let c = ["window_fg_color", "theme_fg_color"]
        .iter()
        .find_map(|n| probe.style_context().lookup_color(n))
        .expect("a label colour");
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgba::new(
        byte(c.red()),
        byte(c.green()),
        byte(c.blue()),
        byte(c.alpha()),
    )
}

/// Switching the GTK theme while running (Adwaita to HighContrast, both
/// light) repaints system colours with the new theme's.
fn system_colors_follow_a_live_theme_change() {
    let settings = gtk4::Settings::default().unwrap();
    let was = settings.gtk_theme_name();
    let app = || {
        App::new().window(
            Window::new("Theme", || {
                Column::new()
                    .padding(12.0)
                    .child(
                        Surface::new()
                            .width(40.0)
                            .height(40.0)
                            .background(SystemColor::Label)
                            .test_id("swatch"),
                    )
                    .into()
            })
            .size(200.0, 100.0),
        )
    };
    let mut driver = boot(app());
    driver.simulate_system_appearance(Some(Appearance::Light));
    driver.pump(SETTLE);
    let swatch = by_test_id(app(), "swatch");
    let before = driver.surface_paint(swatch).unwrap().background;
    assert_eq!(before, Some(theme_label_color()));
    settings.set_gtk_theme_name(Some("HighContrast"));
    driver.pump(SETTLE);
    let high_contrast = theme_label_color();
    let after = driver.surface_paint(swatch).unwrap().background;
    settings.set_gtk_theme_name(was.as_deref());
    driver.pump(SETTLE);
    driver.simulate_system_appearance(None);
    assert_ne!(before, Some(high_contrast), "the themes differ");
    assert_eq!(after, Some(high_contrast), "repainted with the new theme");
}

// ---- windows ---------------------------------------------------------------

/// `open_window(..).close()` in one handler: the window is never shown (GTK
/// warns, and the harness fails, if a destroyed window is presented).
fn a_window_opened_and_closed_in_one_handler_is_never_shown() {
    let mut driver = boot(
        App::new().window(
            Window::new("Main", || {
                Button::new("Blink")
                    .on_click(|| {
                        open_window(Window::new("Blink", || Text::new("x").into())).close();
                    })
                    .into()
            })
            .size(200.0, 80.0),
        ),
    );
    let blink = find_text(&driver, "Blink");
    driver.perform(blink, NativeAction::Click);
    driver.pump(SETTLE);
    let titles: Vec<String> = gtk4::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk4::Window>().ok())
        .filter(|w| w.is_visible())
        .filter_map(|w| w.title().map(|t| t.to_string()))
        .collect();
    assert!(!titles.iter().any(|t| t == "Blink"), "{titles:?}");
    assert!(pump_until(&mut driver, SETTLE, |d| !d.is_quit()));
}
