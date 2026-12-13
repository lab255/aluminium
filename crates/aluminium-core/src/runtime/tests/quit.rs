//! A platform-initiated termination (`Event::QuitRequested`: the Dock's
//! Quit, logout, a GTK application asked to quit) when no window is open.
//! Under `quit_on_last_window_closed(false)` zero windows is a running
//! state, and the platform's quit must still end it with `Quit`.

use crate::prelude::*;
use crate::protocol::{Event, Mutation, WindowId};
use crate::runtime::tree::{AppEvent, NodeId, NodeKind, Op, WindowEventKind, WindowOptions};
use crate::runtime::{on_close_requested, CloseDecision, UiCore};
use std::cell::Cell;
use std::rc::Rc;

fn quits(batch: &[Mutation]) -> bool {
    batch.last() == Some(&Mutation::Quit)
}

fn kept_alive(refuse: Rc<Cell<bool>>) -> App {
    App::new()
        .quit_on_last_window_closed(false)
        .window(Window::new("main", move || {
            let refuse = refuse.clone();
            on_close_requested(move || {
                if refuse.get() {
                    CloseDecision::Cancel
                } else {
                    CloseDecision::Close
                }
            });
            Text::new("main").into()
        }))
}

#[test]
fn a_platform_quit_with_no_window_open_quits() {
    let core = UiCore::new(kept_alive(Rc::default()));
    core.init();
    let closed = core.handle_event(Event::WindowCloseRequested {
        window: WindowId(1),
    });
    assert!(
        closed.contains(&Mutation::CloseWindow {
            window: WindowId(1)
        }),
        "{closed:?}"
    );
    assert!(!quits(&closed), "the policy keeps the app running");
    // Still running with zero windows: an unrelated event changes nothing.
    assert!(core.handle_event(Event::Wake).is_empty());

    assert_eq!(
        core.handle_event(Event::QuitRequested),
        vec![Mutation::Quit]
    );
    assert!(core.handle_event(Event::QuitRequested).is_empty(), "once");
}

#[test]
fn an_app_with_no_windows_at_all_quits_on_a_platform_quit() {
    let core = UiCore::new(App::new().quit_on_last_window_closed(false));
    core.init();
    assert_eq!(
        core.handle_event(Event::QuitRequested),
        vec![Mutation::Quit]
    );
}

#[test]
fn a_close_veto_still_refuses_a_platform_quit_while_a_window_is_open() {
    let refuse = Rc::new(Cell::new(true));
    let core = UiCore::new(kept_alive(refuse.clone()));
    core.init();
    let refused = core.handle_event(Event::QuitRequested);
    assert!(!quits(&refused), "{refused:?}");
    refuse.set(false);
    let batch = core.handle_event(Event::QuitRequested);
    assert!(
        batch.contains(&Mutation::CloseWindow {
            window: WindowId(1)
        }),
        "{batch:?}"
    );
    assert!(quits(&batch), "{batch:?}");
}

#[test]
fn an_ops_client_with_no_window_open_quits_on_a_platform_quit() {
    let core = UiCore::new(App::new().quit_on_last_window_closed(false));
    core.init();
    core.apply_ops(&[
        Op::CreateNode {
            id: NodeId(1),
            kind: NodeKind::Column,
        },
        Op::OpenWindow {
            window: WindowId(1),
            options: WindowOptions::new("client"),
            root: NodeId(1),
        },
    ])
    .unwrap();
    core.flush();

    // With its window open, the client is asked first, and keeping the
    // window open refuses the quit.
    let asked = core.handle_event(Event::QuitRequested);
    assert!(!quits(&asked), "{asked:?}");
    assert!(core.take_app_events().contains(&AppEvent::Window {
        window: WindowId(1),
        kind: WindowEventKind::CloseRequested,
    }));
    assert!(!quits(&core.flush()), "the client kept its window");

    core.apply_ops(&[Op::CloseWindow {
        window: WindowId(1),
    }])
    .unwrap();
    let closed = core.flush();
    assert!(!quits(&closed), "the policy keeps the app running");
    assert_eq!(
        core.handle_event(Event::QuitRequested),
        vec![Mutation::Quit]
    );
}

#[test]
fn request_quit_from_another_thread_with_no_window_open_quits() {
    let core = UiCore::new(App::new().quit_on_last_window_closed(false));
    core.init();
    let handle = core.handle();
    std::thread::spawn(move || handle.request_quit().unwrap())
        .join()
        .unwrap();
    assert_eq!(core.handle_event(Event::Wake), vec![Mutation::Quit]);
}
