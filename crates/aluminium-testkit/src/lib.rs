//! # aluminium-testkit
//!
//! Test infrastructure for Aluminium (see `docs/TESTING.md`):
//!
//! * [`scenario`]: a backend-neutral script format (build an app; click,
//!   type, toggle, select, resize; assert and snapshot) and the [`run`]
//!   function that executes it against any [`ScenarioTarget`].
//! * Targets: [`HeadlessTarget`] over the core's `HeadlessUi`,
//!   [`RecordingTarget`] which also records the exact mutation stream, and
//!   [`DriverTarget`], the generic runner over a native backend's
//!   `BackendTestDriver`.
//! * [`golden`]: checked-in snapshot files, re-blessed with
//!   `ALUMINIUM_BLESS=1`.
//! * [`examples`]: every Rust example compiled in, with a scenario for each
//!   ([`examples::scenario`]).
//! * [`oracle`]: the reconciler property test.
//! * [`conformance`]: the native conformance scenarios, the per-platform
//!   expected-failure lists, and the verdict over a run.
//! * [`a11y`]: the normalized accessibility-tree format and its comparison.
//! * [`native`]: the [`TestDriverExt`] implementations for each platform's
//!   backend test driver, and [`native::launch`].

pub mod a11y;
pub mod conformance;
pub mod driver;
pub mod examples;
pub mod golden;
pub mod headless;
pub mod logical_rows;
pub mod native;
pub mod oracle;
pub mod polish;
pub mod recorder;
pub mod scenario;
pub mod tree;
pub mod until;
pub mod visual;

pub use driver::{
    compare_trees, CoreOrder, DriverTarget, HeadlessDriver, TestDriverExt, WindowReadback,
};
pub use golden::{assert_golden, check_golden};
pub use headless::HeadlessTarget;
pub use recorder::{Coverage, RecordingTarget};
pub use scenario::{
    run, AlertResponse, Expect, FailureKind, Field, Input, Locator, Motion, PointerPress, Report,
    Scenario, ScenarioError, ScenarioTarget, Step, WindowAction, MAIN_WINDOW,
};
pub use tree::Tree;
