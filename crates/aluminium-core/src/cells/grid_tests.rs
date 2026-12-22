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
    let writer = std::thread::spawn(move || {
        sender.update(|f| {
            f.put(0, 0, "x", CellStyle::new());
        });
        wrote.send(Instant::now()).unwrap();
    });
    std::thread::sleep(Duration::from_millis(30));
    assert!(written.try_recv().is_err(), "the writer went first");
    // The UI takes its turn.
    let ui_turn = Instant::now();
    shared.ui_done();
    let at = written.recv().unwrap();
    assert!(at >= ui_turn);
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
