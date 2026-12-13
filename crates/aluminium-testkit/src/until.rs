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
        self.turn_observed(ui, None, |_| {});
    }

    /// [`Pump::turn`], handing the timers the elapsed time a millisecond
    /// at a time and calling `observe` after the flush and after each
    /// millisecond, so a change that a later tick undoes (a colour that
    /// flips back) is still seen. Stops handing out time at `stop`, keeping
    /// the rest for the next turn, so a slow `observe` cannot run the loop
    /// past its deadline.
    fn turn_observed(
        &mut self,
        ui: &mut HeadlessUi,
        stop: Option<Instant>,
        mut observe: impl FnMut(&HeadlessUi),
    ) {
        ui.flush();
        observe(ui);
        let now = Instant::now();
        self.carry += now - self.last;
        self.last = now;
        while self.carry >= Duration::from_millis(1) {
            if stop.is_some_and(|stop| Instant::now() >= stop) {
                return;
            }
            self.carry -= Duration::from_millis(1);
            ui.advance_timers(1);
            // A tick can post work or start timers of its own.
            ui.flush();
            observe(ui);
        }
    }

    /// Whether the timers have been handed all the time that has passed.
    fn caught_up(&self) -> bool {
        self.carry < Duration::from_millis(1)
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

/// Pump `ui` until it goes quiet: for [`QUIET`], no work was posted
/// through a `UiHandle` ([`UiCore::has_posted_work`], checked before every
/// drain, so work that changes nothing on screen still counts) and every
/// widget's state stayed unchanged (no timer changing anything), for at
/// most `timeout`. The state is the whole widget, paint properties
/// (background, opacity, fill, ...) included, so a surface that keeps
/// changing colour is not quiet.
///
/// Timers are still judged by what they change: `HeadlessUi` does not say
/// whether one is running (`has_timers`, requested from WS-1), so an
/// interval that changes nothing looks idle. A worker that is still
/// computing and has not posted yet is invisible to any check, so wait for
/// its result with [`run_until`].
///
/// [`UiCore::has_posted_work`]: aluminium_core::UiCore::has_posted_work
///
/// # Errors
///
/// When the tree is still changing at `timeout` (an interval that updates
/// the screen never goes quiet).
pub fn run_until_idle(ui: &mut HeadlessUi, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    let mut pump = Pump::new();
    pump.turn(ui);
    let mut seen = state(ui);
    let mut since = Instant::now();
    loop {
        // Quiet counts only if it was reached by the deadline, with the
        // timers caught up on the time that passed meanwhile.
        let now = Instant::now();
        if since + QUIET <= now.min(deadline) && pump.caught_up() {
            return Ok(());
        }
        if now >= deadline {
            return Err(format!(
                "still changing after {} ms (or not quiet for {} ms by then); on screen: {:?}",
                timeout.as_millis(),
                QUIET.as_millis(),
                ui.texts()
            ));
        }
        std::thread::sleep(POLL.min(deadline - now));
        // Work posted since the last drain is activity, even when running
        // it changes nothing visible.
        let mut changed = ui.core().has_posted_work();
        pump.turn_observed(ui, Some(deadline), |ui| {
            let now = state(ui);
            if now != seen {
                seen = now;
                changed = true;
            }
        });
        if changed {
            since = Instant::now();
        }
    }
}

/// Every live widget's full state, in tree order: what [`run_until_idle`]
/// waits on to stop changing.
fn state(ui: &HeadlessUi) -> String {
    let tree = crate::headless::tree_of(ui);
    let mut out = tree.render();
    for node in &tree.nodes {
        out.push_str(&format!("\n{:?}", ui.widget(node.id)));
    }
    out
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
    fn a_surface_that_keeps_repainting_is_not_idle() {
        // Only a paint property changes: the text tree stays the same.
        let app = App::new().window(Window::new("w", || {
            let red = signal(true);
            let handle = interval(10, move || red.set(!red.get()));
            std::mem::forget(handle);
            Surface::new()
                .width(20.0)
                .height(20.0)
                .dynamic_background(move || {
                    if red.get() {
                        aluminium_core::Rgba::rgb(255, 0, 0)
                    } else {
                        aluminium_core::Rgba::rgb(0, 0, 255)
                    }
                })
                .into()
        }));
        let mut ui = HeadlessUi::new(app);
        assert!(run_until_idle(&mut ui, Duration::from_millis(300)).is_err());
    }

    /// How late past its deadline [`run_until_idle`] may return, besides
    /// the scans of the tree it cannot interrupt (the first, and the one
    /// after the last flush): one poll and scheduling, not a catch-up of
    /// every timer tick.
    const SLACK: Duration = Duration::from_millis(50);

    /// Astra's probes (round 2): with 1,000 static labels and a 50 ms
    /// timeout (shorter than [`QUIET`], so it cannot go quiet in time) it
    /// returned `Ok` after 1.4 s, rescanning the tree for every timer tick
    /// it caught up on and checking quiet before the deadline; a label
    /// changing every 10 ms with a 150 ms timeout took as long.
    #[test]
    fn idle_returns_by_its_deadline() {
        let many = App::new().window(Window::new("w", || {
            let mut column = Column::new();
            for i in 0..1000 {
                column = column.child(Text::new(format!("label {i}")));
            }
            column.into()
        }));
        let ticking = App::new().window(Window::new("w", || {
            let n = signal(0u32);
            std::mem::forget(interval(10, move || n.set(n.get() + 1)));
            Text::dynamic(move || format!("ticks {}", n.get())).into()
        }));
        for (name, app, timeout) in [
            ("1000 labels", many, Duration::from_millis(50)),
            ("a changing label", ticking, Duration::from_millis(150)),
        ] {
            let mut ui = HeadlessUi::new(app);
            let scan = {
                let started = Instant::now();
                let _ = state(&ui);
                started.elapsed()
            };
            let started = Instant::now();
            let result = run_until_idle(&mut ui, timeout);
            let took = started.elapsed();
            assert!(
                result.is_err(),
                "{name}: not quiet for {QUIET:?} by {timeout:?}"
            );
            assert!(
                took <= timeout + 2 * scan + SLACK,
                "{name}: returned after {took:?}, timeout {timeout:?}, a scan takes {scan:?}"
            );
        }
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

    #[test]
    fn work_posted_without_a_visible_change_is_not_idle() {
        // The worker posts every 2 ms for 400 ms, work that changes no
        // widget, then the result. Judged by the screen alone, the app
        // looked quiet after 100 ms and the wait returned before "done".
        let app = App::new().window(Window::new("w", || {
            let text = signal(String::from("working"));
            RESULT.with(|r| r.set(Some(text)));
            let handle = ui_handle().expect("a handle while building");
            std::thread::spawn(move || {
                let start = std::time::Instant::now();
                while start.elapsed() < Duration::from_millis(400) {
                    if handle.run_on_ui(|| {}).is_err() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                let _ = handle.run_on_ui(|| {
                    RESULT.with(|r| r.get()).unwrap().set("done".into());
                });
            });
            Text::dynamic(move || text.get()).into()
        }));
        let mut ui = HeadlessUi::new(app);
        run_until_idle(&mut ui, Duration::from_secs(5)).unwrap();
        assert!(ui.has_text("done"), "texts: {:?}", ui.texts());
    }
}
