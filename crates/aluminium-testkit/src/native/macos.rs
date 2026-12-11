//! AppKit: [`MacosTestDriver`] as a scenario driver.

use super::hooks::{hooked_methods, DriverHooks};
use crate::driver::{TestDriverExt, WindowReadback};
use crate::scenario::WindowAction;
use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::{App, HeuristicMeasurer, WidgetId, WindowId};
use aluminium_macos::MacosTestDriver;
use objc2_foundation::NSSize;
use std::time::Duration;

impl DriverHooks for MacosTestDriver {}

/// The AppKit driver, with window actions through the `NSWindow`.
pub struct NativeDriver {
    pub driver: MacosTestDriver,
}

/// Start `app` on AppKit with the headless text measurer. Must run on the
/// process main thread.
pub fn launch(app: App) -> Result<NativeDriver, String> {
    let mut driver =
        MacosTestDriver::with_measurer(app, HeuristicMeasurer).map_err(|e| e.to_string())?;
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
    /// Resize with `setContentSize:` (AppKit then sends `windowDidResize:`
    /// to the backend's delegate) and close with `performClose:`, the
    /// close button's action (the delegate's `windowShouldClose:` asks the
    /// core).
    fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
        let Some(native) = self.driver.window(window) else {
            return;
        };
        match action {
            WindowAction::Resize { width, height } => {
                native.setContentSize(NSSize::new(f64::from(*width), f64::from(*height)));
            }
            WindowAction::RequestClose => native.performClose(None),
        }
    }

    fn window(&self, window: WindowId) -> WindowReadback {
        match self.driver.window(window) {
            Some(native) => {
                let content = native.contentRectForFrameRect(native.frame());
                WindowReadback::Native {
                    title: native.title().to_string(),
                    width: content.size.width as f32,
                    height: content.size.height as f32,
                    open: native.isVisible(),
                }
            }
            None => WindowReadback::Native {
                title: String::new(),
                width: 0.0,
                height: 0.0,
                open: false,
            },
        }
    }

    /// Run the real event loop for that long, so timers fire on their own.
    fn advance(&mut self, ms: u64) {
        self.driver.run_for(Duration::from_millis(ms));
    }

    hooked_methods!(driver);
}
