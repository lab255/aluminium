//! The "Don't ask again" checkbox of a native alert (`AlertSuppression`):
//! clicked with the pointer, in an alert of every `AlertBehavior`, and
//! reported however the alert closes.

use std::cell::RefCell;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{
    show_alert_with_answer, AlertAnswer, AlertBehavior, AlertButton, AlertOptions,
    AlertSuppression, ButtonRole, StatusItem, WindowId,
};
use aluminium_macos::MacosTestDriver;

use objc2::rc::Retained;
use objc2_app_kit::{NSAlert, NSApplication, NSButton, NSControlStateValueOn, NSEvent};
use objc2_app_kit::{NSEventModifierFlags, NSEventType};
use objc2_foundation::{NSPoint, NSProcessInfo, NSString};

use super::common::{click_native, driver, find_text, make_key, wait_for, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "alert_suppression::the_checkbox_is_reported_however_the_alert_closes",
        the_checkbox_is_reported_however_the_alert_closes,
    ),
    (
        "alert_suppression::an_app_wide_alert_has_the_checkbox",
        an_app_wide_alert_has_the_checkbox,
    ),
    (
        "alert_suppression::an_alert_over_it_blocks_the_checkbox",
        an_alert_over_it_blocks_the_checkbox,
    ),
];

const BEHAVIORS: [AlertBehavior; 3] = [
    AlertBehavior::Block,
    AlertBehavior::BlockApp,
    AlertBehavior::NonBlocking,
];

thread_local! {
    static NEXT: RefCell<Option<AlertOptions>> = const { RefCell::new(None) };
    static ANSWERS: RefCell<Vec<AlertAnswer>> = const { RefCell::new(Vec::new()) };
}

fn show_next() {
    let options = NEXT.with(|n| n.borrow_mut().take()).expect("an alert");
    show_alert_with_answer(options, |answer| {
        ANSWERS.with(|a| a.borrow_mut().push(answer));
    });
}

/// A window that asks, and a status item that asks with no window.
fn app() -> MacosTestDriver {
    ANSWERS.with(|a| a.borrow_mut().clear());
    let mut driver = driver(
        App::new()
            .window(
                Window::new("Ask", || Button::new("Ask").on_click(show_next).into())
                    .size(360.0, 240.0),
            )
            .status_item(|| {
                StatusItem::new("App").menu(Menu::new("").item(MenuItem::new("Ask", show_next)))
            }),
    );
    make_key(&mut driver, WindowId(1));
    driver
}

fn options(title: &str, behavior: AlertBehavior, checked: bool) -> AlertOptions {
    AlertOptions::new(title)
        .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
        .button(AlertButton::new("Keep").role(ButtonRole::Cancel))
        .behavior(behavior)
        .suppression(AlertSuppression::new("Don't ask again").checked(checked))
}

/// Show `options` and leave the alert up.
fn hold(driver: &mut MacosTestDriver, options: AlertOptions, window: bool) -> Retained<NSAlert> {
    let title = options.title.clone();
    NEXT.with(|n| *n.borrow_mut() = Some(options));
    driver.hold_next_alert();
    if window {
        let ask = find_text(driver, "Ask");
        driver.perform(ask, NativeAction::Click);
    } else {
        let id = driver.status_item_ids()[0];
        driver.respond_to_next_status_menu(Some(vec!["Ask".into()]));
        driver
            .click_status_item(id, PointerButton::Primary)
            .expect("the menu opens");
    }
    wait_for(driver, &title, |driver| {
        driver.last_alert().is_some_and(|alert| {
            alert.messageText().to_string() == title && alert.window().isVisible()
        })
    });
    driver.run_for(SETTLE);
    driver.last_alert().expect("the alert")
}

fn checkbox(alert: &NSAlert) -> Retained<NSButton> {
    assert!(alert.showsSuppressionButton());
    alert.suppressionButton().expect("a checkbox")
}

