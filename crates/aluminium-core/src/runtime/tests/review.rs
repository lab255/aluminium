//! Regression tests for the WS-3A review (Astra, on 98f9254). Each was a
//! probe that failed there; the item number is the review's.

use crate::interval;
use crate::open_file_dialog;
use crate::prelude::*;
use crate::protocol::{
    Event, FileDialogOptions, Mutation, Prop, Rect as Frame, TextEdit, WidgetId, WindowAppearance,
    WindowId,
};
use crate::reactive::{create_scope, dispose_scope, run_in_scope};
use crate::runtime::tree::{EventMask, NodeId, NodeKind, Op, OpError, Ui, WindowOptions};
use crate::runtime::{self, ContextError, UiCore};
use crate::style::Style;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn frames(batch: Vec<Mutation>) -> Vec<Frame> {
    batch
        .into_iter()
        .filter_map(|m| match m {
            Mutation::SetFrame { frame, .. } => Some(frame),
            _ => None,
        })
        .collect()
}

/// A Row root with two buttons, in window 1.
fn row_window(ui: &mut Ui) {
    let root = NodeId(1);
    let mut ops = vec![Op::CreateNode {
        id: root,
        kind: NodeKind::Row,
    }];
    for n in [2, 3] {
        ops.extend([
            Op::CreateNode {
                id: NodeId(n),
                kind: NodeKind::Button,
            },
            Op::InsertChild {
                parent: root,
                child: NodeId(n),
                before: None,
            },
        ]);
    }
    ops.push(Op::OpenWindow {
        window: WindowId(1),
        options: WindowOptions::new("row"),
        root,
    });
    ui.apply(&ops).unwrap();
}

/// Item 2: a window root keeps its own style; only its size is pinned.
#[test]
fn a_row_root_keeps_its_direction_when_opened_resized_and_restyled() {
    let mut ui = Ui::new();
    row_window(&mut ui);
    let f = frames(ui.take_mutations());
    assert_eq!(f[0].y, f[1].y, "opened: {f:?}");
    assert!(f[1].x > f[0].x, "opened: {f:?}");

    ui.handle_event(Event::WindowResized {
        window: WindowId(1),
        width: 900.0,
        height: 500.0,
    });
    // Restyling the root (here: a gap) must not drop the pinned size or the
    // direction either.
    ui.apply(&[Op::SetStyle {
        id: NodeId(1),
        style: Style {
            gap: 30.0,
            ..Style::default()
        },
    }])
    .unwrap();
    let f = frames(ui.take_mutations());
    let buttons: Vec<_> = f.iter().filter(|f| f.width < 900.0).collect();
    assert_eq!(buttons.len(), 2, "{f:?}");
    assert_eq!(buttons[0].y, buttons[1].y, "restyled: {f:?}");
    assert!(
        buttons[1].x - (buttons[0].x + buttons[0].width) >= 29.0,
        "gap: {f:?}"
    );
}

/// Item 1: work queued by a close-request handler that vetoes the close
/// (here a save dialog) arrives in the same batch.
#[test]
fn a_vetoing_close_handler_delivers_its_dialog_in_the_same_batch() {
    let core = UiCore::new(App::new().window(Window::new("document", || {
        runtime::on_close_requested(|| {
            open_file_dialog(FileDialogOptions::default(), |_| {});
            runtime::CloseDecision::Cancel
        });
        Text::new("doc").into()
    })));
    // A backend that shows file dialogs (without the capability the core
    // answers the request itself; see BACKEND_CONTRACT "File dialogs").
    core.set_capabilities(crate::headless::headless_capabilities());
    core.init();
    let batch = core.handle_event(Event::WindowCloseRequested {
        window: WindowId(1),
    });
    assert!(
        batch
            .iter()
            .any(|m| matches!(m, Mutation::ShowFileDialog { .. })),
        "{batch:?}"
    );
    assert!(core.flush().is_empty());
}

