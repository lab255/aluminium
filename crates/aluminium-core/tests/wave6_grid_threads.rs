//! The cell grid's threads (`WAVE6.md` §6.2, §6.7, §6.9): writers on
//! other threads against a UI that resizes and draws, through the headless
//! backend.

use aluminium_core::cells::{CellGridHandle, GridSize};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::prelude::*;
use aluminium_core::protocol::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const W: WindowId = WindowId(1);

fn grid_ui(
    handle: &CellGridHandle,
    size: GridSize,
    inputs: Rc<RefCell<Vec<CellInput>>>,
) -> HeadlessUi {
    let handle = handle.clone();
    let mut ui = HeadlessUi::new(
        App::new().window(
            Window::new("t", move || {
                let inputs = inputs.clone();
                CellGrid::new(&handle)
                    .size(size)
                    .on_input(move |i| inputs.borrow_mut().push(i))
                    .into()
            })
            .size(800.0, 600.0),
        ),
    );
    ui.flush();
    ui
}

/// A line one writer wrote: one character, then blanks.
fn torn(line: &str) -> bool {
    let line = line.trim_end();
    let mut chars = line.chars();
    match chars.next() {
        Some(first) => chars.any(|c| c != first),
        None => false,
    }
}

/// §6.9 "Threads": 4 writers and a resizing window for 10 seconds, with no
/// torn line. Each writer fills whole lines with its own character.
#[test]
fn four_writers_and_a_resizing_window_never_tear_a_line() {
    let handle = CellGridHandle::new();
    let mut ui = grid_ui(&handle, GridSize::Fit, Rc::default());
    let id = ui.only(WidgetKind::CellGrid);
    let stop = Arc::new(AtomicBool::new(false));
    let updates = Arc::new(AtomicU64::new(0));
    let writers: Vec<_> = ['a', 'b', 'c', 'd']
        .into_iter()
        .enumerate()
        .map(|(n, ch)| {
            let sender = handle.sender();
            let (stop, updates) = (stop.clone(), updates.clone());
            std::thread::spawn(move || {
                let mut seed = n as u64 * 7919 + 1;
                while !stop.load(Ordering::Relaxed) {
                    sender.update(|f| {
                        let size = f.size();
                        seed ^= seed << 13;
                        seed ^= seed >> 7;
                        seed ^= seed << 17;
                        let row = (seed % size.rows as u64) as u16;
                        if seed.is_multiple_of(5) {
                            f.scroll(0..size.rows, 1);
                        }
                        f.put(
                            row,
                            0,
                            &ch.to_string().repeat(size.columns as usize),
                            CellStyle::new(),
                        );
                    });
                    updates.fetch_add(1, Ordering::Relaxed);
                }
            })
        })
        .collect();
    let started = Instant::now();
    let mut frames = 0u64;
    let mut checked_rows = 0u64;
    while started.elapsed() < Duration::from_secs(10) {
        // The window resizes every few frames.
        if frames.is_multiple_of(3) {
            let w = 300.0 + (frames * 37 % 500) as f32;
            let h = 200.0 + (frames * 53 % 400) as f32;
            ui.resize(W, w, h);
        }
        ui.advance_timers(16);
        ui.flush();
        frames += 1;
        for row in ui.grid(id).state.viewport.rows_text() {
            assert!(!torn(&row), "frame {frames}: torn line {row:?}");
            checked_rows += 1;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    stop.store(true, Ordering::Relaxed);
    for writer in writers {
        writer.join().unwrap();
    }
    ui.advance_timers(16);
    ui.flush();
    // The history too.
    let text = handle.text();
    for (line, l) in text.lines() {
        assert!(!torn(&l.text), "history line {line}: {:?}", l.text);
    }
    assert!(updates.load(Ordering::Relaxed) > 1_000, "the writers ran");
    eprintln!(
        "threads: {frames} frames, {checked_rows} rows checked, {} updates",
        updates.load(Ordering::Relaxed)
    );
}

/// §6.7's fast writer, as far as a test can hold it: a writer as fast as
/// it can go on another thread (whatever rate this build and machine give,
/// printed; not the 20 million cells a second of §6.7, which a debug build
/// on a loaded host is far from), and frames counted, not timed. Per
/// frame it asserts what §6.7 gates: at most one `UpdateCells` a frame,
/// never two frames in a row without one, a key press handled within two
/// frames, and the frame number the writer puts in the corner changing in
/// at least 25 of every 60 frames (25 times a second at 60 Hz). The
/// wall-clock figures (the writer's rate, the corner's changes a second
/// of real time) are printed for the PR, not asserted.
#[test]
fn a_fast_writer_gets_one_patch_a_frame_and_keys_still_get_through() {
    let handle = CellGridHandle::new();
    let inputs: Rc<RefCell<Vec<CellInput>>> = Rc::default();
    let size = GridSize::Fixed {
        columns: 200,
        rows: 60,
    };
    let mut ui = grid_ui(&handle, size, inputs.clone());
    let id = ui.only(WidgetKind::CellGrid);
    ui.focus(id);
    let stop = Arc::new(AtomicBool::new(false));
    let cells = Arc::new(AtomicU64::new(0));
    let writer = {
        let sender = handle.sender();
        let (stop, cells) = (stop.clone(), cells.clone());
        std::thread::spawn(move || {
            let mut frame = 0u64;
            let lines: Vec<String> = (0..16)
                .map(|n| format!("{:0>200}", n).chars().take(200).collect())
                .collect();
            let styles: Vec<CellStyle> = (0..16u8)
                .map(|n| CellStyle::new().foreground(CellColor::Indexed(n)))
                .collect();
            while !stop.load(Ordering::Relaxed) {
                frame += 1;
                sender.update(|f| {
                    for row in 0..60u16 {
                        let n = (frame as usize + row as usize) % 16;
                        f.put(row, 0, &lines[n], styles[n]);
                    }
                    f.put(0, 0, &format!("{frame:>8}"), CellStyle::new());
                });
                cells.fetch_add(200 * 60, Ordering::Relaxed);
            }
        })
    };
    let started = Instant::now();
    let mut revisions = Vec::new();
    let mut corners = Vec::new();
    let mut key_at = None;
    // Counted in frames, not wall time: a loaded machine stretches a
    // 16 ms sleep to 100 ms and more.
    let frames = 120u32;
    for frame in 0..frames {
        if frame == 30 {
            ui.press_key(W, Key::ArrowUp, Modifiers::NONE);
            key_at = Some((frame, inputs.borrow().len()));
        }
        ui.advance_timers(16);
        ui.flush();
        let v = &ui.grid(id).state.viewport;
        revisions.push(v.revision.unwrap_or(0));
        corners.push(v.row_text(0).chars().take(8).collect::<String>());
        // The writer runs between frames: wait for one whole update after
        // this frame, so a loaded machine (a debug build's update takes
        // about a frame) cannot starve a frame of anything to send.
        let seen = cells.load(Ordering::Relaxed);
        let waited = Instant::now();
        while cells.load(Ordering::Relaxed) == seen && waited.elapsed() < Duration::from_millis(500)
        {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    let elapsed = started.elapsed();
    stop.store(true, Ordering::Relaxed);
    writer.join().unwrap();
    let rate = cells.load(Ordering::Relaxed) as f64 / elapsed.as_secs_f64();
    // At most one patch a frame (a snapshot keeps its revision), and never
    // two frames in a row without one.
    let steps: Vec<u64> = revisions.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(
        steps.iter().all(|&s| s <= 1),
        "more than one a frame: {steps:?}"
    );
    let empty_pairs = steps.windows(2).filter(|w| w[0] == 0 && w[1] == 0).count();
    assert_eq!(
        empty_pairs, 0,
        "two frames in a row without a patch: {steps:?}"
    );
    // The key went to the program at once: within the frame it was
    // pressed in, well within two.
    let (_, before) = key_at.expect("pressed");
    assert_eq!(
        inputs.borrow().get(before - 1),
        Some(&CellInput::Key {
            key: Key::ArrowUp,
            modifiers: Modifiers::NONE
        })
    );
    // The corner's frame number changes at least 25 times a second: at
    // 60 frames a second, in at least 25 of every 60 frames.
    let changes = corners.windows(2).filter(|w| w[0] != w[1]).count() as f64;
    let per_60_frames = changes * 60.0 / (frames - 1) as f64;
    eprintln!(
        "fast writer: {:.2} M cells/s of real time over {elapsed:?} ({:.1} corner changes a \
         second of it); {changes} corner changes in {frames} frames ({per_60_frames:.1} in \
         every 60)",
        rate / 1e6,
        changes / elapsed.as_secs_f64(),
    );
    assert!(
        per_60_frames >= 25.0,
        "{per_60_frames:.1} corner changes in every 60 frames"
    );
}

/// Headless without timers: each pump comes from a wake.
fn untimed_ui(handle: &CellGridHandle, size: GridSize) -> HeadlessUi {
    let mut caps = aluminium_core::headless::headless_capabilities();
    caps.timers = false;
    let handle = handle.clone();
    let mut ui = HeadlessUi::with_capabilities(
        App::new().window(
            Window::new("t", move || {
                CellGrid::new(&handle).size(size).on_input(|_| {}).into()
            })
            .size(800.0, 600.0),
        ),
        caps,
    );
    ui.flush();
    ui
}

/// A writer that takes the lock and holds it until told: returns once it
/// holds it, with the sender of its release.
fn hold_lock(
    handle: &CellGridHandle,
    then: &'static str,
) -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>) {
    let (locked, is_locked) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let sender = handle.sender();
    let writer = std::thread::spawn(move || {
        sender.update(|f| {
            locked.send(()).unwrap();
            let _ = released.recv();
            f.put(0, 0, then, CellStyle::new());
        });
    });
    is_locked.recv().unwrap();
    (release, writer)
}

/// Mounting a grid whose fixed size the screen already has takes no lock,
/// so a writer holding it does not hold up the UI.
#[test]
fn mounting_a_grid_of_the_screens_size_does_not_wait_for_a_writer() {
    let handle = CellGridHandle::new();
    let size = handle.size();
    let (release, writer) = hold_lock(&handle, "late");
    // Let go after two seconds whatever happens, so a UI that waits for
    // the lock fails here instead of hanging.
    let watchdog = {
        let release = release.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            let _ = release.send(());
        })
    };
    let started = Instant::now();
    let ui = untimed_ui(
        &handle,
        GridSize::Fixed {
            columns: size.columns,
            rows: size.rows,
        },
    );
    let took = started.elapsed();
    let _ = release.send(());
    writer.join().unwrap();
    watchdog.join().unwrap();
    drop(ui);
    assert!(
        took < Duration::from_secs(1),
        "mounting waited {took:?} for the writer"
    );
}

/// With no frame timer, a pump that finds the lock held must still be
/// followed by one once the writer lets go.
#[test]
fn a_pump_that_finds_the_lock_held_runs_again_after_the_writer() {
    let handle = CellGridHandle::new();
    let mut ui = untimed_ui(
        &handle,
        GridSize::Fixed {
            columns: 20,
            rows: 2,
        },
    );
    let id = ui.only(WidgetKind::CellGrid);
    let row0 = |ui: &HeadlessUi| {
        ui.grid(id).state.viewport.rows_text()[0]
            .trim_end()
            .to_string()
    };
    // A first write posts a wake; a second writer takes the lock before
    // the UI runs it.
    handle.sender().update(|f| {
        f.put(0, 0, "first", CellStyle::new());
    });
    let (release, writer) = hold_lock(&handle, "second");
    ui.flush();
    release.send(()).unwrap();
    writer.join().unwrap();
    for _ in 0..3 {
        ui.flush();
    }
    assert_eq!(row0(&ui), "second");
    // And when the writer let go before the UI unscheduled.
    let (release, writer) = hold_lock(&handle, "latest");
    release.send(()).unwrap();
    writer.join().unwrap();
    for _ in 0..3 {
        ui.flush();
    }
    assert_eq!(row0(&ui), "latest");
}

/// A write made while a pump runs its callbacks (here `on_resize`, through
/// the sender) is not lost without timers: the pump's wake is still
/// marked as posted then, so the writer posts nothing, and the grid must
/// look again once it unmarks it.
#[test]
fn a_write_from_a_pumps_callback_is_shown_without_timers() {
    let handle = CellGridHandle::new();
    let mut caps = aluminium_core::headless::headless_capabilities();
    caps.timers = false;
    let mut ui = {
        let handle = handle.clone();
        HeadlessUi::with_capabilities(
            App::new().window(
                Window::new("t", move || {
                    let sender = handle.sender();
                    CellGrid::new(&handle)
                        .on_input(|_| {})
                        .on_resize(move |_| {
                            sender.update(|f| {
                                f.put(0, 0, "callback", CellStyle::new());
                            });
                        })
                        .into()
                })
                .size(800.0, 600.0),
            ),
            caps,
        )
    };
    for _ in 0..4 {
        ui.flush();
    }
    let id = ui.only(WidgetKind::CellGrid);
    assert!(
        ui.grid(id).state.viewport.rows_text()[0].starts_with("callback"),
        "{:?}",
        ui.grid(id).state.viewport.rows_text()[0]
    );
}