fn escape(alert: &NSAlert) {
    let window = alert.window();
    let escape = NSString::from_str("\u{1b}");
    let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,
        NSPoint::new(0.0, 0.0),
        NSEventModifierFlags::empty(),
        NSProcessInfo::processInfo().systemUptime(),
        window.windowNumber(),
        None,
        &escape,
        &escape,
        false,
        53,
    )
    .expect("a key event");
    let mtm = objc2::MainThreadMarker::new().expect("the main thread");
    NSApplication::sharedApplication(mtm).postEvent_atStart(&event, false);
}

fn expect_answer(driver: &mut MacosTestDriver, name: &str, button: usize, suppressed: bool) {
    wait_for(driver, name, |_| ANSWERS.with(|a| !a.borrow().is_empty()));
    let answers = ANSWERS.with(|a| std::mem::take(&mut *a.borrow_mut()));
    assert_eq!(answers.len(), 1, "{name}");
    assert_eq!(answers[0].button, Some(button), "{name}");
    assert_eq!(answers[0].suppressed, suppressed, "{name}");
}

fn the_checkbox_is_reported_however_the_alert_closes() {
    let mut driver = app();
    for behavior in BEHAVIORS {
        for checked in [false, true] {
            let name = format!("{behavior:?}, opens checked: {checked}");
            // A click on the checkbox, then on a button.
            let alert = hold(&mut driver, options(&name, behavior, checked), true);
            let check = checkbox(&alert);
            assert_eq!(check.title().to_string(), "Don't ask again", "{name}");
            assert_eq!(check.state() == NSControlStateValueOn, checked, "{name}");
            click_native(&mut driver, &check);
            assert!(alert.window().isVisible(), "{name}: the click leaves it up");
            assert_eq!(check.state() == NSControlStateValueOn, !checked, "{name}");
            // "Keep" has Escape's place, then "Delete".
            let delete = alert.buttons().objectAtIndex(1);
            click_native(&mut driver, &delete);
            expect_answer(&mut driver, &name, 0, !checked);
            // Escape reports it too, untouched here.
            let name = format!("{name}, escaped");
            let alert = hold(&mut driver, options(&name, behavior, checked), true);
            escape(&alert);
            expect_answer(&mut driver, &name, 1, checked);
        }
    }
    // An alert without one.
    let plain = AlertOptions::new("plain").button(AlertButton::new("OK"));
    let alert = hold(&mut driver, plain, true);
    assert!(!alert.showsSuppressionButton());
    click_native(&mut driver, &alert.buttons().objectAtIndex(0));
    expect_answer(&mut driver, "plain", 0, false);
}

fn an_app_wide_alert_has_the_checkbox() {
    let mut driver = app();
    for behavior in [AlertBehavior::Block, AlertBehavior::NonBlocking] {
        let name = format!("app-wide {behavior:?}");
        let alert = hold(&mut driver, options(&name, behavior, false), false);
        click_native(&mut driver, &checkbox(&alert));
        click_native(&mut driver, &alert.buttons().objectAtIndex(1));
        expect_answer(&mut driver, &name, 0, true);
    }
}

/// The checkbox of an alert under one that blocks the app is as blocked as
/// its buttons, for assistive input too, and usable again after it.
fn an_alert_over_it_blocks_the_checkbox() {
    let mut driver = app();
    let under = hold(
        &mut driver,
        options("under", AlertBehavior::NonBlocking, false),
        true,
    );
    let check = checkbox(&under);
    let over = hold(
        &mut driver,
        options("over", AlertBehavior::Block, false),
        false,
    );
    assert!(!check.isEnabled());
    click_native(&mut driver, &check);
    assert_ne!(check.state(), NSControlStateValueOn, "blocked");
    click_native(&mut driver, &over.buttons().objectAtIndex(1));
    expect_answer(&mut driver, "over", 0, false);
    assert!(check.isEnabled());
    click_native(&mut driver, &check);
    click_native(&mut driver, &under.buttons().objectAtIndex(1));
    expect_answer(&mut driver, "under", 0, true);
}
