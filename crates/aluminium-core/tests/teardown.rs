//! Teardown and lifetimes: what the core drops, when, and with what held.
//! App closures are dropped only once the core is released (their
//! captures' `Drop` may touch the UI), and nothing an app gave the core
//! outlives the app's UI.

mod common;
use aluminium_core::{Capabilities, FileDialogOptions};
use common::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Writes `text` into `label` when dropped: an app capture whose `Drop`
/// touches the UI.
struct WritesOnDrop {
    label: Signal<String>,
    text: &'static str,
}
impl Drop for WritesOnDrop {
    fn drop(&mut self) {
        self.label.set(self.text.to_string());
    }
}

#[test]
fn closing_a_window_drops_its_widgets_handlers_after_releasing_the_core() {
    let label = signal(String::from("open"));
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("One", move || {
                Text::dynamic(move || label.get()).into()
            }))
            .window(Window::new("Two", move || {
                let guard = WritesOnDrop {
                    label,
                    text: "closed",
                };
                Button::new("b")
                    .on_click(move || {
                        let _ = &guard;
                    })
                    .into()
            })),
    );
    ui.request_close(WindowId(2));
    assert!(ui.has_text("closed"));
}

#[test]
fn closing_a_window_drops_a_pending_file_dialogs_callback_after_releasing_the_core() {
    let label = signal(String::from("open"));
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("One", move || {
                Text::dynamic(move || label.get()).into()
            }))
            .window(Window::new("Two", move || {
                Button::new("Choose")
                    .on_click(move || {
                        let guard = WritesOnDrop {
                            label,
                            text: "dropped",
                        };
                        choose_files(FileDialogOptions::new("x"), move |_| {
                            let _ = &guard;
                        });
                    })
                    .into()
            })),
    );
    ui.click("Choose");
    ui.request_close(WindowId(2));
    assert!(ui.has_text("dropped"));
}

#[test]
fn closing_an_alerts_window_drops_its_callback_after_releasing_the_core() {
    let label = signal(String::from("open"));
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("One", move || {
                Text::dynamic(move || label.get()).into()
            }))
            .window(Window::new("Two", move || {
                Button::new("Ask")
                    .on_click(move || {
                        let guard = WritesOnDrop {
                            label,
                            text: "dropped",
                        };
                        show_alert(AlertOptions::new("Sure?"), move |_| {
                            let _ = &guard;
                        });
                    })
                    .into()
            })),
    );
    ui.click("Ask");
    ui.request_close(WindowId(2));
    assert!(ui.alerts.is_empty());
    assert!(ui.has_text("dropped"));
}

#[test]
fn dismissing_a_context_menu_drops_its_handlers_after_releasing_the_core() {
    let label = signal(String::from("open"));
    let mut ui = app(move || {
        Column::new()
            .child(Text::dynamic(move || label.get()))
            .child(
                Surface::new()
                    .height(20.0)
                    .test_id("s")
                    .context_menu(move || {
                        let guard = WritesOnDrop {
                            label,
                            text: "dropped",
                        };
                        Menu::new("").item(MenuItem::new("Go", move || {
                            let _ = &guard;
                        }))
                    }),
            )
            .into()
    });
    let s = ui.find_by_test_id("s").unwrap();
    ui.request_context_menu(s, 0.0, 0.0);
    ui.dismiss_context_menu();
    assert!(ui.has_text("dropped"));
}

// ---- requests a backend cannot answer --------------------------------------

fn no_dialogs() -> Capabilities {
    let mut caps = aluminium_core::headless::headless_capabilities();
    caps.alerts = false;
    caps.file_dialogs = false;
    caps
}

#[test]
fn without_alert_support_the_callback_runs_once_with_none_after_the_handler() {
    let log: Rc<RefCell<Vec<String>>> = Rc::default();
    let l = log.clone();
    let mut ui = HeadlessUi::with_capabilities(
        App::new().window(Window::new("t", move || {
            let l = l.clone();
            Button::new("Ask")
                .on_click(move || {
                    let inner = l.clone();
                    show_alert(AlertOptions::new("Sure?"), move |button| {
                        inner.borrow_mut().push(format!("completed {button:?}"));
                    });
                    l.borrow_mut().push("handler returned".into());
                })
                .into()
        })),
        no_dialogs(),
    );
    ui.click("Ask");
    assert!(
        ui.alerts.is_empty(),
        "no ShowAlert for a backend without alerts"
    );
    assert_eq!(*log.borrow(), ["handler returned", "completed None"]);
    ui.flush();
    assert_eq!(log.borrow().len(), 2, "exactly once");
}