fn builder_core() -> UiCore {
    let core =
        UiCore::new(App::new().window(Window::new("document", || Text::new("builder").into())));
    core.init();
    core.set_quit_on_last_window_closed(false);
    core
}

/// Item 3: an ops client cannot close a builder window.
#[test]
fn an_ops_client_cannot_close_a_builder_window() {
    let core = builder_core();
    assert_eq!(
        core.apply_ops(&[Op::CloseWindow {
            window: WindowId(1)
        }]),
        Err(OpError::WindowNotOwned(WindowId(1)))
    );
    assert!(core.flush().is_empty());
}

/// Item 3: nor touch a builder node, whichever op names it.
#[test]
fn an_ops_client_cannot_touch_a_builder_node() {
    let core = builder_core();
    let builder = NodeId(NodeId::RESERVED + 1);
    let mine = NodeId(1);
    core.apply_ops(&[Op::CreateNode {
        id: mine,
        kind: NodeKind::Label,
    }])
    .unwrap();
    for op in [
        Op::RemoveNode { id: builder },
        Op::SetProp {
            id: builder,
            prop: Prop::Text("x".into()),
        },
        Op::InsertChild {
            parent: builder,
            child: mine,
            before: None,
        },
        Op::InsertChild {
            parent: mine,
            child: builder,
            before: None,
        },
        Op::Listen {
            id: builder,
            events: EventMask::CLICKED,
        },
    ] {
        let result = core.apply_ops(std::slice::from_ref(&op));
        assert!(
            matches!(result, Err(OpError::ReservedId(_))),
            "{op:?}: {result:?}"
        );
    }
    assert!(core.flush().is_empty());
}

/// Item 5 (tree level): a client that answers a toggle by writing the old
/// value back is heard.
#[test]
fn a_checkbox_response_can_restore_the_previous_value() {
    let mut ui = Ui::new();
    let id = NodeId(1);
    ui.apply(&[
        Op::CreateNode {
            id,
            kind: NodeKind::Checkbox,
        },
        Op::SetProp {
            id,
            prop: Prop::Checked(false),
        },
        Op::Listen {
            id,
            events: EventMask::TOGGLED,
        },
        Op::OpenWindow {
            window: WindowId(1),
            options: WindowOptions::new(""),
            root: id,
        },
    ])
    .unwrap();
    ui.take_mutations();
    let widget = ui.widget(id).unwrap();
    assert_eq!(
        ui.handle_event(Event::Toggled {
            id: widget,
            value: true
        })
        .len(),
        1
    );
    ui.apply(&[Op::SetProp {
        id,
        prop: Prop::Checked(false),
    }])
    .unwrap();
    assert_eq!(
        ui.take_mutations(),
        [Mutation::SetProp {
            id: widget,
            prop: Prop::Checked(false)
        }]
    );
}

/// Item 4: a cancel applies the held write; a commit beats it.
#[test]
fn an_ime_cancel_applies_and_a_commit_beats_a_held_write() {
    for (end, expected) in [
        (TextEdit::new(WidgetId(0), "").cancelled(true), Some("held")),
        (
            TextEdit::new(WidgetId(0), "committed").discarded_text(true),
            None,
        ),
    ] {
        let mut ui = Ui::new();
        let id = NodeId(1);
        ui.apply(&[
            Op::CreateNode {
                id,
                kind: NodeKind::TextInput,
            },
            Op::OpenWindow {
                window: WindowId(1),
                options: WindowOptions::new(""),
                root: id,
            },
        ])
        .unwrap();
        ui.take_mutations();
        let widget = ui.widget(id).unwrap();
        ui.handle_event(Event::TextEdited(
            TextEdit::new(widget, "k").composing(true),
        ));
        ui.apply(&[Op::SetText {
            id,
            text: "held".into(),
            seq: 1,
        }])
        .unwrap();
        assert!(ui.take_mutations().is_empty());
        ui.handle_event(Event::TextEdited(TextEdit { id: widget, ..end }));
        assert_eq!(
            ui.take_mutations(),
            expected
                .into_iter()
                .map(|s| Mutation::SetProp {
                    id: widget,
                    prop: Prop::Text(s.into())
                })
                .collect::<Vec<_>>()
        );
    }
}

