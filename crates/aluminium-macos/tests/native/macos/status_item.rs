//! Status items, the activation policy, reopening and quitting, the
//! clipboard and opening URLs (WS-4 Phase E).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{StatusItemId, WidgetKind};
use aluminium_core::{Icon, WindowId};
use aluminium_macos::MacosTestDriver;

use objc2::rc::{Retained, Weak};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSPasteboard, NSStatusItem};
use objc2_foundation::{NSDate, NSRunLoop};

use super::common::{driver, find_text, visible_windows, wait_for, QUIET, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "status_item::the_stop_icon_is_not_an_empty_square",
        the_stop_icon_is_not_an_empty_square,
    ),
    (
        "status_item::an_armed_status_menu_answer_belongs_to_its_driver",
        an_armed_status_menu_answer_belongs_to_its_driver,
    ),
    (
        "status_item::a_held_app_leaves_no_status_item_or_armed_answer_behind",
        a_held_app_leaves_no_status_item_or_armed_answer_behind,
    ),
    (
        "status_item::a_status_item_shows_its_title_tooltip_and_template_symbol",
        a_status_item_shows_its_title_tooltip_and_template_symbol,
    ),
    (
        "status_item::an_icon_only_status_item_is_named_by_its_tooltip",
        an_icon_only_status_item_is_named_by_its_tooltip,
    ),
    (
        "status_item::a_status_item_without_a_menu_reports_each_button",
        a_status_item_without_a_menu_reports_each_button,
    ),
    (
        "status_item::a_status_item_menu_opens_on_click_and_reports_its_choice",
        a_status_item_menu_opens_on_click_and_reports_its_choice,
    ),
    (
        "status_item::a_disabled_status_menu_item_cannot_be_chosen",
        a_disabled_status_menu_item_cannot_be_chosen,
    ),
    (
        "status_item::a_rebuilt_status_item_updates_the_same_native_item",
        a_rebuilt_status_item_updates_the_same_native_item,
    ),
    (
        "status_item::status_menus_survive_a_new_menu_bar",
        status_menus_survive_a_new_menu_bar,
    ),
    (
        "status_item::dropping_the_driver_removes_its_status_items",
        dropping_the_driver_removes_its_status_items,
    ),
    (
        "status_item::every_icon_has_an_sf_symbol",
        every_icon_has_an_sf_symbol,
    ),
    (
        "status_item::an_accessory_app_has_no_dock_icon_until_the_driver_drops",
        an_accessory_app_has_no_dock_icon_until_the_driver_drops,
    ),
    (
        "status_item::a_dock_click_reports_reopen_with_window_visibility",
        a_dock_click_reports_reopen_with_window_visibility,
    ),
    (
        "status_item::a_quit_request_honours_a_window_veto",
        a_quit_request_honours_a_window_veto,
    ),
    (
        "status_item::a_quit_request_quits_an_app_that_runs_without_windows",
        a_quit_request_quits_an_app_that_runs_without_windows,
    ),
    (
        "status_item::the_status_menu_quit_item_quits_through_the_core",
        the_status_menu_quit_item_quits_through_the_core,
    ),
    (
        "status_item::clipboard_text_goes_to_the_drivers_own_pasteboard",
        clipboard_text_goes_to_the_drivers_own_pasteboard,
    ),
    (
        "status_item::a_status_menu_changed_while_open_stays_and_runs_the_item_seen",
        a_status_menu_changed_while_open_stays_and_runs_the_item_seen,
    ),
    (
        "status_item::a_new_menu_waits_for_the_open_one_to_close_and_the_click_runs_the_item_seen",
        a_new_menu_waits_for_the_open_one_to_close_and_the_click_runs_the_item_seen,
    ),
    (
        "status_item::the_status_menu_works_while_an_alert_with_no_window_is_up",
        the_status_menu_works_while_an_alert_with_no_window_is_up,
    ),
    (
        "status_item::a_window_an_accessory_app_opens_from_its_status_menu_becomes_key",
        a_window_an_accessory_app_opens_from_its_status_menu_becomes_key,
    ),
    (
        "status_item::a_prohibited_app_never_activates",
        a_prohibited_app_never_activates,
    ),
    (
        "status_item::an_alert_with_no_window_blocks_the_windows_and_the_menu_bar",
        an_alert_with_no_window_blocks_the_windows_and_the_menu_bar,
    ),
    (
        "status_item::open_url_is_recorded_not_opened_and_resolves_a_handler",
        open_url_is_recorded_not_opened_and_resolves_a_handler,
    ),
    (
        "status_item::a_menu_held_open_through_many_rebuilds_runs_the_item_seen",
        a_menu_held_open_through_many_rebuilds_runs_the_item_seen,
    ),
    (
        "status_item::a_menu_waiting_for_the_open_one_takes_state_changes",
        a_menu_waiting_for_the_open_one_takes_state_changes,
    ),
    (
        "status_item::an_alert_with_no_window_blocks_sheets_and_accessibility_presses",
        an_alert_with_no_window_blocks_sheets_and_accessibility_presses,
    ),
    (
        "status_item::an_alert_with_no_window_blocks_pointer_moves_and_hover",
        an_alert_with_no_window_blocks_pointer_moves_and_hover,
    ),
    (
        "status_item::an_alert_with_no_window_blocks_the_title_bar_buttons",
        an_alert_with_no_window_blocks_the_title_bar_buttons,
    ),
    (
        "status_item::an_alert_with_no_window_blocks_text_and_scrolling",
        an_alert_with_no_window_blocks_text_and_scrolling,
    ),
    (
        "status_item::dropping_the_driver_takes_down_an_alert_with_no_window",
        dropping_the_driver_takes_down_an_alert_with_no_window,
    ),
    (
        "status_item::focus_holds_when_its_window_opens_with_others",
        focus_holds_when_its_window_opens_with_others,
    ),
    (
        "status_item::a_regular_app_activates_for_its_launch_and_focus_only",
        a_regular_app_activates_for_its_launch_and_focus_only,
    ),
];

fn mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("main thread")
}

/// The only status item on screen.
fn only_item(driver: &MacosTestDriver) -> (StatusItemId, Retained<NSStatusItem>) {
    let ids = driver.status_item_ids();
    assert_eq!(ids.len(), 1, "expected one status item, got {ids:?}");
    (ids[0], driver.status_item(ids[0]).expect("native item"))
}

fn button_title(item: &NSStatusItem) -> String {
    item.button(mtm()).expect("button").title().to_string()
}

/// An app with one window, so the driver has something to key, and a
/// status item built by `item`.
fn app_with(item: impl Fn() -> StatusItem + 'static) -> App {
    App::new()
        .status_item(item)
        .window(Window::new("Host", || Text::new("host").into()).size(240.0, 80.0))
}

fn a_status_item_shows_its_title_tooltip_and_template_symbol() {
    let driver = driver(app_with(|| {
        StatusItem::new("Appliance")
            .icon(Icon::Cloud)
            .tooltip("Local VMs")
    }));
    let (_, item) = only_item(&driver);
    let button = item.button(mtm()).expect("button");
    assert_eq!(button.title().to_string(), "Appliance");
    assert_eq!(
        button.toolTip().map(|t| t.to_string()).as_deref(),
        Some("Local VMs")
    );
    let image = button.image().expect("the icon as an image");
    assert!(image.isTemplate(), "a menu bar icon is a template image");
    assert_eq!(
        image
            .accessibilityDescription()
            .map(|d| d.to_string())
            .as_deref(),
        Some("Appliance"),
        "the symbol is described by the item's title"
    );
    assert!(item.isVisible());
}

