//! Native tests for phase 5b-5's "Don't ask again" (`ShowAlert`'s and
//! `ShowAppAlert`'s `suppression`): the task dialog's verification
//! checkbox, under every `AlertBehavior`, reported with the answer
//! whichever way the alert closed.

use std::cell::RefCell;
use std::rc::Rc;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    AlertAnswer, AlertBehavior, AlertButton, AlertOptions, AlertSuppression, ButtonRole,
    WidgetKind, WindowId,
};
use aluminium_core::show_alert_with_answer;

use super::tests::{nth, serial, start, SETTLE};

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::Controls::TDM_CLICK_VERIFICATION;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

const W: WindowId = WindowId(1);

type Answers = Rc<RefCell<Vec<AlertAnswer>>>;

/// A window whose button shows one alert with a checkbox that opens
/// `checked`.
fn app(answers: Answers, behavior: AlertBehavior, checked: bool) -> App {
    App::new().window(
        Window::new("Suppression", move || {
            let answers = answers.clone();
            Column::new()
                .padding(12.0)
                .child(Button::new("Ask").on_click(move || {
                    let answers = answers.clone();
                    show_alert_with_answer(
                        AlertOptions::new("Delete the note?")
                            .behavior(behavior)
                            .suppression(AlertSuppression::new("Don't ask again").checked(checked))
                            .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
                            .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
                        move |answer| answers.borrow_mut().push(answer),
                    );
                }))
                .into()
        })
        .size(300.0, 160.0),
    )
}

/// Show the alert held, click its checkbox `clicks` times as the user
/// does (the dialog's own `TDM_CLICK_VERIFICATION`), then answer it.
fn ask(
    behavior: AlertBehavior,
    checked: bool,
    clicks: usize,
    button: Option<usize>,
) -> AlertAnswer {
    let answers = Answers::default();
    let mut driver = start(app(answers.clone(), behavior, checked));
    driver.hold_next_alert();
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    driver.pump(SETTLE * 2);
    let dialog = *driver
        .alert_dialogs(W)
        .first()
        .expect("the alert is up, held");
    for _ in 0..clicks {
        // SAFETY: a post, which accepts any handle; the dialog may run on
        // a thread of its own (`NonBlocking`).
        unsafe {
            let _ = PostMessageW(
                Some(dialog),
                TDM_CLICK_VERIFICATION.0 as u32,
                WPARAM(1),
                LPARAM(0),
            );
        }
        driver.pump(SETTLE);
    }
    driver.respond_to_next_alert(button);
    // A `NonBlocking` dialog answers from its own thread: wait for it.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while answers.borrow().is_empty() && std::time::Instant::now() < deadline {
        driver.pump(SETTLE);
    }
    driver.pump(SETTLE);
    let answers = answers.borrow();
    assert_eq!(answers.len(), 1, "{behavior:?}: one answer, {answers:?}");
    answers[0]
}

#[test]
fn the_checkbox_is_reported_with_the_button_under_every_behavior() {
    let _serial = serial();
    for behavior in [
        AlertBehavior::Block,
        AlertBehavior::BlockApp,
        AlertBehavior::NonBlocking,
    ] {
        let left = ask(behavior, false, 0, Some(0));
        assert_eq!(
            (left.button, left.suppressed),
            (Some(0), false),
            "{behavior:?}"
        );
        let checked = ask(behavior, false, 1, Some(0));
        assert_eq!(
            (checked.button, checked.suppressed),
            (Some(0), true),
            "{behavior:?}: checked by the user"
        );
    }
}

/// It opens as the app says, and is reported whichever way the alert
/// closed, Escape included.
#[test]
fn the_checkbox_opens_checked_and_is_reported_on_escape() {
    let _serial = serial();
    let kept = ask(AlertBehavior::Block, true, 0, None);
    assert_eq!(
        (kept.button, kept.suppressed),
        (Some(1), true),
        "Escape: Cancel"
    );
    // TDM_CLICK_VERIFICATION with TRUE checks it: still checked.
    let still = ask(AlertBehavior::Block, true, 1, Some(1));
    assert!(still.suppressed);
}

super::tests::with_task_dialogs_too!(
    the_checkbox_is_reported_with_the_button_under_every_behavior,
    the_checkbox_opens_checked_and_is_reported_on_escape,
);
