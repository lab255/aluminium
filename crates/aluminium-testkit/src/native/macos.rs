//! AppKit: [`MacosTestDriver`] as a scenario driver.

use super::hooks::{hooked_methods, DriverHooks};
use crate::driver::{TestDriverExt, WindowReadback};
use crate::scenario::WindowAction;
use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::{App, HeuristicMeasurer, WidgetId, WindowId};
use aluminium_macos::MacosTestDriver;
use objc2_app_kit::{NSAppearance, NSAppearanceNameAqua, NSApplication};
use objc2_foundation::{MainThreadMarker, NSSize};
use std::time::Duration;

impl DriverHooks for MacosTestDriver {}

/// The AppKit driver, with window actions through the `NSWindow`.
pub struct NativeDriver {
    pub driver: MacosTestDriver,
}

/// Start `app` on AppKit with the headless text measurer. Must run on the
/// process main thread.
///
/// Both sides of a comparison start Light, whatever the desktop uses: the
/// application's appearance is set to Aqua before the backend starts (the
/// backend reads each view's effective appearance, which inherits it), and
/// the driver's `simulate_system_appearance` hook, where it has one, is
/// told Light. The headless shadow starts Light.
pub fn launch(app: App) -> Result<NativeDriver, String> {
    let mtm = MainThreadMarker::new().ok_or("AppKit must run on the main thread")?;
    // SAFETY: a constant of AppKit's.
    let aqua = NSAppearance::appearanceNamed(unsafe { NSAppearanceNameAqua });
    NSApplication::sharedApplication(mtm).setAppearance(aqua.as_deref());
    let mut driver =
        MacosTestDriver::with_measurer(app, HeuristicMeasurer).map_err(|e| e.to_string())?;
    super::start_light!(driver);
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

    hooked_methods!(driver, before_input = make_key_before_key_press);
}

/// How long each activation attempt waits for the window to become key,
/// in order. AppKit activates asynchronously, and a machine in interactive
/// use (or a busy CI runner) can take well over the driver's own 300 ms.
const KEY_WINDOW_WAITS: [Duration; 4] = [
    Duration::from_millis(300),
    Duration::from_millis(600),
    Duration::from_millis(1200),
    Duration::from_millis(2400),
];

impl NativeDriver {
    /// Before a key press, make its window key, retrying the activation
    /// with longer waits ([`KEY_WINDOW_WAITS`]). The driver's `key_press`
    /// tries once for 300 ms and fails with "could not become key"; that
    /// flaked on CI's macOS runner and on a Mac in use. Never handles the
    /// input itself: the press still goes through `key_press`, which then
    /// finds the window key (or fails as before, after about 4.5 s).
    fn make_key_before_key_press(&mut self, input: &crate::Input) -> Option<Result<(), String>> {
        if let crate::Input::Key { window, .. } = input {
            make_key(&mut self.driver, *window, &KEY_WINDOW_WAITS);
        }
        None
    }
}

/// Activate the app and order `window` front as key, retrying after each
/// wait in `waits` until it is key. Returns whether it became key.
fn make_key(driver: &mut MacosTestDriver, window: WindowId, waits: &[Duration]) -> bool {
    let Some(native) = driver.window(window) else {
        return false;
    };
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let app = NSApplication::sharedApplication(mtm);
    for wait in waits {
        if native.isKeyWindow() {
            return true;
        }
        // Not the cooperative `activate` (macOS 14): it declines while
        // another app is frontmost, which a test run usually has.
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
        native.makeKeyAndOrderFront(None);
        driver.pump(*wait);
    }
    native.isKeyWindow()
}