fn an_icon_only_status_item_is_named_by_its_tooltip() {
    let driver = driver(app_with(|| {
        StatusItem::new("").icon(Icon::Power).tooltip("Power")
    }));
    let (_, item) = only_item(&driver);
    let button = item.button(mtm()).expect("button");
    assert_eq!(button.title().to_string(), "");
    let image = button.image().expect("icon");
    assert_eq!(
        image
            .accessibilityDescription()
            .map(|d| d.to_string())
            .as_deref(),
        Some("Power")
    );
}

fn a_status_item_without_a_menu_reports_each_button() {
    let clicks: Rc<RefCell<Vec<PointerButton>>> = Rc::default();
    let seen = clicks.clone();
    let mut driver = driver(app_with(move || {
        let seen = seen.clone();
        StatusItem::new("Click me").on_click(move |b| seen.borrow_mut().push(b))
    }));
    let (id, _) = only_item(&driver);
    driver
        .click_status_item(id, PointerButton::Primary)
        .expect("primary click");
    driver.pump(SETTLE);
    driver
        .click_status_item(id, PointerButton::Secondary)
        .expect("secondary click");
    driver.pump(SETTLE);
    assert_eq!(
        *clicks.borrow(),
        [PointerButton::Primary, PointerButton::Secondary]
    );
}

fn status_menu(pinged: Rc<Cell<u32>>, enabled: Signal<bool>) -> Menu {
    Menu::new("")
        .item(MenuItem::new("Ping", move || pinged.set(pinged.get() + 1)).enabled(enabled))
        .separator()
        .item(MenuItem::role(MenuRole::Quit))
}

fn a_status_item_menu_opens_on_click_and_reports_its_choice() {
    let pinged = Rc::new(Cell::new(0));
    let clicked = Rc::new(Cell::new(false));
    let (p, c) = (pinged.clone(), clicked.clone());
    let mut driver = driver(app_with(move || {
        let c = c.clone();
        StatusItem::new("Menu")
            .menu(status_menu(p.clone(), signal(true)))
            .on_click(move |_| c.set(true))
    }));
    let (id, item) = only_item(&driver);
    let menu = item
        .menu(mtm())
        .expect("the model's menu is the item's menu");
    let titles: Vec<String> = menu
        .itemArray()
        .iter()
        .map(|i| i.title().to_string())
        .collect();
    assert_eq!(titles[0], "Ping");
    assert!(
        titles.last().is_some_and(|t| t.starts_with("Quit")),
        "{titles:?}"
    );

    driver.respond_to_next_status_menu(Some(vec!["Ping".into()]));
    driver
        .click_status_item(id, PointerButton::Primary)
        .expect("the menu opens");
    driver.pump(SETTLE);
    assert_eq!(pinged.get(), 1, "the chosen item ran its handler");
    assert!(!clicked.get(), "an item with a menu reports no click");

    // Dismissed: nothing runs.
    driver.respond_to_next_status_menu(None);
    driver
        .click_status_item(id, PointerButton::Primary)
        .expect("the menu opens");
    driver.pump(SETTLE);
    assert_eq!(pinged.get(), 1);
    assert!(!driver.is_quit());
}

fn a_disabled_status_menu_item_cannot_be_chosen() {
    let pinged = Rc::new(Cell::new(0));
    let p = pinged.clone();
    let on = signal(false);
    let app = App::new()
        .status_item(move || StatusItem::new("Menu").menu(status_menu(p.clone(), on)))
        .window(Window::new("Host", move || {
            Button::new("Enable").on_click(move || on.set(true)).into()
        }));
    let mut driver = driver(app);
    let (id, item) = only_item(&driver);
    let menu = item.menu(mtm()).expect("menu");
    menu.update();
    assert!(!menu.itemArray().objectAtIndex(0).isEnabled());
    driver.respond_to_next_status_menu(Some(vec!["Ping".into()]));
    driver
        .click_status_item(id, PointerButton::Primary)
        .expect("the menu opens");
    driver.run_for(QUIET);
    assert_eq!(pinged.get(), 0, "a disabled item is not chosen");

    // `SetMenuItemState` reaches the status menu's item.
    let enable = find_text(&driver, "Enable");
    driver.perform(enable, NativeAction::Click);
    driver.pump(SETTLE);
    driver.respond_to_next_status_menu(Some(vec!["Ping".into()]));
    driver
        .click_status_item(id, PointerButton::Primary)
        .expect("the menu opens");
    driver.pump(SETTLE);
    assert_eq!(pinged.get(), 1, "enabled through SetMenuItemState");
}

fn a_rebuilt_status_item_updates_the_same_native_item() {
    let n = signal(0u32);
    let app = App::new()
        .status_item(move || StatusItem::new(format!("{} running", n.get())).icon(Icon::Play))
        .window(Window::new("Host", move || {
            Button::new("Start three").on_click(move || n.set(3)).into()
        }));
    let mut driver = driver(app);
    let (id, before) = only_item(&driver);
    assert_eq!(button_title(&before), "0 running");
    let start = find_text(&driver, "Start three");
    driver.perform(start, NativeAction::Click);
    driver.pump(SETTLE);
    let (id_after, after) = only_item(&driver);
    assert_eq!(id, id_after);
    assert!(
        std::ptr::eq(&*before, &*after),
        "an update keeps the native item (its place in the menu bar)"
    );
    assert_eq!(button_title(&after), "3 running");
}

/// Replacing the app's menu bar forgets the bar's items, not the status
/// item's: its menu still reports choices.
fn status_menus_survive_a_new_menu_bar() {
    let pinged = Rc::new(Cell::new(0));
    let p = pinged.clone();
    let bar_title = signal("File".to_string());
    let app = App::new()
        .status_item(move || StatusItem::new("Menu").menu(status_menu(p.clone(), signal(true))))
        .menu_bar(move || {
            MenuBar::new().menu(Menu::new(bar_title.get()).item(MenuItem::new("New", || {})))
        })
        .window(Window::new("Host", move || {
            Button::new("Rename")
                .on_click(move || bar_title.set("Archive".into()))
                .into()
        }));
    let mut driver = driver(app);
    let rename = find_text(&driver, "Rename");
    driver.perform(rename, NativeAction::Click);
    driver.pump(SETTLE);
    let main = NSApplication::sharedApplication(mtm())
        .mainMenu()
        .expect("menu bar");
    assert!(
        main.itemArray()
            .iter()
            .any(|i| i.title().to_string() == "Archive"),
        "the bar was rebuilt"
    );
    let (id, _) = only_item(&driver);
    driver.respond_to_next_status_menu(Some(vec!["Ping".into()]));
    driver
        .click_status_item(id, PointerButton::Primary)
        .expect("the menu opens");
    driver.pump(SETTLE);
    assert_eq!(pinged.get(), 1);
}

fn dropping_the_driver_removes_its_status_items() {
    // AppKit keeps a status item in the bar only while someone retains it,
    // so the item being deallocated is the item leaving the bar: nothing
    // (no cycle through the controller) outlives the driver.
    let item = objc2::rc::autoreleasepool(|_| {
        let driver = driver(app_with(|| StatusItem::new("Gone soon")));
        Weak::from_retained(&only_item(&driver).1)
    });
    // The status bar's own bookkeeping lets go on a later run-loop turn.
    for _ in 0..40 {
        if item.load().is_none() {
            break;
        }
        NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.05));
    }
    assert!(
        item.load().is_none(),
        "the item outlived its driver, so it is still in the menu bar"
    );
}

