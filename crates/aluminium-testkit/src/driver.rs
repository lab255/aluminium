//! The generic runner over a native backend's [`BackendTestDriver`].
//!
//! A driver can read back and act on a widget by id, but cannot list its
//! widgets. [`DriverTarget`] therefore runs a headless *shadow* of the same
//! app in lockstep. The shadow supplies the structure (which ids exist,
//! their native parents and order) and resolves locators. The driver
//! supplies every widget's state. Because the core allocates ids
//! deterministically, the same app has the same ids on both. Comparing the
//! two per step is the native conformance check (WS-7 Phase B).

use crate::headless::{snapshot_of, HeadlessTarget};
use crate::scenario::{ScenarioTarget, WindowAction};
use crate::tree::Tree;
use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::{App, WidgetId, WindowId};
use std::time::Duration;

/// Window-level actions for a test driver.
///
/// [`BackendTestDriver`] covers widget actions only (see the note on
/// [`NativeAction`]). This is the test kit's local shim until the core
/// trait gains an equivalent method, at which point a blanket impl replaces
/// it.
pub trait WindowTestDriver {
    /// Resize a window's content area or request its close, through the
    /// native window, so the resulting events take the real path.
    fn perform_window(&mut self, window: WindowId, action: &WindowAction);
}

/// Runs scenarios against a native backend through its test driver.
pub struct DriverTarget<D> {
    pub driver: D,
    /// The headless reference, kept in lockstep.
    pub shadow: HeadlessTarget,
    /// How long to pump the native loop after each action.
    pub settle: Duration,
}

impl<D: BackendTestDriver + WindowTestDriver> DriverTarget<D> {
    /// `driver` must be running an app built by the same constructor as
    /// `shadow_app` (normally `scenario.app()` twice).
    pub fn new(driver: D, shadow_app: App) -> Self {
        DriverTarget {
            driver,
            shadow: HeadlessTarget::new(shadow_app),
            settle: Duration::from_millis(50),
        }
    }

    /// The shadow's tree with every widget's state replaced by what the
    /// driver reports, so differences show up in the rendering.
    fn driver_tree(&self) -> Tree {
        let mut tree = self.shadow.tree();
        for node in &mut tree.nodes {
            node.state = self.driver.snapshot(node.id);
        }
        tree
    }
}

impl<D: BackendTestDriver + WindowTestDriver> ScenarioTarget for DriverTarget<D> {
    fn tree(&self) -> Tree {
        self.driver_tree()
    }

    fn perform(&mut self, id: WidgetId, action: &NativeAction) -> Result<(), String> {
        self.shadow.perform(id, action)?;
        self.driver.perform(id, action.clone());
        self.driver.pump(self.settle);
        Ok(())
    }

    fn window_action(&mut self, window: WindowId, action: &WindowAction) -> Result<(), String> {
        self.shadow.window_action(window, action)?;
        self.driver.perform_window(window, action);
        self.driver.pump(self.settle);
        Ok(())
    }

    fn wait(&mut self, ms: u64) {
        self.shadow.wait(ms);
        self.driver.pump(Duration::from_millis(ms));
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
    /// Events are delivered synchronously, so pumping only advances the
    /// virtual timer clock by `max`. Use a zero
    /// [`settle`](DriverTarget::settle) so actions do not move the clock.
    fn pump(&mut self, max: Duration) {
        let ms = u64::try_from(max.as_millis()).unwrap_or(u64::MAX);
        if ms > 0 {
            self.target.wait(ms);
        }
    }

    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        self.target.ui.widgets.get(&id).map(snapshot_of)
    }

    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        if let Err(message) = self.target.perform(id, &action) {
            panic!("HeadlessDriver: {message}");
        }
    }
}

impl WindowTestDriver for HeadlessDriver {
    fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
        if let Err(message) = self.target.window_action(window, action) {
            panic!("HeadlessDriver: {message}");
        }
    }
}
