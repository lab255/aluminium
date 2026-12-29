//! WS-6 Phase C: menus, alerts, pointer input, the presentation
//! primitives, transactions, the waker, dynamic windows, the environment
//! and the zero-window lifecycle, natively. Input goes through the X
//! server (XTEST), so GTK's own popovers, dialogs and controllers run.

use crate::harness::Case;
use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Mutation, Prop};
use aluminium_core::{Event, HeuristicMeasurer, WidgetId, WindowId};
use aluminium_gtk::{GtkTestDriver, ShapeColors};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

#[path = "../../../../tests/native/gradients.rs"]
mod gradients;

pub const CASES: &[Case] = &[
    (
        "gradients_have_the_contracts_pixels",
        gradients_have_the_contracts_pixels,
    ),
    (
        "a_background_thread_post_is_observed_natively",
        a_background_thread_post_is_observed_natively,
    ),
    (
        "the_app_stays_running_with_zero_windows",
        the_app_stays_running_with_zero_windows,
    ),
    (
        "the_production_loop_runs_with_zero_windows",
        the_production_loop_runs_with_zero_windows,
    ),
    (
        "the_menu_bar_shows_the_apps_menus",
        the_menu_bar_shows_the_apps_menus,
    ),
    (
        "choosing_a_menu_bar_item_runs_its_handler",
        choosing_a_menu_bar_item_runs_its_handler,
    ),
    (
        "a_menu_item_disabled_after_the_choice_still_runs",
        a_menu_item_disabled_after_the_choice_still_runs,
    ),
    (
        "an_open_bar_menu_is_a_snapshot",
        an_open_bar_menu_is_a_snapshot,
    ),
    (
        "a_bar_choice_is_delivered_before_the_bar_changes",
        a_bar_choice_is_delivered_before_the_bar_changes,
    ),
    (
        "menu_item_state_follows_the_app",
        menu_item_state_follows_the_app,
    ),
    (
        "a_menu_shortcut_chooses_its_enabled_item",
        a_menu_shortcut_chooses_its_enabled_item,
    ),
    (
        "a_dynamic_window_gets_the_menu_bar",
        a_dynamic_window_gets_the_menu_bar,
    ),
    (
        "control_w_closes_the_window_without_a_menu_bar",
        control_w_closes_the_window_without_a_menu_bar,
    ),
    (
        "a_secondary_click_opens_the_context_menu_and_runs_its_choice",
        a_secondary_click_opens_the_context_menu_and_runs_its_choice,
    ),
    (
        "escape_dismisses_the_context_menu",
        escape_dismisses_the_context_menu,
    ),
    (
        "hiding_the_widget_closes_its_context_menu",
        hiding_the_widget_closes_its_context_menu,
    ),
    (
        "shift_f10_asks_for_the_focused_widgets_context_menu",
        shift_f10_asks_for_the_focused_widgets_context_menu,
    ),
    (
        "an_alert_shows_its_buttons_and_reports_the_choice_once",
        an_alert_shows_its_buttons_and_reports_the_choice_once,
    ),
    (
        "escape_on_an_alert_chooses_its_cancel_button",
        escape_on_an_alert_chooses_its_cancel_button,
    ),
    (
        "an_alert_too_big_for_its_window_is_gtks_own",
        an_alert_too_big_for_its_window_is_gtks_own,
    ),
    (
        "return_answers_an_in_window_alert_with_its_default",
        return_answers_an_in_window_alert_with_its_default,
    ),
    (
        "alerts_in_one_window_are_shown_one_at_a_time",
        alerts_in_one_window_are_shown_one_at_a_time,
    ),
    (
        "closing_a_window_drops_its_alert",
        closing_a_window_drops_its_alert,
    ),
    (
        "a_pointer_drag_is_captured_outside_the_frame",
        a_pointer_drag_is_captured_outside_the_frame,
    ),
    (
        "a_press_goes_through_to_the_sibling_beneath_before_what_they_are_in",
        a_press_goes_through_to_the_sibling_beneath_before_what_they_are_in,
    ),
    (
        "a_press_handed_to_the_sibling_beneath_is_like_any_other",
        a_press_handed_to_the_sibling_beneath_is_like_any_other,
    ),
    (
        "a_press_on_a_disabled_widget_is_nobodys",
        a_press_on_a_disabled_widget_is_nobodys,
    ),
    (
        "a_disabled_cell_keeps_its_keys_its_wheel_and_its_menu",
        a_disabled_cell_keeps_its_keys_its_wheel_and_its_menu,
    ),
    (
        "a_disabled_cell_takes_no_tap_and_no_accessible_press",
        a_disabled_cell_takes_no_tap_and_no_accessible_press,
    ),
    (
        "the_first_click_after_a_wait_counts",
        the_first_click_after_a_wait_counts,
    ),
    (
        "so_does_the_first_after_a_table_or_a_tool_waits",
        so_does_the_first_after_a_table_or_a_tool_waits,
    ),
    (
        "a_press_in_a_pane_of_a_split_view_is_the_panes",
        a_press_in_a_pane_of_a_split_view_is_the_panes,
    ),
    (
        "a_press_on_a_scroll_bar_or_a_divider_is_not_the_surfaces_beneath",
        a_press_on_a_scroll_bar_or_a_divider_is_not_the_surfaces_beneath,
    ),
    (
        "a_press_let_through_to_a_button_is_the_buttons_or_nobodys",
        a_press_let_through_to_a_button_is_the_buttons_or_nobodys,
    ),
    (
        "a_press_goes_through_a_focusable_surface_that_takes_none",
        a_press_goes_through_a_focusable_surface_that_takes_none,
    ),
    (
        "a_second_quick_press_counts_two",
        a_second_quick_press_counts_two,
    ),
    (
        "hiding_a_captured_surface_cancels_the_pointer",
        hiding_a_captured_surface_cancels_the_pointer,
    ),
    (
        "hover_moves_need_the_hover_mask",
        hover_moves_need_the_hover_mask,
    ),
    (
        "a_driver_hover_leaves_when_the_pointer_started_inside",
        a_driver_hover_leaves_when_the_pointer_started_inside,
    ),
    ("cursors_reach_gtk", cursors_reach_gtk),
    (
        "a_shape_is_drawn_with_its_fill",
        a_shape_is_drawn_with_its_fill,
    ),
    (
        "a_surface_shadow_is_drawn_outside_its_frame",
        a_surface_shadow_is_drawn_outside_its_frame,
    ),
    (
        "a_pill_radius_draws_a_pill_wide_or_tall",
        a_pill_radius_draws_a_pill_wide_or_tall,
    ),
    (
        "corner_radii_and_opacity_are_drawn",
        corner_radii_and_opacity_are_drawn,
    ),
    (
        "a_transaction_animates_the_frame",
        a_transaction_animates_the_frame,
    ),
    (
        "a_transaction_animates_opacity",
        a_transaction_animates_opacity,
    ),
    (
        "the_environment_follows_gtk_settings",
        the_environment_follows_gtk_settings,
    ),
    (
        "system_colors_come_from_the_theme_and_follow_the_appearance",
        system_colors_come_from_the_theme_and_follow_the_appearance,
    ),
    (
        "showing_an_a11y_hidden_widget_announces_nothing",
        showing_an_a11y_hidden_widget_announces_nothing,
    ),
    (
        "file_dialogs_choose_several_files_and_folders",
        file_dialogs_choose_several_files_and_folders,
    ),
    (
        "file_dialogs_open_gtk_in_the_requested_mode",
        file_dialogs_open_gtk_in_the_requested_mode,
    ),
];

const MAIN: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(400);

type Log = Rc<RefCell<Vec<String>>>;

fn log() -> Log {
    Rc::default()
}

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

fn click_text(driver: &mut GtkTestDriver, text: &str) {
    let id = find_text(driver, text).unwrap_or_else(|| panic!("no {text:?}"));
    driver.perform(id, NativeAction::Click);
    driver.pump(SETTLE);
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

fn has_event(driver: &GtkTestDriver, f: impl Fn(&Event) -> bool) -> bool {
    driver.events().iter().any(f)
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

// ---- threads and lifecycle -------------------------------------------------

thread_local! {
    static POSTED: RefCell<Option<Signal<String>>> = const { RefCell::new(None) };
}

fn a_background_thread_post_is_observed_natively() {
    let mut driver = boot(
        App::new().window(
            Window::new("Posts", || {
                let text = signal("waiting".to_string());
                POSTED.with(|p| *p.borrow_mut() = Some(text));
                Text::dynamic(move || text.get()).into()
            })
            .size(300.0, 120.0),
        ),
    );
    assert!(find_text(&driver, "waiting").is_some());
    driver.clear_events();
    let handle = driver.core().handle();
    std::thread::spawn(move || {
        handle
            .run_on_ui(|| {
                POSTED.with(|p| p.borrow().unwrap().set("from a thread".to_string()));
            })
            .expect("the UI is running");
    })
    .join()
    .unwrap();
    assert!(
        pump_until(&mut driver, Duration::from_secs(3), |d| find_text(
            d,
            "from a thread"
        )
        .is_some()),
        "the label shows the post"
    );
    assert!(
        has_event(&driver, |e| matches!(e, Event::Wake)),
        "the waker delivered Event::Wake: {:?}",
        driver.events()
    );
}

static TICKS: AtomicUsize = AtomicUsize::new(0);

fn the_app_stays_running_with_zero_windows() {
    let mut driver = boot(
        App::new()
            .window(Window::new("Companion", || Text::new("hello").into()).size(300.0, 120.0))
            .quit_on_last_window_closed(false),
    );
    let handle = driver.core().handle();
    // A timer started from a background post belongs to no window.
    let h = handle.clone();
    std::thread::spawn(move || {
        h.run_on_ui(|| {
            interval(20, || {
                TICKS.fetch_add(1, Ordering::SeqCst);
            })
            .detach();
        })
        .unwrap();
    })
    .join()
    .unwrap();
    assert!(pump_until(&mut driver, Duration::from_secs(2), |_| {
        TICKS.load(Ordering::SeqCst) > 0
    }));

    driver.request_close(MAIN);
    driver.pump(SETTLE);
    assert!(
        driver.window(MAIN).is_none_or(|w| !w.is_visible()),
        "the window closed"
    );
    assert!(!driver.is_quit(), "the app keeps running with zero windows");
    let before = TICKS.load(Ordering::SeqCst);
    assert!(
        pump_until(&mut driver, Duration::from_secs(2), |_| TICKS
            .load(Ordering::SeqCst)
            >= before + 3),
        "timers keep firing after the last window closed"
    );

    // A background thread opens a window again.
    std::thread::spawn(move || {
        handle
            .run_on_ui(|| {
                open_window(Window::new("Again", || Text::new("back").into()).size(200.0, 80.0));
            })
            .unwrap();
    })
    .join()
    .unwrap();
    assert!(
        pump_until(&mut driver, Duration::from_secs(3), |d| d
            .window(WindowId(2))
            .is_some_and(|w| w.is_visible())),
        "the posted window opened"
    );
    let window = driver.window(WindowId(2)).unwrap();
    assert_eq!(window.title().as_deref(), Some("Again"));
    assert!(find_text(&driver, "back").is_some());
}

static LOOP_TICKS: AtomicUsize = AtomicUsize::new(0);
static ZERO_WINDOW_TICKS: AtomicUsize = AtomicUsize::new(0);
static REOPENED_SHOWN: AtomicUsize = AtomicUsize::new(0);

/// The titles of this case's visible windows. Earlier cases in this
/// process leave windows of their own, which are left out.
fn visible_titles() -> Vec<String> {
    gtk4::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk4::Window>().ok())
        .filter(|w| w.is_visible())
        .filter(|w| matches!(w.title().as_deref(), Some("Launcher" | "Again")))
        .filter_map(|w| w.title().map(|t| t.to_string()))
        .collect()
}

/// The production loop (`GtkBackend::run`, a real `GtkApplication`): an
/// app that keeps running with no windows is held, its timer keeps
/// ticking, and it can open a window again. Without the hold, GTK ends
/// the application when its last window closes.
fn the_production_loop_runs_with_zero_windows() {
    use aluminium_gtk::GtkBackend;
    LOOP_TICKS.store(0, Ordering::SeqCst);
    ZERO_WINDOW_TICKS.store(0, Ordering::SeqCst);
    REOPENED_SHOWN.store(0, Ordering::SeqCst);
    // A guard against a hang: the core quits by itself after this.
    std::env::set_var("ALUMINIUM_SMOKE_MS", "8000");
    let app = App::new()
        .quit_on_last_window_closed(false)
        .window(Window::new("Launcher", || {
            // A timer that belongs to no window: started from a post.
            let handle = aluminium_core::ui_handle().expect("a core");
            std::thread::spawn(move || {
                let _ = handle.run_on_ui(|| {
                    interval(30, || {
                        let tick = LOOP_TICKS.fetch_add(1, Ordering::SeqCst) + 1;
                        let titles = visible_titles();
                        match tick {
                            // Closed as the user closes it.
                            2 => {
                                for w in gtk4::Window::list_toplevels() {
                                    if let Ok(w) = w.downcast::<gtk4::Window>() {
                                        if w.title().as_deref() == Some("Launcher") {
                                            w.close();
                                        }
                                    }
                                }
                            }
                            4..=13 if titles.is_empty() => {
                                ZERO_WINDOW_TICKS.fetch_add(1, Ordering::SeqCst);
                            }
                            14 => {
                                open_window(
                                    Window::new("Again", || Text::new("again").into())
                                        .size(200.0, 80.0),
                                );
                            }
                            18 => {
                                if titles.iter().any(|t| t == "Again") {
                                    REOPENED_SHOWN.store(1, Ordering::SeqCst);
                                }
                                quit();
                            }
                            _ => {}
                        }
                    })
                    .detach();
                });
            });
            Text::new("launcher").into()
        }));
    let result = app.run_with(GtkBackend::new().application_id("dev.aluminium.NativeTests"));
    std::env::remove_var("ALUMINIUM_SMOKE_MS");
    assert!(result.is_ok(), "{result:?}");
    // Ticks 4 to 13, less any before the close took effect.
    assert!(
        ZERO_WINDOW_TICKS.load(Ordering::SeqCst) >= 8,
        "the timer ticked with zero windows ({} ticks in all)",
        LOOP_TICKS.load(Ordering::SeqCst)
    );
    assert_eq!(
        REOPENED_SHOWN.load(Ordering::SeqCst),
        1,
        "a window opened again"
    );
}

// ---- menu bar --------------------------------------------------------------

fn menu_app(log: &Log, checked: Signal<bool>) -> App {
    let l = log.clone();
    App::new()
        .window(
            Window::new("Menus", move || {
                Column::new()
                    .child(Text::new("content"))
                    .child(Button::new("Toggle").on_click(move || checked.set(!checked.get())))
                    .into()
            })
            .size(400.0, 200.0),
        )
        .menu_bar(move || {
            MenuBar::new()
                .menu(
                    Menu::new("File")
                        .item(
                            MenuItem::new("Save", push(&l, "save"))
                                .shortcut(Shortcut::primary('s')),
                        )
                        .item(
                            MenuItem::new("Off", push(&l, "off"))
                                .shortcut(Shortcut::primary('o'))
                                .enabled(false),
                        )
                        .separator()
                        .submenu(Menu::new("Export").item(MenuItem::new("PDF", push(&l, "pdf")))),
                )
                .menu(Menu::new("View").item(
                    MenuItem::new("Sidebar", push(&l, "sidebar")).checked(move || checked.get()),
                ))
        })
}

fn the_menu_bar_shows_the_apps_menus() {
    let log = log();
    let driver = boot(menu_app(&log, signal(true)));
    let lines = driver.menu_bar_lines(MAIN).expect("a menu bar");
    assert_eq!(
        lines,
        [
            "File",
            "  Save [<Control>s]",
            "  Off [<Control>o]",
            "  ---",
            "  Export",
            "    PDF",
            "View",
            "  Sidebar",
        ],
        "{lines:#?}"
    );
}

fn choosing_a_menu_bar_item_runs_its_handler() {
    let log = log();
    let mut driver = boot(menu_app(&log, signal(true)));
    driver.choose_menu_item(MAIN, &["File", "Save"]).unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["save"]);
    driver
        .choose_menu_item(MAIN, &["File", "Export", "PDF"])
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["save", "pdf"]);
}

