//! Window lifecycle: windows opened at run time, close vetoes, the
//! quit-on-last-close policy, and timers that carry their window (M8).

use crate::headless::HeadlessUi;
use crate::prelude::*;
use crate::protocol::{Appearance, WindowId};
use crate::runtime::{
    on_close_requested, open_window, quit, quit_on_last_window_closed, CloseDecision, WindowHandle,
};
use crate::IntervalHandle;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn open_ids(ui: &HeadlessUi) -> Vec<WindowId> {
    let mut ids: Vec<WindowId> = ui
        .windows
        .iter()
        .filter(|(_, w)| w.open)
        .map(|(id, _)| *id)
        .collect();
    ids.sort();
    ids
}

/// A second window, opened by the first window's "open" button. Its own
/// "close me" button closes it from its own handler; it vetoes user close
/// requests while `veto` is set.
fn app(veto: Rc<Cell<bool>>, policy_quits: bool) -> App {
    App::new().window(Window::new("main", move || {
        quit_on_last_window_closed(policy_quits);
        let veto = veto.clone();
        let clicks = signal(0);
        Column::new()
            .child(Button::new("open").on_click(move || {
                let veto = veto.clone();
                open_window(
                    Window::new("second", move || {
                        let veto = veto.clone();
                        on_close_requested(move || {
                            if veto.get() {
                                CloseDecision::Cancel
                            } else {
                                CloseDecision::Close
                            }
                        });
                        let this = WindowHandle::current().expect("building a window");
                        Column::new()
                            .child(Text::new("in second"))
                            .child(Button::new("close me").on_click(move || {
                                this.close();
                                // Still running after asking to close.
                                assert!(!this.is_open());
                            }))
                            .into()
                    })
                    .size(300.0, 200.0),
                );
            }))
            .child(Button::new("count").on_click(move || clicks.update(|n| *n += 1)))
            .child(Text::dynamic(move || format!("clicks {}", clicks.get())))
            .into()
    }))
}

#[test]
fn a_window_opened_from_a_click_handler_mounts_and_lays_out() {
    let mut ui = HeadlessUi::new(app(Rc::default(), true));
    assert_eq!(open_ids(&ui), [WindowId(1)]);
    ui.click("open");
    assert_eq!(open_ids(&ui), [WindowId(1), WindowId(2)]);
    let label = ui.find_by_text("in second").expect("mounted");
    assert_eq!(ui.window_of(label), WindowId(2));
    let frame = ui.widget(label).frame;
    assert!(
        frame.width > 0.0 && frame.height > 0.0,
        "laid out: {frame:?}"
    );
    // The new window resizes and lays out like any other.
    let button = ui.find_by_text("close me").unwrap();
    let before = ui.widget(button).frame;
    ui.resize(WindowId(2), 600.0, 200.0);
    assert_ne!(ui.widget(button).frame.width, before.width);
    // A second open gets a fresh id; ids are never reused.
    ui.click("open");
    assert_eq!(open_ids(&ui), [WindowId(1), WindowId(2), WindowId(3)]);
}

#[test]
fn a_close_request_answered_with_cancel_leaves_the_window_open() {
    let veto = Rc::new(Cell::new(true));
    let mut ui = HeadlessUi::new(app(veto.clone(), true));
    ui.click("open");
    ui.request_close(WindowId(2));
    assert_eq!(open_ids(&ui), [WindowId(1), WindowId(2)]);
    assert!(ui.has_text("in second"));
    veto.set(false);
    ui.request_close(WindowId(2));
    assert_eq!(open_ids(&ui), [WindowId(1)]);
    assert!(!ui.has_text("in second"));
    assert!(!ui.is_quit());
}

#[test]
fn a_window_can_close_itself_from_its_own_handler() {
    let mut ui = HeadlessUi::new(app(Rc::new(Cell::new(true)), true));
    ui.click("open");
    // `close()` skips the close handler, which would veto.
    ui.click("close me");
    assert_eq!(open_ids(&ui), [WindowId(1)]);
    assert!(!ui.has_text("in second"));
    ui.click("count");
    assert!(ui.has_text("clicks 1"));
}

#[test]
fn with_the_policy_off_closing_the_last_window_does_not_quit() {
    let mut ui = HeadlessUi::new(app(Rc::default(), false));
    ui.click("open");
    ui.request_close(WindowId(1));
    ui.request_close(WindowId(2));
    assert!(open_ids(&ui).is_empty());
    assert!(!ui.is_quit(), "the policy is off");

    // With the default policy, it quits.
    let mut ui = HeadlessUi::new(app(Rc::default(), true));
    ui.click("open");
    ui.request_close(WindowId(1));
    assert!(!ui.is_quit(), "one window is still open");
    ui.request_close(WindowId(2));
    assert!(ui.is_quit());
}

#[test]
fn quit_ends_the_batch_with_quit() {
    let mut ui = HeadlessUi::new(App::new().window(Window::new("q", || {
        Button::new("quit").on_click(quit).into()
    })));
    ui.click("quit");
    assert!(ui.is_quit());
}

