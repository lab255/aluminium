//! Native tests for alerts (`alerts.rs`): task dialogs opened from the
//! loop and answered through their own buttons.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    AlertBehavior, AlertButton, AlertOptions, AlertStyle, ButtonRole, Event, WidgetKind, WindowId,
};
use aluminium_core::show_alert;

use super::alerts::{display_order, reported_button};
use super::tests::{nth, pump_until_joined, serial, start, watch_modal_dialog, UiProbe, SETTLE};

type Results = Rc<RefCell<Vec<Option<usize>>>>;

fn options(cancel: bool) -> AlertOptions {
    let mut options = AlertOptions::new("Delete the file?")
        .message("This cannot be undone.")
        .style(AlertStyle::Warning)
        .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
        .button(AlertButton::new("Keep").role(ButtonRole::Default));
    if cancel {
        options = options.button(AlertButton::new("Cancel").role(ButtonRole::Cancel));
    }
    options
}

/// A window whose button shows `count` alerts from one handler.
fn alert_app(results: Results, count: usize, cancel: bool) -> App {
    App::new().window(
        Window::new("Alerts", move || {
            let results = results.clone();
            Column::new()
                .padding(12.0)
                .child(Button::new("Ask").on_click(move || {
                    for _ in 0..count {
                        let results = results.clone();
                        show_alert(options(cancel), move |b| results.borrow_mut().push(b));
                    }
                }))
                .into()
        })
        .size(300.0, 160.0),
    )
}

#[test]
fn buttons_are_shown_in_windows_order_and_reported_as_sent() {
    let buttons = options(true).buttons;
    assert_eq!(display_order(&buttons), [0, 1, 2], "Cancel already last");
    let cancel_first = vec![
        AlertButton::new("Cancel").role(ButtonRole::Cancel),
        AlertButton::new("OK").role(ButtonRole::Default),
    ];
    assert_eq!(display_order(&cancel_first), [1, 0], "Cancel goes last");
    assert_eq!(reported_button(&cancel_first, 101), Some(1));
    // Escape or the close box: the Cancel button, else nothing.
    assert_eq!(reported_button(&cancel_first, 2), Some(0));
    assert_eq!(reported_button(&options(false).buttons, 2), None);
    assert_eq!(reported_button(&cancel_first, 102), None, "out of range");
}

#[test]
fn an_alert_reports_the_pressed_button_once() {
    let _serial = serial();
    let results = Results::default();
    let mut driver = start(alert_app(results.clone(), 1, true));
    driver.respond_to_next_alert(Some(1));
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    driver.pump(SETTLE * 4);
    assert_eq!(*results.borrow(), [Some(1)]);
    let completed: Vec<_> = driver
        .take_events()
        .into_iter()
        .filter(|e| matches!(e, Event::AlertCompleted { .. }))
        .collect();
    assert_eq!(completed.len(), 1, "{completed:?}");
    assert!(driver.alert_dialog().is_none(), "the dialog is gone");
    assert!(driver.take_error().is_none());
}

#[test]
fn dismissing_chooses_the_cancel_button_or_reports_none() {
    let _serial = serial();
    let with_cancel = Results::default();
    let mut driver = start(alert_app(with_cancel.clone(), 1, true));
    driver.respond_to_next_alert(None);
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    driver.pump(SETTLE * 4);
    assert_eq!(*with_cancel.borrow(), [Some(2)], "Escape chose Cancel");
    drop(driver);

    let without = Results::default();
    let mut driver = start(alert_app(without.clone(), 1, false));
    driver.respond_to_next_alert(None);
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    driver.pump(SETTLE * 4);
    assert_eq!(*without.borrow(), [None]);
}

#[test]
fn alerts_from_one_handler_show_one_at_a_time_in_request_order() {
    let _serial = serial();
    let results = Results::default();
    let mut driver = start(alert_app(results.clone(), 3, true));
    driver.respond_to_next_alert(Some(0));
    driver.respond_to_next_alert(Some(1));
    driver.respond_to_next_alert(Some(2));
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    driver.pump(SETTLE * 6);
    assert_eq!(*results.borrow(), [Some(0), Some(1), Some(2)]);
}