/// Whatever still holds the dropped driver's app, its items leave the menu
/// bar with the driver. Left behind, an item is a visible window of this
/// process, which the next test would take for its own app's; and an answer
/// armed for a menu that never opened would answer the next test's.
fn a_held_app_leaves_no_status_item_or_armed_answer_behind() {
    let before = visible_windows();
    let mut first = driver(app_with(|| StatusItem::new("Held")));
    assert_ne!(visible_windows(), before, "the item is a window");
    let held = first.applier();
    let answered = Rc::new(Cell::new(false));
    let a = answered.clone();
    first.act_on_next_status_menu(move || {
        a.set(true);
        true
    });
    drop(first);
    assert_eq!(visible_windows(), before, "the item went with its driver");
    assert_eq!(Rc::strong_count(&answered), 1, "the answer went too");
    drop(held);
}

/// An armed answer is its driver's: another driver's end leaves it armed,
/// and another driver's menu does not take it.
fn an_armed_status_menu_answer_belongs_to_its_driver() {
    let app = || {
        app_with(|| StatusItem::new("Mine").menu(Menu::new("").item(MenuItem::new("Ping", || {}))))
    };
    let mut first = driver(app());
    let answered = Rc::new(Cell::new(false));
    let a = answered.clone();
    first.respond_to_next_status_menu_after(None, move || a.set(true));
    {
        let mut second = driver(app());
        let (id, _) = only_item(&second);
        let _ = second.click_status_item(id, PointerButton::Primary);
        assert!(!answered.get(), "the other driver's menu took the answer");
    }
    assert_eq!(Rc::strong_count(&answered), 2, "still armed");
    let (id, _) = only_item(&first);
    first
        .click_status_item(id, PointerButton::Primary)
        .expect("the menu opens");
    assert!(answered.get(), "its own menu is answered");
}

fn every_icon_has_an_sf_symbol() {
    let missing: Vec<String> = Icon::ALL
        .iter()
        .filter(|&&icon| !MacosTestDriver::has_sf_symbol(icon))
        .map(|&icon| {
            format!(
                "{} -> {:?}",
                icon.name(),
                MacosTestDriver::sf_symbol_name(icon)
            )
        })
        .collect();
    assert!(missing.is_empty(), "no SF Symbol for {missing:?}");
}

/// The outlined `stop` symbol is an empty square, which reads as an empty
/// checkbox (design decision D8): Stop is the filled one.
fn the_stop_icon_is_not_an_empty_square() {
    assert_eq!(
        MacosTestDriver::sf_symbol_name(Icon::Stop),
        Some("stop.fill")
    );
}

fn an_accessory_app_has_no_dock_icon_until_the_driver_drops() {
    let app = NSApplication::sharedApplication(mtm());
    {
        let _driver = driver(
            App::new()
                .activation_policy(ActivationPolicy::Accessory)
                .status_item(|| StatusItem::new("Menu-bar only")),
        );
        assert_eq!(
            app.activationPolicy(),
            NSApplicationActivationPolicy::Accessory
        );
    }
    assert_eq!(
        app.activationPolicy(),
        NSApplicationActivationPolicy::Regular,
        "the next test's driver starts as a regular app"
    );
}

fn a_dock_click_reports_reopen_with_window_visibility() {
    let seen: Rc<RefCell<Vec<bool>>> = Rc::default();
    let s = seen.clone();
    let mut driver = driver(
        App::new()
            .on_reopen(move |visible| s.borrow_mut().push(visible))
            .window(Window::new("Reopen", || Text::new("here").into())),
    );
    driver.simulate_reopen().expect("reopen");
    driver.pump(SETTLE);
    driver.window(WindowId(1)).expect("window").orderOut(None);
    driver.simulate_reopen().expect("reopen");
    driver.pump(SETTLE);
    assert_eq!(*seen.borrow(), [true, false]);
}

fn a_quit_request_honours_a_window_veto() {
    let allow = Rc::new(Cell::new(false));
    let a = allow.clone();
    let mut driver = driver(App::new().window(Window::new("Unsaved", move || {
        let a = a.clone();
        on_close_requested(move || {
            if a.get() {
                CloseDecision::Close
            } else {
                CloseDecision::Cancel
            }
        });
        Text::new("draft").into()
    })));
    assert!(!driver.simulate_quit_request().expect("quit request"));
    assert!(!driver.is_quit());
    assert!(
        driver.window(WindowId(1)).is_some(),
        "the vetoing window stays"
    );
    allow.set(true);
    assert!(driver.simulate_quit_request().expect("quit request"));
    assert!(driver.is_quit());
    assert!(driver.window(WindowId(1)).is_none());
}

/// With `quit_on_last_window_closed(false)` and no windows, a platform quit
/// still quits: the core ends `QuitRequested`'s batch with `Quit` (it used
/// to take a posted `quit` and a wake).
fn a_quit_request_quits_an_app_that_runs_without_windows() {
    let mut driver = driver(
        App::new()
            .status_item(|| StatusItem::new("Windowless"))
            .window(Window::new("Last", || {
                quit_on_last_window_closed(false);
                Text::new("closing").into()
            })),
    );
    // The window's close button, as the user would click it.
    driver
        .window(WindowId(1))
        .expect("window")
        .performClose(None);
    driver.pump(SETTLE);
    assert!(driver.window(WindowId(1)).is_none());
    assert!(!driver.is_quit(), "the app runs on without windows");
    assert!(driver.simulate_quit_request().expect("quit request"));
    assert!(driver.is_quit());
}

fn the_status_menu_quit_item_quits_through_the_core() {
    let closed = Rc::new(Cell::new(false));
    let c = closed.clone();
    let mut driver = driver(
        App::new()
            .status_item(|| {
                StatusItem::new("Menu").menu(Menu::new("").item(MenuItem::role(MenuRole::Quit)))
            })
            .window(Window::new("Doc", move || {
                let c = c.clone();
                on_close_requested(move || {
                    c.set(true);
                    CloseDecision::Close
                });
                Text::new("doc").into()
            })),
    );
    let (id, item) = only_item(&driver);
    let quit_title = item
        .menu(mtm())
        .expect("menu")
        .itemArray()
        .objectAtIndex(0)
        .title()
        .to_string();
    driver.respond_to_next_status_menu(Some(vec![quit_title]));
    driver
        .click_status_item(id, PointerButton::Primary)
        .expect("the menu opens");
    driver.pump(SETTLE);
    assert!(closed.get(), "the window was asked to close");
    assert!(driver.is_quit(), "the core quit");
}