/// M8: a tick runs with the window that registered its timer current, so
/// window-scoped APIs work from it; and a closed window's timers stop, even
/// one whose handle outlived the window's scope.
#[test]
fn timers_tick_in_their_window_and_stop_when_it_closes() {
    let ticks = Rc::new(Cell::new(0));
    let kept: Rc<RefCell<Vec<IntervalHandle>>> = Rc::default();
    let app = {
        let (ticks, kept) = (ticks.clone(), kept.clone());
        App::new()
            .window(Window::new("main", || Text::new("main").into()))
            .window(Window::new("timed", move || {
                let (ticks, kept) = (ticks.clone(), kept.clone());
                // Registered in a handler, where no scope owns it; the
                // handle is kept outside the window.
                Button::new("start")
                    .on_click(move || {
                        let ticks = ticks.clone();
                        kept.borrow_mut().push(interval(100, move || {
                            ticks.set(ticks.get() + 1);
                            set_window_appearance(WindowAppearance::Dark);
                        }));
                    })
                    .into()
            }))
    };
    let mut ui = HeadlessUi::new(app);
    ui.click("start");
    ui.advance_timers(100);
    assert_eq!(ticks.get(), 1);
    assert_eq!(
        ui.windows[&WindowId(2)].effective_appearance,
        Appearance::Dark,
        "the tick targeted its own window"
    );
    assert_eq!(
        ui.windows[&WindowId(1)].effective_appearance,
        Appearance::Light
    );
    ui.request_close(WindowId(2));
    ui.advance_timers(500);
    assert_eq!(ticks.get(), 1, "the closed window's timer stopped");
    // Cancelling the stale handle later emits nothing more.
    for handle in kept.borrow_mut().drain(..) {
        handle.cancel();
    }
    ui.flush();
}

/// The `try_` forms of the window-scoped entry points report a missing
/// build context instead of panicking.
#[test]
fn window_scoped_calls_outside_a_window_return_errors() {
    use crate::runtime::{
        try_interval, try_open_file_dialog, try_open_window, try_save_file_dialog,
        try_set_window_appearance, ContextError, OpenWindowError, TimerError,
    };
    assert_eq!(
        try_set_window_appearance(WindowAppearance::Dark),
        Err(ContextError::NoWindow)
    );
    assert_eq!(
        try_open_file_dialog(FileDialogOptions::default(), |_| {}),
        Err(ContextError::NoWindow)
    );
    assert_eq!(
        try_save_file_dialog(FileDialogOptions::default(), |_| {}),
        Err(ContextError::NoWindow)
    );
    assert_eq!(try_interval(10, || {}).err(), Some(TimerError::NoCore));
    assert_eq!(
        try_open_window(Window::new("x", || Text::new("x").into())).err(),
        Some(OpenWindowError::NoCore)
    );
    assert!(WindowHandle::current().is_none());
    // Inside a handler they work.
    let ok = Rc::new(Cell::new(false));
    let mut ui = HeadlessUi::new(App::new().window(Window::new("w", {
        let ok = ok.clone();
        move || {
            let ok = ok.clone();
            Button::new("go")
                .on_click(move || {
                    let zero = try_interval(0, || {}).err();
                    ok.set(
                        try_set_window_appearance(WindowAppearance::Dark).is_ok()
                            && zero == Some(TimerError::ZeroDuration),
                    );
                })
                .into()
        }
    })));
    ui.click("go");
    assert!(ok.get());
}

/// Effects keep the core's state alive until the thread's locals are
/// destroyed, so the core must not own the app: an embedder's teardown
/// lives in the app's builders and must run when the last `UiCore` drops,
/// while thread locals still work (`alu`'s JS timer teardown aborted the
/// process when it ran during thread-local destruction).
#[test]
fn dropping_the_last_core_drops_its_app_while_effects_live() {
    struct Teardown(Rc<Cell<bool>>);
    impl Drop for Teardown {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }
    let dropped = Rc::new(Cell::new(false));
    let teardown = Teardown(dropped.clone());
    let core = crate::UiCore::new(App::new().window(Window::new("main", move || {
        let _owned = &teardown;
        let n = signal(0);
        Column::new()
            .child(Dyn::new(move || Text::new(n.get().to_string()).into()))
            .into()
    })));
    core.init();
    // A clone made while building is the only thing that leaks: through
    // the effects, not through the app.
    drop(core);
    assert!(dropped.get(), "the app outlived its last UiCore");
}

/// A timer registered while a window builds but owned by a scope outside
/// that window is app-wide: closing the window leaves it running (`alu`
/// starts top-level JS timers this way).
#[test]
fn a_timer_owned_by_an_outside_scope_outlives_the_window_it_started_in() {
    use crate::reactive::{create_scope, run_in_scope};
    let ticks = Rc::new(Cell::new(0));
    let (app_root, ()) = create_scope(|| ());
    let app = {
        let ticks = ticks.clone();
        App::new()
            .window(Window::new("first", move || {
                let ticks = ticks.clone();
                run_in_scope(app_root, || {
                    interval(10, move || ticks.set(ticks.get() + 1)).detach();
                });
                Text::new("first").into()
            }))
            .window(Window::new("second", || Text::new("second").into()))
    };
    let mut ui = HeadlessUi::new(app);
    ui.request_close(WindowId(1));
    ui.advance_timers(10);
    assert_eq!(ticks.get(), 1, "the app-wide timer kept running");
    crate::reactive::dispose_scope(app_root);
    ui.flush();
    ui.advance_timers(10);
    assert_eq!(ticks.get(), 1, "its scope stopped it");
}