#[test]
fn without_file_dialog_support_the_callback_runs_once_with_no_paths() {
    let got: Rc<RefCell<Vec<Vec<std::path::PathBuf>>>> = Rc::default();
    let g = got.clone();
    let mut ui = HeadlessUi::with_capabilities(
        App::new().window(Window::new("t", move || {
            let g = g.clone();
            Button::new("Choose")
                .on_click(move || {
                    let g = g.clone();
                    choose_files(FileDialogOptions::new("x").multiple(true), move |paths| {
                        g.borrow_mut().push(paths)
                    });
                })
                .into()
        })),
        no_dialogs(),
    );
    ui.click("Choose");
    assert!(ui.file_dialogs.is_empty());
    assert_eq!(*got.borrow(), [Vec::<std::path::PathBuf>::new()]);
}

#[test]
fn an_owed_completion_runs_in_its_window_and_can_change_the_ui() {
    let answered = signal(false);
    let mut ui = HeadlessUi::with_capabilities(
        App::new().window(Window::new("t", move || {
            Column::new()
                .child(Text::dynamic(move || {
                    if answered.get() {
                        "answered"
                    } else {
                        "waiting"
                    }
                    .into()
                }))
                .child(Button::new("Ask").on_click(move || {
                    show_alert(AlertOptions::new("?"), move |_| {
                        answered.set(true);
                        // Still in the window: a follow-up alert is owed too.
                        show_alert(AlertOptions::new("again"), |_| {});
                    });
                }))
                .into()
        })),
        no_dialogs(),
    );
    ui.click("Ask");
    assert!(ui.has_text("answered"));
}

// ---- nothing outlives the UI -----------------------------------------------

fn session(token: &Rc<()>, env_seen: Rc<Cell<bool>>) -> HeadlessUi {
    let t = token.clone();
    HeadlessUi::new(
        App::new()
            .window(Window::new("t", move || {
                let env = use_environment();
                let seen = env_seen.clone();
                Text::dynamic(move || {
                    seen.set(env().reduce_motion);
                    "x".into()
                })
                .into()
            }))
            .menu_bar(move || {
                let _held = &t;
                MenuBar::standard()
            }),
    )
}

#[test]
fn the_menu_builder_is_released_when_the_app_quits_and_the_ui_drops() {
    let token = Rc::new(());
    let weak: Weak<()> = Rc::downgrade(&token);
    let mut ui = session(&token, Rc::default());
    drop(token);
    assert!(weak.upgrade().is_some(), "held while the app runs");
    ui.request_close(WindowId(1));
    assert!(ui.is_quit());
    drop(ui);
    assert!(weak.upgrade().is_none(), "released after shutdown");
}

#[test]
fn dropping_a_running_ui_releases_the_menu_builder() {
    let token = Rc::new(());
    let weak: Weak<()> = Rc::downgrade(&token);
    let ui = session(&token, Rc::default());
    drop(token);
    drop(ui);
    assert!(weak.upgrade().is_none());
}

#[test]
fn repeated_sessions_on_one_thread_each_work_and_leak_nothing() {
    for _ in 0..3 {
        let token = Rc::new(());
        let weak: Weak<()> = Rc::downgrade(&token);
        let seen = Rc::new(Cell::new(false));
        let mut ui = session(&token, seen.clone());
        drop(token);
        assert!(ui.menu_item(&["File", "Quit"]).is_some());
        let mut env = aluminium_core::Environment::default();
        env.reduce_motion = true;
        ui.set_environment(env);
        assert!(seen.get(), "the environment is live in every session");
        ui.choose_menu_item(&["File", "Quit"]).unwrap();
        assert!(ui.is_quit());
        drop(ui);
        assert!(weak.upgrade().is_none());
    }
}