/// The choice of a bar or context menu item is reported from the loop, once
/// the menu has closed. An item the app disables in between was enabled
/// when the user chose it: it runs.
fn a_menu_item_disabled_after_the_choice_still_runs() {
    let log = log();
    let on = signal(true);
    let (bar, context) = (log.clone(), log.clone());
    let mut driver = boot(
        App::new()
            .window(
                Window::new("Menus", move || {
                    let l = context.clone();
                    Surface::new()
                        .height(60.0)
                        .context_menu(move || {
                            Menu::new("")
                                .item(MenuItem::new("Rename", push(&l, "rename")).enabled(on))
                        })
                        .into()
                })
                .size(400.0, 240.0),
            )
            .menu_bar(move || {
                MenuBar::new().menu(
                    Menu::new("File").item(MenuItem::new("Save", push(&bar, "save")).enabled(on)),
                )
            }),
    );
    // What GTK does with a click on the item in `group`: activates its
    // action (ids are small, and only one is in the group).
    let choose = |from: &gtk4::Widget, group: &str| {
        let ids = 1..50;
        let chosen = ids.filter(|id| {
            from.activate_action(&format!("{group}.item-{id}"), None)
                .is_ok()
        });
        assert_eq!(chosen.count(), 1, "one item in {group}");
    };
    let window = driver.window(MAIN).expect("the window");
    choose(window.upcast_ref(), "alu");
    on.set(false);
    driver.flush();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["save"]);

    on.set(true);
    driver.flush();
    let surface = driver
        .widgets()
        .into_iter()
        .find(|(_, kind)| *kind == aluminium_core::protocol::WidgetKind::Surface)
        .expect("the surface")
        .0;
    driver.secondary_click(surface).unwrap();
    driver.pump(SETTLE);
    let popover = descendants(window.upcast_ref())
        .into_iter()
        .filter_map(|w| w.downcast::<gtk4::PopoverMenu>().ok())
        .find(|p| p.is_mapped())
        .expect("the context menu");
    choose(popover.upcast_ref(), "ctx");
    popover.popdown();
    on.set(false);
    driver.flush();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["save", "rename"]);
}

/// While a menu of the bar is open the app rebuilds the bar and disables
/// the item: nothing on screen changes, and the choice runs the handler of
/// the item the user sees. Closed, the bar is the newest, and the handlers
/// of the one that was open are gone, with no other menu opened.
fn an_open_bar_menu_is_a_snapshot() {
    let log = log();
    let (n, on) = (signal(0u32), signal(true));
    let l = log.clone();
    // One token per bar, which its item's handler holds.
    let bars: Rc<RefCell<Vec<std::rc::Weak<()>>>> = Rc::default();
    let built = bars.clone();
    let live = |at: usize| bars.borrow()[at].upgrade().is_some();
    let mut driver = boot(
        App::new()
            .window(Window::new("Menus", || Text::new("x").into()).size(400.0, 240.0))
            .menu_bar(move || {
                let title = format!("Run {}", n.get());
                let (push, token) = (push(&l, &title), Rc::new(()));
                built.borrow_mut().push(Rc::downgrade(&token));
                let run = move || {
                    let _held = &token;
                    push();
                };
                let run = MenuItem::new(title, run).enabled(on);
                MenuBar::new().menu(Menu::new("File").item(run))
            }),
    );
    let window = driver.window(MAIN).expect("the window");
    let open = |driver: &mut GtkTestDriver| {
        driver.choose_menu_item(MAIN, &["File"]).expect("File");
        driver.pump(SETTLE);
        let popovers = descendants(window.upcast_ref()).into_iter();
        let mut shown = popovers.filter_map(|w| w.downcast::<gtk4::PopoverMenu>().ok());
        shown.find(|p| p.is_mapped()).expect("the open menu")
    };
    let popover = open(&mut driver);
    for i in 1..=40 {
        n.set(i);
        driver.flush();
    }
    on.set(false);
    driver.flush();
    driver.pump(SETTLE);
    assert!(popover.is_mapped(), "the open menu was taken down");
    assert_eq!(driver.menu_bar_lines(MAIN).unwrap(), ["File", "  Run 0"]);
    assert!(live(0), "the open bar lost its handlers");
    // As GTK does with a click on the item.
    let chosen = (1..200).filter(|id| {
        let action = format!("alu.item-{id}");
        gtk4::prelude::WidgetExt::activate_action(&window, &action, None).is_ok()
    });
    assert_eq!(chosen.count(), 1);
    popover.popdown();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["Run 0"]);
    assert!(!live(0), "the closed bar is kept");
    let kept = (0..bars.borrow().len()).filter(|at| live(*at)).count();
    assert_eq!(kept, 1, "of {} bars", bars.borrow().len());
    assert_eq!(driver.menu_bar_lines(MAIN).unwrap(), ["File", "  Run 40"]);
    assert_eq!(
        driver.menu_item_state(MAIN, &["File", "Run 40"]),
        Some((false, None))
    );

    // Closed with no choice.
    let popover = open(&mut driver);
    n.set(41);
    driver.flush();
    popover.popdown();
    driver.pump(SETTLE);
    assert_eq!(driver.menu_bar_lines(MAIN).unwrap(), ["File", "  Run 41"]);
    let kept = (0..bars.borrow().len()).filter(|at| live(*at)).count();
    assert_eq!(kept, 1, "closed with no choice");

    // A window that goes with its menu open holds nothing back.
    open(&mut driver);
    n.set(42);
    driver.flush();
    assert_eq!(driver.menu_bar_lines(MAIN).unwrap(), ["File", "  Run 41"]);
}

/// The choice is reported from the loop, a moment after the menu closed.
/// The bar changes after that: the handler still sees the bar of the
/// choice, whatever the loop did in between.
fn a_bar_choice_is_delivered_before_the_bar_changes() {
    let n = signal(0u32);
    let seen: Rc<RefCell<Vec<String>>> = Rc::default();
    let shown: Rc<RefCell<Option<gtk4::ApplicationWindow>>> = Rc::default();
    let (s, w) = (seen.clone(), shown.clone());
    let mut driver = boot(
        App::new()
            .window(Window::new("Menus", || Text::new("x").into()).size(400.0, 240.0))
            .menu_bar(move || {
                let (s, w) = (s.clone(), w.clone());
                let ran = n.get();
                // In the menu bar, or in libadwaita's primary menu.
                let run = move || {
                    let window = w.borrow().clone().expect("the window");
                    let labels = descendants(window.upcast_ref()).into_iter();
                    let labels = labels.filter_map(|w| w.downcast::<gtk4::Label>().ok());
                    let mut titles = labels.map(|l| l.text()).filter(|t| t.starts_with("Menu "));
                    let title = titles.next().unwrap_or_default();
                    s.borrow_mut().push(format!("{ran} with {title}"));
                };
                let title = format!("Menu {ran}");
                MenuBar::new().menu(Menu::new(title).item(MenuItem::new("Run", run)))
            }),
    );
    let window = driver.window(MAIN).expect("the window");
    *shown.borrow_mut() = Some(window.clone());
    driver.choose_menu_item(MAIN, &["Menu 0"]).expect("Menu 0");
    driver.pump(SETTLE);
    let popovers = descendants(window.upcast_ref()).into_iter();
    let mut popovers = popovers.filter_map(|w| w.downcast::<gtk4::PopoverMenu>().ok());
    let popover = popovers.find(|p| p.is_mapped()).expect("the open menu");
    n.set(1);
    driver.flush();
    let chosen = (1..20).filter(|id| {
        let action = format!("alu.item-{id}");
        gtk4::prelude::WidgetExt::activate_action(&window, &action, None).is_ok()
    });
    assert_eq!(chosen.count(), 1);
    popover.popdown();
    driver.pump(SETTLE);
    assert_eq!(*seen.borrow(), ["0 with Menu 0"]);
    assert_eq!(driver.menu_bar_lines(MAIN).unwrap(), ["Menu 1", "  Run"]);
}

fn menu_item_state_follows_the_app() {
    let log = log();
    let mut driver = boot(menu_app(&log, signal(true)));
    assert_eq!(
        driver.menu_item_state(MAIN, &["File", "Save"]),
        Some((true, None))
    );
    assert_eq!(
        driver.menu_item_state(MAIN, &["File", "Off"]),
        Some((false, None)),
        "a disabled item's action is disabled, so GTK cannot activate it"
    );
    assert_eq!(
        driver.menu_item_state(MAIN, &["View", "Sidebar"]),
        Some((true, Some(true)))
    );
    click_text(&mut driver, "Toggle");
    assert_eq!(
        driver.menu_item_state(MAIN, &["View", "Sidebar"]),
        Some((true, Some(false))),
        "SetMenuItemState reached the action"
    );
}

