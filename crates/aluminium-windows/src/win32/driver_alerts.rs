//! [`ShellDriver`] and the alerts and context menus it leaves up: the
//! pump that returns under one ([`super::driver_fiber`]), and reading back what is on screen.

use std::time::{Duration, Instant};

use aluminium_core::inspect::{AlertResponse, DriverResult};
use aluminium_core::protocol::{Key, WindowId};

use super::alerts::{self, ArmedAlert};
use super::driver_fiber::PumpFiber;
use super::driver_shell::{pump_loop, ShellDriver};
use super::menus::{self, ArmedMenu};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

/// How long a pump waits at most for a held `NonBlocking` alert to open, and for
/// an answer to do what it does.
const SETTLES: Duration = Duration::from_secs(5);

impl ShellDriver {
    /// Arm the next alert to stay up, unanswered, so a test can read it
    /// back ([`alert_titles`](Self::alert_titles)), capture it or use the
    /// app under it, whatever the alert blocks. The next answer armed while
    /// it is up goes to it. A key that closes nothing (Return on an alert
    /// with no default button) leaves an alert up the same way. A held
    /// alert ends, unreported, when its window closes or with the driver.
    ///
    /// `pump` returns once the dialog is idle: at a tick of its timer, up
    /// to 200 ms later, however short its `max`.
    pub fn hold_next_alert(&mut self) {
        self.arm_alert(ArmedAlert::Hold);
    }

    /// The titles of the alerts on screen for `window`, front first, as the
    /// task dialogs show them (their main instruction, read through UI
    /// Automation), or as an alert drawn inside its window does (its title,
    /// which is also its dialog's name).
    pub fn alert_titles(&self, window: WindowId) -> Vec<String> {
        let shared = self.session.shared.clone();
        let read = |dialog| {
            if let Some(title) = super::drawn_alert::title_of(&shared, dialog) {
                return title;
            }
            match super::uia::main_instruction(dialog) {
                Ok(title) => title,
                Err(why) => format!("(cannot read the alert: {why})"),
            }
        };
        self.alert_dialogs(window).into_iter().map(read).collect()
    }

    /// The task dialogs of the alerts on screen for `window`, front first.
    pub fn alert_dialogs(&self, window: WindowId) -> Vec<HWND> {
        alerts::dialogs_of(&self.session.shared, window)
    }

    /// Drawn alert `dialog` (one of [`alert_dialogs`](Self::alert_dialogs))
    /// as it shows, rendered into memory by its own painting, wherever it
    /// is on screen; `None` for a task dialog, which only Windows draws.
    /// Its client area: the window's client area for a blocking alert, the
    /// card alone otherwise.
    pub fn drawn_alert_image(
        &self,
        dialog: HWND,
    ) -> Option<aluminium_core::inspect::WindowCapture> {
        super::drawn_alert::render(&self.session.shared, dialog)
    }

    /// Arm the next context menu to stay up, so a test can read it back
    /// ([`held_context_menu_items`](Self::held_context_menu_items)) and
    /// capture it. It is the real menu, in its own modal loop. The next
    /// answer armed while it is up
    /// ([`respond_to_next_context_menu`](Self::respond_to_next_context_menu))
    /// goes to it; unanswered, it ends with its widget or the driver,
    /// unreported.
    pub fn hold_next_context_menu(&mut self) {
        self.session
            .shared
            .context_responses
            .borrow_mut()
            .get_or_insert_with(Default::default)
            .push_back(ArmedMenu::Hold);
    }

    /// The window of the context menu held over `window`.
    pub fn held_context_menu(&self, window: WindowId) -> Option<HWND> {
        menus::held_popup(&self.session.shared, window)
    }

    /// The items the context menu held over `window` shows, from the menu
    /// itself: separators left out, a submenu's title followed by ` ▸`.
    pub fn held_context_menu_items(&self, window: WindowId) -> Option<Vec<String>> {
        self.held_context_menu(window).map(|popup| {
            super::drawn_menu::titles(&self.session.shared, popup)
                .unwrap_or_else(|| super::driver_menus::popup_menu_items(popup))
        })
    }

    /// The menu open that the backend draws, as it is on the screen: a
    /// picture of each of its levels, the first below, with its shadow, and
    /// where on the screen its top left corner is. Empty while there is
    /// none, or a native one.
    pub fn drawn_menu_images(&self) -> Vec<(aluminium_core::inspect::WindowCapture, (i32, i32))> {
        super::drawn_menu::pictures(&self.session.shared)
    }