/// Item 6: an explicit quit disposes every window's scope.
#[test]
fn an_explicit_quit_disposes_the_windows() {
    let cleaned = Rc::new(Cell::new(false));
    let core = UiCore::new(App::new().window(Window::new("doc", {
        let cleaned = cleaned.clone();
        move || {
            let cleaned = cleaned.clone();
            on_cleanup(move || cleaned.set(true));
            Button::new("quit").on_click(runtime::quit).into()
        }
    })));
    let id = core
        .init()
        .into_iter()
        .find_map(|m| match m {
            Mutation::Create { id, .. } => Some(id),
            _ => None,
        })
        .unwrap();
    let batch = core.handle_event(Event::Clicked { id });
    assert_eq!(batch.last(), Some(&Mutation::Quit));
    assert!(cleaned.get(), "cleanup did not run at quit");
    drop(core);
}

/// Item 6: a local task that never finishes drops with the last core.
#[test]
fn a_forgotten_local_task_drops_with_the_core() {
    struct Token(Rc<Cell<bool>>);
    impl Drop for Token {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }
    let dropped = Rc::new(Cell::new(false));
    let core = UiCore::new(App::new().window(Window::new("doc", {
        let dropped = dropped.clone();
        move || {
            let token = Token(dropped.clone());
            runtime::spawn_local(async move {
                let _token = token;
                std::future::pending::<()>().await;
            })
            .unwrap();
            let s = signal(1);
            Text::dynamic(move || s.get().to_string()).into()
        }
    })));
    core.init();
    core.wake();
    assert!(!dropped.get());
    drop(core);
    assert!(dropped.get());
}