/// An app that asks twice: the second alert opens from the first one's
/// answer. Each has the answer armed for it, whichever way that is given,
/// and both are in when `pump` returns, also when its time was up before
/// the first was even open (a busy machine).
#[test]
fn an_alert_opened_by_an_answer_has_its_own_answer_in_time() {
    let _serial = serial();
    let results = Rc::new(RefCell::new(Vec::new()));
    let app = {
        let results = results.clone();
        App::new().window(
            Window::new("Twice", move || {
                let results = results.clone();
                Button::new("Ask")
                    .on_click(move || {
                        let results = results.clone();
                        show_alert(options(true), move |first| {
                            results.borrow_mut().push(("first", first));
                            let results = results.clone();
                            show_alert(options(true), move |second| {
                                results.borrow_mut().push(("second", second));
                            });
                        });
                    })
                    .into()
            })
            .size(300.0, 160.0),
        )
    };
    let mut driver = start(app);
    for (first, second) in [
        (Some(0), None),
        (None, Some(0)),
        (Some(1), Some(0)),
        (None, None),
    ] {
        driver.respond_to_next_alert(first);
        driver.respond_to_next_alert(second);
        driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
        driver.pump(Duration::ZERO);
        // Dismissed is the Cancel button, the third.
        let expected = [("first", first.or(Some(2))), ("second", second.or(Some(2)))];
        assert_eq!(results.take(), expected);
    }
    assert!(driver.take_error().is_none());
}

#[test]
fn an_alert_whose_window_closed_first_never_opens_or_reports() {
    let _serial = serial();
    let results = Results::default();
    let app = {
        let results = results.clone();
        App::new()
            .window(Window::new("Keep", || Text::new("keep").into()).size(200.0, 100.0))
            .window(
                Window::new("Closing", move || {
                    let results = results.clone();
                    Button::new("Ask and close")
                        .on_click(move || {
                            let results = results.clone();
                            show_alert(options(true).behavior(AlertBehavior::Block), move |b| {
                                results.borrow_mut().push(b)
                            });
                            WindowHandle::current().unwrap().close();
                        })
                        .into()
                })
                .size(200.0, 100.0),
            )
    };
    let mut driver = start(app);
    driver.respond_to_next_alert(Some(0));
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    driver.pump(SETTLE * 2);
    assert_eq!(driver.windows(), vec![WindowId(1)]);
    assert!(results.borrow().is_empty(), "the callback was dropped");
    assert!(!driver
        .take_events()
        .iter()
        .any(|e| matches!(e, Event::AlertCompleted { .. })));
    assert!(driver.take_error().is_none());
}

#[test]
fn a_modal_alert_completes_and_enables_the_other_windows_again() {
    let _serial = serial();
    use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    let seen = Rc::new(RefCell::new(None));
    let app = {
        let seen = seen.clone();
        App::new()
            .window(
                Window::new("Main", move || {
                    let seen = seen.clone();
                    Button::new("Ask")
                        .on_click(move || {
                            let seen = seen.clone();
                            show_alert(options(true).behavior(AlertBehavior::BlockApp), move |b| {
                                *seen.borrow_mut() = Some(b)
                            });
                        })
                        .into()
                })
                .size(200.0, 100.0),
            )
            .window(Window::new("Other", || Text::new("other").into()).size(200.0, 100.0))
    };
    let mut driver = start(app);
    let main = driver.window_hwnd(WindowId(1)).unwrap();
    let other = driver.window_hwnd(WindowId(2)).unwrap();
    driver.respond_to_next_alert(Some(1));
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    driver.pump(SETTLE * 4);
    assert_eq!(*seen.borrow(), Some(Some(1)));
    // Left unanswered, the alert stays open while a helper looks at the
    // other window, then cancels it.
    driver.leave_unarmed_dialogs_open();
    let watcher = watch_modal_dialog(main, other);
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    assert_eq!(
        pump_until_joined(&mut driver, watcher),
        Some(false),
        "the other window is disabled while the alert shows"
    );
    assert_eq!(*seen.borrow(), Some(Some(2)), "cancelled");
    // SAFETY: plain query.
    assert!(
        unsafe { IsWindowEnabled(other) }.as_bool(),
        "enabled again afterwards"
    );
}

