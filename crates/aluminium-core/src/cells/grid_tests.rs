//! The sender's lock rule (`WAVE6.md` §6.2): a writer that finds the UI
//! waiting lets it go first.

use super::*;
use std::sync::mpsc;

#[test]
fn a_writer_lets_a_waiting_ui_go_first() {
    let handle = CellGridHandle::new();
    let shared = handle.0.shared.clone();
    // The UI found the lock held and left the flag.
    shared.ui_waiting.store(true, Ordering::Release);
    let (wrote, written) = mpsc::channel();
    let sender = handle.sender();
    let started = Instant::now();
    let writer = std::thread::spawn(move || {
        sender.update(|f| {
            f.put(0, 0, "x", CellStyle::new());
        });
        wrote.send(Instant::now()).unwrap();
    });
    std::thread::sleep(Duration::from_millis(30));
    // The UI takes its turn.
    let ui_turn = Instant::now();
    shared.ui_done();
    let at = written.recv().unwrap();
    // The write waited for the UI's turn, or, if this thread's 30 ms ran
    // past it on a loaded machine, for the writer's own deadline: never
    // less than both.
    let deadline = started + WRITER_WAIT;
    assert!(
        at >= ui_turn.min(deadline),
        "the writer went first: {:?} after it started, the UI's turn at {:?}",
        at - started,
        ui_turn - started
    );
    writer.join().unwrap();
}

#[test]
fn a_writer_does_not_wait_for_a_ui_that_never_comes() {
    let handle = CellGridHandle::new();
    handle.0.shared.ui_waiting.store(true, Ordering::Release);
    let started = Instant::now();
    handle.sender().update(|f| {
        f.put(0, 0, "x", CellStyle::new());
    });
    let waited = started.elapsed();
    assert!(
        waited >= WRITER_WAIT && waited < WRITER_WAIT * 5,
        "{waited:?}"
    );
}

#[test]
fn writes_before_the_first_mount_wait_in_the_screen() {
    let handle = CellGridHandle::new();
    handle.sender().update(|f| {
        f.put(0, 0, "early", CellStyle::new());
    });
    assert!(!handle.0.shared.link().scheduled, "nothing posted");
    assert_eq!(handle.0.shared.lock().row(0).unwrap().text(), "early");
}

/// The focus handle the core owns must not own the core back.
#[test]
fn dropping_the_handle_frees_the_grid() {
    let handle = CellGridHandle::new();
    let core = Rc::downgrade(&handle.0);
    drop(handle);
    assert!(core.upgrade().is_none(), "the grid outlived its handle");
}

/// Nor after it has been mounted and its window closed.
#[test]
fn a_grid_whose_window_closed_is_freed_with_its_handle() {
    use crate::headless::HeadlessUi;
    use crate::prelude::*;
    let handle = CellGridHandle::new();
    let core = Rc::downgrade(&handle.0);
    {
        let h = handle.clone();
        let ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
            CellGrid::new(&h).on_input(|_| {}).into()
        })));
        handle.sender().update(|f| {
            f.put(0, 0, "kept", CellStyle::new());
        });
        drop(ui);
    }
    drop(handle);
    assert!(
        core.upgrade().is_none(),
        "the grid outlived its window and handle"
    );
}

/// What was typed is kept to tell an echo from output that is read out:
/// with announcements off, not at all; on, for no longer than an echo.
#[test]
fn typed_text_is_kept_only_while_announcements_need_it() {
    use crate::headless::HeadlessUi;
    use crate::prelude::*;
    use crate::protocol::WidgetKind;
    for announce in [Announce::Off, Announce::Output] {
        let handle = CellGridHandle::new();
        let h = handle.clone();
        let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
            CellGrid::new(&h).announce(announce).on_input(|_| {}).into()
        })));
        let id = ui.only(WidgetKind::CellGrid);
        for _ in 0..64 {
            ui.type_cells(id, "x");
        }
        let kept = handle.0.st.borrow().typed.len();
        match announce {
            Announce::Off => assert_eq!(kept, 0),
            _ => assert_eq!(kept, 64),
        }
        if announce == Announce::Output {
            // Older than an echo: dropped by the next keystroke.
            for (at, _) in handle.0.st.borrow_mut().typed.iter_mut() {
                *at -= ECHO * 2;
            }
            ui.type_cells(id, "y");
            assert_eq!(handle.0.st.borrow().typed.len(), 1);
        }
    }
}

/// Announcing new lines reads only those lines: output that scrolls
/// straight into the history makes no block of history text, which would
/// stay alive as long as the block (§6.7's memory gate). Which lines are
/// read out depends on the time, so kept blocks made memory vary.
#[test]
fn announcing_history_lines_makes_no_block_of_text() {
    use crate::headless::HeadlessUi;
    use crate::prelude::*;
    use crate::protocol::CellStyle;
    let handle = CellGridHandle::new();
    let h = handle.clone();
    let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
        CellGrid::new(&h).announce(Announce::Output).into()
    })));
    let rows = handle.size().rows;
    handle.sender().update(|f| {
        for n in 0..600 {
            f.put(rows - 1, 0, &format!("line {n}"), CellStyle::new());
            f.scroll(0..rows, 1);
        }
    });
    ui.flush();
    ui.advance_timers(16);
    ui.flush();
    let spoken: Vec<&str> = ui
        .chrome
        .announcements
        .iter()
        .map(|(_, a)| a.as_str())
        .collect();
    let spoken = spoken.join("\n");
    assert!(spoken.contains("line 0"), "announced: {spoken:?}");
    assert_eq!(handle.text().made_blocks(), 0);
}

/// A handle has one live view: a second claim is refused until the live
/// one is released, a waiter's release only leaves the queue, and the
/// warning is once per handle (Astra r5, r6).
#[test]
fn a_handle_has_one_live_view_and_warns_once_per_handle() {
    let core = CellGridHandle::new().0;
    let first = core.new_view();
    assert!(core.claim_view(first), "the first view binds");
    let second = core.new_view();
    assert!(!core.claim_view(second), "a second is refused");
    assert!(core.warn_waiting(), "the first warning is printed");
    assert!(!core.warn_waiting(), "only once per handle");
    core.release_view(second);
    let third = core.new_view();
    assert!(
        !core.claim_view(third),
        "a waiter's release is not the live one's"
    );
    core.release_view(first);
    assert!(core.claim_view(third), "binds once the live one is gone");
    let other = CellGridHandle::new().0;
    let view = other.new_view();
    other.claim_view(view);
    assert!(!other.claim_view(other.new_view()));
    assert!(other.warn_waiting(), "another handle warns for itself");
}
