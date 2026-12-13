//! The repository's Rust examples, compiled into the test kit.
//!
//! `build.rs` copies each `examples/*-rs/src/main.rs` and
//! `examples/showcase-*/src/main.rs` here with `aluminium::`
//! paths redirected to [`shim`], so calling an example's `main` returns the
//! exact [`App`] it would run, without starting any backend. See
//! [`Example::app`].

use aluminium_core::App;

include!(concat!(env!("OUT_DIR"), "/examples_gen.rs"));

/// One Rust example from `examples/`.
#[derive(Clone, Copy)]
pub struct Example {
    /// The package name, for example `counter-rs`.
    pub name: &'static str,
    main: fn() -> Result<(), aluminium_core::AluError>,
}

impl Example {
    /// Build the example's `App`, exactly as its `main` does. Each call
    /// builds a fresh app with fresh state.
    pub fn app(&self) -> App {
        shim::capture(self.main)
            .unwrap_or_else(|| panic!("{}: main returned without calling run()", self.name))
    }

    /// The example called `name` (for example `"counter-rs"`).
    pub fn named(name: &str) -> Example {
        *ALL.iter()
            .find(|example| example.name == name)
            .unwrap_or_else(|| panic!("no example named {name:?}"))
    }

    /// The name without the `-rs` suffix, used for snapshot file names.
    pub fn short_name(&self) -> &'static str {
        self.name.strip_suffix("-rs").unwrap_or(self.name)
    }
}

/// Stand-in for the umbrella `aluminium` crate inside the examples: the same
/// re-exports, but [`AppExt::run`](shim::AppExt::run) hands the app to
/// the test kit instead of running a platform backend.
pub mod shim {
    pub use aluminium_core::*;
    use std::cell::{Cell, RefCell};

    thread_local! {
        static CAPTURED: RefCell<Option<App>> = const { RefCell::new(None) };
        static FROZEN: Cell<bool> = const { Cell::new(true) };
    }

    /// Set whether the intervals the examples start on this thread from
    /// now on are frozen (see [`super::freeze_timers`]).
    pub(crate) fn set_frozen(frozen: bool) {
        FROZEN.with(|f| f.set(frozen));
    }

    /// The testkit's time hook for the examples: the core's `interval`,
    /// with the same period (so `StartTimer` and the platform's ticks are
    /// unchanged), but while timers are frozen its callback does nothing.
    pub fn interval(ms: u64, f: impl FnMut() + 'static) -> IntervalHandle {
        if FROZEN.with(Cell::get) {
            aluminium_core::interval(ms, || {})
        } else {
            aluminium_core::interval(ms, f)
        }
    }

    /// Mirrors `aluminium::AppExt`.
    pub trait AppExt {
        /// Capture the app for the test kit; never starts a backend.
        fn run(self) -> Result<(), AluError>;
    }

    impl AppExt for App {
        fn run(self) -> Result<(), AluError> {
            CAPTURED.with(|slot| *slot.borrow_mut() = Some(self));
            Ok(())
        }
    }

    /// Mirrors `aluminium::prelude`.
    pub mod prelude {
        pub use super::interval;
        pub use super::AppExt;
        pub use aluminium_core::prelude::*;
    }

    /// Run an example's `main` and return the app it tried to run.
    pub(crate) fn capture(main: fn() -> Result<(), AluError>) -> Option<App> {
        CAPTURED.with(|slot| slot.borrow_mut().take());
        main().expect("the shim's run() never fails");
        CAPTURED.with(|slot| slot.borrow_mut().take())
    }
}

/// Freeze the examples' clocks on this thread: the callback of every
/// `interval` an example starts from now on does nothing (the timer still
/// starts and ticks). This is the default; [`unfreeze_timers`] undoes it.
///
/// A replay compares an example on a native backend with a headless
/// shadow, or with a golden snapshot. Native time is wall-clock time and
/// the shadow's is virtual, so a free-running clock (the gallery's
/// one-second clock) would change on one side only, whenever its first
/// tick happened to land inside the replay, and the trees would differ for
/// no fault of the backend. Frozen timers make every replay deterministic;
/// native timer delivery is covered by the `timers` conformance scenario,
/// which uses the core's `interval` directly.
pub fn freeze_timers() {
    shim::set_frozen(true);
}

/// Let the examples' intervals started from now on, on this thread, run
/// their callbacks (see [`freeze_timers`]).
pub fn unfreeze_timers() {
    shim::set_frozen(false);
}

mod scenarios;
pub use scenarios::{bespoke_scenario, capture_scenes, default_scenario, scenario, CaptureScene};