/// A window opened while a `Modal` alert is up is blocked like those that
/// were there first, and works once the alert is answered.
#[test]
fn a_window_opened_under_a_modal_alert_is_disabled_until_it_closes() {
    let _serial = serial();
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    use windows::Win32::UI::WindowsAndMessaging::{
        IsWindowVisible, PostMessageW, IDCANCEL, WM_COMMAND,
    };
    let seen = Results::default();
    let s = seen.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Main", move || {
                let s = s.clone();
                Button::new("Ask")
                    .on_click(move || {
                        let s = s.clone();
                        show_alert(options(true).behavior(AlertBehavior::BlockApp), move |b| {
                            s.borrow_mut().push(b)
                        });
                    })
                    .into()
            })
            .size(200.0, 100.0),
        ),
    );
    driver.leave_unarmed_dialogs_open();
    let probe = UiProbe::new(&driver);
    let helper = std::thread::spawn(move || {
        let up = probe.wait(|s| s.alerts.borrow().dialog.is_some());
        let _ = probe.ask(|_| {
            aluminium_core::runtime::open_window(Window::new("Later", || Text::new("hi").into()));
        });
        // Its batch shows and disables it before the next question.
        let enabled = |s: &Rc<super::content::Win32Content>| {
            let later = s.shell_state().windows.get(&2).map(|w| w.hwnd);
            later
                // SAFETY: plain queries on a live window.
                .filter(|h| unsafe { IsWindowVisible(*h) }.as_bool())
                .map(|h| unsafe { IsWindowEnabled(h) }.as_bool())
        };
        let shown = probe.wait(move |s| enabled(s).is_some());
        let enabled = probe.ask(enabled).flatten();
        let _ = probe.ask(|s| {
            let dialog = s.alerts.borrow().dialog;
            // SAFETY: a post, which accepts any handle.
            unsafe {
                let _ = PostMessageW(dialog, WM_COMMAND, WPARAM(IDCANCEL.0 as usize), LPARAM(0));
            }
        });
        (up, shown, enabled)
    });
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    let (up, shown, enabled) = pump_until_joined(&mut driver, helper);
    assert!(up, "the alert opened");
    assert!(shown, "the window opened under the alert");
    assert_eq!(enabled, Some(false), "the new window is blocked too");
    assert_eq!(*seen.borrow(), [Some(2)], "cancelled");
    for window in [WindowId(1), WindowId(2)] {
        let hwnd = driver.window_hwnd(window).unwrap();
        // SAFETY: plain query.
        assert!(
            unsafe { IsWindowEnabled(hwnd) }.as_bool(),
            "{window:?} is enabled again"
        );
    }
}

/// Escape with no `Cancel` button closes the alert, with no button: as a
/// sheet and app-modal.
#[test]
fn escape_without_a_cancel_button_closes_the_alert_with_no_button() {
    use aluminium_core::inspect::AlertResponse;
    use aluminium_core::protocol::Key;
    let _serial = serial();
    let results = Results::default();
    let r = results.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Alerts", move || {
                let ask = |title, behavior| {
                    let r = r.clone();
                    Button::new(title).on_click(move || {
                        let r = r.clone();
                        show_alert(
                            AlertOptions::new("Delete the file?")
                                .behavior(behavior)
                                .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
                                .button(AlertButton::new("Keep")),
                            move |b| r.borrow_mut().push(b),
                        );
                    })
                };
                Column::new()
                    .child(ask("Sheet", AlertBehavior::Block))
                    .child(ask("Modal", AlertBehavior::BlockApp))
                    .into()
            })
            .size(300.0, 160.0),
        ),
    );
    for (n, title) in ["sheet", "modal"].into_iter().enumerate() {
        BackendTestDriver::respond_to_next_alert(&mut driver, AlertResponse::Key(Key::Escape))
            .unwrap();
        driver.perform(nth(&driver, WidgetKind::Button, n), NativeAction::Click);
        driver.pump(SETTLE * 4);
        assert_eq!(*results.borrow(), vec![None; n + 1], "{title}");
        let gave_up = driver.session().shared.alerts.borrow().gave_up;
        assert!(!gave_up, "Escape itself closed the {title}");
    }
}

/// "Ask" (the first button) shows an alert, and Return typed into it
/// answers nothing and leaves it up.
fn return_leaves_it_up(driver: &mut super::driver::Win32TestDriver, results: &Results) {
    use aluminium_core::inspect::AlertResponse;
    use aluminium_core::protocol::Key;
    BackendTestDriver::respond_to_next_alert(driver, AlertResponse::Key(Key::Enter)).unwrap();
    driver.perform(nth(driver, WidgetKind::Button, 0), NativeAction::Click);
    driver.run_for(SETTLE * 4);
    assert!(results.borrow().is_empty(), "Return answered the alert");
    assert!(driver.alert_dialog().is_some(), "Return closed the alert");
}

