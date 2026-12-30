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

// ---- app values are dropped only once the core is released -----------------

/// The running core, reachable from inside the app.
type Live = Rc<RefCell<Option<UiCore>>>;

/// Reads the core when dropped (once): panics if the core is still
/// borrowed, as it would for an app capture whose `Drop` touches the UI.
struct InspectOnDrop {
    live: Live,
    armed: Rc<Cell<bool>>,
    dropped: Rc<Cell<bool>>,
}
impl InspectOnDrop {
    fn new(live: &Live, dropped: &Rc<Cell<bool>>) -> Self {
        InspectOnDrop {
            live: live.clone(),
            armed: Rc::new(Cell::new(true)),
            dropped: dropped.clone(),
        }
    }
}
impl Drop for InspectOnDrop {
    fn drop(&mut self) {
        if self.armed.replace(false) {
            if let Some(core) = self.live.borrow().as_ref() {
                core.capabilities();
            }
            self.dropped.set(true);
        }
    }
}

fn run(live: &Live, core: UiCore) -> Vec<Mutation> {
    let init = core.init();
    *live.borrow_mut() = Some(core);
    init
}

fn with_core<R>(live: &Live, f: impl FnOnce(&UiCore) -> R) -> R {
    let core = live.borrow().as_ref().unwrap().clone();
    f(&core)
}

#[test]
fn replacing_a_reused_widgets_handlers_drops_the_old_ones_after_releasing_the_core() {
    let live: Live = Rc::default();
    let dropped = Rc::new(Cell::new(false));
    let version = signal(0);
    let (l, d) = (live.clone(), dropped.clone());
    let core = UiCore::new(App::new().window(Window::new("W", move || {
        let (l, d) = (l.clone(), d.clone());
        Dyn::new(move || {
            let probe = (version.get() == 0).then(|| InspectOnDrop::new(&l, &d));
            Surface::new()
                .context_menu(move || {
                    let _ = &probe;
                    Menu::new("")
                })
                .into()
        })
        .into()
    })));
    run(&live, core);
    version.set(1);
    with_core(&live, |core| core.flush());
    assert!(dropped.get(), "the replaced handler was dropped");
}

#[test]
fn cancelling_a_timer_drops_its_callback_after_releasing_the_core() {
    let live: Live = Rc::default();
    let dropped = Rc::new(Cell::new(false));
    let (l, d) = (live.clone(), dropped.clone());
    let core = UiCore::new(App::new().window(Window::new("W", move || {
        let probe = InspectOnDrop::new(&l, &d);
        let timer = interval(50, move || {
            let _ = &probe;
        });
        Button::new("Stop").on_click(move || timer.cancel()).into()
    })));
    let stop = find_button(&run(&live, core), "Stop");
    with_core(&live, |core| core.handle_event(Event::Clicked { id: stop }));
    assert!(dropped.get());
}

#[test]
fn removing_a_keyed_row_drops_its_handlers_without_waiting_for_a_flush() {
    let live: Live = Rc::default();
    let dropped = Rc::new(Cell::new(false));
    let keys = signal(vec![1, 2]);
    let (l, d) = (live.clone(), dropped.clone());
    let core = UiCore::new(App::new().window(Window::new("W", move || {
        let (l, d) = (l.clone(), d.clone());
        list_keyed(
            move || keys.get(),
            |key| *key,
            move |_, &key| {
                let probe = (key == 2).then(|| InspectOnDrop::new(&l, &d));
                Button::new(key.to_string())
                    .on_click(move || {
                        let _ = &probe;
                    })
                    .into()
            },
        )
    })));
    run(&live, core);
    keys.set(vec![1]);
    assert!(
        dropped.get(),
        "dropped as the row was removed, not at the next flush"
    );
}