    /// The items of the drawn context menu opened last, as
    /// [`held_context_menu_items`](Self::held_context_menu_items) gives
    /// them, also once it is closed.
    pub fn last_drawn_menu_items(&self) -> Option<Vec<String>> {
        super::drawn_menu::last_titles(&self.session.shared)
    }

    /// Forget it: [`last_drawn_menu_items`](Self::last_drawn_menu_items) is
    /// `None` until another opens.
    pub fn forget_drawn_menu(&mut self) {
        super::drawn_menu::forget_titles(&self.session.shared);
    }

    /// Arm the answer for the next alert, by a button or a key
    /// ([`respond_to_next_alert`](Self::respond_to_next_alert) knows buttons
    /// only).
    ///
    /// # Errors
    ///
    /// An answer that no alert of Windows takes: another key.
    pub fn answer_next_alert(&mut self, response: AlertResponse) -> DriverResult {
        let armed = match response {
            AlertResponse::Button(index) => ArmedAlert::Button(index),
            AlertResponse::Key(Key::Enter) => ArmedAlert::Return,
            AlertResponse::Key(Key::Escape) | AlertResponse::Dismiss => ArmedAlert::Escape,
            other => return Err(format!("the driver cannot answer an alert with {other:?}")),
        };
        self.arm_alert(armed);
        Ok(())
    }

    pub(super) fn arm_alert(&mut self, armed: ArmedAlert) {
        let shared = &self.session.shared;
        shared
            .alert_responses
            .borrow_mut()
            .get_or_insert_with(Default::default)
            .push_back(armed);
        alerts::offer_answers(shared);
    }

    /// The pump, on a fiber while an alert may stay up in it, and on until
    /// a held alert with a thread of its own is up, and an answer given to one
    /// that is drawn or has its own thread has closed it or not.
    pub(super) fn pump_under_alerts(&mut self, max: Duration) {
        self.pump_on_a_fiber(max);
        let shared = self.session.shared.clone();
        let deadline = Instant::now() + SETTLES;
        while (alerts::held_one_is_opening(&shared) || alerts::one_is_answering(&shared))
            && !shared.quit.get()
            && Instant::now() < deadline
        {
            self.pump_on_a_fiber(Duration::from_millis(10));
        }
    }

    fn pump_on_a_fiber(&mut self, max: Duration) {
        let shared = self.session.shared.clone();
        let deadline = Instant::now() + max;
        alerts::offer_answers(&shared);
        super::drawn_alert::answer_now(&shared);
        // A native menu left up is under a fiber; a drawn one needs none.
        menus::resume_held(&shared);
        loop {
            let under_an_alert = self.fiber.is_some();
            if !under_an_alert {
                let (of_fiber, driving) = (shared.clone(), self.driving_pointer);
                self.fiber = (alerts::may_hold(&shared)
                    || menus::may_hold(&shared)
                    || super::drawn_menu_bar::may_hold(&shared))
                .then(|| PumpFiber::new(move || pump_loop(&of_fiber, driving, deadline)))
                .flatten();
            }
            let Some(fiber) = &self.fiber else {
                return pump_loop(&shared, self.driving_pointer, deadline);
            };
            match fiber.resume() {
                Ok(false) => return, // an alert or a menu is up and waits
                Ok(true) => self.fiber = None,
                Err(panic) => {
                    self.fiber = None;
                    std::panic::resume_unwind(panic);
                }
            }
            if !under_an_alert {
                return;
            }
            // The alert closed: the app's own loop has the rest of the time.
        }
    }
}

impl Drop for ShellDriver {
    /// End an alert held up, and the pump under it, while the session is
    /// whole: its windows close through the core, as without one, which
    /// takes their dialogs down unreported.
    fn drop(&mut self) {
        let Some(fiber) = self.fiber.take() else {
            return;
        };
        let shared = self.session.shared.clone();
        shared.quit.set(true); // no further alert opens
        menus::end_held(&shared);
        super::close_open_windows(&shared);
        let dialog = shared.alerts.borrow().dialog;
        if let Some(dialog) = dialog {
            // With no window, or one that refused to close.
            // SAFETY: the live dialog of this thread.
            unsafe {
                let _ = DestroyWindow(dialog);
            }
        }
        // Its modal loop ends once it runs again. (Were it not to, the fiber
        // is left behind, not deleted under live frames.)
        if !matches!(fiber.resume(), Ok(true)) {
            eprintln!("aluminium: an alert or a menu outlived its test driver");
        }
    }
}
