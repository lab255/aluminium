//! GTK 4: [`GtkTestDriver`] as a scenario driver.

use super::hooks::{hooked_methods, DriverHooks};
use crate::driver::{TestDriverExt, WindowReadback};
use crate::scenario::{Input, WindowAction};
use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::{App, Event, HeuristicMeasurer, WidgetId, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::time::{Duration, Instant};

impl DriverHooks for GtkTestDriver {}

/// How long a resize may take to round-trip through the X server.
const RESIZE_TIMEOUT: Duration = Duration::from_secs(5);

/// The GTK driver, with window actions through the `GtkWindow`.
pub struct NativeDriver {
    pub driver: GtkTestDriver,
    /// Cancels armed through the emulation of
    /// `respond_to_next_file_dialog(None)` (see
    /// [`NativeDriver::emulate_file_dialog_response`]).
    armed_cancels: usize,
    /// Whether file panel responses are emulated (the driver has no
    /// `respond_to_next_file_dialog`).
    emulating: bool,
}

/// Start `app` on GTK with the headless text measurer. Needs a display.
pub fn launch(app: App) -> Result<NativeDriver, String> {
    let mut driver =
        GtkTestDriver::with_measurer(app, HeuristicMeasurer).map_err(|e| e.to_string())?;
    super::start_light!(driver);
    driver.pump(super::STARTUP);
    Ok(NativeDriver {
        driver,
        armed_cancels: 0,
        emulating: false,
    })
}

impl BackendTestDriver for NativeDriver {
    fn pump(&mut self, max: Duration) {
        self.driver.pump(max);
        self.cancel_opened_panels();
    }
    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        self.driver.snapshot(id)
    }
    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        self.driver.perform(id, action);
    }
}

impl NativeDriver {
    /// Until `GtkTestDriver` has `respond_to_next_file_dialog` itself, arm
    /// a cancel with the hook it has: the next action's panel is cancelled
    /// through `cancel_file_dialogs` once it opens. Choosing paths needs
    /// the real hook, so `Some(paths)` falls through to it (and fails as a
    /// missing hook until it exists).
    fn emulate_file_dialog_response(&mut self, input: &Input) -> Option<Result<(), String>> {
        use super::hooks::{missing_hook_name, HookOutput as _};
        let Input::RespondToNextFileDialog(None) = input else {
            return None;
        };
        let real = self.driver.respond_to_next_file_dialog(None).into_hook();
        match real {
            Err(e) if missing_hook_name(&e).is_some() => {
                self.emulating = true;
                self.armed_cancels += 1;
                Some(Ok(()))
            }
            other => Some(other),
        }
    }

    /// While emulating: press Cancel on each panel that has opened, using
    /// up one armed response per panel. GTK's panel is not modal to the
    /// test, so it is answered once it is open, never by an action that
    /// opened none. A panel opened with nothing armed is cancelled too, as
    /// the hook's contract says.
    fn cancel_opened_panels(&mut self) {
        if !self.emulating {
            return;
        }
        let open = self.driver.open_file_dialogs();
        if open > 0 {
            self.armed_cancels = self.armed_cancels.saturating_sub(open);
            self.driver.cancel_file_dialogs();
            // The completions arrive on the next pump.
            self.driver.pump(Duration::from_millis(50));
        }
    }

    /// The content area of a window: its child, the backend's root.
    fn content_size(window: &gtk4::ApplicationWindow) -> (f32, f32) {
        match window.child() {
            Some(child) => (child.width() as f32, child.height() as f32),
            None => (window.width() as f32, window.height() as f32),
        }
    }
}

impl TestDriverExt for NativeDriver {
    /// Resize with `set_default_size` and wait for the window manager's
    /// answer to reach the core as `WindowResized`; close through
    /// `close-request`, as the window manager does.
    fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
        let Some(native) = self.driver.window(window) else {
            return;
        };
        match action {
            WindowAction::Resize { width, height } => {
                self.driver.clear_events();
                native.set_default_size(*width as i32, *height as i32);
                let want = (*width, *height);
                let deadline = Instant::now() + RESIZE_TIMEOUT;
                while Instant::now() < deadline {
                    self.driver.pump(Duration::from_millis(20));
                    let resized = self.driver.events().iter().any(|e| {
                        matches!(e, Event::WindowResized { window: w, width, height }
                            if *w == window && (*width, *height) == want)
                    });
                    if resized {
                        break;
                    }
                }
            }
            WindowAction::RequestClose => self.driver.request_close(window),
        }
    }

    fn window(&self, window: WindowId) -> WindowReadback {
        match self.driver.window(window) {
            Some(native) => {
                let (width, height) = Self::content_size(&native);
                WindowReadback::Native {
                    title: native.title().map(|t| t.to_string()).unwrap_or_default(),
                    width,
                    height,
                    open: native.is_visible(),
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

    hooked_methods!(driver, before_input = emulate_file_dialog_response);
}