fn a_menu_shortcut_chooses_its_enabled_item() {
    let log = log();
    let mut driver = boot(menu_app(&log, signal(true)));
    driver.key_press(MAIN, Key::Character('s'), Modifiers::PRIMARY);
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["save"]);
    driver.key_press(MAIN, Key::Character('o'), Modifiers::PRIMARY);
    driver.pump(SETTLE);
    assert_eq!(
        *log.borrow(),
        ["save"],
        "a disabled item's shortcut does nothing"
    );
}

fn a_dynamic_window_gets_the_menu_bar() {
    let log = log();
    let mut driver = boot(
        menu_app(&log, signal(true)).window(
            Window::new("Opener", || {
                Button::new("Open")
                    .on_click(|| {
                        open_window(
                            Window::new("Later", || Text::new("later").into()).size(300.0, 120.0),
                        );
                    })
                    .into()
            })
            .size(300.0, 120.0),
        ),
    );
    click_text(&mut driver, "Open");
    let later = WindowId(3);
    assert!(driver.window(later).is_some(), "the window opened");
    assert_eq!(
        driver.menu_bar_lines(later),
        driver.menu_bar_lines(MAIN),
        "every window shows the app's menu bar"
    );
    driver.choose_menu_item(later, &["File", "Save"]).unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["save"]);
}

fn control_w_closes_the_window_without_a_menu_bar() {
    let mut driver = boot(
        App::new().window(Window::new("Plain", || Text::new("plain").into()).size(300.0, 120.0)),
    );
    assert_eq!(driver.menu_bar_lines(MAIN), None, "no menu bar");
    driver.key_press(MAIN, Key::Character('w'), Modifiers::PRIMARY);
    driver.pump(SETTLE);
    assert!(
        has_event(&driver, |e| matches!(
            e,
            Event::WindowCloseRequested { window } if *window == MAIN
        )),
        "{:?}",
        driver.events()
    );
    assert!(driver.is_quit(), "closing the last window quit the app");
}

// ---- context menus ---------------------------------------------------------

fn context_app(log: &Log, present: Signal<bool>) -> App {
    let l = log.clone();
    App::new().window(
        Window::new("Context", move || {
            let l = l.clone();
            Column::new()
                .padding(20.0)
                .gap(10.0)
                .child({
                    let (l, l2) = (l.clone(), l.clone());
                    // Hidden, not destroyed: a destroyed widget's menu
                    // ends without a report.
                    Surface::new()
                        .height(60.0)
                        .background(Rgba::rgb(200, 200, 230))
                        .test_id("card")
                        .hidden(move || !present.get())
                        .context_menu(move || {
                            Menu::new("")
                                .item(MenuItem::new("Rename", push(&l, "rename")))
                                .item(MenuItem::new("Delete", push(&l2, "delete")).enabled(false))
                        })
                })
                .child(Button::new("Hide").on_click(move || present.set(false)))
                .into()
        })
        .size(400.0, 240.0),
    )
}

fn card(log: &Log) -> WidgetId {
    by_test_id(context_app(log, signal(true)), "card")
}

fn a_secondary_click_opens_the_context_menu_and_runs_its_choice() {
    let log = log();
    let mut driver = boot(context_app(&log, signal(true)));
    let card = card(&log);
    driver.secondary_click(card).unwrap();
    driver.pump(SETTLE);
    assert!(
        has_event(
            &driver,
            |e| matches!(e, Event::ContextMenuRequested { id, .. } if *id == card)
        ),
        "{:?}",
        driver.events()
    );
    let (widget, _) = driver.context_menu().expect("a context menu on screen");
    assert_eq!(widget, card);
    assert_eq!(driver.context_menu_lines(), ["Rename", "Delete"]);
    driver.choose_context_menu_item(&["Rename"]).unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["rename"]);
    assert_eq!(driver.context_menu(), None, "choosing closed the menu");
    assert!(
        !has_event(&driver, |e| matches!(e, Event::ContextMenuClosed { .. })),
        "a choice is reported as MenuAction, not ContextMenuClosed"
    );
}

fn escape_dismisses_the_context_menu() {
    let log = log();
    let mut driver = boot(context_app(&log, signal(true)));
    let card = card(&log);
    driver.secondary_click(card).unwrap();
    driver.pump(SETTLE);
    let (_, opening) = driver.context_menu().expect("a context menu");
    driver.clear_events();
    driver.dismiss_context_menu().unwrap();
    driver.pump(SETTLE);
    assert_eq!(driver.context_menu(), None);
    assert!(
        has_event(&driver, |e| matches!(
            e,
            Event::ContextMenuClosed { id, opening: o } if *id == card && *o == opening
        )),
        "{:?}",
        driver.events()
    );
    assert!(log.borrow().is_empty());
}

fn hiding_the_widget_closes_its_context_menu() {
    let log = log();
    let mut driver = boot(context_app(&log, signal(true)));
    let card = card(&log);
    driver.secondary_click(card).unwrap();
    driver.pump(SETTLE);
    assert!(driver.context_menu().is_some());
    driver.clear_events();
    // The popover is modal to the user; the app hides the card (here
    // through the button's action, as a timer or a post would).
    click_text(&mut driver, "Hide");
    assert_eq!(driver.context_menu(), None);
    assert!(
        has_event(
            &driver,
            |e| matches!(e, Event::ContextMenuClosed { id, .. } if *id == card)
        ),
        "{:?}",
        driver.events()
    );
}

fn shift_f10_asks_for_the_focused_widgets_context_menu() {
    let log = log();
    let l = log.clone();
    let mut driver = boot(
        App::new().window(
            Window::new("Keys", move || {
                let l = l.clone();
                Button::new("Row")
                    .context_menu(move || {
                        Menu::new("").item(MenuItem::new("Open", push(&l, "open")))
                    })
                    .into()
            })
            .size(300.0, 120.0),
        ),
    );
    let row = find_text(&driver, "Row").unwrap();
    driver.perform(row, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.key_press(MAIN, Key::F(10), Modifiers::SHIFT);
    driver.pump(SETTLE);
    let frame = driver.frame(row).unwrap();
    assert!(
        has_event(&driver, |e| matches!(
            e,
            Event::ContextMenuRequested { id, x, y }
                if *id == row && (*x - frame.width / 2.0).abs() < 1.0
                    && (*y - frame.height / 2.0).abs() < 1.0
        )),
        "asked at the frame's centre: {:?}",
        driver.events()
    );
    assert_eq!(driver.context_menu().map(|c| c.0), Some(row));
    driver.choose_context_menu_item(&["Open"]).unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["open"]);
}

// ---- alerts ----------------------------------------------------------------

type Answers = Rc<RefCell<Vec<Option<usize>>>>;

fn alert_app(answers: &Answers, times: usize) -> App {
    let a = answers.clone();
    App::new().window(
        Window::new("Alerts", move || {
            let a = a.clone();
            Button::new("Ask")
                .on_click(move || {
                    for n in 0..times {
                        let a = a.clone();
                        show_alert(
                            AlertOptions::new(format!("Delete {n}?"))
                                .message("This cannot be undone.")
                                .style(AlertStyle::Warning)
                                .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
                                .button(AlertButton::new("Keep").role(ButtonRole::Default))
                                .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
                            move |button| a.borrow_mut().push(button),
                        );
                    }
                })
                .into()
        })
        // Above libadwaita 1.6+'s compact dialog height (a 360 px host),
        // where alerts get a window of their own: this fixture is the
        // in-window dialog's.
        .size(400.0, 320.0),
    )
}

fn type_name(widget: &gtk4::Widget) -> String {
    widget.type_().name().to_string()
}

/// `root` and every widget under it.
fn descendants(root: &gtk4::Widget) -> Vec<gtk4::Widget> {
    let mut all = vec![root.clone()];
    let mut next = 0;
    while next < all.len() {
        let mut child = all[next].first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            all.push(widget);
        }
        next += 1;
    }
    all
}

fn an_alert_shows_its_buttons_and_reports_the_choice_once() {
    let answers: Answers = Rc::default();
    let mut driver = boot(alert_app(&answers, 1));
    click_text(&mut driver, "Ask");
    let alerts = driver.alerts();
    assert_eq!(alerts.len(), 1, "{alerts:?}");
    let (id, window, titles) = alerts[0].clone();
    assert_eq!(window, Some(MAIN));
    assert_eq!(titles, ["Cancel", "Delete", "Keep"], "GNOME's order");
    let main = driver.window(MAIN).map(|w| w.upcast::<gtk4::Widget>());
    if GtkTestDriver::uses_libadwaita() {
        // libadwaita's dialog, drawn inside its window, with the roles'
        // appearances.
        let dialog = driver.alert_widget(id).expect("libadwaita's dialog");
        assert!(dialog.is_mapped());
        assert_eq!(type_name(&dialog), "AdwAlertDialog");
        assert!(driver.alert_window(id).is_none(), "no window of its own");
        assert_eq!(
            dialog.root().map(|r| r.upcast::<gtk4::Widget>()),
            main,
            "inside its window"
        );
        let class_of = |title: &str| {
            let button = descendants(&dialog)
                .into_iter()
                .find(|w| {
                    w.downcast_ref::<gtk4::Button>()
                        .is_some_and(|b| b.label().as_deref() == Some(title))
                })
                .unwrap_or_else(|| panic!("no button {title:?}"));
            (
                // libadwaita 1.5 names them without `-action`.
                button.has_css_class("destructive-action") || button.has_css_class("destructive"),
                button.has_css_class("suggested-action") || button.has_css_class("suggested"),
            )
        };
        assert_eq!(class_of("Delete"), (true, false), "Destructive");
        assert_eq!(class_of("Keep"), (false, true), "Default is suggested");
        assert_eq!(class_of("Cancel"), (false, false));
        // The response appearances themselves, as libadwaita reads them
        // (responses in screen order: Cancel, Delete, Keep).
        #[cfg(feature = "libadwaita")]
        {
            use libadwaita::prelude::*;
            use libadwaita::ResponseAppearance;
            let alert = dialog
                .clone()
                .downcast::<libadwaita::AlertDialog>()
                .expect("an AdwAlertDialog");
            let appearances: Vec<_> = (0..3)
                .map(|i| alert.response_appearance(&format!("b{i}")))
                .collect();
            assert_eq!(
                appearances,
                [
                    ResponseAppearance::Default,
                    ResponseAppearance::Destructive,
                    ResponseAppearance::Suggested
                ]
            );
        }
    } else {
        let dialog = driver.alert_window(id).expect("GTK's dialog");
        assert!(dialog.is_visible());
        assert_eq!(
            dialog.transient_for().map(|w| w.upcast::<gtk4::Widget>()),
            main,
            "transient for its window"
        );
    }
    driver.clear_events();
    driver.respond_to_alert(id, Some(0)).unwrap();
    driver.pump(SETTLE);
    assert_eq!(
        *answers.borrow(),
        [Some(0)],
        "the index into the buttons as sent"
    );
    assert!(driver.alerts().is_empty());
    let completions = driver
        .events()
        .iter()
        .filter(|e| matches!(e, Event::AlertCompleted { .. }))
        .count();
    assert_eq!(completions, 1);
}

