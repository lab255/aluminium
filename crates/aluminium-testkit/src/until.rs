//! Smoke-testing asynchronous flows headless: pump posted work and timers
//! in wall-clock time until a condition holds or the app goes quiet.
//!
//! A scenario step and [`HeadlessUi::flush`] see only what is already
//! there; a worker thread's result arrives later, through a
//! [`UiHandle`](aluminium_core::UiHandle) post, and an interval ticks only
//! when the clock moves. [`run_until`] and [`run_until_idle`] loop: drain
//! posted work ([`HeadlessUi::flush`]), advance the deterministic timers by
//! the wall time that really passed (so a 100 ms interval ticks about ten
//! times a second, as on a backend), and check.
//!
//! ```
//! use aluminium_core::headless::HeadlessUi;
//! use aluminium_core::prelude::*;
//! use aluminium_testkit::until::run_until;
//! use std::time::Duration;
//!
//! let mut ui = HeadlessUi::new(App::new().window(Window::new("w", || {
//!     Text::new("ready").into()
//! })));
//! run_until(&mut ui, |ui| ui.has_text("ready"), Duration::from_secs(1)).unwrap();
//! ```

use aluminium_core::headless::HeadlessUi;
use std::time::{Duration, Instant};

/// How long each turn of the loop sleeps when nothing is ready yet.
const POLL: Duration = Duration::from_millis(5);

/// How long the tree must stay unchanged for [`run_until_idle`] to call
/// the app idle.
pub const QUIET: Duration = Duration::from_millis(100);

/// The pump: drains posted work and moves the timers by real elapsed time.
struct Pump {
    last: Instant,
    /// Milliseconds of wall time not yet handed to the timers.
    carry: Duration,
}

impl Pump {
    fn new() -> Self {
        Pump {
            last: Instant::now(),
            carry: Duration::ZERO,
        }
    }

    fn turn(&mut self, ui: &mut HeadlessUi) {
        ui.flush();
        let now = Instant::now();
        self.carry += now - self.last;
        self.last = now;
        let ms = self.carry.as_millis() as u64;
        if ms > 0 {
            self.carry -= Duration::from_millis(ms);
            ui.advance_timers(ms);
            // A tick can post work or start timers of its own.
            ui.flush();
        }
    }
}

/// Pump `ui` until `done` holds, for at most `timeout`. Checks once before
/// waiting, so a condition that already holds returns at once.
///
/// # Errors
///
/// When `timeout` passes first, with the texts on screen then, to show
/// how far the flow got.
pub fn run_until(
    ui: &mut HeadlessUi,
    mut done: impl FnMut(&HeadlessUi) -> bool,
    timeout: Duration,
) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    let mut pump = Pump::new();
    loop {
        pump.turn(ui);
        if done(ui) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "not done after {} ms; on screen: {:?}",
                timeout.as_millis(),
                ui.texts()
            ));
        }
        std::thread::sleep(POLL);
    }
}