fn clipboard_text_goes_to_the_drivers_own_pasteboard() {
    let general = NSPasteboard::generalPasteboard();
    let before = general.changeCount();
    let mut driver = driver(App::new().window(Window::new("Copy", || {
        Button::new("Copy")
            .on_click(|| {
                assert!(set_clipboard_text("vm-42 ✓"));
            })
            .into()
    })));
    assert_eq!(driver.clipboard_text().expect("readback"), None);
    let copy = find_text(&driver, "Copy");
    driver.perform(copy, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(
        driver.clipboard_text().expect("readback").as_deref(),
        Some("vm-42 ✓")
    );
    assert_eq!(
        general.changeCount(),
        before,
        "the user's clipboard was not touched"
    );
}

fn open_url_is_recorded_not_opened_and_resolves_a_handler() {
    let mut driver = driver(App::new().window(Window::new("Open", || {
        Button::new("Docs")
            .on_click(|| {
                assert!(open_url("https://example.com/docs?q=a%20b"));
            })
            .into()
    })));
    let docs = find_text(&driver, "Docs");
    driver.perform(docs, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(driver.opened_urls(), ["https://example.com/docs?q=a%20b"]);
    // The real path passes the same NSURL to `-[NSWorkspace openURL:]`;
    // LaunchServices resolves an app for it without opening anything.
    assert!(MacosTestDriver::url_has_handler(
        "https://example.com/docs?q=a%20b"
    ));
    assert!(!MacosTestDriver::url_has_handler(
        "aluminium-no-such-scheme-4e://x"
    ));
}

/// A menu-bar app's status item whose menu follows `running`: one item
/// that starts or stops, logging what ran.
fn appliance(running: Signal<bool>, ran: Rc<RefCell<Vec<String>>>) -> App {
    app_with(move || {
        let title = if running.get() { "Stop" } else { "Start" };
        let log = ran.clone();
        StatusItem::new("Appliance").menu(Menu::new("").item(MenuItem::new(title, move || {
            log.borrow_mut().push(title.to_string())
        })))
    })
}

/// The Appliance repro: the status menu's signal changes while the menu is
/// open (a poll, here posted from inside the menu's tracking loop). The
/// open menu stays as it is, though the new one has the same shape, and
/// choosing its item runs that item's handler. Closed, it shows the change.
fn a_status_menu_changed_while_open_stays_and_runs_the_item_seen() {
    let running = signal(false);
    let ran = Rc::new(RefCell::new(Vec::new()));
    let mut driver = driver(appliance(running, ran.clone()));
    let (id, _) = only_item(&driver);
    let set = driver.core().handle().setter(&running);
    driver.respond_to_next_status_menu_after(Some(vec!["Start".into()]), move || set.set(true));
    driver
        .click_status_item(id, PointerButton::Primary)
        .expect("the menu opens");
    driver.pump(SETTLE);
    assert_eq!(*ran.borrow(), ["Start"]);
    let after = driver.status_item_menu(id).expect("menu");
    assert_eq!(after.itemAtIndex(0).unwrap().title().to_string(), "Stop");
}

/// Menus of other shapes that arrive while the menu is open wait for it to
/// close: the user's click on an item of the menu they see runs that
/// item's handler (the core keeps it), however many menus came since, and
/// the newest replaces the old once it has closed.
fn a_new_menu_waits_for_the_open_one_to_close_and_the_click_runs_the_item_seen() {
    let stage = signal(0usize);
    let ran = Rc::new(RefCell::new(Vec::new()));
    let log = ran.clone();
    let mut driver = driver(app_with(move || {
        let titles: &[&'static str] = match stage.get() {
            0 => &["Start"],
            1 => &["Starting", "Cancel"],
            _ => &["Stop", "Copy URL", "Logs"],
        };
        let mut menu = Menu::new("");
        for &title in titles {
            let log = log.clone();
            menu = menu.item(MenuItem::new(title, move || log.borrow_mut().push(title)));
        }
        StatusItem::new("Appliance").menu(menu)
    }));
    let (id, _) = only_item(&driver);
    let menu = driver.status_item_menu(id).expect("menu");
    let handle = driver.core().handle();
    let set = handle.setter(&stage);
    // "Start" is what the user sees and clicks; the app has moved on
    // twice by then, in two updates.
    driver.respond_to_next_status_menu_after(Some(vec!["Start".into()]), move || {
        set.set(1);
        set.set(2);
    });
    driver
        .click_status_item(id, PointerButton::Primary)
        .expect("the menu opens");
    driver.pump(SETTLE);
    assert_eq!(*ran.borrow(), ["Start"], "the item the user saw ran");
    let after = driver.status_item_menu(id).expect("menu");
    assert!(
        !std::ptr::eq(&*menu, &*after),
        "the new menu did not arrive"
    );
    let titles: Vec<String> = after
        .itemArray()
        .iter()
        .map(|i| i.title().to_string())
        .collect();
    assert_eq!(titles, ["Stop", "Copy URL", "Logs"]);
    driver.respond_to_next_status_menu(Some(vec!["Copy URL".into()]));
    driver
        .click_status_item(id, PointerButton::Primary)
        .expect("the menu opens");
    driver.pump(SETTLE);
    assert_eq!(*ran.borrow(), ["Start", "Copy URL"]);
}

/// An alert asked for from the status menu (no window) is app-modal but
/// leaves the status menus working: with it up, the status menu opens and
/// its choice runs. Its answer reaches the callback.
fn the_status_menu_works_while_an_alert_with_no_window_is_up() {
    let copied = Rc::new(Cell::new(0));
    let answers = Rc::new(RefCell::new(Vec::new()));
    let (c, a) = (copied.clone(), answers.clone());
    let mut driver = driver(app_with(move || {
        let (c, a) = (c.clone(), a.clone());
        StatusItem::new("Appliance").menu(
            Menu::new("")
                .item(MenuItem::new("Stop…", move || {
                    let a = a.clone();
                    aluminium_core::show_alert(
                        aluminium_core::AlertOptions::new("Stop the appliance?")
                            .button(
                                aluminium_core::AlertButton::new("Stop")
                                    .role(aluminium_core::ButtonRole::Destructive),
                            )
                            .button(
                                aluminium_core::AlertButton::new("Cancel")
                                    .role(aluminium_core::ButtonRole::Cancel),
                            ),
                        move |button| a.borrow_mut().push(button),
                    );
                }))
                .item(MenuItem::new("Copy URL", move || c.set(c.get() + 1))),
        )
    }));
    let (id, _) = only_item(&driver);
    driver.hold_next_alert();
    driver.respond_to_next_status_menu(Some(vec!["Stop…".into()]));
    driver
        .click_status_item(id, PointerButton::Primary)
        .expect("the menu opens");
    alert_up(&mut driver);
    let (alert, title) = driver.app_alert().expect("the alert is up");
    assert_eq!(title, "Stop the appliance?");
    assert!(alert.isVisible());

    driver.respond_to_next_status_menu(Some(vec!["Copy URL".into()]));
    driver
        .click_status_item(id, PointerButton::Primary)
        .expect("the menu opens with the alert up");
    wait_for(&mut driver, "the status menu's choice", |_| {
        copied.get() == 1
    });
    assert!(driver.app_alert().is_some(), "the alert is still up");

    driver.press_app_alert_button("Stop").expect("the button");
    wait_for(&mut driver, "the answer", |_| !answers.borrow().is_empty());
    assert!(driver.app_alert().is_none());
    assert_eq!(*answers.borrow(), [Some(0)]);
}

/// A menu-bar app (Accessory policy) that opens a window from its status
/// menu brings it to the front: the app becomes active and the window key,
/// although the app had no window and was not active. Opening another
/// window activates again, and focusing the first one through its handle
/// makes it key again.
fn a_window_an_accessory_app_opens_from_its_status_menu_becomes_key() {
    let handles: Rc<RefCell<Vec<aluminium_core::runtime::WindowHandle>>> = Rc::default();
    let h = handles.clone();
    let mut driver = driver(
        App::new()
            .activation_policy(aluminium_core::ActivationPolicy::Accessory)
            .quit_on_last_window_closed(false)
            .status_item(move || {
                let (open, focus) = (h.clone(), h.clone());
                StatusItem::new("App").menu(
                    Menu::new("")
                        .item(MenuItem::new("New Window", move || {
                            let n = open.borrow().len() + 1;
                            let window = aluminium_core::runtime::open_window(Window::new(
                                format!("Window {n}"),
                                || Text::new("hi").into(),
                            ));
                            open.borrow_mut().push(window);
                        }))
                        .item(MenuItem::new("Show First", move || {
                            focus.borrow()[0].focus()
                        })),
                )
            }),
    );
    driver.pump(SETTLE);
    assert_eq!(driver.activations(), 0, "no window shown yet");
    let (id, _) = only_item(&driver);
    let choose = |driver: &mut MacosTestDriver, title: &str| {
        driver.respond_to_next_status_menu(Some(vec![title.into()]));
        driver
            .click_status_item(id, PointerButton::Primary)
            .expect("the menu opens");
        driver.pump(SETTLE);
    };
    choose(&mut driver, "New Window");
    let app = NSApplication::sharedApplication(mtm());
    let first = driver.window(WindowId(1)).expect("window 1");
    assert_eq!(
        driver.activations(),
        1,
        "opening a window activates the app"
    );
    assert!(app.isActive(), "the app is active");
    assert!(
        first.isKeyWindow(),
        "the window an accessory app opened is key"
    );

    choose(&mut driver, "New Window");
    let second = driver.window(WindowId(2)).expect("window 2");
    assert_eq!(driver.activations(), 2);
    assert!(second.isKeyWindow());

    choose(&mut driver, "Show First");
    assert!(
        first.isKeyWindow(),
        "WindowHandle::focus makes the window key"
    );
    assert_eq!(driver.activations(), 3);
}

/// A background app (`Prohibited`) never activates: neither opening a
/// window nor focusing it does. (macOS itself keeps the windows of such an
/// app off screen.)
fn a_prohibited_app_never_activates() {
    let mut driver = driver(
        App::new()
            .activation_policy(aluminium_core::ActivationPolicy::Prohibited)
            .quit_on_last_window_closed(false)
            .on_start(move |_| {
                aluminium_core::runtime::open_window(Window::new("Background", || {
                    Text::new("hi").into()
                }))
                .focus();
            }),
    );
    driver.pump(SETTLE);
    let app = NSApplication::sharedApplication(mtm());
    assert_eq!(
        app.activationPolicy(),
        NSApplicationActivationPolicy::Prohibited
    );
    assert!(driver.window(WindowId(1)).is_some(), "the window was built");
    assert_eq!(driver.activations(), 0, "a background app was activated");
    drop(driver);
    // The next tests' apps are regular ones; the process is shared.
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
}

/// The other half of the rule: while an alert with no window is up, the
/// app's windows take no clicks or keys and its menu bar's items are
/// disabled; all of it works again once the alert is answered.
fn an_alert_with_no_window_blocks_the_windows_and_the_menu_bar() {
    let clicks = Rc::new(Cell::new(0));
    let commands = Rc::new(Cell::new(0));
    let (c, m) = (clicks.clone(), commands.clone());
    let mut driver = driver(
        App::new()
            .menu_bar(move || {
                let m = m.clone();
                MenuBar::new().menu(
                    Menu::new("Appliance")
                        .item(MenuItem::new("Deploy", move || m.set(m.get() + 1))),
                )
            })
            .window(
                Window::new("Main", move || {
                    let c = c.clone();
                    Button::new("Press")
                        .on_click(move || c.set(c.get() + 1))
                        .into()
                })
                .size(300.0, 200.0),
            )
            .status_item(|| {
                StatusItem::new("Appliance").menu(Menu::new("").item(MenuItem::new(
                    "About…",
                    || {
                        aluminium_core::show_alert(
                            aluminium_core::AlertOptions::new("About"),
                            |_| {},
                        );
                    },
                )))
            }),
    );
    super::common::make_key(&mut driver, WindowId(1));
    let press = |driver: &mut MacosTestDriver| {
        let button = super::common::find_text(driver, "Press");
        let frame = driver.snapshot(button).expect("snapshot").frame;
        let (x, y) = (frame.x + frame.width / 2.0, frame.y + frame.height / 2.0);
        driver
            .pointer_down(WindowId(1), x, y, PointerButton::Primary)
            .expect("press");
        driver
            .pointer_up(WindowId(1), x, y, PointerButton::Primary)
            .expect("release");
        driver.pump(SETTLE);
    };
    press(&mut driver);
    assert_eq!(clicks.get(), 1, "the button works with no alert up");
    driver
        .choose_menu_item(&["Appliance", "Deploy"])
        .expect("the menu bar works with no alert up");
    assert_eq!(commands.get(), 1);

    let (id, _) = only_item(&driver);
    driver.hold_next_alert();
    driver.respond_to_next_status_menu(Some(vec!["About…".into()]));
    driver
        .click_status_item(id, PointerButton::Primary)
        .expect("the menu opens");
    let alert = alert_up(&mut driver);

    press(&mut driver);
    assert_eq!(clicks.get(), 1, "a blocked window took a click");
    assert!(alert.isVisible(), "the alert stays up");
    let refused = driver.choose_menu_item(&["Appliance", "Deploy"]);
    assert!(refused.is_err(), "the menu bar is disabled: {refused:?}");
    assert_eq!(commands.get(), 1);

    driver.press_app_alert_button("OK").expect("the button");
    driver.pump(SETTLE);
    press(&mut driver);
    assert_eq!(clicks.get(), 2, "the window works again");
    driver
        .choose_menu_item(&["Appliance", "Deploy"])
        .expect("the menu bar works again");
    assert_eq!(commands.get(), 2);
}

/// The displayed command never expires: the menu stays open through more
/// rebuilds than the core keeps menus for, some of the same shape and some
/// of others, and the item the user sees still runs.
fn a_menu_held_open_through_many_rebuilds_runs_the_item_seen() {
    const REBUILDS: usize = 50;
    let stage = signal(0usize);
    let ran: Rc<RefCell<Vec<usize>>> = Rc::default();
    let builds = Rc::new(Cell::new(0));
    let (log, b) = (ran.clone(), builds.clone());
    let mut driver = driver(app_with(move || {
        let n = stage.get();
        b.set(b.get() + 1);
        let log = log.clone();
        let mut menu =
            Menu::new("").item(MenuItem::new("Restart", move || log.borrow_mut().push(n)));
        // The first updates keep the shape; the rest alternate two others.
        for extra in 0..if n < 2 { 0 } else { 1 + n % 2 } {
            menu = menu.item(MenuItem::new(format!("Extra {extra}"), || {}));
        }
        StatusItem::new("Appliance").menu(menu)
    }));
    let (id, _) = only_item(&driver);
    let set = driver.core().handle().setter(&stage);
    driver.respond_to_next_status_menu_after(Some(vec!["Restart".into()]), move || {
        // One at a time, each applied by the menu's tracking loop before
        // the next, as a poller's are.
        for n in 1..=REBUILDS {
            set.set(n);
            let soon = NSDate::dateWithTimeIntervalSinceNow(0.01);
            // SAFETY: the mode is AppKit's immutable constant.
            NSRunLoop::currentRunLoop()
                .runMode_beforeDate(unsafe { objc2_app_kit::NSEventTrackingRunLoopMode }, &soon);
        }
    });
    driver
        .click_status_item(id, PointerButton::Primary)
        .expect("the menu opens");
    driver.pump(SETTLE);
    assert_eq!(builds.get(), REBUILDS + 1, "every update rebuilt the menu");
    assert_eq!(*ran.borrow(), [0], "the item on screen ran");
}

/// A menu that waits for the open one to close takes the state changes
/// that arrive meanwhile: reopened, it shows them.
fn a_menu_waiting_for_the_open_one_takes_state_changes() {
    let stage = signal(0usize);
    let ready = signal(false);
    let ran = Rc::new(Cell::new(0));
    let r = ran.clone();
    let mut driver = driver(app_with(move || {
        let r = r.clone();
        let mut menu = Menu::new("").item(MenuItem::new("Logs", || {}));
        if stage.get() > 0 {
            menu = menu.item(
                MenuItem::new("Stop", move || r.set(r.get() + 1))
                    .enabled(move || ready.get())
                    .checked(move || ready.get()),
            );
        }
        StatusItem::new("Appliance").menu(menu)
    }));
    let (id, _) = only_item(&driver);
    let handle = driver.core().handle();
    let (add, enable) = (handle.setter(&stage), handle.setter(&ready));
    driver.respond_to_next_status_menu_after(None, move || {
        add.set(1);
        enable.set(true);
    });
    driver
        .click_status_item(id, PointerButton::Primary)
        .expect("the menu opens");
    driver.pump(SETTLE);
    let stop = driver
        .status_item_menu(id)
        .and_then(|menu| menu.itemAtIndex(1))
        .expect("the new menu arrived");
    assert_eq!(stop.title().to_string(), "Stop");
    assert_eq!(stop.state(), objc2_app_kit::NSControlStateValueOn);
    driver.respond_to_next_status_menu(Some(vec!["Stop".into()]));
    driver
        .click_status_item(id, PointerButton::Primary)
        .expect("the menu opens");
    driver.pump(SETTLE);
    assert_eq!(ran.get(), 1, "the enabled item can be chosen");
}

/// Longer than AppKit takes to minimise a window or take a sheet away: what
/// has not happened by then was refused.
const ANIMATION: std::time::Duration = std::time::Duration::from_millis(800);

/// A status item whose "About…" shows an alert with no window.
fn about_item() -> StatusItem {
    StatusItem::new("Appliance").menu(Menu::new("").item(MenuItem::new("About…", || {
        aluminium_core::show_alert(aluminium_core::AlertOptions::new("About"), |_| {});
    })))
}

/// Choose "About…" and leave its alert up.
fn open_about(driver: &mut MacosTestDriver) -> Retained<objc2_app_kit::NSWindow> {
    let (id, _) = only_item(driver);
    driver.hold_next_alert();
    driver.respond_to_next_status_menu(Some(vec!["About…".into()]));
    driver
        .click_status_item(id, PointerButton::Primary)
        .expect("the menu opens");
    alert_up(driver)
}

/// The alert with no window, once it is up.
fn alert_up(driver: &mut MacosTestDriver) -> Retained<objc2_app_kit::NSWindow> {
    wait_for(driver, "the alert", |driver| {
        driver
            .app_alert()
            .is_some_and(|(alert, _)| alert.isVisible())
    });
    driver.app_alert().expect("the alert is up").0
}

/// An alert with no window also blocks a sheet that was up before it, and
/// what reaches the windows' controls without an event: an accessibility
/// press. A refused press leaves a toggle as it was.
fn an_alert_with_no_window_blocks_sheets_and_accessibility_presses() {
    use objc2_app_kit::{NSAccessibility, NSButton, NSEvent, NSEventModifierFlags, NSEventType};
    use objc2_foundation::NSPoint;
    let log: Rc<RefCell<Vec<String>>> = Rc::default();
    let l = log.clone();
    let mut driver = driver(
        App::new()
            .window(
                Window::new("Main", move || {
                    let (ask, press, check) = (l.clone(), l.clone(), l.clone());
                    Column::new()
                        .child(Button::new("Ask").on_click(move || {
                            let ask = ask.clone();
                            aluminium_core::show_alert(
                                aluminium_core::AlertOptions::new("Sheet"),
                                move |button| ask.borrow_mut().push(format!("sheet {button:?}")),
                            );
                        }))
                        .child(
                            Button::new("Press")
                                .on_click(move || press.borrow_mut().push("press".into())),
                        )
                        .child(
                            Checkbox::new("Check").on_toggle(move |on| {
                                check.borrow_mut().push(format!("check {on}"))
                            }),
                        )
                        .into()
                })
                .size(400.0, 300.0),
            )
            .status_item(about_item),
    );
    super::common::make_key(&mut driver, WindowId(1));
    let native = |driver: &MacosTestDriver, text: &str| {
        let id = find_text(driver, text);
        Retained::downcast::<NSButton>(driver.view(id).expect("a view")).expect("a button")
    };
    let (press, check) = (native(&driver, "Press"), native(&driver, "Check"));
    driver.hold_next_alert();
    driver.perform(find_text(&driver, "Ask"), NativeAction::Click);
    wait_for(&mut driver, "the sheet", |driver| {
        driver.attached_sheet(WindowId(1)).is_some()
    });
    let sheet = driver.attached_sheet(WindowId(1)).expect("the sheet");
    let ok = driver
        .last_alert()
        .expect("its alert")
        .buttons()
        .objectAtIndex(0);

    open_about(&mut driver);
    press.accessibilityPerformPress();
    check.accessibilityPerformPress();
    driver.run_for(SETTLE);
    assert!(
        log.borrow().is_empty(),
        "a press went through: {:?}",
        log.borrow()
    );
    assert_eq!(
        check.state(),
        objc2_app_kit::NSControlStateValueOff,
        "still off"
    );

    // A click on the sheet's button, delivered as the system's are.
    let click = |_: &mut MacosTestDriver| {
        let size = ok.bounds().size;
        let at = ok.convertPoint_toView(NSPoint::new(size.width / 2.0, size.height / 2.0), None);
        for kind in [NSEventType::LeftMouseDown, NSEventType::LeftMouseUp] {
            let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind, at, NSEventModifierFlags::empty(), 0.0, sheet.windowNumber(), None, 0, 1, 1.0,
            )
            .expect("an event");
            NSApplication::sharedApplication(mtm()).postEvent_atStart(&event, false);
        }
    };
    click(&mut driver);
    ok.accessibilityPerformPress();
    // Longer than a sheet takes to go away and report.
    driver.run_for(ANIMATION);
    assert!(
        log.borrow().is_empty(),
        "the sheet answered: {:?}",
        log.borrow()
    );
    assert!(driver.attached_sheet(WindowId(1)).is_some(), "still up");

    // Answered, it blocks nothing any more; the sheet still does.
    driver.press_app_alert_button("OK").expect("the button");
    driver.run_for(SETTLE);
    press.accessibilityPerformPress();
    check.accessibilityPerformPress();
    driver.run_for(SETTLE);
    assert!(log.borrow().is_empty(), "the sheet blocks its window");
    click(&mut driver);
    // Reported once AppKit has taken the sheet away.
    wait_for(&mut driver, "the sheet's answer", |_| {
        !log.borrow().is_empty()
    });
    press.accessibilityPerformPress();
    check.accessibilityPerformPress();
    wait_for(&mut driver, "the presses", |_| log.borrow().len() >= 3);
    assert_eq!(*log.borrow(), ["sheet Some(0)", "press", "check true"]);
}

/// Nor do the windows under an alert with no window follow the pointer. A
/// hover that ended meanwhile is reported once the alert is gone.
fn an_alert_with_no_window_blocks_pointer_moves_and_hover() {
    use aluminium_core::protocol::{PointerMask, PointerPhase};
    use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
    use objc2_foundation::NSPoint;
    let log: Rc<RefCell<Vec<String>>> = Rc::default();
    let l = log.clone();
    let mut driver = driver(
        App::new()
            .window(
                Window::new("Main", move || {
                    let (moves, hovers) = (l.clone(), l.clone());
                    Surface::new()
                        .on_pointer_events(PointerMask::HOVER, move |event| {
                            if event.phase == PointerPhase::Move {
                                moves.borrow_mut().push("move".into());
                            }
                        })
                        .on_hover(move |over| hovers.borrow_mut().push(format!("hover {over}")))
                        .child(Text::new("surface"))
                        .into()
                })
                .size(400.0, 300.0),
            )
            .status_item(about_item),
    );
    let main = super::common::make_key(&mut driver, WindowId(1));
    let id = driver
        .widget_ids()
        .into_iter()
        .find(|id| {
            driver
                .snapshot(*id)
                .is_some_and(|s| s.kind == WidgetKind::Surface)
        })
        .expect("the surface");
    let view = driver.view(id).expect("its view");
    // Through the event queue, as the system's are.
    let move_over = |driver: &mut MacosTestDriver| {
        let size = view.bounds().size;
        let at = view.convertPoint_toView(NSPoint::new(size.width / 2.0, size.height / 2.0), None);
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            NSEventType::MouseMoved, at, NSEventModifierFlags::empty(), 0.0, main.windowNumber(), None, 0, 0, 0.0,
        )
        .expect("an event");
        NSApplication::sharedApplication(mtm()).postEvent_atStart(&event, false);
        driver.run_for(SETTLE);
    };
    // The real pointer may be anywhere: only what the test does counts.
    let count = |what: &str| log.borrow().iter().filter(|l| *l == what).count();
    driver.perform(id, NativeAction::Hover(true));
    move_over(&mut driver);
    assert!(count("move") > 0, "moves are reported: {:?}", log.borrow());

    open_about(&mut driver);
    driver.perform(id, NativeAction::Hover(true));
    log.borrow_mut().clear();
    move_over(&mut driver);
    for over in [false, true, false] {
        driver.perform(id, NativeAction::Hover(over));
    }
    driver.run_for(SETTLE);
    assert!(
        log.borrow().is_empty(),
        "under the alert: {:?}",
        log.borrow()
    );

    driver.press_app_alert_button("OK").expect("the button");
    driver.run_for(SETTLE);
    move_over(&mut driver);
    assert!(count("move") > 0, "moves are reported again");
    log.borrow_mut().clear();
    driver.perform(id, NativeAction::Hover(true));
    assert_eq!(count("hover true"), 1);

    // Hovered when the alert comes, left while it is up.
    open_about(&mut driver);
    driver.perform(id, NativeAction::Hover(true));
    driver.perform(id, NativeAction::Hover(false));
    let mut states = log.borrow().clone();
    states.retain(|l| l.starts_with("hover"));
    driver.press_app_alert_button("OK").expect("the button");
    driver.run_for(SETTLE);
    let mut after = log.borrow().clone();
    after.retain(|l| l.starts_with("hover"));
    assert_eq!(after.last().map(String::as_str), Some("hover false"));
    assert!(after.len() <= states.len() + 1, "reported once: {after:?}");
}