/// A real Return press answers libadwaita's in-window alert with its
/// default button: the window's key dispatch leaves the dialog its keys
/// (it used to consume plain Return, so the alert stayed open).
fn return_answers_an_in_window_alert_with_its_default() {
    if !GtkTestDriver::uses_libadwaita() {
        return;
    }
    // Behind the alert, a Cancel-role button with a shortcut: the core
    // would give it Escape, Tab would move to it and its shortcut would
    // click it if those keys reached the content, so only the in-window
    // alert's own guard keeps them for the alert.
    let answers: Answers = Rc::default();
    let behind: Rc<RefCell<u32>> = Rc::default();
    let app = |answers: &Answers, behind: &Rc<RefCell<u32>>| {
        let a = answers.clone();
        let b = behind.clone();
        App::new().window(
            Window::new("Alerts", move || {
                let a = a.clone();
                let b = b.clone();
                Row::new()
                    .child(Button::new("Ask").on_click(move || {
                        let a = a.clone();
                        show_alert(
                            AlertOptions::new("Delete?")
                                .message("This cannot be undone.")
                                .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
                                .button(AlertButton::new("Keep").role(ButtonRole::Default))
                                .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
                            move |button| a.borrow_mut().push(button),
                        );
                    }))
                    .child(
                        Button::new("Back")
                            .role(ButtonRole::Cancel)
                            .shortcut(Shortcut::primary('d'))
                            .on_click(move || *b.borrow_mut() += 1),
                    )
                    .into()
            })
            .size(400.0, 320.0),
        )
    };
    let mut driver = boot(app(&answers, &behind));
    click_text(&mut driver, "Ask");
    assert_eq!(driver.alerts().len(), 1);
    driver.key_press(MAIN, Key::Enter, Modifiers::NONE);
    driver.pump(SETTLE);
    assert_eq!(*answers.borrow(), [Some(1)], "Keep, the default");
    assert!(driver.alerts().is_empty());
    click_text(&mut driver, "Ask");
    let alerts = driver.alerts();
    assert_eq!(alerts.len(), 1);
    // Tab moves within the alert, not to the content behind.
    let dialog = driver
        .alert_widget(alerts[0].0)
        .expect("libadwaita's dialog");
    let main = driver.window(MAIN).expect("the window");
    for _ in 0..3 {
        driver.key_press(MAIN, Key::Tab, Modifiers::NONE);
        driver.pump(SETTLE);
        let focus = gtk4::prelude::RootExt::focus(&main);
        assert!(
            focus.as_ref().is_some_and(|f| f.is_ancestor(&dialog)),
            "Tab stays in the alert: {focus:?}"
        );
    }
    // The shortcut of the button behind does nothing while the alert is up.
    driver.key_press(MAIN, Key::Character('d'), Modifiers::CONTROL);
    driver.pump(SETTLE);
    assert_eq!(*behind.borrow(), 0, "no shortcut behind the alert");
    assert_eq!(driver.alerts().len(), 1, "the alert is still up");
    driver.key_press(MAIN, Key::Escape, Modifiers::NONE);
    driver.pump(SETTLE);
    assert_eq!(*answers.borrow(), [Some(1), Some(2)], "Cancel, the alert's");
    assert!(driver.alerts().is_empty());
    assert_eq!(*behind.borrow(), 0, "nothing behind the alert");
}

/// With libadwaita, an alert too big for its window is GTK's alert dialog
/// in a window of its own, transient for and modal to the alert's
/// (libadwaita would squeeze its own inside, and warn), and answers as one
/// inside does.
fn an_alert_too_big_for_its_window_is_gtks_own() {
    if !GtkTestDriver::uses_libadwaita() {
        return;
    }
    let answers: Answers = Rc::default();
    let a = answers.clone();
    let app = App::new().window(
        Window::new("Tiny", move || {
            let a = a.clone();
            Button::new("Ask")
                .on_click(move || {
                    let a = a.clone();
                    show_alert(
                        AlertOptions::new("Delete?")
                            .message("This cannot be undone.")
                            .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
                            .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
                        move |button| a.borrow_mut().push(button),
                    );
                })
                .into()
        })
        .size(200.0, 80.0),
    );
    let mut driver = boot(app);
    click_text(&mut driver, "Ask");
    let id = driver.alerts()[0].0;
    let own = driver.alert_window(id).expect("a window of its own");
    assert!(own.is_visible() && own.is_modal());
    assert_eq!(
        own.transient_for().map(|w| w.upcast::<gtk4::Widget>()),
        driver.window(MAIN).map(|w| w.upcast::<gtk4::Widget>()),
        "transient for the alert's window"
    );
    assert_eq!(
        driver.alert_widget(id),
        Some(own.clone().upcast()),
        "GTK's dialog, not libadwaita's"
    );
    driver.respond_to_alert(id, None).unwrap();
    driver.pump(SETTLE);
    assert_eq!(*answers.borrow(), [Some(1)], "Escape chose Cancel");
    assert!(driver.alerts().is_empty());
}

fn escape_on_an_alert_chooses_its_cancel_button() {
    let answers: Answers = Rc::default();
    let mut driver = boot(alert_app(&answers, 1));
    click_text(&mut driver, "Ask");
    let id = driver.alerts()[0].0;
    driver.respond_to_alert(id, None).unwrap();
    driver.pump(SETTLE);
    assert_eq!(*answers.borrow(), [Some(2)]);
}

fn alerts_in_one_window_are_shown_one_at_a_time() {
    let answers: Answers = Rc::default();
    let mut driver = boot(alert_app(&answers, 2));
    click_text(&mut driver, "Ask");
    let alerts = driver.alerts();
    assert_eq!(alerts.len(), 1, "the second waits: {alerts:?}");
    driver.respond_to_alert(alerts[0].0, Some(1)).unwrap();
    driver.pump(SETTLE);
    let next = driver.alerts();
    assert_eq!(next.len(), 1, "then the second shows");
    assert_ne!(next[0].0, alerts[0].0);
    driver.respond_to_alert(next[0].0, Some(0)).unwrap();
    driver.pump(SETTLE);
    assert_eq!(*answers.borrow(), [Some(1), Some(0)]);
}

fn closing_a_window_drops_its_alert() {
    let answers: Answers = Rc::default();
    let app = alert_app(&answers, 2)
        .window(Window::new("Other", || Text::new("other").into()).size(200.0, 80.0));
    let mut driver = boot(app);
    click_text(&mut driver, "Ask");
    assert_eq!(driver.alerts().len(), 1);
    driver.clear_events();
    driver.close_as_the_app(MAIN);
    driver.pump(SETTLE);
    assert!(driver.alerts().is_empty(), "the alert went with its window");
    driver.pump(SETTLE);
    assert!(answers.borrow().is_empty(), "and reported nothing");
    assert!(!has_event(&driver, |e| matches!(
        e,
        Event::AlertCompleted { .. }
    )));
    assert!(!driver.is_quit());
}

// ---- pointer ---------------------------------------------------------------

fn pointer_app(present: Signal<bool>, mask: PointerMask) -> App {
    App::new().window(
        Window::new("Pointer", move || {
            Column::new()
                .padding(20.0)
                .gap(10.0)
                .child(
                    Surface::new()
                        .width(120.0)
                        .height(60.0)
                        .background(Rgba::rgb(220, 220, 220))
                        .test_id("pad")
                        .hidden(move || !present.get())
                        .on_pointer_events(mask, |_| {}),
                )
                .child(Button::new("Hide").on_click(move || present.set(false)))
                .into()
        })
        .size(400.0, 240.0),
    )
}

fn pad() -> WidgetId {
    by_test_id(pointer_app(signal(true), PointerMask::PRESS), "pad")
}

fn a_pointer_drag_is_captured_outside_the_frame() {
    let mut driver = boot(pointer_app(
        signal(true),
        PointerMask::PRESS | PointerMask::DRAG,
    ));
    let pad = pad();
    driver.pointer_move(pad, 10.0, 12.0).unwrap();
    driver.pump(SETTLE);
    driver.clear_events();
    driver.pointer_button(1, true).unwrap();
    driver.pump(SETTLE);
    assert!(driver.captured(pad), "a press captures the pointer");
    driver.pointer_move(pad, 200.0, 30.0).unwrap();
    driver.pump(SETTLE);
    driver.pointer_button(1, false).unwrap();
    driver.pump(SETTLE);
    assert!(!driver.captured(pad));
    let events = pointer_events(&driver);
    let phases: Vec<PointerPhase> = events.iter().map(|e| e.phase).collect();
    assert_eq!(phases.first(), Some(&PointerPhase::Down), "{events:?}");
    assert_eq!(phases.last(), Some(&PointerPhase::Up), "{events:?}");
    assert!(phases.contains(&PointerPhase::Move), "{events:?}");
    let down = &events[0];
    assert_eq!((down.x.round(), down.y.round()), (10.0, 12.0));
    assert_eq!(down.button, Some(PointerButton::Primary));
    assert_eq!(down.click_count, 1);
    let up = events.last().unwrap();
    assert_eq!(
        (up.x.round(), up.y.round()),
        (200.0, 30.0),
        "the capture reports outside the frame"
    );
    assert_eq!(up.click_count, 1);
    assert!(events.iter().all(|e| e.id == pad));
    assert!(
        !has_event(&driver, |e| matches!(e, Event::Clicked { .. })),
        "released outside: no click"
    );
}