#[test]
fn rebuilding_the_menu_bar_drops_the_old_items_after_releasing_the_core() {
    let live: Live = Rc::default();
    let dropped = Rc::new(Cell::new(false));
    let version = signal(0);
    let (l, d) = (live.clone(), dropped.clone());
    let core = UiCore::new(
        App::new()
            .window(Window::new("W", || Text::new("x").into()))
            .menu_bar(move || {
                let probe = (version.get() == 0).then(|| InspectOnDrop::new(&l, &d));
                MenuBar::new().menu(Menu::new("File").item(MenuItem::new("Go", move || {
                    let _ = &probe;
                })))
            }),
    );
    // A backend with menus: without one the bar is never built.
    core.set_capabilities(aluminium_core::headless::headless_capabilities());
    run(&live, core);
    version.set(1);
    with_core(&live, |core| core.flush());
    assert!(dropped.get());
}

#[test]
fn completing_an_alert_drops_its_callback_after_releasing_the_core() {
    let live: Live = Rc::default();
    let dropped = Rc::new(Cell::new(false));
    let (l, d) = (live.clone(), dropped.clone());
    let core = UiCore::new(App::new().window(Window::new("W", move || {
        let (l, d) = (l.clone(), d.clone());
        Button::new("Ask")
            .on_click(move || {
                let probe = InspectOnDrop::new(&l, &d);
                show_alert(AlertOptions::new("?"), move |_| {
                    let _ = &probe;
                });
            })
            .into()
    })));
    core.set_capabilities(aluminium_core::headless::headless_capabilities());
    let ask = find_button(&run(&live, core), "Ask");
    let batch = with_core(&live, |core| core.handle_event(Event::Clicked { id: ask }));
    let alert = batch
        .iter()
        .find_map(|m| match m {
            Mutation::ShowAlert { id, .. } => Some(*id),
            _ => None,
        })
        .unwrap();
    with_core(&live, |core| {
        core.handle_event(Event::AlertCompleted {
            id: alert,
            button: Some(0),
            suppressed: false,
        })
    });
    assert!(dropped.get());
}

#[test]
fn closing_a_window_with_a_pending_alert_drops_it_after_releasing_the_core() {
    let live: Live = Rc::default();
    let dropped = Rc::new(Cell::new(false));
    let (l, d) = (live.clone(), dropped.clone());
    let core = UiCore::new(
        App::new()
            .window(Window::new("One", || Text::new("1").into()))
            .window(Window::new("Two", move || {
                let (l, d) = (l.clone(), d.clone());
                Button::new("Ask")
                    .on_click(move || {
                        let probe = InspectOnDrop::new(&l, &d);
                        show_alert(AlertOptions::new("?"), move |_| {
                            let _ = &probe;
                        });
                        let probe = InspectOnDrop::new(&l, &d);
                        choose_files(FileDialogOptions::new("?"), move |_| {
                            let _ = &probe;
                        });
                    })
                    .into()
            })),
    );
    core.set_capabilities(aluminium_core::headless::headless_capabilities());
    let ask = find_button(&run(&live, core), "Ask");
    with_core(&live, |core| {
        core.handle_event(Event::Clicked { id: ask });
        core.handle_event(Event::WindowCloseRequested {
            window: WindowId(2),
        });
    });
    assert!(dropped.get());
}

#[test]
fn dismissing_a_context_menu_drops_its_items_after_releasing_the_core() {
    let live: Live = Rc::default();
    let dropped = Rc::new(Cell::new(false));
    let (l, d) = (live.clone(), dropped.clone());
    let core = UiCore::new(App::new().window(Window::new("W", move || {
        let (l, d) = (l.clone(), d.clone());
        Surface::new()
            .height(20.0)
            .context_menu(move || {
                let probe = InspectOnDrop::new(&l, &d);
                Menu::new("").item(MenuItem::new("Go", move || {
                    let _ = &probe;
                }))
            })
            .into()
    })));
    core.set_capabilities(aluminium_core::headless::headless_capabilities());
    let init = run(&live, core);
    let surface = init
        .iter()
        .find_map(|m| match m {
            Mutation::Create {
                id,
                kind: WidgetKind::Surface,
                ..
            } => Some(*id),
            _ => None,
        })
        .unwrap();
    let batch = with_core(&live, |core| {
        core.handle_event(Event::ContextMenuRequested {
            id: surface,
            x: 0.0,
            y: 0.0,
        })
    });
    let opening = batch
        .iter()
        .find_map(|m| match m {
            Mutation::ShowContextMenu { opening, .. } => Some(*opening),
            _ => None,
        })
        .unwrap();
    with_core(&live, |core| {
        core.handle_event(Event::ContextMenuClosed {
            id: surface,
            opening,
        })
    });
    assert!(dropped.get());
}