/// Nor can an assistive app close, minimise or zoom them: the title-bar
/// buttons, whose actions are AppKit's, are disabled, those of a window
/// opened meanwhile too. Each is as it was once the alert is gone.
fn an_alert_with_no_window_blocks_the_title_bar_buttons() {
    use objc2_app_kit::{NSAccessibility, NSWindow, NSWindowButton};
    let closes = Rc::new(Cell::new(0));
    let c = closes.clone();
    let mut driver = driver(
        App::new()
            .window(
                Window::new("Main", move || {
                    let c = c.clone();
                    on_close_requested(move || {
                        c.set(c.get() + 1);
                        CloseDecision::Cancel
                    });
                    Text::new("main").into()
                })
                .size(400.0, 300.0),
            )
            .status_item(about_item),
    );
    let main = super::common::make_key(&mut driver, WindowId(1));
    let buttons = |window: &NSWindow| {
        [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ]
        .map(|kind| window.standardWindowButton(kind).expect("the button"))
    };
    let [close, minimize, zoom] = buttons(&main);
    // One the app's window had disabled stays so.
    zoom.setEnabled(false);
    open_about(&mut driver);
    driver
        .core()
        .handle()
        .run_on_ui(|| {
            aluminium_core::runtime::open_window(Window::new("Later", || Text::new("hi").into()));
        })
        .expect("the UI accepts work");
    driver.run_for(SETTLE);
    let later = driver.window(WindowId(2)).expect("the later window");
    for window in [&main, &later] {
        let frame = window.frame();
        for button in buttons(window) {
            assert!(!button.isEnabled(), "{:?}", window.title());
            button.accessibilityPerformPress();
        }
        driver.run_for(ANIMATION);
        assert!(!window.isMiniaturized(), "minimised under the alert");
        assert!(window.isVisible(), "closed under the alert");
        assert_eq!(window.frame(), frame, "zoomed under the alert");
    }
    assert_eq!(closes.get(), 0, "asked to close under the alert");

    driver.press_app_alert_button("OK").expect("the button");
    driver.run_for(SETTLE);
    assert!(close.isEnabled() && minimize.isEnabled(), "enabled again");
    assert!(!zoom.isEnabled(), "still as the window had it");
    assert!(buttons(&later).iter().all(|button| button.isEnabled()));
    close.accessibilityPerformPress();
    wait_for(&mut driver, "a close request", |_| closes.get() == 1);
    minimize.accessibilityPerformPress();
    wait_for(&mut driver, "the window minimised", |_| {
        main.isMiniaturized()
    });
}