/// A surface that takes no press lies over siblings that do, all in a
/// surface that takes presses: each press goes where the reference says, to
/// the sibling beneath, and where that does not reach, to what they are in.
fn a_press_goes_through_to_the_sibling_beneath_before_what_they_are_in() {
    const OVER: [&str; 9] = [
        "bare",
        "text",
        "nested",
        "divider",
        "focusable",
        "hover",
        "tooltip",
        "cursor",
        "menu",
    ];
    fn app(over: &'static str, clicks: bool) -> App {
        App::new().window(
            Window::new("Pointer", move || {
                let part = |width: f32| Surface::new().width(width).height(60.0);
                let up = Edges {
                    top: -60.0,
                    ..Edges::default()
                };
                let beneath = part(60.0).test_id("beneath");
                let beneath = match clicks {
                    true => beneath.on_click(|| {}),
                    false => beneath.on_pointer_events(PointerMask::PRESS, |_| {}),
                };
                let top = part(120.0).margin(up).test_id("over");
                let top = match over {
                    "text" => top.child(
                        Text::new("Some text that is long")
                            .width(120.0)
                            .height(60.0),
                    ),
                    "nested" => {
                        top.child(part(120.0).child(part(120.0).focusable(true).a11y_label("In")))
                    }
                    "divider" => top.child(Divider::new()),
                    "focusable" => top.focusable(true).a11y_label("Over"),
                    "hover" => top.on_hover(|_| {}),
                    "tooltip" => top.tooltip("Over"),
                    "cursor" => top.cursor(CursorKind::PointingHand),
                    "menu" => top.context_menu(|| Menu::new("").item(MenuItem::new("Item", || {}))),
                    _ => top,
                };
                Surface::new()
                    .test_id("pad")
                    .on_pointer_events(PointerMask::PRESS, |_| {})
                    .child(beneath)
                    .child(top)
                    .into()
            })
            .size(400.0, 240.0),
        )
    }
    let mut wrong = Vec::new();
    for over in OVER {
        for clicks in [true, false] {
            let mut driver = boot(app(over, clicks));
            let reference = HeadlessUi::new(app(over, clicks));
            let [pad, beneath] = ["pad", "beneath"].map(|id| by_test_id(app(over, clicks), id));
            for (x, y, target) in [
                (30.0, 1.0, beneath),
                (30.0, 30.0, beneath),
                (90.0, 30.0, pad),
            ] {
                let what = format!("{over}, clicks: {clicks}, at {x},{y}");
                assert_eq!(
                    reference.hit_test(WindowId(1), x, y),
                    Some(target),
                    "{what}"
                );
                driver.pointer_move(pad, x, y).unwrap();
                driver.pump(SETTLE);
                driver.clear_events();
                driver.pointer_button(1, true).unwrap();
                driver.pump(SETTLE);
                driver.pointer_button(1, false).unwrap();
                driver.pump(SETTLE);
                let mut got: Vec<_> = pointer_events(&driver)
                    .iter()
                    .map(|e| (e.id, e.phase))
                    .collect();
                if has_event(&driver, |e| *e == Event::Clicked { id: beneath }) {
                    got.push((beneath, PointerPhase::Up));
                }
                let expected = match target == beneath && clicks {
                    true => vec![(beneath, PointerPhase::Up)],
                    false => vec![(target, PointerPhase::Down), (target, PointerPhase::Up)],
                };
                if got != expected {
                    wrong.push(format!("{what}: {got:?}, not {expected:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A press handed to the sibling beneath is a press like any other: it is
/// captured, positions are the sibling's own, and what lies over it keeps
/// its hover and gets the focus it asks for on a click.
fn a_press_handed_to_the_sibling_beneath_is_like_any_other() {
    fn app(shown: Signal<bool>, focusable: bool, clicks: bool) -> App {
        App::new().window(
            Window::new("Pointer", move || {
                let beneath = Surface::new()
                    .width(60.0)
                    .height(60.0)
                    .test_id("beneath")
                    .hidden(move || !shown.get());
                let beneath = match clicks {
                    true => beneath.on_click(|| {}),
                    false => {
                        beneath.on_pointer_events(PointerMask::PRESS | PointerMask::DRAG, |_| {})
                    }
                };
                let over = Surface::new()
                    .width(120.0)
                    .height(80.0)
                    .margin(Edges {
                        top: -70.0,
                        ..Edges::default()
                    })
                    .on_hover(|_| {})
                    .test_id("over");
                Column::new()
                    .align(Align::Start)
                    .padding(20.0)
                    .child(beneath)
                    .child(match focusable {
                        true => over.focusable(true).a11y_label("Over"),
                        false => over,
                    })
                    .child(Button::new("Hide").on_click(move || shown.set(false)))
                    .into()
            })
            .size(400.0, 240.0),
        )
    }
    let ids = || ["beneath", "over"].map(|id| by_test_id(app(signal(true), true, false), id));
    let [beneath, over] = ids();
    let mut driver = boot(app(signal(true), true, false));
    driver.pointer_move(beneath, 10.0, 12.0).unwrap();
    driver.pump(SETTLE);
    let hovered = |e: &Event| {
        *e == Event::HoverChanged {
            id: over,
            hovered: true,
        }
    };
    assert!(has_event(&driver, hovered), "{:?}", driver.events());
    driver.clear_events();
    driver.pointer_button(1, true).unwrap();
    driver.pump(SETTLE);
    assert!(driver.captured(beneath), "a press captures the pointer");
    driver.pointer_move(beneath, 200.0, 30.0).unwrap();
    driver.pump(SETTLE);
    driver.pointer_button(1, false).unwrap();
    driver.pump(SETTLE);
    assert!(!driver.captured(beneath));
    let events = pointer_events(&driver);
    assert!(events.iter().all(|e| e.id == beneath), "{events:?}");
    let ends = [events.first().unwrap(), events.last().unwrap()].map(|e| {
        let at = (e.x.round(), e.y.round());
        (e.phase, at, e.click_count)
    });
    let (down, up) = (PointerPhase::Down, PointerPhase::Up);
    assert_eq!(ends, [(down, (10.0, 12.0), 1), (up, (200.0, 30.0), 1)]);
    assert!(events.iter().any(|e| e.phase == PointerPhase::Move));
    // It was not a press on the surface above, which takes the focus.
    assert_eq!(driver.focused(), None);
    drop(driver);

    // Hidden while it holds the pointer.
    let mut driver = boot(app(signal(true), false, false));
    driver.pointer_move(beneath, 10.0, 12.0).unwrap();
    driver.pump(SETTLE);
    driver.pointer_button(1, true).unwrap();
    driver.pump(SETTLE);
    driver.clear_events();
    click_text(&mut driver, "Hide");
    driver.pointer_button(1, false).unwrap();
    driver.pump(SETTLE);
    let phases: Vec<_> = pointer_events(&driver).iter().map(|e| e.phase).collect();
    assert_eq!(phases, [PointerPhase::Cancel]);
    drop(driver);

    // A click ends where it began.
    let mut driver = boot(app(signal(true), false, true));
    for (to, clicked) in [(50.0, true), (90.0, false), (30.0, true)] {
        driver.pointer_move(beneath, 10.0, 12.0).unwrap();
        driver.pump(SETTLE);
        driver.clear_events();
        driver.pointer_button(1, true).unwrap();
        driver.pump(SETTLE);
        driver.pointer_move(beneath, to, 12.0).unwrap();
        driver.pump(SETTLE);
        driver.pointer_button(1, false).unwrap();
        driver.pump(SETTLE);
        let got = has_event(&driver, |e| *e == Event::Clicked { id: beneath });
        assert_eq!(got, clicked, "released at {to}");
    }
}

/// A button beneath: GTK sends it the press when what lies over it has no
/// use for the pointer. Beneath one that has, nothing comes of the press
/// (the contract's known exception); what both are in does not get it.
fn a_press_let_through_to_a_button_is_the_buttons_or_nobodys() {
    for hover in [false, true] {
        let mut driver = boot(
            App::new().window(
                Window::new("Pointer", move || {
                    let up = Edges {
                        top: -60.0,
                        ..Edges::default()
                    };
                    let over = Surface::new().width(120.0).height(60.0).margin(up);
                    Surface::new()
                        .on_pointer_events(PointerMask::PRESS, |_| {})
                        .child(
                            Button::new("Beneath")
                                .width(120.0)
                                .height(60.0)
                                .on_click(|| {}),
                        )
                        .child(match hover {
                            true => over.on_hover(|_| {}),
                            false => over,
                        })
                        .into()
                })
                .size(400.0, 240.0),
            ),
        );
        let button = find_text(&driver, "Beneath").unwrap();
        driver.pointer_move(button, 30.0, 30.0).unwrap();
        driver.pump(SETTLE);
        driver.clear_events();
        driver.pointer_button(1, true).unwrap();
        driver.pump(SETTLE);
        driver.pointer_button(1, false).unwrap();
        driver.pump(SETTLE);
        let clicked = has_event(&driver, |e| *e == Event::Clicked { id: button });
        assert_eq!(clicked, !hover, "{:?}", driver.events());
        assert_eq!(pointer_events(&driver), [], "hover: {hover}");
    }
}

/// A disabled widget takes its press, and nothing comes of it, for what is
/// beneath it, what it is in and itself. What lets a press through does so
/// disabled too.
fn a_press_on_a_disabled_widget_is_nobodys() {
    // What is disabled, whether something with a tooltip lies over it, and
    // whether the press is for the surface beneath.
    let cases = [
        ("button", false, false),
        ("button", true, false),
        ("surface", false, false),
        ("surface", true, false),
        ("focusable", true, false),
        ("cell", false, false),
        ("cell", true, false),
        ("cell with events", false, false),
        ("cell with events", true, false),
        ("label", false, true),
        ("label", true, true),
        ("group", false, true),
        ("inside", false, false),
    ];
    let mut wrong = Vec::new();
    for (what, covered, goes_on) in cases {
        let app = move || {
            App::new().window(
                Window::new("Pointer", move || {
                    let part = || Surface::new().width(120.0).height(60.0);
                    let up = Edges {
                        top: -60.0,
                        ..Edges::default()
                    };
                    let button = || Button::new("Off").width(120.0).height(60.0).enabled(false);
                    let beneath = part().test_id("beneath").on_click(|| {});
                    if what == "inside" {
                        return Column::new()
                            .align(Align::Start)
                            .child(beneath.child(button()))
                            .into();
                    }
                    let off: View = match what {
                        "button" => button().margin(up).into(),
                        "surface" => part().margin(up).test_id("off").on_click(|| {}).into(),
                        "focusable" => part()
                            .margin(up)
                            .test_id("off")
                            .focusable(true)
                            .on_click(|| {})
                            .into(),
                        // It stays sensitive, for the keys.
                        "cell" | "cell with events" => {
                            let cell = part()
                                .margin(up)
                                .test_id("off")
                                .focusable(true)
                                .a11y_role(AccessibilityRole::Cell)
                                .on_click(|| {});
                            match what {
                                "cell" => cell.into(),
                                _ => cell.on_pointer_events(PointerMask::PRESS, |_| {}).into(),
                            }
                        }
                        "label" => Text::new("Off")
                            .width(120.0)
                            .height(60.0)
                            .margin(up)
                            .test_id("off")
                            .into(),
                        _ => part()
                            .margin(up)
                            .test_id("off")
                            .child(Text::new("In").width(120.0).height(60.0))
                            .into(),
                    };
                    let mut all = Column::new().align(Align::Start).child(beneath).child(off);
                    if covered {
                        all = all.child(part().margin(up).tooltip("Over"));
                    }
                    all.into()
                })
                .size(400.0, 240.0),
            )
        };
        let mut driver = boot(app());
        let beneath = by_test_id(app(), "beneath");
        if !matches!(what, "button" | "inside") {
            // As the themed controls do it: apps have no such setting.
            let id = by_test_id(app(), "off");
            let prop = Prop::Enabled(false);
            driver.apply_mutations(vec![Mutation::SetProp { id, prop }]);
        }
        driver.pointer_move(beneath, 30.0, 30.0).unwrap();
        driver.pump(SETTLE);
        driver.clear_events();
        driver.pointer_button(1, true).unwrap();
        driver.pump(SETTLE);
        driver.pointer_button(1, false).unwrap();
        driver.pump(SETTLE);
        let clicks: Vec<_> = driver
            .events()
            .iter()
            .filter(|e| matches!(e, Event::Clicked { .. } | Event::Pointer(_)))
            .cloned()
            .collect();
        let expected = match goes_on {
            true => vec![Event::Clicked { id: beneath }],
            false => Vec::new(),
        };
        if clicks != expected {
            wrong.push(format!("{what}, covered: {covered}: {clicks:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What a disabled cell loses is its press: the keys and the wheel reach it,
/// and a secondary press opens its menu, or does nothing where it has none.
fn a_disabled_cell_keeps_its_keys_its_wheel_and_its_menu() {
    for menu in [false, true] {
        let app = move || {
            App::new().window(
                Window::new("Pointer", move || {
                    let cell = Surface::new()
                        .width(120.0)
                        .min_height(600.0)
                        .focusable(true)
                        .a11y_role(AccessibilityRole::Cell)
                        .test_id("cell")
                        .on_click(|| {})
                        .on_pointer_events(PointerMask::PRESS, |_| {})
                        .on_key_down(|_, _| {});
                    let cell = match menu {
                        true => {
                            cell.context_menu(|| Menu::new("").item(MenuItem::new("Item", || {})))
                        }
                        false => cell,
                    };
                    Scroll::new(cell).grow().into()
                })
                .size(400.0, 240.0),
            )
        };
        let mut driver = boot(app());
        let cell = by_test_id(app(), "cell");
        let prop = Prop::Enabled(false);
        driver.apply_mutations(vec![Mutation::SetProp { id: cell, prop }]);
        driver.pointer_move(cell, 30.0, 30.0).unwrap();
        driver.pump(SETTLE);
        driver.clear_events();
        driver.pointer_button(3, true).unwrap();
        driver.pump(SETTLE);
        driver.pointer_button(3, false).unwrap();
        driver.pump(SETTLE);
        assert_eq!(pointer_events(&driver), [], "menu: {menu}");
        let asked = |e: &Event| matches!(e, Event::ContextMenuRequested { id, .. } if *id == cell);
        assert_eq!(has_event(&driver, asked), menu, "{:?}", driver.events());
        if menu {
            continue;
        }

        driver.apply_mutations(vec![Mutation::Focus { id: cell }]);
        driver.pump(SETTLE);
        assert_eq!(driver.focused(), Some(cell));
        driver.clear_events();
        driver.key_press(WindowId(1), Key::ArrowRight, Modifiers::NONE);
        driver.pump(SETTLE);
        let key = |e: &Event| matches!(e, Event::KeyDown { id, .. } if *id == cell);
        assert!(has_event(&driver, key), "{:?}", driver.events());
        // A press takes no focus away either.
        driver.pointer_button(1, true).unwrap();
        driver.pointer_button(1, false).unwrap();
        driver.pump(SETTLE);
        assert_eq!(driver.focused(), Some(cell));

        // Scrolls as an enabled one does.
        let top = |driver: &GtkTestDriver| {
            let widget = driver.native_widget(cell).unwrap();
            let window = driver.window(WindowId(1)).unwrap();
            widget.compute_bounds(&window).unwrap().y()
        };
        for enabled in [true, false] {
            let prop = Prop::Enabled(enabled);
            driver.apply_mutations(vec![Mutation::SetProp { id: cell, prop }]);
            let before = top(&driver);
            driver.wheel(WindowId(1), (30.0, 100.0), false, 1).unwrap();
            driver.pump(SETTLE);
            let after = top(&driver);
            assert!(after < before, "enabled: {enabled}, {before} -> {after}");
        }
    }
}

/// The routes to a click that do not come as a pointer's press: a finger's
/// tap, and the press action of assistive technology, with and without
/// pointer events (which have the action, but no gesture for taps).
fn a_disabled_cell_takes_no_tap_and_no_accessible_press() {
    let mut wrong = Vec::new();
    for events in [false, true] {
        let app = move || {
            App::new().window(
                Window::new("Pointer", move || {
                    let cell = Surface::new()
                        .width(120.0)
                        .height(60.0)
                        .focusable(true)
                        .a11y_role(AccessibilityRole::Cell)
                        .a11y_label("Day")
                        .test_id("cell")
                        .on_click(|| {});
                    match events {
                        true => cell.on_pointer_events(PointerMask::PRESS, |_| {}).into(),
                        false => cell.into(),
                    }
                })
                .size(400.0, 240.0),
            )
        };
        let mut driver = boot(app());
        let cell = by_test_id(app(), "cell");
        for enabled in [true, false] {
            let prop = Prop::Enabled(enabled);
            driver.apply_mutations(vec![Mutation::SetProp { id: cell, prop }]);
            driver.pump(SETTLE);
            let mut check = |driver: &GtkTestDriver, route: &str| {
                let clicked = has_event(driver, |e| *e == Event::Clicked { id: cell });
                if clicked != enabled {
                    wrong.push(format!(
                        "{route}, events: {events}, enabled: {enabled}, clicked: {clicked}"
                    ));
                }
            };
            // Xvfb has no touch screen: the gesture gets the signals that a
            // tap gives it. It is there where nothing else reports clicks.
            let widget = driver.native_widget(cell).unwrap();
            let gestures: Vec<gtk4::GestureClick> = widget
                .observe_controllers()
                .iter::<gtk4::glib::Object>()
                .flatten()
                .filter_map(|c| c.downcast().ok())
                .collect();
            assert_eq!(gestures.len(), usize::from(!events));
            driver.clear_events();
            for tap in &gestures {
                tap.emit_by_name::<()>("pressed", &[&1i32, &30.0f64, &30.0f64]);
                tap.emit_by_name::<()>("released", &[&1i32, &30.0f64, &30.0f64]);
                driver.pump(SETTLE);
                check(&driver, "tap");
            }
            if crate::harness::accessibility_bus_available() {
                driver.clear_events();
                let _ = driver.a11y_do_action(cell, 0);
                driver.pump(SETTLE);
                check(&driver, "accessible press");
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A form disabled while it saves: the pointer rests where it is, and its
/// first click afterwards counts, on what is in the form and on what is
/// disabled itself.
fn the_first_click_after_a_wait_counts() {
    let mut wrong = Vec::new();
    for what in ["surface", "surface with events", "button"] {
        let app = move || {
            App::new().window(
                Window::new("Pointer", move || {
                    let part = || Surface::new().width(120.0).height(60.0).test_id("part");
                    let part: View = match what {
                        "surface" => part().on_click(|| {}).into(),
                        "surface with events" => part()
                            .on_click(|| {})
                            .on_pointer_events(PointerMask::PRESS, |_| {})
                            .into(),
                        _ => Button::new("Go")
                            .width(120.0)
                            .height(60.0)
                            .test_id("part")
                            .into(),
                    };
                    Column::new()
                        .align(Align::Start)
                        .child(Surface::new().test_id("group").child(part))
                        .into()
                })
                .size(400.0, 240.0),
            )
        };
        let mut driver = boot(app());
        let part = by_test_id(app(), "part");
        driver.pointer_move(part, 30.0, 30.0).unwrap();
        driver.pump(SETTLE);
        for disabled in ["group", "part"] {
            let id = by_test_id(app(), disabled);
            // At once, and with frames drawn in between.
            for wait in [false, true] {
                for enabled in [false, true] {
                    let prop = Prop::Enabled(enabled);
                    driver.apply_mutations(vec![Mutation::SetProp { id, prop }]);
                    if wait || enabled {
                        driver.pump(SETTLE);
                    }
                }
                driver.clear_events();
                driver.pointer_button(1, true).unwrap();
                driver.pump(SETTLE);
                driver.pointer_button(1, false).unwrap();
                driver.pump(SETTLE);
                let clicked = |e: &&Event| **e == Event::Clicked { id: part };
                let clicks = driver.events().iter().filter(clicked).count();
                if clicks != 1 {
                    wrong.push(format!(
                        "{what}, {disabled} disabled, wait: {wait}: {clicks} clicks"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The same of a table's row and a toolbar's button.
fn so_does_the_first_after_a_table_or_a_tool_waits() {
    use aluminium_core::components::content::{Cell, Table, TableColumn};
    use aluminium_core::protocol::WidgetKind;
    use aluminium_core::view::{Toolbar, ToolbarItem};
    let window = WindowId(1);
    let app = App::new().window(
        Window::new("Waits", || {
            let name = |i: &u32| Cell::text(format!("Person {i}"));
            Table::new(|| (0..3u32).collect::<Vec<_>>(), |i: &u32| *i)
                .label("People")
                .column(TableColumn::new("name", "Name", name))
                .multi_selection(signal(Vec::<u32>::new()))
                .into()
        })
        .size(500.0, 300.0)
        .toolbar(|| Toolbar::new().item(ToolbarItem::button("Tool").on_action(|| {}))),
    );
    let mut driver = boot(app);
    let mut all = driver.widgets().into_iter();
    let (table, _) = all
        .find(|(_, kind)| *kind == WidgetKind::Table)
        .expect("the table");
    let list = driver.native_widget(table).unwrap();
    let row = descendants(&list)
        .into_iter()
        .filter(|w| w.css_name() == "row" && w.is_mapped())
        .nth(1)
        .expect("a row");
    let tool = descendants(driver.window(window).unwrap().upcast_ref())
        .into_iter()
        .find(|w| {
            let button = w.downcast_ref::<gtk4::Button>();
            button.is_some_and(|b| b.label().as_deref() == Some("Tool"))
        })
        .expect("the toolbar's button");
    let click = |driver: &mut GtkTestDriver| {
        driver.pump(SETTLE);
        driver.clear_events();
        driver.pointer_button(1, true).unwrap();
        driver.pump(SETTLE);
        driver.pointer_button(1, false).unwrap();
        driver.pump(SETTLE);
        driver.events()
    };
    let rest_on = |driver: &mut GtkTestDriver, widget: &gtk4::Widget| {
        let bounds = widget.compute_bounds(&list).expect("in one window");
        let at = bounds.center();
        driver.pointer_move(table, at.x(), at.y()).unwrap();
    };

    rest_on(&mut driver, &tool);
    let item = click(&mut driver).iter().find_map(|e| match e {
        Event::ToolbarAction { item, .. } => Some(*item),
        _ => None,
    });
    let item = item.expect("the tool's first click");
    for enabled in [false, true] {
        driver.apply_mutations(vec![Mutation::SetToolbarItemState {
            window,
            item,
            enabled,
            checked: None,
        }]);
    }
    let events = click(&mut driver);
    let acted = |e: &Event| matches!(e, Event::ToolbarAction { .. });
    let tool = events.iter().any(acted);

    rest_on(&mut driver, &row);
    driver.pump(SETTLE);
    for enabled in [false, true] {
        let prop = Prop::Enabled(enabled);
        driver.apply_mutations(vec![Mutation::SetProp { id: table, prop }]);
    }
    let events = click(&mut driver);
    let chosen = |e: &Event| matches!(e, Event::RowSelectionChanged { .. });
    let row = events.iter().any(chosen);
    assert_eq!((tool, row), (true, true), "(tool, row)");
}

/// The split view denies its own drag for a press that is on no divider, and
/// the press goes on as in any other widget.
fn a_press_in_a_pane_of_a_split_view_is_the_panes() {
    let app = || {
        App::new().window(
            Window::new("Pointer", || {
                let pad = |id| Surface::new().grow().test_id(id).on_click(|| {});
                SplitView::new()
                    .pane(Pane::new(pad("pad")).size(150.0))
                    .pane(Pane::new(pad("other")))
                    .into()
            })
            .size(400.0, 200.0),
        )
    };
    let mut driver = boot(app());
    for id in ["pad", "other"] {
        let pad = by_test_id(app(), id);
        driver.pointer_move(pad, 60.0, 100.0).unwrap();
        driver.pump(SETTLE);
        driver.clear_events();
        driver.pointer_button(1, true).unwrap();
        driver.pump(SETTLE);
        driver.pointer_button(1, false).unwrap();
        driver.pump(SETTLE);
        assert!(
            has_event(
                &driver,
                |e| matches!(e, Event::Clicked { id, .. } if *id == pad)
            ),
            "{id}: {:?}",
            driver.events()
        );
    }
}

/// The scroll bar over a clickable surface, and the divider beside one, take
/// their presses: they are the backend's, and nothing goes through them.
fn a_press_on_a_scroll_bar_or_a_divider_is_not_the_surfaces_beneath() {
    let pad = |id| Surface::new().grow().test_id(id).on_click(|| {});
    let scroll = move || {
        App::new().window(
            Window::new("Pointer", move || {
                Scroll::new(pad("pad").min_height(2000.0)).grow().into()
            })
            .size(240.0, 200.0),
        )
    };
    let split = move || {
        App::new().window(
            Window::new("Pointer", move || {
                SplitView::new()
                    .pane(Pane::new(pad("pad")).size(150.0))
                    .pane(Pane::new(pad("other")))
                    .into()
            })
            .size(400.0, 200.0),
        )
    };
    for (what, app, on, beside) in [
        ("scroll bar", &scroll as &dyn Fn() -> App, 237.0, 100.0),
        ("divider", &split, 149.0, 100.0),
    ] {
        let pad = by_test_id(app(), "pad");
        let mut driver = boot(app());
        if what == "scroll bar" {
            // It shows, and takes the pointer, once there is something to do.
            driver.wheel(WindowId(1), (100.0, 100.0), false, 1).unwrap();
        }
        // Beside it first: a press on the scroll bar scrolls the pad away.
        for (x, clicked) in [(beside, true), (on, false)] {
            driver.pointer_move(pad, x, 100.0).unwrap();
            driver.pump(SETTLE);
            driver.clear_events();
            driver.pointer_button(1, true).unwrap();
            driver.pump(SETTLE);
            driver.pointer_button(1, false).unwrap();
            driver.pump(SETTLE);
            let got = has_event(&driver, |e| matches!(e, Event::Clicked { .. }));
            assert_eq!(got, clicked, "{what}, at {x}: {:?}", driver.events());
        }
    }
}

/// A press on a surface inside a draggable one goes through it, focusable
/// or not, unless it is clickable (BACKEND_CONTRACT.md, "Hit testing").
fn a_press_goes_through_a_focusable_surface_that_takes_none() {
    fn app() -> App {
        let part = |id: &'static str| Surface::new().width(60.0).height(60.0).test_id(id);
        App::new().window(
            Window::new("Pointer", move || {
                Surface::new()
                    .test_id("pad")
                    .on_pointer_events(PointerMask::PRESS, |_| {})
                    .child(
                        Row::new()
                            .child(part("plain"))
                            .child(part("focusable").focusable(true))
                            .child(part("clickable").focusable(true).on_click(|| {})),
                    )
                    .into()
            })
            .size(400.0, 240.0),
        )
    }
    let mut driver = boot(app());
    let pad = by_test_id(app(), "pad");
    for (part, through) in [("plain", true), ("focusable", true), ("clickable", false)] {
        let id = by_test_id(app(), part);
        driver.pointer_move(id, 30.0, 30.0).unwrap();
        driver.pump(SETTLE);
        driver.clear_events();
        driver.pointer_button(1, true).unwrap();
        driver.pump(SETTLE);
        assert_eq!(driver.captured(pad), through, "{part}");
        driver.pointer_button(1, false).unwrap();
        driver.pump(SETTLE);
        let phases: Vec<_> = pointer_events(&driver).iter().map(|e| e.phase).collect();
        let clicked = has_event(&driver, |e| *e == Event::Clicked { id });
        if through {
            assert_eq!(phases, [PointerPhase::Down, PointerPhase::Up], "{part}");
        } else {
            assert_eq!(phases, [], "{part}");
        }
        assert_eq!(clicked, !through, "{part}");
    }
}

fn a_second_quick_press_counts_two() {
    let mut driver = boot(pointer_app(signal(true), PointerMask::PRESS));
    let pad = pad();
    driver.pointer_move(pad, 30.0, 30.0).unwrap();
    driver.pump(SETTLE);
    driver.clear_events();
    for _ in 0..2 {
        driver.pointer_button(1, true).unwrap();
        driver.pointer_button(1, false).unwrap();
        driver.pump(Duration::from_millis(30));
    }
    driver.pump(SETTLE);
    let counts: Vec<(PointerPhase, u32)> = pointer_events(&driver)
        .iter()
        .map(|e| (e.phase, e.click_count))
        .collect();
    assert_eq!(
        counts,
        [
            (PointerPhase::Down, 1),
            (PointerPhase::Up, 1),
            (PointerPhase::Down, 2),
            (PointerPhase::Up, 2),
        ]
    );
}

fn hiding_a_captured_surface_cancels_the_pointer() {
    let present = signal(true);
    let mut driver = boot(pointer_app(present, PointerMask::PRESS | PointerMask::DRAG));
    let pad = pad();
    driver.pointer_move(pad, 30.0, 30.0).unwrap();
    driver.pointer_button(1, true).unwrap();
    driver.pump(SETTLE);
    assert!(driver.captured(pad));
    driver.clear_events();
    click_text(&mut driver, "Hide");
    driver.pointer_button(1, false).unwrap();
    driver.pump(SETTLE);
    let events = pointer_events(&driver);
    assert_eq!(
        events.iter().map(|e| e.phase).collect::<Vec<_>>(),
        [PointerPhase::Cancel],
        "{events:?}"
    );
    assert_eq!(events[0].button, Some(PointerButton::Primary));
}

fn hover_moves_need_the_hover_mask() {
    for (mask, hover) in [
        (PointerMask::PRESS, false),
        (PointerMask::PRESS | PointerMask::HOVER, true),
    ] {
        let mut driver = boot(pointer_app(signal(true), mask));
        let pad = pad();
        driver.pointer_move(pad, 5.0, 5.0).unwrap();
        driver.pump(SETTLE);
        driver.pointer_move(pad, 40.0, 20.0).unwrap();
        driver.pump(SETTLE);
        let moves = pointer_events(&driver)
            .into_iter()
            .filter(|e| e.phase == PointerPhase::Move && e.button.is_none())
            .count();
        assert_eq!(moves > 0, hover, "mask {mask:?}: {:?}", driver.events());
    }
}

/// `Hover(false)` leaves the surface even when the pointer was over it
/// before `Hover(true)` (the driver puts the pointer back where it was,
/// which must not be inside).
fn a_driver_hover_leaves_when_the_pointer_started_inside() {
    let app = || {
        App::new().window(
            Window::new("Hover", || {
                let inside = signal(false);
                Column::new()
                    .padding(16.0)
                    .child(
                        Surface::new()
                            .width(120.0)
                            .height(60.0)
                            .test_id("card")
                            .on_hover(move |on| inside.set(on)),
                    )
                    .child(Text::dynamic(move || format!("inside {}", inside.get())))
                    .into()
            })
            .size(300.0, 160.0),
        )
    };
    let mut driver = boot(app());
    let card = by_test_id(app(), "card");
    driver.pointer_move(card, 30.0, 30.0).unwrap();
    driver.pump(SETTLE);
    driver.perform(card, NativeAction::Hover(true));
    driver.pump(SETTLE);
    assert!(find_text(&driver, "inside true").is_some());
    driver.perform(card, NativeAction::Hover(false));
    driver.pump(SETTLE);
    assert!(
        find_text(&driver, "inside false").is_some(),
        "the pointer left the card"
    );
}

fn cursors_reach_gtk() {
    let driver = boot(
        App::new().window(
            Window::new("Cursors", || {
                Column::new()
                    .child(Button::new("Link").cursor(CursorKind::PointingHand))
                    .child(Text::new("Plain"))
                    .into()
            })
            .size(300.0, 120.0),
        ),
    );
    let link = find_text(&driver, "Link").unwrap();
    let plain = find_text(&driver, "Plain").unwrap();
    assert_eq!(driver.cursor(link).as_deref(), Some("pointer"));
    assert_eq!(driver.cursor(plain), None);
}

// ---- drawing ---------------------------------------------------------------

/// `(x, y)` of widget `id` in its window content's coordinates (what
/// `capture` reads).
fn content_point(
    driver: &GtkTestDriver,
    window: WindowId,
    id: WidgetId,
    x: f32,
    y: f32,
) -> (usize, usize) {
    let widget = driver.native_widget(id).unwrap();
    // The capture's origin: the content, below the header bar.
    let content = driver.content_root(window).unwrap();
    let p = widget
        .compute_point(&content, &gtk4::graphene::Point::new(x, y))
        .unwrap();
    (p.x().floor() as usize, p.y().floor() as usize)
}

fn close(a: Rgba, b: Rgba) -> bool {
    let d = |x: u8, y: u8| (i16::from(x) - i16::from(y)).abs() <= 8;
    d(a.r, b.r) && d(a.g, b.g) && d(a.b, b.b) && d(a.a, b.a)
}

const RED: Rgba = Rgba::rgb(230, 20, 20);
const BLACK: Rgba = Rgba::rgb(0, 0, 0);

/// Interpolation, straight alpha, hard edges, the colours that run on, the
/// outline over the gradient, stacked gradients, and the changes: none (the
/// fill again), other colours, another size.
fn gradients_have_the_contracts_pixels() {
    let mut driver = GtkTestDriver::new(gradients::app()).expect("a driver");
    driver.pump(Duration::from_millis(300));
    let shot = BackendTestDriver::capture(&driver, WindowId(1)).expect("a capture");
    gradients::check(&shot, false).unwrap_or_else(|e| panic!("before:\n{e}"));
    let button = driver
        .widgets()
        .into_iter()
        .find(|(_, kind)| *kind == aluminium_core::WidgetKind::Button)
        .expect("the button")
        .0;
    driver.perform(button, NativeAction::Click);
    driver.pump(Duration::from_millis(300));
    let shot = BackendTestDriver::capture(&driver, WindowId(1)).expect("a capture");
    gradients::check(&shot, true).unwrap_or_else(|e| panic!("after:\n{e}"));
}

fn a_shape_is_drawn_with_its_fill() {
    let app = || {
        App::new().window(
            Window::new("Shape", || {
                Column::new()
                    .padding(20.0)
                    .child(
                        Shape::new(
                            PathBuilder::new(10.0, 10.0)
                                .move_to(0.0, 0.0)
                                .line_to(10.0, 0.0)
                                .line_to(10.0, 10.0)
                                .close()
                                .build(),
                        )
                        .width(60.0)
                        .height(60.0)
                        .fill(RED)
                        .stroke(Stroke::new(BLACK, 2.0))
                        .test_id("tri"),
                    )
                    .into()
            })
            .size(200.0, 140.0),
        )
    };
    let driver = boot(app());
    let tri = by_test_id(app(), "tri");
    assert_eq!(
        driver.shape_paint(tri),
        Some(ShapeColors {
            fill: Some(RED),
            stroke: Some((BLACK, 2.0)),
        })
    );
    let capture = driver.capture(MAIN).expect("a capture");
    // Above the diagonal (top right): filled. Below it: the background.
    let (x, y) = content_point(&driver, MAIN, tri, 45.0, 15.0);
    let inside = capture.pixel(x, y).unwrap();
    assert!(close(inside, RED), "inside the triangle: {inside:?}");
    let (x, y) = content_point(&driver, MAIN, tri, 15.0, 45.0);
    let outside = capture.pixel(x, y).unwrap();
    assert!(!close(outside, RED), "outside the triangle: {outside:?}");
    // The stroke along the top edge.
    let (x, y) = content_point(&driver, MAIN, tri, 30.0, 0.0);
    let edge = capture.pixel(x, y).unwrap();
    assert!(close(edge, BLACK), "the stroke: {edge:?}");
}

fn a_surface_shadow_is_drawn_outside_its_frame() {
    let app = || {
        App::new().window(
            Window::new("Shadow", || {
                Column::new()
                    .padding(30.0)
                    .child(
                        Surface::new()
                            .width(100.0)
                            .height(40.0)
                            .background(Rgba::rgb(255, 255, 255))
                            .shadow(Shadow::new(BLACK, 0.0, 10.0, 0.0))
                            .test_id("card"),
                    )
                    .into()
            })
            .size(200.0, 140.0),
        )
    };
    let driver = boot(app());
    let card = by_test_id(app(), "card");
    let paint = driver.surface_paint(card).unwrap();
    assert_eq!(paint.shadow, Some((BLACK, 0.0, 10.0, 0.0)));
    let capture = driver.capture(MAIN).unwrap();
    let below = capture
        .pixel(
            content_point(&driver, MAIN, card, 50.0, 45.0).0,
            content_point(&driver, MAIN, card, 50.0, 45.0).1,
        )
        .unwrap();
    assert!(close(below, BLACK), "the shadow under the card: {below:?}");
    let (x, y) = content_point(&driver, MAIN, card, 50.0, 20.0);
    let on = capture.pixel(x, y).unwrap();
    assert!(
        close(on, Rgba::rgb(255, 255, 255)),
        "the card over its shadow: {on:?}"
    );
    let (x, y) = content_point(&driver, MAIN, card, 50.0, 56.0);
    let clear = capture.pixel(x, y).unwrap();
    assert!(!close(clear, BLACK), "past the shadow's offset: {clear:?}");
}

/// A pill radius (`RadiusStyle::Pill` sets 999) is drawn as a pill, wide
/// or tall. The core clamps it to half the box before sending it (#47);
/// the backend would also scale a larger radius to the frame the CSS way
/// when it is drawn (AppKit drew nothing for an unclamped layer radius,
/// WS-11C4).
fn a_pill_radius_draws_a_pill_wide_or_tall() {
    let app = || {
        App::new().window(
            Window::new("Pill", || {
                Row::new()
                    .padding(20.0)
                    .gap(20.0)
                    .child(
                        Surface::new()
                            .width(120.0)
                            .height(40.0)
                            .background(BLACK)
                            .corner_radius(999.0)
                            .test_id("wide"),
                    )
                    .child(
                        Surface::new()
                            .width(40.0)
                            .height(100.0)
                            .background(BLACK)
                            .corner_radius(999.0)
                            .test_id("tall"),
                    )
                    .into()
            })
            .size(260.0, 160.0),
        )
    };
    let driver = boot(app());
    let capture = driver.capture(MAIN).unwrap();
    for (name, w, h) in [("wide", 120.0, 40.0), ("tall", 40.0, 100.0)] {
        let id = by_test_id(app(), name);
        // The core sends the radius at most half the box (#47's
        // `clamp_radius`), so the backend gets the pill's own radius.
        let r = f32::min(w, h) / 2.0;
        assert_eq!(driver.surface_paint(id).unwrap().radii, [r; 4]);
        let at = |x, y| {
            let (px, py) = content_point(&driver, MAIN, id, x, y);
            capture.pixel(px, py).unwrap()
        };
        assert!(close(at(w / 2.0, h / 2.0), BLACK), "{name}: drawn");
        assert!(close(at(r, r), BLACK), "{name}: a cap's centre");
        assert!(
            close(at(w / 2.0, 2.0), BLACK) || h > w,
            "{name}: the straight top edge"
        );
        assert!(
            close(at(2.0, h / 2.0), BLACK) || w > h,
            "{name}: the straight side"
        );
        assert!(!close(at(2.0, 2.0), BLACK), "{name}: the corner is cut");
        assert!(
            !close(at(w - 2.0, h - 2.0), BLACK),
            "{name}: so is the opposite"
        );
    }
}

fn corner_radii_and_opacity_are_drawn() {
    let app = || {
        App::new().window(
            Window::new("Corners", || {
                Column::new()
                    .padding(20.0)
                    .gap(10.0)
                    .child(
                        Surface::new()
                            .width(60.0)
                            .height(60.0)
                            .background(BLACK)
                            .corner_radii(CornerRadii::new(24.0, 0.0, 0.0, 0.0))
                            .test_id("corner"),
                    )
                    .child(
                        Surface::new()
                            .width(60.0)
                            .height(30.0)
                            .background(BLACK)
                            .opacity(0.5)
                            .test_id("faded"),
                    )
                    .into()
            })
            .size(200.0, 180.0),
        )
    };
    let driver = boot(app());
    let corner = by_test_id(app(), "corner");
    let faded = by_test_id(app(), "faded");
    assert_eq!(
        driver.surface_paint(corner).unwrap().radii,
        [24.0, 0.0, 0.0, 0.0]
    );
    // GTK keeps opacity in 8 bits.
    let opacity = driver.opacity(faded).unwrap();
    assert!((opacity - 0.5).abs() <= 1.0 / 255.0, "{opacity}");
    let capture = driver.capture(MAIN).unwrap();
    let at = |id, x, y| {
        let (px, py) = content_point(&driver, MAIN, id, x, y);
        capture.pixel(px, py).unwrap()
    };
    assert!(
        !close(at(corner, 2.0, 2.0), BLACK),
        "the rounded corner is cut"
    );
    assert!(
        close(at(corner, 57.0, 2.0), BLACK),
        "the square corner is not"
    );
    let background = at(corner, 100.0, 15.0);
    let half = at(faded, 30.0, 15.0);
    for (h, b) in [
        (half.r, background.r),
        (half.g, background.g),
        (half.b, background.b),
    ] {
        let want = f32::from(b) / 2.0;
        assert!(
            (f32::from(h) - want).abs() <= 8.0,
            "half over {background:?}: {half:?}"
        );
    }
}

// ---- transactions ----------------------------------------------------------

fn growing(grown: Signal<bool>) -> App {
    App::new().window(
        Window::new("Grow", move || {
            Column::new()
                .padding(10.0)
                .child(show(
                    move || grown.get(),
                    || Surface::new().width(80.0).height(100.0).into(),
                ))
                .child(
                    Surface::new()
                        .width(80.0)
                        .height(40.0)
                        .background(BLACK)
                        .opacity(move || if grown.get() { 0.2 } else { 1.0 })
                        .test_id("card"),
                )
                .child(Button::new("Grow").on_click(move || {
                    with_animation(Animation::linear(600), || grown.set(true));
                }))
                .into()
        })
        .size(300.0, 260.0),
    )
}

fn a_transaction_animates_the_frame() {
    let mut driver = boot(growing(signal(false)));
    let card = by_test_id(growing(signal(false)), "card");
    let start = driver.presented_frame(card).unwrap().y;
    let id = find_text(&driver, "Grow").unwrap();
    driver.perform(id, NativeAction::Click);
    let end = driver.frame(card).unwrap().y;
    assert_eq!(end, start + 100.0, "the model jumps");
    assert!(
        pump_until(&mut driver, Duration::from_secs(2), |d| {
            let y = d.presented_frame(card).unwrap().y;
            y > start + 5.0 && y < end - 5.0
        }),
        "an intermediate frame was presented"
    );
    assert!(
        pump_until(&mut driver, Duration::from_secs(3), |d| d
            .presented_frame(card)
            .unwrap()
            .y
            == end),
        "the animation ends at the frame"
    );
    assert!(driver.allocation_mismatches().is_empty());
}

fn a_transaction_animates_opacity() {
    let mut driver = boot(growing(signal(false)));
    let card = by_test_id(growing(signal(false)), "card");
    assert_eq!(driver.opacity(card), Some(1.0));
    let id = find_text(&driver, "Grow").unwrap();
    driver.perform(id, NativeAction::Click);
    assert!(
        pump_until(&mut driver, Duration::from_secs(2), |d| {
            let o = d.opacity(card).unwrap();
            o > 0.25 && o < 0.95
        }),
        "an intermediate opacity was presented"
    );
    assert!(pump_until(&mut driver, Duration::from_secs(3), |d| {
        (d.opacity(card).unwrap() - 0.2).abs() < 1e-3
    }));
}

// ---- environment -----------------------------------------------------------

fn the_environment_follows_gtk_settings() {
    let settings = gtk4::Settings::default().expect("GTK settings");
    let was = settings.is_gtk_enable_animations();
    settings.set_gtk_enable_animations(true);
    let seen: Rc<Cell<bool>> = Rc::default();
    let s = seen.clone();
    let mut driver = boot(
        App::new().window(
            Window::new("Env", move || {
                let env = use_environment();
                let s = s.clone();
                Text::dynamic(move || {
                    let reduce = env().reduce_motion;
                    s.set(reduce);
                    format!("reduce:{reduce}")
                })
                .into()
            })
            .size(300.0, 100.0),
        ),
    );
    assert!(find_text(&driver, "reduce:false").is_some());
    driver.clear_events();
    settings.set_gtk_enable_animations(false);
    let changed = pump_until(&mut driver, Duration::from_secs(2), |d| {
        find_text(d, "reduce:true").is_some()
    });
    let events = driver.events();
    let reduced = seen.get();
    settings.set_gtk_enable_animations(was);
    assert!(changed, "reduce motion reached the app: {events:?}");
    assert!(reduced);
    assert!(events.iter().any(|e| matches!(
        e,
        Event::EnvironmentChanged(env) if env.reduce_motion
    )));
}

// ---- system colours --------------------------------------------------------

/// The first of `names` the theme defines, in its light or dark variant
/// as GTK renders it: the driver renders that appearance first (through
/// `GtkSettings`, or libadwaita's style manager, which warns if the
/// setting is touched).
fn theme_color(driver: &mut GtkTestDriver, names: &[&str], dark: bool) -> Rgba {
    let appearance = if dark {
        Appearance::Dark
    } else {
        Appearance::Light
    };
    driver.simulate_system_appearance(Some(appearance));
    driver.pump(SETTLE);
    let probe = gtk4::Label::new(None);
    #[allow(deprecated)]
    let found = names
        .iter()
        .find_map(|n| probe.style_context().lookup_color(n))
        .expect("the theme names the colour");
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgba::new(
        byte(found.red()),
        byte(found.green()),
        byte(found.blue()),
        byte(found.alpha()),
    )
}

fn system_colors_come_from_the_theme_and_follow_the_appearance() {
    let app = || {
        App::new().window(
            Window::new("System", || {
                Column::new()
                    .padding(20.0)
                    .child(
                        Surface::new()
                            .width(60.0)
                            .height(40.0)
                            .background(SystemColor::WindowBackground)
                            .test_id("swatch"),
                    )
                    .into()
            })
            .size(200.0, 120.0),
        )
    };
    let mut driver = boot(app());
    assert!(driver.capabilities().system_colors);
    let swatch = by_test_id(app(), "swatch");
    let names = ["window_bg_color", "theme_bg_color"];
    let light = theme_color(&mut driver, &names, false);
    let dark = theme_color(&mut driver, &names, true);
    assert_ne!(light, dark, "the theme has two variants");

    driver.simulate_system_appearance(Some(Appearance::Light));
    driver.pump(SETTLE);
    let background = |d: &GtkTestDriver| d.surface_paint(swatch).unwrap().background;
    assert_eq!(background(&driver), Some(light), "the theme's light colour");
    driver.simulate_system_appearance(Some(Appearance::Dark));
    driver.pump(SETTLE);
    assert_eq!(background(&driver), Some(dark), "followed into dark");
    driver.simulate_system_appearance(Some(Appearance::Light));
    driver.pump(SETTLE);
    assert_eq!(background(&driver), Some(light), "and back");
    driver.simulate_system_appearance(None);
}

// ---- accessibility ---------------------------------------------------------

/// Widgets hidden from assistive technology, one hidden and shown by the
/// app, one remapped with its parent.
fn quiet_app() -> App {
    App::new().window(
        Window::new("Quiet", || {
            let shown = signal(true);
            Column::new()
                .padding(12.0)
                .gap(6.0)
                .child(Button::new("Toggle").on_click(move || shown.set(!shown.get())))
                .child(
                    Text::new("Secret")
                        .a11y_hidden(true)
                        .hidden(move || !shown.get()),
                )
                // Remapped with its parent.
                .child(
                    Surface::new()
                        .padding(4.0)
                        .a11y_label("Box")
                        .test_id("box")
                        .hidden(move || !shown.get())
                        .child(Text::new("Inner").a11y_hidden(true)),
                )
                .into()
        })
        .size(300.0, 160.0),
    )
}

/// A widget hidden from assistive technology stays out of the AT-SPI tree
/// while it is hidden and shown again: GTK clears the accessible `hidden`
/// state when it maps a widget, and no transient addition (and removal)
/// may reach the screen reader.
fn showing_an_a11y_hidden_widget_announces_nothing() {
    if !crate::harness::accessibility_bus_available() {
        return;
    }
    let mut driver = boot(quiet_app());
    let surface = by_test_id(quiet_app(), "box");
    let tree = |d: &GtkTestDriver| d.a11y_tree().expect("AT-SPI tree");
    let quiet = |t: &str| !t.contains("Secret") && !t.contains("Inner");
    assert!(quiet(&tree(&driver)), "{}", tree(&driver));
    let surface_path = driver.a11y_node_path(surface).expect("the box's node");
    driver.a11y_record_tree_changes().expect("AT-SPI events");
    for _ in 0..2 {
        click_text(&mut driver, "Toggle");
        driver.pump(SETTLE);
    }
    assert!(find_text(&driver, "Secret").is_some());
    assert!(quiet(&tree(&driver)), "{}", tree(&driver));
    let changes = driver.a11y_tree_changes();
    // The box itself leaves and comes back; nothing else is announced.
    let others: Vec<_> = changes.iter().filter(|(_, p)| *p != surface_path).collect();
    assert!(others.is_empty(), "transient announcements: {changes:?}");
    assert_eq!(
        changes.iter().map(|(d, _)| d.as_str()).collect::<Vec<_>>(),
        ["remove", "add"]
    );
}

// ---- file dialogs ----------------------------------------------------------

fn file_dialogs_choose_several_files_and_folders() {
    let chosen: Rc<RefCell<Vec<Vec<std::path::PathBuf>>>> = Rc::default();
    let c = chosen.clone();
    let mut driver = boot(
        App::new().window(
            Window::new("Files", move || {
                let (c1, c2) = (c.clone(), c.clone());
                Column::new()
                    .child(Button::new("Files").on_click(move || {
                        let c = c1.clone();
                        choose_files(
                            FileDialogOptions::new("Open").multiple(true),
                            move |paths| c.borrow_mut().push(paths),
                        );
                    }))
                    .child(Button::new("Folder").on_click(move || {
                        let c = c2.clone();
                        choose_files(
                            FileDialogOptions::new("Open").directories(true),
                            move |paths| c.borrow_mut().push(paths),
                        );
                    }))
                    .into()
            })
            .size(300.0, 120.0),
        ),
    );
    let (a, b) = (
        std::path::PathBuf::from("/tmp/a.txt"),
        std::path::PathBuf::from("/tmp/b.txt"),
    );
    driver
        .respond_to_next_file_dialog(Some(vec![a.clone(), b.clone()]))
        .unwrap();
    click_text(&mut driver, "Files");
    driver.pump(SETTLE);
    driver
        .respond_to_next_file_dialog(Some(vec![std::path::PathBuf::from("/tmp")]))
        .unwrap();
    click_text(&mut driver, "Folder");
    driver.pump(SETTLE);
    assert_eq!(
        *chosen.borrow(),
        [vec![a, b], vec![std::path::PathBuf::from("/tmp")]]
    );
}

/// The real panel opens in the mode asked for: files or folders, one or
/// several. Without a desktop portal that is GTK's own chooser, read
/// back; with one, the portal request's `directory` and `multiple`.
fn file_dialogs_open_gtk_in_the_requested_mode() {
    use gtk4::FileChooserAction as A;
    let modes = [
        ("One file", false, false, A::Open, false),
        ("Files", false, true, A::Open, true),
        ("One folder", true, false, A::SelectFolder, false),
        ("Folders", true, true, A::SelectFolder, true),
    ];
    let portal = crate::review_c::PortalWatch::start();
    let mut driver = boot(
        App::new().window(
            Window::new("Modes", move || {
                let mut column = Column::new();
                for (title, directories, multiple, _, _) in modes {
                    column = column.child(Button::new(title).on_click(move || {
                        choose_files(
                            FileDialogOptions::new(title)
                                .directories(directories)
                                .multiple(multiple),
                            |_| {},
                        );
                    }));
                }
                column.into()
            })
            .size(300.0, 200.0),
        ),
    );
    for (title, directories, _, action, multiple) in modes {
        driver.clear_events();
        let sent = portal.requests().len();
        click_text(&mut driver, title);
        assert!(
            pump_until(&mut driver, Duration::from_secs(5), |d| {
                !d.file_choosers().is_empty() || portal.requests().len() > sent
            }),
            "{title}: a chooser opened (GTK's own, or the portal's)"
        );
        match portal.requests().get(sent) {
            // A desktop portal owns the chooser: the request carries the
            // mode.
            Some(request) => {
                assert_eq!(request.method, "OpenFile", "{title}");
                assert_eq!(
                    (request.directory, request.multiple),
                    (directories, multiple),
                    "{title}: {request:?}"
                );
            }
            None => assert_eq!(driver.file_choosers(), [(action, multiple)], "{title}"),
        }
        driver.cancel_file_dialogs();
        assert!(
            pump_until(&mut driver, Duration::from_secs(3), |d| {
                d.file_choosers().is_empty()
                    && has_event(d, |e| matches!(e, Event::FileDialogFinished(_)))
            }),
            "{title}: cancelled"
        );
    }
    // With an old portal (or none) on the bus, GTK warns that it cannot
    // choose folders through it, and uses its own chooser: that warning
    // only.
    let unexpected: Vec<String> = crate::harness::take_warnings()
        .into_iter()
        .filter(|w| {
            !w.contains("not supported by GtkFileChooserNativePortal because portal is too old")
        })
        .collect();
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}
