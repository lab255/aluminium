//! UIKit: [`IosTestDriver`] as a scenario driver, inside the test app that
//! `tests/conformance.rs` is on iOS.

use super::hooks::{hooked_methods, refuse_unified, DriverHooks};
use crate::driver::{TestDriverExt, WindowReadback};
use crate::scenario::{Input, WindowAction};
use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::{App, HeuristicMeasurer, NativeParent, Rect, WidgetId, WindowId};
use aluminium_mobile::IosTestDriver;
use std::time::Duration;

impl DriverHooks for IosTestDriver {
    fn opacity(&self, id: WidgetId) -> Result<Option<f32>, String> {
        Ok(IosTestDriver::opacity(self, id))
    }

    fn indeterminate(&self, id: WidgetId) -> Result<Option<bool>, String> {
        Ok(IosTestDriver::indeterminate(self, id))
    }

    /// Web pages' own; of the rest, which the driver has none of yet, the
    /// refusal names the hook.
    fn unified_input(&mut self, input: &Input) -> Result<(), String> {
        if let Input::SimulateEnvironment(environment) = input {
            self.simulate_environment(*environment);
            return Ok(());
        }
        super::apple_web::input(self, input)
            .or_else(|| super::hooks::by_name!(self, input))
            .or_else(|| super::hooks::forward_phase_d(self, input))
            .unwrap_or_else(|| refuse_unified(input))
    }
}

super::apple_web::web_driver!(IosTestDriver);

/// The UIKit driver, with window actions through the `UIWindow`.
pub struct NativeDriver {
    pub driver: IosTestDriver,
}

/// Start `app` on UIKit with the headless text measurer. Must run inside
/// `aluminium_mobile::run_tests`.
pub fn launch(app: App) -> Result<NativeDriver, String> {
    let mut driver =
        IosTestDriver::with_measurer(app, HeuristicMeasurer).map_err(|e| e.to_string())?;
    driver.pump(super::STARTUP);
    Ok(NativeDriver { driver })
}

impl BackendTestDriver for NativeDriver {
    fn pump(&mut self, max: Duration) {
        self.driver.pump(max);
    }
    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        self.driver.snapshot(id)
    }
    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        self.driver.perform(id, action);
    }
}

impl TestDriverExt for NativeDriver {
    fn try_perform(&mut self, id: WidgetId, action: NativeAction) -> Result<(), String> {
        self.driver.try_perform(id, action)
    }

    /// iPadOS has no close button for a `UIWindow`, and the backend one scene,
    /// so a request to close does nothing: the comparison then finds the
    /// window open.
    fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
        if let WindowAction::Resize { width, height } = action {
            // A window that is gone shows in the comparison.
            let _ = self.driver.resize_window(window, *width, *height);
        }
    }

    fn window(&self, window: WindowId) -> WindowReadback {
        match self.driver.window_snapshot(window) {
            Some(w) => WindowReadback::Native {
                title: w.title,
                width: w.width,
                height: w.height,
                open: w.open,
            },
            None => WindowReadback::Unverifiable,
        }
    }

    fn window_frame(&self, id: WidgetId) -> Option<Result<Rect, String>> {
        let frame = self.driver.window_frame(id);
        Some(frame.ok_or_else(|| format!("{id}'s view is not in a window")))
    }

    fn scrolled_into_view(&self, id: WidgetId) -> Option<bool> {
        self.driver.scrolled_into_view(id)
    }

    fn native_tree(&self, _windows: &[WindowId]) -> Option<Vec<(WidgetId, Option<NativeParent>)>> {
        let parents = self.driver.native_parents().into_iter();
        Some(parents.map(|(id, parent)| (id, Some(parent))).collect())
    }

    fn web_messages(&self, id: WidgetId) -> Option<Vec<String>> {
        self.driver.page_messages(id)
    }

    fn web_failures(&mut self, id: WidgetId, at_least: u32, timeout: Duration) -> Option<u32> {
        super::apple_web::failures(&mut self.driver, id, at_least, timeout)
    }

    fn opened_urls(&self) -> Result<Vec<String>, String> {
        super::hooks::opened_urls_by_name!(self.driver)
    }

    fn capabilities(&self) -> Option<aluminium_core::Capabilities> {
        Some(self.driver.core().capabilities())
    }

    fn core_order(&self) -> Option<crate::driver::CoreOrder> {
        Some(self.driver.core().document_order())
    }

    fn installed_metrics(&self) -> Option<std::rc::Rc<dyn aluminium_core::PlatformMetrics>> {
        Some(self.driver.core().metrics())
    }

    hooked_methods!(driver);
}