/// Nor does text get into the windows under an alert with no window, by a
/// drop, dictation or an assistive app, none of which needs the key window
/// or sends it an event; and they do not scroll.
fn an_alert_with_no_window_blocks_text_and_scrolling() {
    use objc2_app_kit::{NSEvent, NSSecureTextField, NSTextField, NSTextInputClient, NSTextView};
    use objc2_core_graphics::{CGEvent, CGEventField, CGScrollEventUnit};
    use objc2_foundation::{NSNotificationCenter, NSPoint, NSRange, NSString};
    /// More than the text area shows.
    const LINES: &str = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n14\n15\n16\n17\n18\n19\n20";
    let log: Rc<RefCell<Vec<String>>> = Rc::default();
    let (w, l) = (log.clone(), log.clone());
    let mut driver = driver(
        App::new()
            .window(
                Window::new("Main", move || {
                    let (field, area, secret) = (w.clone(), w.clone(), w.clone());
                    Column::new()
                        .child(
                            TextInput::new()
                                .text(|| "field".into())
                                .on_input(move |t| field.borrow_mut().push(t.to_string())),
                        )
                        .child(
                            TextArea::new()
                                .text(|| LINES.into())
                                .on_input(move |t| area.borrow_mut().push(t.to_string())),
                        )
                        .child(
                            SecureInput::new()
                                .text(|| "secret".into())
                                .on_input(move |t| secret.borrow_mut().push(t.to_string())),
                        )
                        .into()
                })
                .size(400.0, 300.0)
                .toolbar(move || {
                    let l = l.clone();
                    Toolbar::new().item(
                        ToolbarItem::search("Find").on_change(move |t| l.borrow_mut().push(t)),
                    )
                }),
            )
            .status_item(about_item),
    );
    let main = super::common::make_key(&mut driver, WindowId(1));
    let of = |driver: &MacosTestDriver, kind| {
        let id = driver
            .widget_ids()
            .into_iter()
            .find(|id| driver.snapshot(*id).is_some_and(|s| s.kind == kind))
            .expect("the widget");
        driver.view(id).expect("a view")
    };
    let field = Retained::downcast::<NSTextField>(of(&driver, WidgetKind::TextInput)).unwrap();
    let secret =
        Retained::downcast::<NSSecureTextField>(of(&driver, WidgetKind::SecureInput)).unwrap();
    let area = of(&driver, WidgetKind::TextArea);
    let scroll = Retained::downcast::<objc2_app_kit::NSScrollView>(area).unwrap();
    let area = Retained::downcast::<NSTextView>(scroll.documentView().unwrap()).unwrap();
    let find = {
        let items = main.toolbar().expect("a toolbar").items();
        let found = items
            .iter()
            .find_map(|item| item.downcast::<objc2_app_kit::NSSearchToolbarItem>().ok());
        found.expect("the search item").searchField()
    };
    main.makeFirstResponder(Some(&field));
    let editor = Retained::downcast::<NSTextView>(field.currentEditor().unwrap()).unwrap();
    driver.run_for(SETTLE);
    log.borrow_mut().clear();

    // How a drop or an assistive app edits a text view, and a field set
    // without one.
    let edit = |view: &NSTextView| {
        let text = NSString::from_str("!");
        // SAFETY: plain text at the end of the view's text.
        unsafe { view.insertText_replacementRange(&text, NSRange::new(view.string().length(), 0)) };
    };
    let set = |field: &NSTextField| {
        field.setStringValue(&NSString::from_str("set"));
        // SAFETY: the notification AppKit posts for an edit of the field.
        unsafe {
            NSNotificationCenter::defaultCenter().postNotificationName_object(
                objc2_app_kit::NSControlTextDidChangeNotification,
                Some(field),
            )
        };
    };
    let wheel = |driver: &mut MacosTestDriver| {
        let cg = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 1, -40, 0, 0);
        let cg = cg.expect("a scroll event");
        // The field `-[NSEvent windowNumber]` reads, which has no name.
        let window = CGEventField(51);
        CGEvent::set_integer_value_field(Some(&cg), window, main.windowNumber() as i64);
        // Over the middle of the text area. The window server fills in the
        // place in the window; no public call does.
        unsafe extern "C" {
            fn CGEventSetWindowLocation(event: &CGEvent, at: NSPoint);
        }
        let middle = scroll.convertRect_toView(scroll.bounds(), None);
        let at = NSPoint::new(
            middle.origin.x + middle.size.width / 2.0,
            // From the top there.
            main.frame().size.height - middle.origin.y - middle.size.height / 2.0,
        );
        // SAFETY: CoreGraphics' own setter of one field of a live event.
        unsafe { CGEventSetWindowLocation(&cg, at) };
        let event = NSEvent::eventWithCGEvent(&cg).expect("an event");
        assert_eq!(event.windowNumber(), main.windowNumber());
        NSApplication::sharedApplication(mtm()).postEvent_atStart(&event, false);
        driver.run_for(SETTLE);
        scroll.contentView().bounds().origin.y > 0.0
    };

    open_about(&mut driver);
    edit(&editor);
    edit(&area);
    set(&secret);
    set(&find);
    driver.run_for(SETTLE);
    assert!(log.borrow().is_empty(), "text got in: {:?}", log.borrow());
    assert_eq!(field.stringValue().to_string(), "field");
    assert_eq!(area.string().to_string(), LINES);
    assert_eq!(secret.stringValue().to_string(), "secret");
    assert_eq!(find.stringValue().to_string(), "");
    assert!(!wheel(&mut driver), "the window got the scroll");

    driver.press_app_alert_button("OK").expect("the button");
    driver.run_for(SETTLE);
    edit(&editor);
    edit(&area);
    set(&secret);
    set(&find);
    driver.run_for(SETTLE);
    assert_eq!(
        *log.borrow(),
        ["field!", &format!("{LINES}!"), "set", "set"]
    );
    // Back to the top, where the edit at the end may have left it.
    scroll.contentView().scrollToPoint(NSPoint::new(0.0, 0.0));
    assert!(wheel(&mut driver), "scrolling works again");
}