/// Blocker from review: for [Delete (Destructive), Cancel (Cancel)] with
/// no Default, Windows would default to Delete, the first button, and
/// Return would delete. The contract: Return, typed into the dialog,
/// presses neither and the dialog stays up; Escape then answers Cancel.
#[test]
fn on_a_destructive_alert_without_a_default_return_does_nothing_and_escape_cancels() {
    use aluminium_core::inspect::AlertResponse;
    use aluminium_core::protocol::Key;
    let _serial = serial();
    let results = Results::default();
    let r = results.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Alerts", move || {
                let r = r.clone();
                Column::new()
                    .padding(12.0)
                    .child(Button::new("Ask").on_click(move || {
                        let r = r.clone();
                        show_alert(
                            AlertOptions::new("Delete the file?")
                                .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
                                .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
                            move |b| r.borrow_mut().push(b),
                        );
                    }))
                    .into()
            })
            .size(300.0, 160.0),
        ),
    );
    return_leaves_it_up(&mut driver, &results);
    BackendTestDriver::respond_to_next_alert(&mut driver, AlertResponse::Key(Key::Escape)).unwrap();
    driver.pump(SETTLE * 4);
    assert_eq!(
        *results.borrow(),
        [Some(1)],
        "Return pressed nothing; Escape chose Cancel"
    );
    assert!(driver.alert_dialog().is_none());
}

/// With a default, Tab can still move the focus to the `Destructive` button:
/// Return there presses nothing, neither it nor the default; Space presses
/// it. Return on the default is the default's. The button is known by what it
/// is, not by its title: the two may have the same one, and Windows ends one
/// at a NUL.
#[test]
fn return_on_a_focused_destructive_button_presses_nothing_and_space_presses_it() {
    use super::tests_drawn_alerts::key;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, VK_RETURN, VK_SPACE, VK_TAB};
    let _serial = serial();
    for (delete, keep) in [("Delete", "Keep"), ("OK", "OK"), ("Delete\0 all", "Keep")] {
        let results = Results::default();
        let r = results.clone();
        let mut driver = start(
            App::new().window(
                Window::new("Alerts", move || {
                    let r = r.clone();
                    Column::new()
                        .padding(12.0)
                        .child(Button::new("Ask").on_click(move || {
                            let r = r.clone();
                            show_alert(
                                AlertOptions::new("Delete the file?")
                                    .button(AlertButton::new(delete).role(ButtonRole::Destructive))
                                    .button(AlertButton::new(keep).role(ButtonRole::Default)),
                                move |b| r.borrow_mut().push(b),
                            );
                        }))
                        .into()
                })
                .size(300.0, 160.0),
            ),
        );
        // SAFETY: a plain query.
        let focus = || unsafe { GetFocus() };
        let ask = |driver: &mut super::driver::Win32TestDriver| {
            driver.hold_next_alert();
            driver.perform(nth(driver, WidgetKind::Button, 0), NativeAction::Click);
            driver.pump(SETTLE * 4);
            assert!(driver.alert_dialog().is_some(), "{delete:?}: no alert");
            focus()
        };
        // Two buttons: the default has the focus, the other is destructive.
        let default = ask(&mut driver);
        key(&mut driver, VK_TAB.0);
        assert_ne!(focus(), default, "{delete:?}: Tab reaches the other");
        key(&mut driver, VK_RETURN.0);
        driver.run_for(SETTLE * 4);
        assert!(results.borrow().is_empty(), "{delete:?}: Return answered");
        assert!(
            driver.alert_dialog().is_some(),
            "{delete:?}: Return closed it"
        );
        key(&mut driver, VK_SPACE.0);
        driver.run_for(SETTLE * 4);
        assert_eq!(*results.borrow(), [Some(0)], "{delete:?}: Space presses it");
        ask(&mut driver);
        key(&mut driver, VK_RETURN.0);
        driver.run_for(SETTLE * 4);
        let answers = results.borrow().clone();
        assert_eq!(
            answers,
            [Some(0), Some(1)],
            "{keep:?}: Return on the default"
        );
    }
}

