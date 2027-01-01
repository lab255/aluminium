//! [`ShellDriver`] and what the system asks and is asked of: status items, quit
//! requests, the clipboard and URLs.
//!
//! Inputs take the platform's own paths where a test can reach them: a
//! status item click is the shell's callback message posted to the tray
//! window (the notification area itself belongs to Explorer); a quit
//! request is `WM_QUERYENDSESSION` sent as Windows sends it at logoff.
//! The clipboard and `OpenUrl` are stubbed at the boundary (see
//! `services.rs`) unless a test opts back into the system clipboard.

use std::time::Duration;

use aluminium_core::protocol::{PointerButton, StatusItemId, WindowId};

use super::driver_shell::ShellDriver;
use super::state::Shared;

use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, PostMessageW, SendMessageW, WM_CONTEXTMENU, WM_MBUTTONUP, WM_QUERYENDSESSION,
};

/// Set up a driver session's boundaries: status menus nobody armed an
/// answer for are dismissed; the clipboard and URLs are recorded.
pub(super) fn arm(shared: &Shared) {
    shared.appliance.tray.borrow_mut().responses = Some(Default::default());
    shared.appliance.services.borrow_mut().stub = Some(Default::default());
}

/// What the driver reads back of a status item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusItemReadback {
    /// The tooltip handed to the shell (its accessible name).
    pub tooltip: String,
    /// It shows its own icon (drawn from its `Icon`), not the stock one.
    pub has_icon: bool,
    /// The notification area has the icon (a no-change `NIM_MODIFY`
    /// succeeds).
    pub registered: bool,
}

impl ShellDriver {
    // ---- status items ------------------------------------------------------

    /// The status items shown, ascending.
    pub fn status_items(&self) -> Vec<StatusItemId> {
        super::tray::ids(&self.session.shared)
    }

    /// What the notification area was given for status item `id`.
    pub fn status_item(&self, id: StatusItemId) -> Option<StatusItemReadback> {
        super::tray::readback(&self.session.shared, id).map(|(tooltip, has_icon, registered)| {
            StatusItemReadback {
                tooltip,
                has_icon,
                registered,
            }
        })
    }

    /// Arm the answer to the next status menu that opens: the titles of
    /// the item to choose (submenus, then the item), or `None` to dismiss
    /// it.
    pub fn respond_to_next_status_menu(&mut self, path: Option<&[&str]>) {
        let path = path.map(|p| p.iter().map(|s| (*s).to_owned()).collect());
        if let Some(answers) = self
            .session
            .shared
            .appliance
            .tray
            .borrow_mut()
            .responses
            .as_mut()
        {
            answers.push_back(path);
        }
    }

    /// How many status menus have opened.
    pub fn status_menus_opened(&self) -> usize {
        self.session.shared.appliance.tray.borrow().menus_opened
    }

    /// Click status item `id` with `button`: the shell's
    /// `NOTIFYICON_VERSION_4` callback for that gesture, posted to the
    /// tray window at the cursor, then delivered by the pump. An item with
    /// a menu opens it (answered as armed).
    pub fn click_status_item_with(
        &mut self,
        id: StatusItemId,
        button: PointerButton,
    ) -> Result<(), String> {
        let (owner, icon, message) = super::tray::callback_target(&self.session.shared, id)
            .ok_or_else(|| format!("no status item {}", id.0))?;
        let event = match button {
            PointerButton::Primary => 0x0400, // NIN_SELECT
            PointerButton::Secondary => WM_CONTEXTMENU,
            _ => WM_MBUTTONUP,
        };
        let mut at = POINT::default();
        // SAFETY: at is valid for writes.
        let _ = unsafe { GetCursorPos(&mut at) };
        let anchor = ((at.y as u16 as usize) << 16) | at.x as u16 as usize;
        // SAFETY: posting to the session's live tray window.
        unsafe {
            PostMessageW(
                Some(owner),
                message,
                WPARAM(anchor),
                LPARAM(((icon << 16) | event) as isize),
            )
        }
        .map_err(|e| e.to_string())?;
        self.pump(Duration::from_millis(200));
        Ok(())
    }

    /// Hold the core's timers (`true`), or let them run again: while they
    /// are held no `Event::Tick` reaches the core, so a toast stays up and
    /// an app's clock stands still however long a slow machine takes. Ticks
    /// that fall due meanwhile are dropped, not saved up. The test kit holds
    /// them for a visual capture.
    pub fn hold_timers(&mut self, held: bool) {
        self.session.shared.timers_held.set(held);
    }

    /// Whether [`hold_timers`](Self::hold_timers) holds them.
    pub fn timers_held(&self) -> bool {
        self.session.shared.timers_held.get()
    }

    /// Ask the app to quit as Windows does at logoff: `WM_QUERYENDSESSION`
    /// to the session's broadcast window. Returns whether it agreed.
    pub fn quit_request(&mut self) -> bool {
        let target = self.session.shared.state.borrow().broadcast_hwnd;
        if target.0.is_null() {
            return false;
        }
        // SAFETY: sending to a live window of this thread.
        let agreed = unsafe { SendMessageW(target, WM_QUERYENDSESSION, None, None) };
        agreed.0 != 0
    }

    /// Whether `window` would get a taskbar button (the accessory policy
    /// removes it).
    pub fn has_taskbar_presence(&self, window: WindowId) -> Option<bool> {
        self.window_hwnd(window)
            .map(super::services::has_taskbar_presence)
    }

    // ---- clipboard and URLs ------------------------------------------------

    /// Write `SetClipboardText` to the system clipboard from now on,
    /// instead of the driver's private one.
    pub fn use_system_clipboard(&mut self) {
        if let Some(stub) = self
            .session
            .shared
            .appliance
            .services
            .borrow_mut()
            .stub
            .as_mut()
        {
            stub.system_clipboard = true;
        }
    }

    /// The text on the clipboard the backend writes: the driver's private
    /// one, or the system's after [`use_system_clipboard`](Self::use_system_clipboard).
    pub fn read_clipboard(&self) -> Result<Option<String>, String> {
        let shared = &self.session.shared;
        {
            let services = shared.appliance.services.borrow();
            if let Some(stub) = services.stub.as_ref() {
                if !stub.system_clipboard {
                    return Ok(stub.clipboard.clone());
                }
            }
        }
        let owner = shared.state.borrow().timer_hwnd;
        super::clipboard::read_system_clipboard(owner)
    }

    /// URLs `OpenUrl` asked to open, in order (recorded, never opened).
    pub fn opened_urls(&self) -> Vec<String> {
        self.session
            .shared
            .appliance
            .services
            .borrow()
            .stub
            .as_ref()
            .map(|s| s.opened_urls.clone())
            .unwrap_or_default()
    }

    /// `OpenUrl` is already intercepted in a driver session (WS-7D's
    /// `intercept_open_url`).
    pub fn intercept_open_url(&mut self) -> Result<(), String> {
        Ok(())
    }

    /// The program the shell would open `url` with (nothing is opened).
    pub fn url_handler(url: &str) -> Option<String> {
        super::services::url_handler(url)
    }

    // ---- changes of the core's ------------------------------------------------

    /// Apply `batch` to the backend as if the core had sent it, outside
    /// any event (two `Url`s in quick succession, say).
    pub fn apply_mutations(
        &mut self,
        batch: Vec<aluminium_core::protocol::Mutation>,
    ) -> Result<(), String> {
        super::batch::apply_batch(&self.session.shared, batch).map_err(|e| format!("{e:?}"))
    }
}