/// Dropping the driver takes down an alert with no window, which belongs
/// to none of the windows it closes, and does not show the one queued
/// behind it.
fn dropping_the_driver_takes_down_an_alert_with_no_window() {
    let mut driver = driver(
        App::new()
            .quit_on_last_window_closed(false)
            .window(Window::new("Main", || Text::new("main").into()))
            .status_item(|| {
                StatusItem::new("Appliance").menu(Menu::new("").item(MenuItem::new(
                    "About…",
                    || {
                        for title in ["About", "Queued"] {
                            aluminium_core::show_alert(
                                aluminium_core::AlertOptions::new(title),
                                |_| {},
                            );
                        }
                    },
                )))
            }),
    );
    let alert = open_about(&mut driver);
    assert!(alert.isVisible());
    let visible = || {
        NSApplication::sharedApplication(mtm())
            .windows()
            .iter()
            .filter(|w| w.isVisible())
            .filter(|w| w.class().name().to_string_lossy().contains("AlertPanel"))
            .count()
    };
    assert_eq!(visible(), 1);
    drop(driver);
    assert!(!alert.isVisible(), "the alert outlived the driver");
    assert_eq!(visible(), 0, "no other alert came up");
}

/// `focus()` for the first of two windows opened together holds: it is key
/// once both are shown, not the one shown last.
fn focus_holds_when_its_window_opens_with_others() {
    let mut driver = driver(App::new().on_start(|start| {
        let a = start.open_window(Window::new("A", || Text::new("a").into()).size(300.0, 200.0));
        start.open_window(Window::new("B", || Text::new("b").into()).size(300.0, 200.0));
        a.focus();
    }));
    driver.pump(SETTLE);
    let key = |id| driver.window(WindowId(id)).expect("a window").isKeyWindow();
    assert!(key(1), "A, which asked for the focus, is key");
    assert!(!key(2));
}

