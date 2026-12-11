//! The generic runner over a native backend's [`BackendTestDriver`].
//!
//! A driver can read back and act on a widget by id, but cannot list its
//! widgets. [`DriverTarget`] therefore runs a headless *shadow* of the same
//! app in lockstep. The shadow supplies the structure (which ids exist,
//! their native parents and order) and resolves locators. The driver
//! supplies every widget's and window's state. Because the core allocates
//! ids deterministically, the same app has the same ids on both. Comparing
//! the two per step is the native conformance check (WS-7 Phase B).
//!
//! What the shadow cannot vouch for, the runner checks against the driver:
//!
//! * **Disposal.** Every id the shadow has destroyed is *retired*, and the
//!   driver must stop reporting a native widget for it. A retired widget
//!   the backend still has is a [problem](Tree::problems) that fails the
//!   scenario, even if no step looks at it again.
//! * **Windows.** Window state comes from [`TestDriverExt::window`], not
//!   from the shadow. A window the app closed but the backend still shows
//!   is a problem. A driver that cannot read a window back says so with
//!   [`WindowReadback::Unverifiable`], and any snapshot that would include
//!   that window fails instead of passing on the shadow's word.
//!
//! ## Time
//!
//! Scenario time passes only in [`Step::Wait`](crate::Step::Wait), and it
//! passes equally on both sides: the shadow's virtual clock advances by the
//! same amount as [`TestDriverExt::advance`] lets pass on the backend.
//! Actions do not move the clock. After each action the runner pumps the
//! native loop until it is idle, for at most [`DriverTarget::settle`]. A
//! virtual-time driver ([`HeadlessDriver`]) is idle at once, so its clock
//! stays put. A real backend spends wall-clock time settling, so a timer
//! in a conformance scenario should be longer than `settle`.

use crate::headless::{snapshot_of, HeadlessTarget};
use crate::scenario::{ScenarioTarget, WindowAction};
use crate::tree::{Tree, WindowInfo};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::{App, WidgetId, WindowId};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

/// A window as the native toolkit reports it.
#[derive(Clone, PartialEq, Debug)]
pub enum WindowReadback {
    /// Read back from the native window. A closed or destroyed window is
    /// `open: false`.
    Native {
        title: String,
        width: f32,
        height: f32,
        open: bool,
    },
    /// The driver cannot read this window back. Snapshots that include it
    /// fail rather than trust the shadow.
    Unverifiable,
}

/// What the generic runner needs from a driver beyond
/// [`BackendTestDriver`].
///
/// [`BackendTestDriver`] covers widget actions and widget readback only
/// (see the note on [`NativeAction`]). This is the test kit's local
/// extension until the core trait gains window actions, window readback and
/// a way to let time pass. The methods then move there.
pub trait TestDriverExt: BackendTestDriver {
    /// Resize a window's content area or request its close, through the
    /// native window, so the resulting events take the real path.
    fn perform_window(&mut self, window: WindowId, action: &WindowAction);

    /// Read a window's state back from the native toolkit.
    fn window(&self, window: WindowId) -> WindowReadback;

    /// Let `ms` milliseconds of scenario time pass, running the native loop
    /// meanwhile. The default pumps until that much wall-clock time has
    /// elapsed. A driver with a virtual clock advances the clock instead.
    fn advance(&mut self, ms: u64) {
        let deadline = Instant::now() + Duration::from_millis(ms);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            self.pump(left);
        }
    }
}

/// Runs scenarios against a native backend through its test driver.
pub struct DriverTarget<D> {
    pub driver: D,
    /// The headless reference, kept in lockstep.
    pub shadow: HeadlessTarget,
    /// The most the native loop is pumped after each action while it
    /// settles. This is a wall-clock budget, not scenario time (see the
    /// module docs).
    pub settle: Duration,
    /// Ids the shadow has right now.
    live: BTreeSet<WidgetId>,
    /// Ids the shadow has destroyed. The driver must not report them.
    retired: BTreeSet<WidgetId>,
}

impl<D: TestDriverExt> DriverTarget<D> {
    /// `driver` must be running an app built by the same constructor as
    /// `shadow_app` (normally `scenario.app()` twice).
    pub fn new(driver: D, shadow_app: App) -> Self {
        let shadow = HeadlessTarget::new(shadow_app);
        let live = shadow.ui.widgets.keys().copied().collect();
        DriverTarget {
            driver,
            shadow,
            settle: Duration::from_millis(50),
            live,
            retired: BTreeSet::new(),
        }
    }

