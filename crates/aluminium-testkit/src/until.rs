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

/// Run `ui` until it is idle, for at most `timeout` of wall time: no posted
/// work waiting ([`UiCore::has_posted_work`]), no timer running but
/// background ones ([`HeadlessUi::has_foreground_timers`]), and nothing
/// posted for [`QUIET`].
///
/// Posted work and timers run exactly, through the core's
/// [`HeadlessUi::run_until_idle`]: the headless clock jumps to each timer
/// as it falls due ([`HeadlessUi::next_timer_due`]), so a timeout finishes
/// at once however long it is, and an interval that is still running (and
/// not background) is never idle, whether or not it changes anything on screen. The quiet
/// period is for work no check can see: a worker thread still computing
/// posts when it is done, which starts the run again. A worker that takes
/// longer than [`QUIET`] to post is not waited for: wait for its result
/// with [`run_until`].
///
/// [`UiCore::has_posted_work`]: aluminium_core::UiCore::has_posted_work
///
/// # Errors
///
/// When a timer is still running after `timeout` of headless clock time
/// (an interval that never stops), when posted work keeps posting more,
/// or when work keeps arriving so that the app is not quiet for [`QUIET`]
/// by `timeout`.
pub fn run_until_idle(ui: &mut HeadlessUi, timeout: Duration) -> Result<(), String> {
    let started = Instant::now();
    let deadline = started + timeout;
    let mut since = started;
    loop {
        let busy = ui.core().has_posted_work() || ui.has_foreground_timers();
        ui.run_until_idle(timeout)
            .map_err(|e| format!("not idle: {e}"))?;
        let now = Instant::now();
        if busy {
            since = now;
        }
        // Quiet counts only if it was reached by the deadline.
        if since + QUIET <= now.min(deadline) {
            return Ok(());
        }
        if now >= deadline {
            return Err(format!(
                "work kept arriving: not quiet for {} ms by {} ms; on screen: {:?}",
                QUIET.as_millis(),
                timeout.as_millis(),
                ui.texts()
            ));
        }
        std::thread::sleep(POLL.min(deadline - now));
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

    /// How late past its deadline [`run_until_idle`] may return: one poll
    /// and scheduling.
    const SLACK: Duration = Duration::from_millis(50);

    /// How often a run is tried again that returned later than that: a busy
    /// machine keeps one waiting, now and then, and not each of so many. One
    /// that does not mind its deadline is late each time.
    const TRIES: usize = 50;

    /// Astra's probes (round 2): with 1,000 static labels and a 50 ms
    /// timeout (shorter than [`QUIET`], so it cannot go quiet in time) it
    /// returned `Ok` after 1.4 s; a label changing every 10 ms with a
    /// 150 ms timeout took as long.
    #[test]
    fn idle_returns_by_its_deadline() {
        fn many() -> View {
            let mut column = Column::new();
            for i in 0..1000 {
                column = column.child(Text::new(format!("label {i}")));
            }
            column.into()
        }
        fn ticking() -> View {
            let n = signal(0u32);
            std::mem::forget(interval(10, move || n.set(n.get() + 1)));
            Text::dynamic(move || format!("ticks {}", n.get())).into()
        }
        for (name, content, timeout) in [
            ("1000 labels", many as fn() -> View, 50),
            ("a changing label", ticking, 150),
        ] {
            let timeout = Duration::from_millis(timeout);
            let in_time = (0..TRIES).any(|_| {
                let mut ui = HeadlessUi::new(App::new().window(Window::new("w", content)));
                let started = Instant::now();
                let result = run_until_idle(&mut ui, timeout);
                let took = started.elapsed();
                assert!(
                    result.is_err(),
                    "{name}: not quiet for {QUIET:?} by {timeout:?}"
                );
                took <= timeout + SLACK
            });
            assert!(in_time, "{name}: late each time, timeout {timeout:?}");
        }
    }

    /// Astra's round-1 probe on #42: a permanent 1,000 ms interval that
    /// changes nothing, with a 150 ms timeout, returned `Ok` while
    /// `has_timers` was true. A running timer is never idle.
    #[test]
    fn a_live_interval_is_not_idle() {
        let app = App::new().window(Window::new("w", || {
            std::mem::forget(interval(1000, || {}));
            Text::new("static").into()
        }));
        let mut ui = HeadlessUi::new(app);
        assert!(ui.has_timers());
        let result = run_until_idle(&mut ui, Duration::from_millis(150));
        assert!(result.is_err(), "{result:?}");
    }

    /// A background interval (housekeeping such as a calendar's midnight
    /// refresh) does not keep an app's tests from going idle.
    #[test]
    fn a_background_interval_is_idle() {
        let app = App::new().window(Window::new("w", || {
            let housekeeping = interval(1000, || {});
            housekeeping.set_background(true);
            housekeeping.detach();
            Text::new("static").into()
        }));
        let mut ui = HeadlessUi::new(app);
        assert!(ui.has_timers());
        assert!(!ui.has_foreground_timers());
        run_until_idle(&mut ui, Duration::from_secs(2)).unwrap();
        assert!(ui.has_timers(), "still ticking");
    }

    /// A timer runs on the headless clock: a one-minute interval that
    /// stops itself after firing finishes at once, and the wait returns
    /// once it has fired, with its effect.
    #[test]
    fn a_stopping_timer_runs_exactly() {
        let app = App::new().window(Window::new("w", || {
            let text = signal(String::from("waiting"));
            let slot: std::rc::Rc<std::cell::RefCell<Option<aluminium_core::IntervalHandle>>> =
                std::rc::Rc::default();
            let stop = slot.clone();
            let handle = interval(60_000, move || {
                text.set("fired".into());
                if let Some(h) = stop.borrow_mut().take() {
                    h.cancel();
                }
            });
            *slot.borrow_mut() = Some(handle);
            std::mem::forget(slot);
            Text::dynamic(move || text.get()).into()
        }));
        let mut ui = HeadlessUi::new(app);
        let started = Instant::now();
        run_until_idle(&mut ui, Duration::from_secs(120)).unwrap();
        assert!(ui.has_text("fired"), "texts: {:?}", ui.texts());
        assert!(!ui.has_timers());
        assert!(started.elapsed() < Duration::from_secs(5));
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
