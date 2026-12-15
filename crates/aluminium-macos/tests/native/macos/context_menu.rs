//! Context menus: a secondary click (or Control-click, or Shift-F10)
//! delivered through `NSApplication::sendEvent`, the native `NSMenu` shown
//! with `popUpMenuPositioningItem:`, and the chosen item run by the core.

use std::cell::RefCell;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{Key, Modifiers, WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;

use objc2_app_kit::NSMenu;

use super::common::{driver, find_text, make_key, only, QUIET, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "context_menu::a_right_click_shows_the_menu_and_the_chosen_item_runs",
        a_right_click_shows_the_menu_and_the_chosen_item_runs,
    ),
    (
        "context_menu::a_control_click_shows_the_menu",
        a_control_click_shows_the_menu,
    ),
    (
        "context_menu::a_label_in_a_row_gets_the_rows_menu",
        a_label_in_a_row_gets_the_rows_menu,
    ),
    (
        "context_menu::dismissing_the_menu_runs_nothing",
        dismissing_the_menu_runs_nothing,
    ),
    (
        "context_menu::a_disabled_item_cannot_be_chosen",
        a_disabled_item_cannot_be_chosen,
    ),
    (
        "context_menu::a_widget_without_a_menu_shows_none",
        a_widget_without_a_menu_shows_none,
    ),
    (
        "context_menu::shift_f10_on_a_focused_surface_shows_its_menu",
        shift_f10_on_a_focused_surface_shows_its_menu,
    ),
    (
        "context_menu::a_number_input_shows_its_own_menu",
        a_number_input_shows_its_own_menu,
    ),
    (
        "context_menu::each_opening_rebuilds_the_menu",
        each_opening_rebuilds_the_menu,
    ),
];

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn log(entry: impl Into<String>) {
    let entry = entry.into();
    LOG.with(|l| l.borrow_mut().push(entry));
}

fn logged() -> Vec<String> {
    LOG.with(|l| l.borrow().clone())
}

/// A row (a surface) holding a label, with a context menu of Open, Delete
/// and a disabled Archive; and a label with no menu beside it.
fn rows() -> App {
    LOG.with(|l| l.borrow_mut().clear());
    App::new().window(
        Window::new("Rows", || {
            let opened = signal(0u32);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Surface::new()
                        .padding(8.0)
                        .focusable(true)
                        .on_click(|| {})
                        .child(Text::new("Row 1"))
                        .context_menu(move || {
                            opened.update(|n| *n += 1);
                            log(format!("built {}", opened.get_untracked()));
                            Menu::new("Row")
                                .item(MenuItem::new("Open", || log("open")))
                                .separator()
                                .item(MenuItem::new("Delete", || log("delete")))
                                .item(MenuItem::new("Archive", || log("archive")).enabled(false))
                        }),
                )
                .child(Text::new("No menu"))
                .into()
        })
        .size(320.0, 160.0),
    )
}

fn row(driver: &MacosTestDriver) -> aluminium_core::WidgetId {
    only(driver, WidgetKind::Surface)
}

fn titles(menu: &NSMenu) -> Vec<String> {
    menu.itemArray()
        .iter()
        .map(|item| {
            if item.isSeparatorItem() {
                "-".to_string()
            } else {
                item.title().to_string()
            }
        })
        .collect()
}

fn a_right_click_shows_the_menu_and_the_chosen_item_runs() {
    let mut driver = driver(rows());
    make_key(&mut driver, WindowId(1));
    let row = row(&driver);
    driver.respond_to_next_context_menu(Some(vec!["Delete".into()]));
    driver.context_click(row, 4.0, 4.0, false).expect("click");
    driver.pump(SETTLE);
    let menu = driver.last_context_menu().expect("a menu was shown");
    assert_eq!(titles(&menu), ["Open", "-", "Delete", "Archive"]);
    assert_eq!(logged(), ["built 1", "delete"]);
}

fn a_control_click_shows_the_menu() {
    let mut driver = driver(rows());
    make_key(&mut driver, WindowId(1));
    let row = row(&driver);
    driver.respond_to_next_context_menu(Some(vec!["Open".into()]));
    driver.context_click(row, 4.0, 4.0, true).expect("click");
    driver.pump(SETTLE);
    assert_eq!(logged(), ["built 1", "open"]);
}

