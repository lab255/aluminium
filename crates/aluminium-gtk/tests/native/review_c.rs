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
        "a_heading_only_alert_in_a_small_window_is_not_squeezed",
        a_heading_only_alert_in_a_small_window_is_not_squeezed,
    ),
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
        "a_modal_alert_blocks_a_window_opened_while_it_is_up",
        a_modal_alert_blocks_a_window_opened_while_it_is_up,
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
    (
        "a_modal_alert_blocks_an_open_sheet",
        a_modal_alert_blocks_an_open_sheet,
    ),
    (
        "two_file_sheets_block_their_window_until_both_end",
        two_file_sheets_block_their_window_until_both_end,
    ),
    (
        "closing_a_window_cancels_its_open_panel",
        closing_a_window_cancels_its_open_panel,
    ),
    (
        "ordinary_updates_do_not_reread_the_palette",
        ordinary_updates_do_not_reread_the_palette,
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

/// libadwaita's app-modal alert, drawn inside its window, blocks a window
/// opened while it is up (posted from elsewhere, as a timer or worker
/// would), not only the windows that were open when it went up; and gives
/// it back when answered.
fn a_modal_alert_blocks_a_window_opened_while_it_is_up() {
    if !GtkTestDriver::uses_libadwaita() {
        // GTK's own modal alert window blocks its whole window group.
        return;
    }
    let handle: Rc<RefCell<Option<aluminium_core::UiHandle>>> = Rc::default();
    let h = handle.clone();
    let mut driver = boot(
        App::new().window(
            Window::new("Owner", move || {
                let h = h.clone();
                Button::new("Ask")
                    .on_click(move || {
                        *h.borrow_mut() = aluminium_core::runtime::ui_handle();
                        show_alert(
                            AlertOptions::new("Sure?").presentation(DialogPresentation::Modal),
                            |_| {},
                        );
                    })
                    .into()
            })
            // Above libadwaita 1.6+'s compact dialog height, so the alert
            // is drawn inside (a small window gets it in a window of its
            // own: a_heading_only_alert_in_a_small_window_is_not_squeezed).
            .size(640.0, 480.0),
        ),
    );
    driver.perform(find_text(&driver, "Ask"), NativeAction::Click);
    driver.pump(SETTLE);
    let alerts = driver.alerts();
    assert_eq!(alerts.len(), 1);
    assert!(driver.alert_window(alerts[0].0).is_none(), "drawn inside");
    let ui = handle.borrow().clone().expect("a UI handle");
    ui.run_on_ui(|| {
        open_window(Window::new("Later", || Text::new("later").into()).size(300.0, 200.0));
    })
    .unwrap();
    driver.pump(SETTLE);
    let later = (1..10)
        .map(WindowId)
        .filter_map(|id| driver.window(id))
        .find(|w| w.title().as_deref() == Some("Later"))
        .expect("the window opened later");
    assert!(later.is_visible());
    assert!(!later.is_sensitive(), "blocked by the app-modal alert");
    // Without a window manager it opened on top of the alert: move it off
    // before the alert's button is clicked.
    driver
        .place_native_window(later.upcast_ref(), 700, 500)
        .unwrap();
    driver.respond_to_alert(alerts[0].0, Some(0)).unwrap();
    driver.pump(SETTLE);
    assert!(driver.alerts().is_empty(), "answered");
    assert!(
        driver.window(MAIN).unwrap().is_sensitive(),
        "owner sensitive"
    );
    assert!(later.is_sensitive(), "given back");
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
    if GtkTestDriver::uses_libadwaita() {
        // libadwaita draws its own stylesheet whatever `gtk-theme-name`
        // says (its high contrast follows the portal): this is the plain
        // GTK configuration's behaviour, which the suite also runs
        // (ALUMINIUM_GTK_ADWAITA=0, and --no-default-features).
        eprintln!("plain GTK only: libadwaita ignores gtk-theme-name");
        return;
    }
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

// ---- round 3: modality -----------------------------------------------------

/// A sheet is up in one window when another window's app-modal alert goes
/// up: the sheet is blocked too (a real click on its button does nothing)
/// until the app-modal alert ends.
fn a_modal_alert_blocks_an_open_sheet() {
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
    for title in ["Show sheet", "Show modal"] {
        let button = find_text(&driver, title);
        driver.perform(button, NativeAction::Click);
        driver.pump(SETTLE);
    }
    let alerts = driver.alerts();
    assert_eq!(alerts.len(), 2, "{alerts:?}");
    let sheet = alerts.iter().find(|a| a.1 == Some(MAIN)).unwrap().0;
    let modal = alerts.iter().find(|a| a.1 != Some(MAIN)).unwrap().0;
    // Apart, so the click on the sheet lands on the sheet.
    // (With libadwaita the alert may be drawn inside its window: move that.)
    let in_window = driver.alert_window(modal).is_none();
    let modal_window = driver.alert_window(modal).unwrap_or_else(|| {
        let root = driver.alert_widget(modal).unwrap().root().unwrap();
        root.downcast::<gtk4::Window>().unwrap()
    });
    driver.place_native_window(&modal_window, 600, 400).unwrap();
    driver.pump(SETTLE);

    driver.respond_to_alert(sheet, Some(0)).unwrap();
    driver.pump(SETTLE);
    assert_eq!(
        driver.alerts().len(),
        2,
        "the sheet took a click while an app-modal alert was up"
    );

    // The app-modal alert ends (back at the origin, where the driver's
    // clicks expect a toplevel): the sheet answers again.
    driver.place_native_window(&modal_window, 0, 0).unwrap();
    driver.respond_to_alert(modal, Some(0)).unwrap();
    driver.pump(SETTLE);
    assert_eq!(
        driver.alerts().iter().map(|a| a.0).collect::<Vec<_>>(),
        [sheet]
    );
    if in_window {
        // The alert was drawn in its owner window, still open over the
        // sheet's window: apart again.
        driver.place_native_window(&modal_window, 600, 400).unwrap();
        driver.pump(SETTLE);
    }
    driver.respond_to_alert(sheet, Some(0)).unwrap();
    assert!(
        pump_until(&mut driver, Duration::from_secs(2), |d| d
            .alerts()
            .is_empty()),
        "the sheet answered once the app-modal alert ended"
    );
}

/// The FileChooser portal requests this process sends (when a desktop
/// portal owns the chooser): seen by a filter on the shared session bus
/// connection, which GTK's portal client uses.
pub(crate) struct PortalWatch {
    connection: Option<gtk4::gio::DBusConnection>,
    filter: Option<gtk4::gio::FilterId>,
    seen: std::sync::Arc<std::sync::Mutex<Vec<PortalRequest>>>,
}

/// One FileChooser portal call: its method, parent window handle and the
/// `multiple` and `directory` options.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PortalRequest {
    pub method: String,
    pub parent: String,
    pub multiple: bool,
    pub directory: bool,
}

impl PortalWatch {
    pub(crate) fn start() -> Self {
        use gtk4::gio;
        let seen: std::sync::Arc<std::sync::Mutex<Vec<PortalRequest>>> = Default::default();
        let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok();
        let filter = connection.as_ref().map(|c| {
            let seen = seen.clone();
            c.add_filter(move |_, message, incoming| {
                if !incoming
                    && message.message_type() == gio::DBusMessageType::MethodCall
                    && message.interface().as_deref() == Some("org.freedesktop.portal.FileChooser")
                {
                    if let Some(body) = message.body() {
                        let options = gtk4::glib::VariantDict::new(Some(&body.child_value(2)));
                        let flag =
                            |key: &str| options.lookup::<bool>(key).ok().flatten().unwrap_or(false);
                        seen.lock().unwrap().push(PortalRequest {
                            method: message.member().map(|m| m.to_string()).unwrap_or_default(),
                            parent: body.child_value(0).get::<String>().unwrap_or_default(),
                            multiple: flag("multiple"),
                            directory: flag("directory"),
                        });
                    }
                }
                Some(message.clone())
            })
        });
        PortalWatch {
            connection,
            filter,
            seen,
        }
    }

    pub(crate) fn requests(&self) -> Vec<PortalRequest> {
        self.seen.lock().unwrap().clone()
    }
}

impl Drop for PortalWatch {
    fn drop(&mut self) {
        if let (Some(connection), Some(filter)) = (&self.connection, self.filter.take()) {
            connection.remove_filter(filter);
        }
    }
}

/// One handler asks for two file sheets on one window: the window stays
/// blocked (a real click does nothing) until both have ended, not just
/// the first to end, and nothing warns (the harness fails on a GTK
/// critical). With a desktop portal the portal owns both choosers and
/// their modality: then both requests are sent, each parented to the
/// window.
fn two_file_sheets_block_their_window_until_both_end() {
    let portal = PortalWatch::start();
    let mut driver = boot(
        App::new().window(
            Window::new("Owner", || {
                Column::new()
                    .child(Button::new("Ask").on_click(|| {
                        for title in ["First", "Second"] {
                            choose_files(
                                FileDialogOptions::new(title)
                                    .presentation(DialogPresentation::Sheet),
                                |_| {},
                            );
                        }
                    }))
                    .child(Button::new("Owner edit").on_click(|| {}))
                    .into()
            })
            .size(220.0, 150.0),
        ),
    );
    let ask = find_text(&driver, "Ask");
    let edit = find_text(&driver, "Owner edit");
    driver.clear_events();
    real_click(&mut driver, edit);
    assert!(clicked(&driver, edit), "the owner answers before");

    driver.perform(ask, NativeAction::Click);
    let opened = pump_until(&mut driver, Duration::from_secs(5), |d| {
        d.file_chooser_windows().len() == 2 || portal.requests().len() == 2
    });
    assert!(opened, "both choosers opened");
    if driver.file_chooser_windows().is_empty() {
        let requests = portal.requests();
        assert!(
            requests.iter().all(|r| r.parent.starts_with("x11:")),
            "{requests:?}"
        );
        driver.cancel_file_dialogs();
        driver.pump(SETTLE);
        return;
    }
    // Clear of the owner, so a click on the owner reaches it.
    let choosers = driver.file_chooser_windows();
    for chooser in &choosers {
        driver.place_native_window(chooser, 400, 0).unwrap();
    }
    driver.pump(SETTLE);
    driver.clear_events();
    real_click(&mut driver, edit);
    assert!(
        !clicked(&driver, edit),
        "the owner is blocked by both sheets"
    );

    let titled = |d: &GtkTestDriver, title: &str| {
        d.file_chooser_windows()
            .into_iter()
            .find(|w| w.title().as_deref() == Some(title))
    };
    let second = titled(&driver, "Second").expect("the Second chooser");
    driver.cancel_file_chooser(&second).unwrap();
    assert!(
        pump_until(&mut driver, Duration::from_secs(3), |d| d
            .open_file_dialogs()
            == 1),
        "the Second sheet ended"
    );
    assert!(
        titled(&driver, "First").is_some(),
        "the First sheet is still up"
    );
    driver.clear_events();
    real_click(&mut driver, edit);
    assert!(
        !clicked(&driver, edit),
        "the owner took a click while the First sheet was still up"
    );

    let first = titled(&driver, "First").unwrap();
    driver.cancel_file_chooser(&first).unwrap();
    assert!(
        pump_until(&mut driver, Duration::from_secs(3), |d| d
            .open_file_dialogs()
            == 0),
        "the First sheet ended"
    );
    driver.pump(SETTLE);
    driver.clear_events();
    real_click(&mut driver, edit);
    assert!(clicked(&driver, edit), "the owner answers once both ended");
}

/// The user closes a window while its file panel is open: the panel is
/// cancelled (one cancelled `FileDialogFinished`) and goes. With a desktop
/// portal, cancelling it after its window was destroyed crashed GTK.
fn closing_a_window_cancels_its_open_panel() {
    let portal = PortalWatch::start();
    let mut driver = boot(
        App::new().quit_on_last_window_closed(false).window(
            Window::new("Panel owner", || {
                Button::new("Open")
                    .on_click(|| choose_files(FileDialogOptions::new("Pick"), |_| {}))
                    .into()
            })
            .size(200.0, 80.0),
        ),
    );
    let open = find_text(&driver, "Open");
    real_click(&mut driver, open);
    assert!(
        pump_until(&mut driver, Duration::from_secs(5), |d| {
            !d.file_chooser_windows().is_empty() || !portal.requests().is_empty()
        }),
        "the panel opened"
    );
    driver.clear_events();
    driver.request_close(MAIN);
    assert!(
        pump_until(&mut driver, Duration::from_secs(3), |d| {
            d.open_file_dialogs() == 0 && d.file_chooser_windows().is_empty()
        }),
        "the panel went with its window"
    );
    let finished: Vec<Event> = driver
        .events()
        .into_iter()
        .filter(|e| matches!(e, Event::FileDialogFinished(_)))
        .collect();
    assert_eq!(finished.len(), 1, "{finished:?}");
}

// ---- round 3: palette ------------------------------------------------------

/// Ordinary updates (a label's text, through real clicks) never re-read
/// the system palette: only a theme or appearance change does.
fn ordinary_updates_do_not_reread_the_palette() {
    let mut driver = boot(
        App::new().window(
            Window::new("Counter", || {
                let n = signal(0);
                Column::new()
                    .child(Button::new("Next").on_click(move || n.set(n.get() + 1)))
                    .child(Text::dynamic(move || format!("count {}", n.get())))
                    .into()
            })
            .size(200.0, 100.0),
        ),
    );
    let next = find_text(&driver, "Next");
    let before = driver.palette_reads();
    for _ in 0..10 {
        real_click(&mut driver, next);
    }
    driver.pump(SETTLE);
    find_text(&driver, "count 10");
    assert_eq!(
        driver.palette_reads(),
        before,
        "ten text updates re-read the palette"
    );
}

/// A heading-only alert in a small window (400 x 260): drawn inside only
/// if libadwaita can give it its full size there (libadwaita 1.9 would
/// allocate it 9 px below its minimum, and warn: the harness fails on
/// that), else in a window of its own (Astra round 2).
fn a_heading_only_alert_in_a_small_window_is_not_squeezed() {
    for presentation in [DialogPresentation::Modal, DialogPresentation::Sheet] {
        let mut driver = boot(
            App::new().window(
                Window::new("Small", move || {
                    Button::new("Ask")
                        .on_click(move || {
                            show_alert(
                                AlertOptions::new("Sure?").presentation(presentation),
                                |_| {},
                            );
                        })
                        .into()
                })
                .size(400.0, 260.0),
            ),
        );
        driver.perform(find_text(&driver, "Ask"), NativeAction::Click);
        driver.pump(SETTLE);
        let alerts = driver.alerts();
        assert_eq!(alerts.len(), 1, "{presentation:?}");
        driver.respond_to_alert(alerts[0].0, Some(0)).unwrap();
        driver.pump(SETTLE);
    }
}