// ---- completions a backend cannot deliver -----------------------------------

#[test]
fn owed_completions_wait_for_the_outermost_dispatch() {
    let live: Live = Rc::default();
    let in_handler = Rc::new(Cell::new(false));
    let seen = Rc::new(Cell::new(None));
    let (l, h, s) = (live.clone(), in_handler.clone(), seen.clone());
    let core = UiCore::new(App::new().window(Window::new("W", move || {
        let (l, h, s) = (l.clone(), h.clone(), s.clone());
        Button::new("Ask")
            .on_click(move || {
                h.set(true);
                let (h2, s2) = (h.clone(), s.clone());
                show_alert(AlertOptions::new("?"), move |_| s2.set(Some(h2.get())));
                // A nested dispatch while the handler is still running.
                let core = l.borrow().as_ref().unwrap().clone();
                core.handle_event(Event::EnvironmentChanged(Default::default()));
                h.set(false);
            })
            .into()
    })));
    core.set_capabilities(no_dialogs());
    let ask = find_button(&run(&live, core), "Ask");
    with_core(&live, |core| core.handle_event(Event::Clicked { id: ask }));
    assert_eq!(seen.get(), Some(false), "ran once, after the handler");
}

#[test]
fn an_owed_completion_whose_window_an_earlier_one_closed_does_not_run() {
    let live: Live = Rc::default();
    let called = signal(false);
    let closing = Rc::new(RefCell::new(Vec::new()));
    let (l, c) = (live.clone(), closing.clone());
    let core = UiCore::new(
        App::new()
            .window(Window::new("W", move || {
                let (l, c) = (l.clone(), c.clone());
                Button::new("Ask")
                    .on_click(move || {
                        let (l, c) = (l.clone(), c.clone());
                        show_alert(AlertOptions::new("1"), move |_| {
                            let core = l.borrow().as_ref().unwrap().clone();
                            *c.borrow_mut() = core.handle_event(Event::WindowCloseRequested {
                                window: WindowId(1),
                            });
                        });
                        choose_files(FileDialogOptions::new("2"), move |_| called.set(true));
                    })
                    .into()
            }))
            .window(Window::new("Other", || Text::new("open").into())),
    );
    core.set_capabilities(no_dialogs());
    let ask = find_button(&run(&live, core), "Ask");
    with_core(&live, |core| core.handle_event(Event::Clicked { id: ask }));
    assert!(
        closing.borrow().iter().any(|m| matches!(
            m,
            Mutation::CloseWindow {
                window: WindowId(1)
            }
        )),
        "the first completion closed the window"
    );
    assert!(!called.get(), "the second completion's window was gone");
}

// ---- the bin drains on every exit -------------------------------------------

/// A session whose menu-bar cleanup panics at quit, holding a token in a
/// pending alert's callback. Returns the core and a weak ref to the token.
fn panicking_quit_session() -> (UiCore, Rc<RefCell<Weak<()>>>) {
    let held = Rc::new(RefCell::new(Weak::new()));
    let h = held.clone();
    let core = UiCore::new(
        App::new()
            .window(Window::new("W", move || {
                let h = h.clone();
                Button::new("Ask")
                    .on_click(move || {
                        let token = Rc::new(());
                        *h.borrow_mut() = Rc::downgrade(&token);
                        show_alert(AlertOptions::new("?"), move |_| drop(token));
                    })
                    .into()
            }))
            .menu_bar(|| {
                aluminium_core::reactive::on_cleanup(|| panic!("menu cleanup panic"));
                MenuBar::standard()
            }),
    );
    core.set_capabilities(aluminium_core::headless::headless_capabilities());
    let ask = find_button(&core.init(), "Ask");
    core.handle_event(Event::Clicked { id: ask });
    assert!(held.borrow().upgrade().is_some());
    (core, held)
}

