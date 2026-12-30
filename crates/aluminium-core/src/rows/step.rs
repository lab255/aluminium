//! The row step's dispatcher on a native backend (`WAVE6.md` §2.1, "What
//! every backend promises for the first frame").
//!
//! Each backend runs [`RowStep::run`] (through `UiCore::run_row_step`)
//! after realization and layout and before the paint, whatever brought the
//! paint about: a batch, or a native scroll or resize with none.
//!
//! - AppKit: in the outermost `apply`, once `applying` is false and before
//!   it shows new windows; as a clip view posts that its bounds or frame
//!   changed; and in a main run-loop observer (common modes, before
//!   waiting) ordered ahead of Core Animation's commit
//!   (`appkit/row_step.rs`).
//! - GTK: in a handler connected after GTK's own to the frame clock's
//!   `layout` signal, which every scroll and resize goes through.
//! - Win32: in `pump`, when its event queue is empty and before
//!   `show_created_windows`. A scroll by the wheel or the bar, which has no
//!   batch, pumps right after `ScrollWindowEx`, before `WM_PAINT`.
//!
//! W6-A2 lands it **empty**: no table is native yet, so a run does no
//! round. The backend phases (W6-F, G, I) fill in the rounds, at most
//! [`ROW_STEP_ROUNDS`], as the headless
//! reference runs them (`headless/table.rs`). What holds already:
//!
//! - It never runs inside itself. A request made while it runs (an
//!   accessibility call, a clip-view notification, a reply that asks
//!   again) is recorded, and does not start a second run: what it asked
//!   for waits for the next frame.
//! - A test can watch each run with [`set_probe`]: a native test reads the
//!   platform's state from inside the run, and makes a request there.

use std::cell::{Cell, RefCell};

/// The row step's budget: rounds per frame (`WAVE6.md` §2.1).
pub const ROW_STEP_ROUNDS: u32 = 3;

/// The dispatcher's state, one per core.
#[derive(Debug, Default)]
pub struct RowStep {
    running: Cell<bool>,
    runs: Cell<u64>,
    recorded: Cell<u64>,
}

/// A test's watcher of each run ([`set_probe`]).
pub type Probe = Box<dyn FnMut(&RowStep)>;

thread_local! {
    static PROBE: RefCell<Option<Probe>> = const { RefCell::new(None) };
}

/// Watch every run of the dispatcher on this thread: `probe` is called
/// inside each run, with the dispatcher. `None` stops watching. For tests.
pub fn set_probe(probe: Option<Probe>) {
    PROBE.with(|p| *p.borrow_mut() = probe);
}

impl RowStep {
    pub fn new() -> Self {
        Self::default()
    }

    /// Run the dispatcher, unless it is already running: then the request
    /// is recorded and nothing else happens. Returns whether it ran.
    pub fn run(&self) -> bool {
        if self.running.get() {
            self.recorded.set(self.recorded.get() + 1);
            return false;
        }
        self.running.set(true);
        self.runs.set(self.runs.get() + 1);
        // The probe is taken out while it runs, so a request it makes
        // reaches `run` (and is recorded) without borrowing it again.
        let probe = PROBE.with(|p| p.borrow_mut().take());
        if let Some(mut probe) = probe {
            probe(self);
            PROBE.with(|p| {
                let mut slot = p.borrow_mut();
                if slot.is_none() {
                    *slot = Some(probe);
                }
            });
        }
        // No native table yet: no round to run.
        self.running.set(false);
        true
    }

    /// Whether a run is in progress.
    pub fn is_running(&self) -> bool {
        self.running.get()
    }

    /// How many times it has run.
    pub fn runs(&self) -> u64 {
        self.runs.get()
    }

    /// How many requests came while it was running.
    pub fn recorded_requests(&self) -> u64 {
        self.recorded.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    #[test]
    fn a_request_made_while_it_runs_is_recorded_and_starts_no_second_run() {
        let step = RowStep::new();
        let inner = Rc::new(Cell::new(None));
        let seen = inner.clone();
        set_probe(Some(Box::new(move |step: &RowStep| {
            assert!(step.is_running());
            seen.set(Some(step.run()));
        })));
        assert!(step.run());
        set_probe(None);
        assert_eq!(inner.get(), Some(false), "the nested request ran");
        assert_eq!(step.runs(), 1);
        assert_eq!(step.recorded_requests(), 1);
        assert!(!step.is_running());
        // The next request runs again.
        assert!(step.run());
        assert_eq!((step.runs(), step.recorded_requests()), (2, 1));
    }
}