/// Review round 2, finding 1: a task dialog posts itself the press that Return
/// makes, behind what is in the queue already. Whatever comes in between,
/// Return on a `Destructive` button presses nothing, and Space and the pointer
/// press it, right after a refused Return too. All of it is in the queue
/// before the dialog's loop gets any.
#[test]
fn a_return_with_more_keys_behind_it_never_presses_a_destructive_button() {
    use super::tests_drawn_alerts::key;
    use windows::Win32::Foundation::{LPARAM, RECT, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetFocus, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClientRect, PostMessageW, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP,
    };
    const RETURN: u16 = VK_RETURN.0;
    const SPACE: u16 = VK_SPACE.0;
    /// Stands for a click of the pointer.
    const CLICK: u16 = 0;
    let _serial = serial();
    let results = Results::default();
    let mut driver = start(alert_app(results.clone(), 1, false));
    // SAFETY: a plain query.
    let focus = || unsafe { GetFocus() };
    // What is typed at once, first the button it is typed on (Delete is 0,
    // Keep 1), and the answer.
    let cases: [(usize, &[u16], Option<usize>); 9] = [
        (0, &[RETURN, VK_SHIFT.0], None),
        (0, &[RETURN, VK_TAB.0], None),
        (0, &[RETURN, u16::from(b'X')], None),
        (0, &[RETURN, RETURN, VK_SHIFT.0], None),
        (0, &[RETURN, SPACE], Some(0)),
        (0, &[RETURN, VK_SHIFT.0, SPACE], Some(0)),
        (0, &[RETURN, CLICK], Some(0)),
        (0, &[SPACE, RETURN, VK_SHIFT.0], Some(0)),
        (1, &[RETURN, VK_SHIFT.0], Some(1)),
    ];
    for (on, typed, answer) in cases {
        let what = format!("{typed:?} on button {on}");
        results.borrow_mut().clear();
        driver.hold_next_alert();
        driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
        driver.pump(SETTLE * 4);
        assert!(driver.alert_dialog().is_some(), "{what}: no alert");
        let keep = focus();
        if on == 0 {
            key(&mut driver, VK_TAB.0);
            assert_ne!(focus(), keep, "{what}: Tab reaches Delete");
        }
        let button = focus();
        let post = |message: u32, wparam: usize, lparam: isize| {
            // SAFETY: a post to a live window of this thread.
            unsafe { PostMessageW(Some(button), message, WPARAM(wparam), LPARAM(lparam)) }.unwrap()
        };
        for vk in typed {
            if *vk == CLICK {
                let mut r = RECT::default();
                // SAFETY: a plain query on a live window.
                unsafe { GetClientRect(button, &mut r) }.unwrap();
                let middle = ((r.bottom / 2) << 16 | (r.right / 2)) as isize;
                post(WM_LBUTTONDOWN, 1, middle);
                post(WM_LBUTTONUP, 0, middle);
            } else {
                post(WM_KEYDOWN, usize::from(*vk), 1);
                post(WM_KEYUP, usize::from(*vk), 0xC000_0001u32 as isize);
            }
        }
        driver.run_for(SETTLE * 6);
        let wanted: Vec<_> = answer.into_iter().map(Some).collect();
        assert_eq!(*results.borrow(), wanted, "{what}");
        assert_eq!(driver.alert_dialog().is_some(), answer.is_none(), "{what}");
        if answer.is_none() {
            // Still there for one that may press it.
            if focus() != button {
                key(&mut driver, VK_TAB.0);
            }
            assert_eq!(focus(), button, "{what}: Delete again");
            key(&mut driver, SPACE);
            driver.run_for(SETTLE * 4);
            assert_eq!(*results.borrow(), [Some(0)], "{what}: then Space");
        }
    }
}

/// Without a default nothing is chosen at first, so Return does nothing on
/// the button that the focus starts on; once Tab has moved it to one that is
/// not `Destructive`, that button takes Return.
#[test]
fn without_a_default_return_presses_the_button_that_tab_moved_to() {
    use super::tests_drawn_alerts::key;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, VK_RETURN, VK_TAB};
    let _serial = serial();
    let results = Results::default();
    let r = results.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Alerts", move || {
                let r = r.clone();
                Column::new()
                    .padding(12.0)
                    .child(Button::new("Ask").on_click(move || {
                        let r = r.clone();
                        show_alert(
                            AlertOptions::new("Delete the file?")
                                .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
                                .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
                            move |b| r.borrow_mut().push(b),
                        );
                    }))
                    .into()
            })
            .size(300.0, 160.0),
        ),
    );
    driver.hold_next_alert();
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    driver.pump(SETTLE * 4);
    // SAFETY: a plain query.
    let focus = || unsafe { GetFocus() };
    let cancel = focus();
    let up = |driver: &mut super::driver::Win32TestDriver, what: &str| {
        key(driver, VK_RETURN.0);
        driver.run_for(SETTLE * 4);
        assert!(results.borrow().is_empty(), "{what}: Return answered");
        assert!(driver.alert_dialog().is_some(), "{what}: Return closed it");
    };
    up(&mut driver, "at first");
    key(&mut driver, VK_TAB.0);
    assert_ne!(focus(), cancel, "Tab reaches Delete");
    up(&mut driver, "on Delete");
    key(&mut driver, VK_TAB.0);
    assert_eq!(focus(), cancel, "and comes back");
    key(&mut driver, VK_RETURN.0);
    driver.run_for(SETTLE * 4);
    assert_eq!(*results.borrow(), [Some(1)], "Return on Cancel");
}