/// A regular app activates for the windows of its launch. A window opened
/// later, by background work, does not take the user from another app:
/// not when it is the first either. `focus()` does.
fn a_regular_app_activates_for_its_launch_and_focus_only() {
    let app = |launch_window: bool| {
        let go = signal(0u32);
        let app = App::new()
            .quit_on_last_window_closed(false)
            .status_item(move || {
                // Background work: an effect the test's post runs.
                let n = go.get();
                if n > 0 {
                    let window = aluminium_core::runtime::open_window(Window::new(
                        format!("Later {n}"),
                        || Text::new("later").into(),
                    ));
                    if n == 2 {
                        window.focus();
                    }
                }
                StatusItem::new("App")
            });
        let app = if launch_window {
            app.window(Window::new("Main", || Text::new("main").into()))
        } else {
            app
        };
        (app, go)
    };
    for launch_window in [true, false] {
        let (app, go) = app(launch_window);
        let mut driver = driver(app);
        driver.pump(SETTLE);
        let launch = u32::from(launch_window);
        assert_eq!(driver.activations(), launch, "for its launch");
        let set = driver.core().handle().setter(&go);
        set.set(1);
        driver.pump(SETTLE);
        assert!(
            driver
                .window(WindowId(launch + 1))
                .is_some_and(|w| w.isVisible()),
            "the later window is shown"
        );
        assert_eq!(
            driver.activations(),
            launch,
            "a later window took the focus"
        );
        set.set(2);
        driver.pump(SETTLE);
        assert_eq!(driver.activations(), launch + 1, "focus() activates");
    }
}