#[test]
fn a_panicking_cleanup_at_quit_still_releases_what_the_core_held() {
    // The default policy contains the panic and reports it.
    let (core, held) = panicking_quit_session();
    let batch = core.handle_event(Event::WindowCloseRequested {
        window: WindowId(1),
    });
    assert_eq!(batch.last(), Some(&Mutation::Quit));
    assert!(
        core.take_panic()
            .is_some_and(|m| m.contains("menu cleanup panic")),
        "the cleanup panicked"
    );
    assert!(
        held.borrow().upgrade().is_none(),
        "released despite the panic"
    );
}

#[test]
fn a_panicking_cleanup_at_quit_still_releases_what_the_core_held_when_unwinding() {
    let (core, held) = panicking_quit_session();
    core.set_panic_policy(aluminium_core::runtime::PanicPolicy::Unwind);
    let quit = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        core.handle_event(Event::WindowCloseRequested {
            window: WindowId(1),
        })
    }));
    assert!(quit.is_err(), "the cleanup panicked");
    assert!(
        held.borrow().upgrade().is_none(),
        "released despite the panic"
    );
}

#[test]
fn dropping_a_clone_of_the_core_leaves_the_session_running() {
    let answer = signal(None);
    let core = UiCore::new(
        App::new()
            .window(Window::new("W", move || {
                Button::new("Ask")
                    .on_click(move || {
                        show_alert(AlertOptions::new("?"), move |b| answer.set(b));
                    })
                    .into()
            }))
            .menu_bar(MenuBar::standard),
    );
    core.set_capabilities(aluminium_core::headless::headless_capabilities());
    let ask = find_button(&core.init(), "Ask");
    let batch = core.handle_event(Event::Clicked { id: ask });
    let alert = batch
        .iter()
        .find_map(|m| match m {
            Mutation::ShowAlert { id, .. } => Some(*id),
            _ => None,
        })
        .unwrap();
    drop(core.clone());
    core.handle_event(Event::AlertCompleted {
        id: alert,
        button: Some(0),
        suppressed: false,
    });
    assert_eq!(answer.get(), Some(0));
}

/// Three lists in a status bar, whose rows are built when visible: the
/// effect that builds the bar reads one signal before and after those of the
/// lists, so it holds several subscriptions to it when the bar goes.
#[test]
fn a_status_bar_with_several_lists_can_be_removed() {
    use aluminium_core::protocol::*;
    use aluminium_core::tree::composite::{CompositeKind, Value};
    use aluminium_core::tree::*;
    let composite = |id, kind| Op::CreateNode {
        id: NodeId(id),
        kind: NodeKind::Composite(CompositeKind::named(kind)),
    };
    for lists in 1..8 {
        let core = UiCore::new(App::new());
        let mut caps = aluminium_core::headless::headless_capabilities();
        caps.tables = true;
        let mut ui = HeadlessUi::from_core(core, caps);
        ui.flush();
        let mut ops = vec![
            Op::CreateNode {
                id: NodeId(1),
                kind: NodeKind::Column,
            },
            Op::OpenWindow {
                window: WindowId(1),
                options: WindowOptions::new("Test"),
                root: NodeId(1),
            },
            composite(2, "StatusBar"),
            Op::InsertChild {
                parent: NodeId(1),
                child: NodeId(2),
                before: None,
            },
        ];
        for id in 10..10 + lists {
            ops.extend([
                composite(id, "List"),
                Op::SetCompositeProp {
                    id: NodeId(id),
                    name: "buildRows".into(),
                    value: Value::Text("Visible".into()),
                },
                Op::InsertSlotChild {
                    parent: NodeId(2),
                    slot: "trailing".into(),
                    child: NodeId(id),
                    before: None,
                },
            ]);
        }
        ui.core().apply_ops(&ops).unwrap();
        ui.flush();
        ui.core()
            .apply_ops(&[Op::RemoveNode { id: NodeId(2) }])
            .unwrap();
        ui.flush();
    }
}