/// Blocker from review, round 2: an alert whose only button is
/// Destructive has no default, through the real task dialog: Return does
/// not press Delete (the dialog stays up), and Escape closes it with no
/// button.
#[test]
fn return_on_a_destructive_only_alert_presses_nothing() {
    use aluminium_core::inspect::AlertResponse;
    use aluminium_core::protocol::Key;
    let _serial = serial();
    let results = Results::default();
    let r = results.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Alerts", move || {
                let r = r.clone();
                Column::new()
                    .padding(12.0)
                    .child(Button::new("Ask").on_click(move || {
                        let r = r.clone();
                        show_alert(
                            AlertOptions::new("Delete the file?")
                                .button(AlertButton::new("Delete").role(ButtonRole::Destructive)),
                            move |b| r.borrow_mut().push(b),
                        );
                    }))
                    .into()
            })
            .size(300.0, 160.0),
        ),
    );
    return_leaves_it_up(&mut driver, &results);
    BackendTestDriver::respond_to_next_alert(&mut driver, AlertResponse::Key(Key::Escape)).unwrap();
    driver.pump(SETTLE * 4);
    assert_eq!(
        *results.borrow(),
        [None],
        "neither Return nor Escape pressed Delete"
    );
    assert!(driver.alert_dialog().is_none());
}

/// From the WS-10B review: [Delete (Destructive), Keep (Normal)], in that
/// order, has no Default or Cancel button, so no default: Return presses
/// neither (the task dialog would default to Delete), Escape closes it
/// with no button, and a click on Keep still answers.
#[test]
fn return_on_delete_then_keep_presses_nothing() {
    use aluminium_core::inspect::AlertResponse;
    use aluminium_core::protocol::Key;
    let _serial = serial();
    let results = Results::default();
    let r = results.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Alerts", move || {
                let r = r.clone();
                Column::new()
                    .padding(12.0)
                    .child(Button::new("Ask").on_click(move || {
                        let r = r.clone();
                        show_alert(
                            AlertOptions::new("Delete the file?")
                                .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
                                .button(AlertButton::new("Keep")),
                            move |b| r.borrow_mut().push(b),
                        );
                    }))
                    .into()
            })
            .size(300.0, 160.0),
        ),
    );
    return_leaves_it_up(&mut driver, &results);
    BackendTestDriver::respond_to_next_alert(&mut driver, AlertResponse::Key(Key::Escape)).unwrap();
    driver.pump(SETTLE * 4);
    assert_eq!(*results.borrow(), [None], "Escape closed it");
    BackendTestDriver::respond_to_next_alert(&mut driver, AlertResponse::Button(1)).unwrap();
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    driver.pump(SETTLE * 4);
    assert_eq!(
        *results.borrow(),
        [None, Some(1)],
        "Return and Escape pressed nothing; a click on Keep answered Keep"
    );
    assert!(driver.alert_dialog().is_none());
}

super::tests::with_task_dialogs_too!(
    buttons_are_shown_in_windows_order_and_reported_as_sent,
    an_alert_reports_the_pressed_button_once,
    dismissing_chooses_the_cancel_button_or_reports_none,
    alerts_from_one_handler_show_one_at_a_time_in_request_order,
    an_alert_opened_by_an_answer_has_its_own_answer_in_time,
    an_alert_whose_window_closed_first_never_opens_or_reports,
    a_modal_alert_completes_and_enables_the_other_windows_again,
    a_window_opened_under_a_modal_alert_is_disabled_until_it_closes,
    escape_without_a_cancel_button_closes_the_alert_with_no_button,
    on_a_destructive_alert_without_a_default_return_does_nothing_and_escape_cancels,
    a_return_with_more_keys_behind_it_never_presses_a_destructive_button,
    return_on_a_focused_destructive_button_presses_nothing_and_space_presses_it,
    return_on_a_destructive_only_alert_presses_nothing,
    without_a_default_return_presses_the_button_that_tab_moved_to,
    return_on_delete_then_keep_presses_nothing,
);