    /// Ids retired so far: every widget the app has destroyed.
    pub fn retired(&self) -> &BTreeSet<WidgetId> {
        &self.retired
    }

    /// Move ids the shadow no longer has to the retired set.
    fn retire(&mut self) {
        let now: BTreeSet<WidgetId> = self.shadow.ui.widgets.keys().copied().collect();
        self.retired.extend(self.live.difference(&now));
        self.retired.retain(|id| !now.contains(id));
        self.live = now;
    }

    /// The shadow's structure with every widget's and window's state read
    /// back from the driver, plus whatever the driver still has that the
    /// app destroyed.
    fn driver_tree(&self) -> Tree {
        let mut tree = self.shadow.tree();
        for node in &mut tree.nodes {
            node.state = self.driver.snapshot(node.id);
        }
        for window in &mut tree.windows {
            let expected_open = window.open;
            match self.driver.window(window.id) {
                WindowReadback::Native {
                    title,
                    width,
                    height,
                    open,
                } => {
                    if open != expected_open {
                        tree.problems.push(format!(
                            "window {} is {} natively, but the app {} it",
                            window.id.0,
                            if open { "open" } else { "closed" },
                            if expected_open {
                                "keeps it open"
                            } else {
                                "closed"
                            },
                        ));
                    }
                    *window = WindowInfo {
                        id: window.id,
                        title,
                        width,
                        height,
                        open,
                        verified: true,
                    };
                }
                WindowReadback::Unverifiable => window.verified = false,
            }
        }
        for &id in &self.retired {
            if let Some(state) = self.driver.snapshot(id) {
                tree.problems.push(format!(
                    "{id} was destroyed by the app, but the backend still has it: {:?} {:?}",
                    state.kind, state.text
                ));
            }
        }
        tree
    }
}

impl<D: TestDriverExt> ScenarioTarget for DriverTarget<D> {
    fn tree(&self) -> Tree {
        self.driver_tree()
    }

    fn perform(&mut self, id: WidgetId, action: &NativeAction) -> Result<(), String> {
        self.shadow.perform(id, action)?;
        self.driver.perform(id, action.clone());
        self.driver.pump(self.settle);
        self.retire();
        Ok(())
    }

    fn window_action(&mut self, window: WindowId, action: &WindowAction) -> Result<(), String> {
        self.shadow.window_action(window, action)?;
        self.driver.perform_window(window, action);
        self.driver.pump(self.settle);
        self.retire();
        Ok(())
    }

    fn wait(&mut self, ms: u64) {
        self.shadow.wait(ms);
        self.driver.advance(ms);
        self.retire();
    }
}

/// A [`BackendTestDriver`] over [`HeadlessUi`]: the loopback driver. It
/// lets the generic runner be tested without a display, and shows a
/// backend author the minimum a driver must do.
pub struct HeadlessDriver {
    target: HeadlessTarget,
}

impl HeadlessDriver {
    pub fn new(app: App) -> Self {
        HeadlessDriver {
            target: HeadlessTarget::new(app),
        }
    }

    pub fn ui(&self) -> &HeadlessUi {
        &self.target.ui
    }
}

impl BackendTestDriver for HeadlessDriver {
    /// Events are delivered synchronously, so the loop is always idle and
    /// pumping does nothing. In particular it does not move the clock; only
    /// [`TestDriverExt::advance`] does.
    fn pump(&mut self, _max: Duration) {}

    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        self.target.ui.widgets.get(&id).map(snapshot_of)
    }

    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        if let Err(message) = self.target.perform(id, &action) {
            panic!("HeadlessDriver: {message}");
        }
    }
}

impl TestDriverExt for HeadlessDriver {
    fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
        if let Err(message) = self.target.window_action(window, action) {
            panic!("HeadlessDriver: {message}");
        }
    }

    fn window(&self, window: WindowId) -> WindowReadback {
        match self.target.ui.windows.get(&window) {
            Some(w) => WindowReadback::Native {
                title: w.title.clone(),
                width: w.width,
                height: w.height,
                open: w.open,
            },
            None => WindowReadback::Native {
                title: String::new(),
                width: 0.0,
                height: 0.0,
                open: false,
            },
        }
    }

    /// Advances the virtual timer clock, exactly as the shadow's does.
    fn advance(&mut self, ms: u64) {
        self.target.wait(ms);
    }
}