/// Item 6, and WS-1C's ordering: dropping a clone of the core tears
/// nothing down (Win32 drops its original during startup); dropping the
/// last one disposes the window scopes before cancelling the tasks.
#[test]
fn only_the_last_core_clone_tears_down_scopes_then_tasks() {
    struct Token(Rc<std::cell::RefCell<Vec<&'static str>>>);
    impl Drop for Token {
        fn drop(&mut self) {
            self.0.borrow_mut().push("task dropped");
        }
    }
    let log = Rc::new(std::cell::RefCell::new(Vec::new()));
    let core = UiCore::new(App::new().window(Window::new("doc", {
        let log = log.clone();
        move || {
            let token = Token(log.clone());
            runtime::spawn_local(async move {
                let _token = token;
                std::future::pending::<()>().await;
            })
            .unwrap();
            let log = log.clone();
            on_cleanup(move || log.borrow_mut().push("scope disposed"));
            Text::new("doc").into()
        }
    })));
    let clone = core.clone();
    clone.init();
    let handle = core.handle();
    drop(core);
    assert!(
        log.borrow().is_empty(),
        "a clone's drop tore down: {:?}",
        log.borrow()
    );
    assert!(handle.is_open());
    handle.run_on_ui(|| {}).unwrap();
    clone.wake();
    clone.handle_event(Event::WindowResized {
        window: WindowId(1),
        width: 300.0,
        height: 200.0,
    });
    drop(clone);
    assert_eq!(*log.borrow(), ["scope disposed", "task dropped"]);
    assert!(!handle.is_open());
}

/// Teardown runs a window's cleanups with that window current, at quit
/// and at the last drop alike, so window-scoped setters in them work.
#[test]
fn teardown_runs_cleanups_in_their_window() {
    for quit_first in [true, false] {
        let ran = Rc::new(Cell::new(false));
        let core = UiCore::new(App::new().window(Window::new("doc", {
            let ran = ran.clone();
            move || {
                let ran = ran.clone();
                on_cleanup(move || {
                    crate::set_window_appearance(WindowAppearance::Light);
                    ran.set(true);
                });
                Button::new("quit").on_click(runtime::quit).into()
            }
        })));
        let button = core
            .init()
            .into_iter()
            .find_map(|m| match m {
                Mutation::Create { id, .. } => Some(id),
                _ => None,
            })
            .unwrap();
        if quit_first {
            core.handle_event(Event::Clicked { id: button });
        }
        drop(core);
        assert!(ran.get(), "quit first: {quit_first}");
    }
}

/// Item 11: opening and closing the client's only window in one batch
/// still counts as closing the last window.
#[test]
fn closing_the_last_window_in_the_batch_that_opened_it_quits() {
    let core = UiCore::new(App::new());
    let id = NodeId(1);
    core.apply_ops(&[
        Op::CreateNode {
            id,
            kind: NodeKind::Label,
        },
        Op::OpenWindow {
            window: WindowId(1),
            options: WindowOptions::new(""),
            root: id,
        },
        Op::CloseWindow {
            window: WindowId(1),
        },
    ])
    .unwrap();
    let batch = core.flush();
    assert_eq!(batch.last(), Some(&Mutation::Quit), "{batch:?}");
}

/// Item 8: one wake polls a bounded amount of work, asks to be woken again
/// for the rest, and the next wake carries on.
#[test]
fn a_wake_polls_a_budget_and_rewakes_for_the_rest() {
    let polled = Rc::new(Cell::new(0));
    let core = UiCore::new(App::new().window(Window::new("doc", {
        let polled = polled.clone();
        move || {
            let polled = polled.clone();
            runtime::spawn_local(std::future::poll_fn(move |cx| {
                polled.set(polled.get() + 1);
                if polled.get() == 4096 {
                    std::task::Poll::Ready(())
                } else {
                    cx.waker().wake_by_ref();
                    std::task::Poll::Pending
                }
            }))
            .unwrap();
            Text::new("a").into()
        }
    })));
    core.init();
    let wakes = Arc::new(AtomicUsize::new(0));
    core.set_waker({
        let wakes = wakes.clone();
        move || {
            wakes.fetch_add(1, Ordering::SeqCst);
        }
    });
    let before = wakes.load(Ordering::SeqCst);
    core.wake();
    let first = polled.get();
    assert!(first < 4096, "{first} polls in one turn");
    assert!(core.has_posted_work());
    assert!(wakes.load(Ordering::SeqCst) > before, "no rewake asked for");
    core.wake();
    assert!(polled.get() > first, "the next wake did not continue");
    let mut turns = 0;
    while core.has_posted_work() {
        core.wake();
        turns += 1;
        assert!(turns < 4096);
    }
    assert_eq!(polled.get(), 4096);
}

/// Item 12: a surface that stops listening for keys stops taking focus.
#[test]
fn a_surface_that_stops_listening_for_keys_gives_up_focus() {
    let id = NodeId(1);
    let mut ui = Ui::new();
    ui.apply(&[
        Op::CreateNode {
            id,
            kind: NodeKind::Surface,
        },
        Op::Listen {
            id,
            events: EventMask::KEY_DOWN,
        },
        Op::OpenWindow {
            window: WindowId(1),
            options: WindowOptions::new(""),
            root: id,
        },
    ])
    .unwrap();
    ui.take_mutations();
    ui.apply(&[Op::Listen {
        id,
        events: EventMask::NONE,
    }])
    .unwrap();
    assert!(ui.take_mutations().iter().any(|m| matches!(
        m,
        Mutation::SetProp {
            prop: Prop::Focusable(false),
            ..
        }
    )));
}

/// Item 12: an explicit focusable setting outlives listener changes.
#[test]
fn an_explicit_focusable_setting_survives_listener_changes() {
    let id = NodeId(1);
    let mut ui = Ui::new();
    ui.apply(&[
        Op::CreateNode {
            id,
            kind: NodeKind::Surface,
        },
        Op::SetProp {
            id,
            prop: Prop::Focusable(true),
        },
        Op::OpenWindow {
            window: WindowId(1),
            options: WindowOptions::new(""),
            root: id,
        },
    ])
    .unwrap();
    ui.take_mutations();
    for events in [EventMask::KEY_DOWN, EventMask::NONE] {
        ui.apply(&[Op::Listen { id, events }]).unwrap();
        let batch = ui.take_mutations();
        assert!(
            !batch.iter().any(|m| matches!(
                m,
                Mutation::SetProp {
                    prop: Prop::Focusable(false),
                    ..
                }
            )),
            "{events:?}: {batch:?}"
        );
    }
}

/// Item 7: a timer that outlives its window no longer runs in that
/// window's context.
#[test]
fn a_surviving_timer_cannot_target_its_closed_window() {
    let (scope, ()) = create_scope(|| {});
    let core = UiCore::new(
        App::new()
            .window(Window::new("one", move || {
                run_in_scope(scope, || {
                    interval(10, || {
                        let _ = runtime::try_set_window_appearance(WindowAppearance::Dark);
                    })
                    .detach()
                });
                Text::new("one").into()
            }))
            .window(Window::new("two", || Text::new("two").into())),
    );
    let timer = core
        .init()
        .into_iter()
        .find_map(|m| match m {
            Mutation::StartTimer { id, .. } => Some(id),
            _ => None,
        })
        .unwrap();
    core.handle_event(Event::WindowCloseRequested {
        window: WindowId(1),
    });
    let batch = core.handle_event(Event::Tick { id: timer });
    dispose_scope(scope);
    assert!(
        !batch.iter().any(|m| matches!(
            m,
            Mutation::SetWindowAppearance {
                window: WindowId(1),
                ..
            }
        )),
        "{batch:?}"
    );
}

/// Item 10: a post racing the last core's drop either lands before the
/// queue closes (and is dropped with it) or is refused; nothing is left
/// stranded in a closed queue.
#[test]
fn a_post_racing_the_close_is_never_stranded() {
    struct Token(Arc<AtomicUsize>);
    impl Drop for Token {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    for _ in 0..500 {
        let core = UiCore::new(App::new());
        let dropped = Arc::new(AtomicUsize::new(0));
        let start = Arc::new(std::sync::Barrier::new(5));
        let posters: Vec<_> = (0..4)
            .map(|_| {
                let handle = core.handle();
                let dropped = dropped.clone();
                let start = start.clone();
                std::thread::spawn(move || {
                    start.wait();
                    let mut accepted = 0;
                    while handle
                        .run_on_ui({
                            let token = Token(dropped.clone());
                            move || drop(token)
                        })
                        .is_ok()
                    {
                        accepted += 1;
                    }
                    (handle, accepted)
                })
            })
            .collect();
        start.wait();
        drop(core);
        let results: Vec<_> = posters.into_iter().map(|p| p.join().unwrap()).collect();
        // Every accepted closure was dropped by the close, and each poster's
        // one refused closure by `run_on_ui`, while the handles still live.
        let accepted: usize = results.iter().map(|(_, n)| n).sum();
        assert_eq!(dropped.load(Ordering::SeqCst), accepted + results.len());
        assert!(results.iter().all(|(h, _)| !h.is_open()));
    }
}

/// Item 15: the `try_` hooks return errors outside a window build.
#[test]
fn the_try_hooks_refuse_outside_a_window() {
    assert!(matches!(
        runtime::try_use_window_size(),
        Err(ContextError::NoWindow)
    ));
    assert!(matches!(
        runtime::try_use_appearance(),
        Err(ContextError::NoWindow)
    ));
    assert!(matches!(
        runtime::try_use_appearance_setter(),
        Err(ContextError::NoWindow)
    ));
}