/// Pump `ui` until it goes quiet: its widget tree unchanged for [`QUIET`]
/// (posted work drained, no timer changing anything), for at most
/// `timeout`.
///
/// Quiet is judged from the tree because the headless reference does not
/// say whether posted work or timers are pending; a worker that is still
/// computing and posts only after a longer pause than [`QUIET`] is
/// invisible to it, so wait for a result with [`run_until`] instead.
///
/// # Errors
///
/// When the tree is still changing at `timeout` (an interval that updates
/// the screen never goes quiet).
pub fn run_until_idle(ui: &mut HeadlessUi, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    let mut pump = Pump::new();
    pump.turn(ui);
    let mut seen = crate::headless::tree_of(ui).render();
    let mut since = Instant::now();
    loop {
        if since.elapsed() >= QUIET {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "still changing after {} ms; on screen: {:?}",
                timeout.as_millis(),
                ui.texts()
            ));
        }
        std::thread::sleep(POLL);
        pump.turn(ui);
        let now = crate::headless::tree_of(ui).render();
        if now != seen {
            seen = now;
            since = Instant::now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aluminium_core::prelude::*;
    use aluminium_core::ui_handle;
    use std::cell::Cell;

    thread_local! {
        static RESULT: Cell<Option<Signal<String>>> = const { Cell::new(None) };
    }

    /// An app whose window starts a worker that answers after `delay`.
    fn worker_app(delay: Duration) -> App {
        App::new().window(Window::new("w", move || {
            let text = signal(String::from("working"));
            RESULT.with(|r| r.set(Some(text)));
            let handle = ui_handle().expect("a handle while building");
            std::thread::spawn(move || {
                std::thread::sleep(delay);
                let _ = handle.run_on_ui(|| {
                    RESULT.with(|r| r.get()).unwrap().set("done".into());
                });
            });
            Text::dynamic(move || text.get()).into()
        }))
    }

    #[test]
    fn a_worker_result_lands_before_run_until_returns() {
        let mut ui = HeadlessUi::new(worker_app(Duration::from_millis(40)));
        assert!(ui.has_text("working"));
        run_until(&mut ui, |ui| ui.has_text("done"), Duration::from_secs(5)).unwrap();
    }

    #[test]
    fn run_until_times_out_with_the_screen() {
        let mut ui = HeadlessUi::new(worker_app(Duration::from_secs(30)));
        let err =
            run_until(&mut ui, |ui| ui.has_text("done"), Duration::from_millis(50)).unwrap_err();
        assert!(err.contains("working"), "{err}");
    }

    #[test]
    fn intervals_tick_in_wall_time() {
        let app = App::new().window(Window::new("w", || {
            let n = signal(0u32);
            let handle = interval(10, move || n.set(n.get() + 1));
            std::mem::forget(handle);
            Text::dynamic(move || format!("ticks {}", n.get())).into()
        }));
        let mut ui = HeadlessUi::new(app);
        let ticks = |ui: &HeadlessUi| {
            ui.texts()
                .iter()
                .find_map(|t| t.strip_prefix("ticks ")?.parse::<u32>().ok())
                .unwrap_or(0)
        };
        run_until(&mut ui, |ui| ticks(ui) >= 3, Duration::from_secs(5)).unwrap();
        // And an interval that updates the screen never goes quiet.
        assert!(run_until_idle(&mut ui, Duration::from_millis(200)).is_err());
    }

    #[test]
    fn idle_drains_work_posted_before_it_starts() {
        // The worker posts only once the UI is built (a post during
        // `init` is drained by it), and reports once its post is queued,
        // so the wait starts with work pending whatever the scheduling:
        // run_until_idle must drain it (only `flush` drains, and nothing
        // has flushed since).
        let (go_tx, go) = std::sync::mpsc::channel::<()>();
        let go = std::sync::Arc::new(std::sync::Mutex::new(Some(go)));
        let (posted_tx, posted) = std::sync::mpsc::channel::<()>();
        let posted_tx = std::sync::Arc::new(std::sync::Mutex::new(Some(posted_tx)));
        let app = App::new().window(Window::new("w", move || {
            let text = signal(String::from("working"));
            RESULT.with(|r| r.set(Some(text)));
            let handle = ui_handle().expect("a handle while building");
            let tx = posted_tx.lock().unwrap().take();
            let go = go.lock().unwrap().take();
            std::thread::spawn(move || {
                if let Some(go) = go {
                    let _ = go.recv();
                }
                let _ = handle.run_on_ui(|| {
                    RESULT.with(|r| r.get()).unwrap().set("done".into());
                });
                if let Some(tx) = tx {
                    let _ = tx.send(());
                }
            });
            Text::dynamic(move || text.get()).into()
        }));
        let mut ui = HeadlessUi::new(app);
        go_tx.send(()).expect("the worker waits");
        posted
            .recv_timeout(Duration::from_secs(10))
            .expect("the worker posts");
        assert!(ui.has_text("working"), "not drained yet");
        run_until_idle(&mut ui, Duration::from_secs(5)).unwrap();
        assert!(ui.has_text("done"), "texts: {:?}", ui.texts());
    }
}