/// The click lands on the label; the nearest widget with a menu, the row,
/// gets it.
fn a_label_in_a_row_gets_the_rows_menu() {
    let mut driver = driver(rows());
    make_key(&mut driver, WindowId(1));
    let label = find_text(&driver, "Row 1");
    driver.respond_to_next_context_menu(Some(vec!["Open".into()]));
    driver.context_click(label, 2.0, 2.0, false).expect("click");
    driver.pump(SETTLE);
    assert_eq!(logged(), ["built 1", "open"]);
}

fn dismissing_the_menu_runs_nothing() {
    let mut driver = driver(rows());
    make_key(&mut driver, WindowId(1));
    let row = row(&driver);
    driver.respond_to_next_context_menu(None);
    driver.context_click(row, 4.0, 4.0, false).expect("click");
    driver.run_for(QUIET);
    assert!(driver.last_context_menu().is_some());
    assert_eq!(logged(), ["built 1"]);
}

/// A disabled item is shown disabled; trying to choose it leaves the menu
/// to be dismissed, and nothing runs.
fn a_disabled_item_cannot_be_chosen() {
    let mut driver = driver(rows());
    make_key(&mut driver, WindowId(1));
    let row = row(&driver);
    driver.respond_to_next_context_menu(Some(vec!["Archive".into()]));
    driver.context_click(row, 4.0, 4.0, false).expect("click");
    driver.run_for(QUIET);
    let menu = driver.last_context_menu().expect("a menu was shown");
    let archive = menu.itemWithTitle(&objc2_foundation::NSString::from_str("Archive"));
    assert!(!archive.expect("Archive").isEnabled());
    assert_eq!(logged(), ["built 1"]);
}

/// A label outside the row has no menu: nothing is built or shown.
fn a_widget_without_a_menu_shows_none() {
    let mut driver = driver(rows());
    make_key(&mut driver, WindowId(1));
    let label = find_text(&driver, "No menu");
    driver.respond_to_next_context_menu(Some(vec!["Open".into()]));
    driver.context_click(label, 2.0, 2.0, false).expect("click");
    driver.run_for(QUIET);
    assert!(driver.last_context_menu().is_none());
    assert!(logged().is_empty());
}

/// The keyboard route: Shift-F10 with the row focused opens its menu.
fn shift_f10_on_a_focused_surface_shows_its_menu() {
    let mut driver = driver(rows());
    make_key(&mut driver, WindowId(1));
    let row = row(&driver);
    driver.perform(row, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.respond_to_next_context_menu(Some(vec!["Open".into()]));
    driver
        .key_press(WindowId(1), Key::F(10), Modifiers::SHIFT)
        .expect("key press");
    driver.pump(SETTLE);
    assert_eq!(logged(), ["built 1", "open"]);
}

/// The menu is built for each opening, from the app's current state.
fn each_opening_rebuilds_the_menu() {
    let mut driver = driver(rows());
    make_key(&mut driver, WindowId(1));
    let row = row(&driver);
    driver.respond_to_next_context_menu(None);
    driver.context_click(row, 4.0, 4.0, false).expect("click");
    driver.pump(SETTLE);
    driver.respond_to_next_context_menu(Some(vec!["Open".into()]));
    driver.context_click(row, 4.0, 4.0, false).expect("click");
    driver.pump(SETTLE);
    assert_eq!(logged(), ["built 1", "built 2", "open"]);
}

/// A number input is not one of the text widgets that keep the platform's
/// editing menu: Shift-F10 with it focused opens the app's menu, and the
/// chosen item runs.
fn a_number_input_shows_its_own_menu() {
    LOG.with(|l| l.borrow_mut().clear());
    let mut driver = driver(
        App::new().window(
            Window::new("Quantity", || {
                Column::new()
                    .padding(16.0)
                    .child(NumberInput::new(1.0, 10.0).context_menu(|| {
                        Menu::new("Quantity").item(MenuItem::new("Pick", || log("pick")))
                    }))
                    .into()
            })
            .size(320.0, 120.0),
        ),
    );
    make_key(&mut driver, WindowId(1));
    let input = only(&driver, WidgetKind::NumberInput);
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.respond_to_next_context_menu(Some(vec!["Pick".into()]));
    driver
        .key_press(WindowId(1), Key::F(10), Modifiers::SHIFT)
        .expect("key press");
    driver.pump(SETTLE);
    assert_eq!(logged(), ["pick"]);
}
