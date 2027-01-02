//! [`ShellDriver`]: the shell's half of a test driver, for every content
//! (`line.rs`): the loop, the windows, the real pointer, menus, dialogs, the
//! toolbar, the tray and the system's settings. What is inside a window is its
//! content's: [`Win32TestDriver`](super::driver::Win32TestDriver) has it for
//! the common controls.

use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::{DriverResult, WindowCapture, WindowSnapshot};
use aluminium_core::protocol::{
    Appearance, Environment, Event, Key, Modifiers, PointerButton, WindowId,
};
use aluminium_core::{AluError, UiCore};

use super::alerts::ArmedAlert;
use super::appearance::IMMERSIVE_COLOR_SET;
use super::driver_fiber::PumpFiber;
use super::line::{Content, Measuring, Shell};
use super::menus::ArmedMenu;
use super::state::Shared;
use super::text::get_window_text;
use super::util::wide;
use super::{absorb_panic, process_message, Session};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WAIT_TIMEOUT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::UI::Controls::{EM_REPLACESEL, EM_SETMODIFY, EM_SETSEL};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, GetCapture, GetFocus, GetKeyboardState, SetActiveWindow, SetKeyboardState,
    VkKeyScanW, VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU,
    VK_PROCESSKEY, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClientRect, GetWindowRect, IsWindowVisible, MsgWaitForMultipleObjects,
    PeekMessageW, PostMessageW, PostQuitMessage, SendMessageW, SetCursorPos, SetForegroundWindow,
    SetWindowPos, WindowFromPoint, GA_ROOT, MSG, PM_REMOVE, QS_ALLINPUT, SC_CLOSE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOZORDER, WM_CANCELMODE, WM_COMMAND, WM_DPICHANGED, WM_ENTERMENULOOP,
    WM_EXITMENULOOP, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEMOVE, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETTINGCHANGE,
    WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

/// How long the queue must stay empty for [`ShellDriver::pump`] to
/// consider the loop idle.
const IDLE: Duration = Duration::from_millis(25);

/// Drives the shell of a session for tests, whatever its content is.
///
/// A test driver of a content lends it, and answers for the widgets itself. Its
/// input is real: the pointer goes to what is under the point, and a menu or a
/// dialog is answered through its own controls.
pub struct ShellDriver {
    /// Ends when the driver goes.
    pub(super) session: Session,
    /// The `MK_*` button flags the pointer hooks hold down.
    pub(super) held_buttons: usize,
    /// Set once a pointer hook or a hover action has moved the pointer:
    /// from then on [`ShellDriver::pump`] delivers only the
    /// `WM_MOUSEMOVE`s the driver posted (tagged with [`INJECTED_MOVE`])
    /// to this session's windows, and drops the ones Windows generates
    /// itself. `SetCursorPos` makes the system generate a move of its own
    /// (at the cursor's real, screen-clamped position), and on a hosted
    /// runner the real cursor can move under the window; either would add
    /// a `Move` the scripted sequence never made.
    pub(super) driving_pointer: bool,
    /// The pump, while an alert it opened is left up
    /// ([`hold_next_alert`](Self::hold_next_alert)).
    pub(super) fiber: Option<PumpFiber>,
}

/// A bit outside the `MK_*` flags that marks a `WM_MOUSEMOVE` posted by the
/// driver (see `ShellDriver::driving_pointer`). The pump clears it
/// before the message is dispatched, so the backend never sees it.
pub(super) const INJECTED_MOVE: usize = 1 << 30;

/// How long a hook pumps to deliver what it posted.
pub(super) const HOOK_SETTLE: Duration = Duration::from_millis(100);

impl ShellDriver {
    /// Start a session for `core` with the content that `content` makes, apply
    /// its initial batch and show its windows. `measuring` is `Given` for a
    /// core that has its measurer already.
    pub fn start(
        core: UiCore,
        content: impl FnOnce(Shell, Measuring) -> Result<Rc<dyn Content>, AluError>,
        measuring: Measuring,
    ) -> Result<Self, AluError> {
        // Stubs the clipboard and URLs before the initial batch (WS-5E).
        let session = Session::start(core, content, measuring, true, true)?;
        // A file dialog nobody armed an answer for is cancelled (through
        // its own Cancel button), never left blocking the pump. Dialogs
        // open from the message loop, which has not run yet.
        *session.shared.dialog_responses.borrow_mut() = Some(Default::default());
        // Likewise a context menu nobody armed an answer for is dismissed.
        *session.shared.context_responses.borrow_mut() = Some(Default::default());
        *session.shared.bar_menu_responses.borrow_mut() = Some(Default::default());
        // And an alert nobody armed an answer for is dismissed.
        *session.shared.alert_responses.borrow_mut() = Some(Default::default());
        let driver = ShellDriver {
            session,
            held_buttons: 0,
            driving_pointer: false,
            fiber: None,
        };
        // Best effort: keyboard focus behaves as for a user when the window
        // is in the foreground. Not for a background app, whose windows
        // must never be.
        let background = driver.session.shared.appliance.services.borrow().policy
            == aluminium_core::protocol::ActivationPolicy::Prohibited;
        if let Some(hwnd) = driver.first_window().filter(|_| !background) {
            // SAFETY: hwnd is a live top-level window of this thread.
            unsafe {
                let _ = SetForegroundWindow(hwnd);
            }
        }
        Ok(driver)
    }

    /// Run the message loop until it is idle, `max` has passed, or an alert or
    /// a menu stays up in it.
    pub fn pump(&mut self, max: Duration) {
        self.pump_under_alerts(max);
    }

    /// Whether the time of the last [`pump`](Self::pump) was up before the app
    /// had heard of all that was done: no alert or menu holds it.
    pub fn has_untold(&self) -> bool {
        let shared = &self.session.shared;
        self.fiber.is_none() && !shared.quit.get() && !shared.pending.borrow().is_empty()
    }

    /// The windows the backend has open, in id order.
    pub fn windows(&self) -> Vec<WindowId> {
        let mut ids: Vec<WindowId> = self
            .session
            .shared
            .state
            .borrow()
            .windows
            .keys()
            .map(|id| WindowId(*id))
            .collect();
        ids.sort();
        ids
    }

    /// The core this driver runs.
    pub fn core(&self) -> &UiCore {
        &self.session.shared.core
    }

    /// Every event the backend has delivered to the core since the last
    /// call (or since startup), oldest first.
    pub fn take_events(&mut self) -> Vec<Event> {
        self.session
            .shared
            .event_log
            .borrow_mut()
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// The error that stopped the backend, if any: a failed mutation, or a
    /// panic caught in a window procedure (an app event handler included).
    pub fn take_error(&mut self) -> Option<AluError> {
        // A panic raised by an action sent straight to a control (outside
        // the pump) is still waiting in the panic slot.
        absorb_panic(&self.session.shared);
        self.session.shared.error.borrow_mut().take()
    }

    /// Whether the backend has stopped (the core quit, or an error).
    pub fn is_stopped(&self) -> bool {
        absorb_panic(&self.session.shared);
        self.session.shared.quit.get()
    }

    /// Stand in for the system's light/dark app mode (`None` reads the
    /// real setting again), then deliver the change notification Windows
    /// broadcasts when the user switches it: `WM_SETTINGCHANGE` for
    /// `"ImmersiveColorSet"`, sent to every top-level window. (Windows
    /// broadcasts it with `SendMessageTimeout`; a message carrying a
    /// string pointer cannot be posted, `PostMessageW` refuses it.)
    pub fn set_system_appearance(&mut self, appearance: Option<Appearance>) {
        let shared = &self.session.shared;
        shared.system_override.set(appearance);
        let windows: Vec<HWND> = shared
            .state
            .borrow()
            .windows
            .values()
            .map(|w| w.hwnd)
            .collect();
        for hwnd in windows {
            // SAFETY: sending to a live window of this thread; the string
            // is static.
            unsafe {
                SendMessageW(
                    hwnd,
                    WM_SETTINGCHANGE,
                    Some(WPARAM(0)),
                    Some(LPARAM(IMMERSIVE_COLOR_SET.as_ptr() as isize)),
                );
            }
        }
    }

    /// Arm the answer for the next file dialog the app opens: type the
    /// path into its file name box and press Open or Save, or press Cancel
    /// for `None`. Each call arms one answer; dialogs take them in order,
    /// and a dialog that opens with none armed is cancelled. The dialog
    /// opens for real, modally inside [`ShellDriver::pump`], and a
    /// helper thread answers it through its own controls, as a user would.
    /// `Some` holds at least one path; several (for a dialog with
    /// `multiple`) must share a folder, which the dialog shows.
    pub fn respond_to_next_file_dialog(
        &mut self,
        paths: Option<Vec<std::path::PathBuf>>,
    ) -> Result<(), String> {
        let response = match paths {
            Some(paths) if paths.is_empty() => {
                return Err("an answer that chooses holds at least one path".into())
            }
            response => response,
        };
        self.session
            .shared
            .dialog_responses
            .borrow_mut()
            .get_or_insert_with(Default::default)
            .push_back(response);
        Ok(())
    }

    /// Choose the menu bar item at `path` (the top-level menu's title,
    /// then submenu titles, then the item's) in `window`, as Windows
    /// reports a click on it: the item's `WM_COMMAND` is posted to the
    /// window whose bar shows it, as the menu loop ends. A disabled item cannot be chosen, so
    /// nothing is posted for one. Call [`ShellDriver::pump`] to
    /// deliver it.
    pub fn choose_menu_item(&mut self, window: WindowId, path: &[&str]) -> Result<(), String> {
        let (hwnd, command) = super::menus::bar_item_command(&self.session.shared, window, path)?;
        let command = WPARAM(usize::from(command));
        // SAFETY: messages to a live window of this thread.
        unsafe {
            SendMessageW(hwnd, WM_ENTERMENULOOP, None, None);
            SendMessageW(hwnd, WM_EXITMENULOOP, None, None);
            PostMessageW(Some(hwnd), WM_COMMAND, command, LPARAM(0))
        }
        .map_err(|e| e.to_string())
    }

    /// Arm the answer for the next context menu the backend shows: choose
    /// the item at `path` (submenu titles, then the item's), or dismiss the
    /// menu with Escape for `None` or an empty path. Each call arms one answer; menus take
    /// them in order, and a menu that opens with none armed is dismissed.
    /// The menu opens for real, drawn or native (`TrackPopupMenuEx`), and a
    /// helper thread answers it with the keyboard, as a user would, before
    /// [`ShellDriver::pump`] returns.
    pub fn respond_to_next_context_menu(&mut self, path: Option<&[&str]>) {
        self.session
            .shared
            .context_responses
            .borrow_mut()
            .get_or_insert_with(Default::default)
            .push_back(ArmedMenu::Answer(
                path.map(|p| p.iter().map(|s| s.to_string()).collect()),
            ));
    }

    /// Arm the answer for the next alert the app shows: press the button
    /// at `button` (an index into the buttons as the app gave them), or
    /// dismiss the alert (Escape) for `None`. Each call arms one answer;
    /// alerts take them in order, and one that opens with none armed is
    /// dismissed. The task dialog opens for real, modally inside
    /// [`ShellDriver::pump`], and the answer is clicked through the
    /// dialog's own `TDM_CLICK_BUTTON`.
    pub fn respond_to_next_alert(&mut self, button: Option<usize>) {
        self.arm_alert(button.map_or(ArmedAlert::Escape, ArmedAlert::Button));
    }

    /// For this crate's tests: leave the next file dialogs and alerts
    /// nobody armed an answer for open, as a user would see them, for a
    /// helper thread to observe and close.
    #[cfg(test)]
    pub(super) fn leave_unarmed_dialogs_open(&mut self) {
        *self.session.shared.dialog_responses.borrow_mut() = None;
        *self.session.shared.alert_responses.borrow_mut() = None;
    }

    /// The task dialog of the alert on screen, if one is.
    pub fn alert_dialog(&self) -> Option<HWND> {
        self.session.shared.alerts.borrow().dialog
    }

    fn first_window(&self) -> Option<HWND> {
        let st = self.session.shared.state.borrow();
        let mut ids: Vec<&u32> = st.windows.keys().collect();
        ids.sort();
        ids.first()
            .and_then(|id| st.windows.get(id))
            .map(|w| w.hwnd)
    }

    /// What `window` shows as a window: its title, its content's size, its scale
    /// and insets. `None` for one that never was there.
    pub fn window_snapshot(&self, window: WindowId) -> Option<WindowSnapshot> {
        let Some(hwnd) = self.window_hwnd(window) else {
            // A closed window reads back closed; one that never existed
            // does not read back.
            if !self
                .session
                .shared
                .state
                .borrow()
                .closed_windows
                .contains(&window.0)
            {
                return None;
            }
            let mut closed = WindowSnapshot::new("", 0.0, 0.0);
            closed.open = false;
            return Some(closed);
        };
        let scale = self.window_scale(window);
        let mut client = RECT::default();
        // SAFETY: plain queries on a live window of this thread.
        let open = unsafe {
            let _ = GetClientRect(hwnd, &mut client);
            IsWindowVisible(hwnd).as_bool()
        };
        let insets = super::chrome::insets(&self.session.shared, window);
        // The content's size: under a standard title bar the command bar
        // is above the content, not in it.
        let bar = {
            let st = self.session.shared.state.borrow();
            super::command_bar::content_top_px(&st, window)
        };
        let mut snapshot = WindowSnapshot::new(
            get_window_text(hwnd),
            (client.right - client.left) as f32 / scale,
            (client.bottom - client.top - bar).max(0) as f32 / scale,
        );
        snapshot.open = open;
        snapshot.scale = scale;
        snapshot.insets = insets;
        Some(snapshot)
    }

    /// Make the content of `window` `width` x `height` logical points, as a drag
    /// of its edge does.
    pub fn resize_window(&mut self, window: WindowId, width: f32, height: f32) -> DriverResult {
        let hwnd = self
            .window_hwnd(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        let scale = self.window_scale(window);
        // `height` is the content's: a command bar above it comes on top.
        let bar = {
            let st = self.session.shared.state.borrow();
            super::command_bar::content_top_px(&st, window)
        };
        let (mut outer, mut client) = (RECT::default(), RECT::default());
        // SAFETY: plain queries and a resize of a live window of this
        // thread; SetWindowPos sends WM_SIZE as a user's drag does.
        unsafe {
            let _ = GetWindowRect(hwnd, &mut outer);
            let _ = GetClientRect(hwnd, &mut client);
            let extra_w = (outer.right - outer.left) - (client.right - client.left);
            let extra_h = (outer.bottom - outer.top) - (client.bottom - client.top);
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                (width * scale).round() as i32 + extra_w,
                (height * scale).round() as i32 + bar + extra_h,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .map_err(|e| e.to_string())?;
        }
        self.pump(HOOK_SETTLE);
        Ok(())
    }

    /// Press the close button of `window`.
    pub fn request_window_close(&mut self, window: WindowId) -> DriverResult {
        let hwnd = self
            .window_hwnd(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        // What the close button sends.
        // SAFETY: posting to a live window of this thread.
        unsafe {
            PostMessageW(
                Some(hwnd),
                WM_SYSCOMMAND,
                WPARAM(SC_CLOSE as usize),
                LPARAM(0),
            )
        }
        .map_err(|e| e.to_string())?;
        self.pump(HOOK_SETTLE);
        Ok(())
    }

    /// `PrintWindow` with `PW_RENDERFULLCONTENT` (`capture.rs`).
    pub fn capture(&self, window: WindowId) -> Option<WindowCapture> {
        let hwnd = self.window_hwnd(window)?;
        super::capture::capture(&self.session.shared, window, hwnd)
    }

    /// The maximum tracking size as content points. Our WM_GETMINMAXINFO
    /// handler changes only the minimum. Windows limits the outer rectangle
    /// (including invisible resize borders) against the virtual desktop.
    /// The monitor's work area can be smaller by the taskbar's height.
    pub fn window_content_limit(&self, window: WindowId) -> Option<(f32, f32)> {
        use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
        use windows::Win32::UI::WindowsAndMessaging::{SM_CXMAXTRACK, SM_CYMAXTRACK};

        let hwnd = self.window_hwnd(window)?;
        let outer = screen_rect(hwnd)?;
        // SAFETY: read-only queries for a live window on this thread.
        let (max_width, max_height) = unsafe {
            let dpi = GetDpiForWindow(hwnd);
            if dpi == 0 {
                return None;
            }
            (
                GetSystemMetricsForDpi(SM_CXMAXTRACK, dpi),
                GetSystemMetricsForDpi(SM_CYMAXTRACK, dpi),
            )
        };
        if max_width <= 0 || max_height <= 0 {
            return None;
        }
        // Apply the remaining outer pixels to the measured content. This
        // keeps the actual caption, menu and command bar out of the limit.
        let content = self.window_snapshot(window)?;
        Some((
            content.width + (max_width - (outer.right - outer.left)) as f32 / content.scale,
            content.height + (max_height - (outer.bottom - outer.top)) as f32 / content.scale,
        ))
    }

    /// The insets `window` last reported to its core with
    /// `WindowInsetsChanged` (its Fluent title band and caption buttons);
    /// `None` for a window that never reported any (a standard frame).
    pub fn reported_window_insets(
        &self,
        window: WindowId,
    ) -> Option<aluminium_core::protocol::WindowInsets> {
        self.session
            .shared
            .state
            .borrow()
            .windows
            .get(&window.0)
            .and_then(|w| w.insets)
    }

    /// Move `window` so that all of it lies in its monitor's work area,
    /// clear of the taskbar. Nothing happens if it does already, or if it
    /// fills the work area.
    pub fn keep_in_work_area(&mut self, window: WindowId) {
        if let Some(hwnd) = self.window_hwnd(window) {
            super::driver_front::keep_in_work_area(hwnd);
        }
    }

    /// Show or hide the focus visual and the underlined letters of the
    /// top-level window `hwnd`, as a key or a press there would. Sending
    /// `WM_CHANGEUISTATE` does not: a window takes it from the backend only.
    pub fn set_cues(&self, hwnd: HWND, shown: bool) {
        super::cues::pin(hwnd, shown);
    }

    /// The top-level window of `window`, while it is open.
    pub fn window_hwnd(&self, window: WindowId) -> Option<HWND> {
        self.session
            .shared
            .state
            .borrow()
            .windows
            .get(&window.0)
            .map(|w| w.hwnd)
    }

    /// Press `key` with `modifiers` held, in `window`: the key goes to the
    /// focused control if the window holds the focus, else to the window.
    /// The modifiers are set in this thread's key state for the press (as
    /// the keyboard leaves them) and restored afterwards; `TranslateMessage`
    /// produces the characters, as for a real key. While the focused input
    /// composes, the key arrives as `VK_PROCESSKEY`, as an input method's
    /// does (it types nothing; what the input method makes of it is for
    /// the composition hooks). `composing`: it is an input of the content's
    /// that does.
    pub fn key_press(
        &mut self,
        window: WindowId,
        key: Key,
        modifiers: Modifiers,
        composing: bool,
    ) -> Result<(), String> {
        let top = self
            .window_hwnd(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        let mut vk = virtual_key(key).ok_or_else(|| format!("{key:?} has no virtual key"))?;
        let shared = &self.session.shared;
        // SAFETY: a plain query.
        let focus = unsafe { GetFocus() };
        if composing || super::command_bar::composing_field(shared, focus) {
            // The input method has the key: Windows sends this in its place.
            vk = VK_PROCESSKEY;
        }
        // SAFETY: plain focus queries.
        let target = unsafe {
            let focus = GetFocus();
            if !focus.0.is_null() && GetAncestor(focus, GA_ROOT) == top {
                focus
            } else {
                top
            }
        };
        let mut keys = [0u8; 256];
        // SAFETY: the buffer is the documented 256 bytes.
        unsafe { GetKeyboardState(&mut keys) }.map_err(|e| e.to_string())?;
        let saved = keys;
        for (flag, vks) in [
            (Modifiers::SHIFT, [VK_SHIFT, VK_LSHIFT]),
            (Modifiers::CONTROL, [VK_CONTROL, VK_LCONTROL]),
            (Modifiers::ALT, [VK_MENU, VK_LMENU]),
            (Modifiers::META, [VK_LWIN, VK_LWIN]),
        ] {
            if modifiers.contains(flag) {
                for vk in vks {
                    keys[vk.0 as usize] = 0x80;
                }
            }
        }
        let alt = modifiers.contains(Modifiers::ALT);
        let (down, up, context) = if alt {
            (WM_SYSKEYDOWN, WM_SYSKEYUP, 1 << 29)
        } else {
            (WM_KEYDOWN, WM_KEYUP, 0)
        };
        // SAFETY: the key state buffer is 256 bytes; posting to a live
        // window of this thread.
        unsafe {
            SetKeyboardState(&keys).map_err(|e| e.to_string())?;
            let _ = PostMessageW(
                Some(target),
                down,
                WPARAM(vk.0 as usize),
                LPARAM(1 | context),
            );
            let _ = PostMessageW(
                Some(target),
                up,
                WPARAM(vk.0 as usize),
                LPARAM((0xC000_0001u32 as isize) | context),
            );
        }
        self.pump(HOOK_SETTLE);
        // SAFETY: as above.
        unsafe {
            let _ = SetKeyboardState(&saved);
        }
        Ok(())
    }

    /// Stand `environment` in for the system's settings (`None`: the
    /// system's again), then broadcast `WM_SETTINGCHANGE` as Windows does
    /// when one changes.
    pub fn simulate_environment(&mut self, environment: Option<Environment>) {
        let shared = self.session.shared.clone();
        shared.environment_override.set(environment);
        let broadcast = shared.state.borrow().broadcast_hwnd;
        // SAFETY: a message to the session's live broadcast window (sent:
        // Windows refuses to post WM_SETTINGCHANGE).
        unsafe {
            SendMessageW(
                broadcast,
                WM_SETTINGCHANGE,
                Some(WPARAM(0)),
                Some(LPARAM(0)),
            );
        }
        self.pump(HOOK_SETTLE);
    }

    /// Press `button` at `(x, y)`, logical points from `window`'s client
    /// origin, with `modifiers` (Shift and Control) held. See
    /// [`ShellDriver::pointer_move`] for how the press is delivered.
    pub fn pointer_down(
        &mut self,
        window: WindowId,
        at: (f32, f32),
        button: PointerButton,
        modifiers: Modifiers,
    ) -> Result<(), String> {
        let (msg, flag) = button_messages(button).0;
        self.held_buttons |= flag;
        self.mouse(window, at, msg, modifiers)
    }

    /// Release `button` at `(x, y)` (see [`ShellDriver::pointer_down`]).
    pub fn pointer_up(
        &mut self,
        window: WindowId,
        at: (f32, f32),
        button: PointerButton,
        modifiers: Modifiers,
    ) -> Result<(), String> {
        let (msg, flag) = button_messages(button).1;
        self.held_buttons &= !flag;
        self.mouse(window, at, msg, modifiers)
    }

    /// Move the pointer to `(x, y)`, logical points from `window`'s client
    /// origin (with the buttons the hooks hold down). The real cursor
    /// moves there; the message goes to the capture window if this thread
    /// has one, else to the window `WindowFromPoint` finds there (which
    /// hit-tests with `WM_NCHITTEST`, so a window answering
    /// `HTTRANSPARENT` passes it on), posted with its client coordinates,
    /// as the mouse delivers it.
    pub fn pointer_move(
        &mut self,
        window: WindowId,
        at: (f32, f32),
        modifiers: Modifiers,
    ) -> Result<(), String> {
        self.mouse(window, at, WM_MOUSEMOVE, modifiers)
    }

    /// The system takes the pointer away (`WM_CANCELMODE`, as for a system
    /// gesture or modal UI), ending any capture.
    pub fn cancel_pointer(&mut self) {
        self.held_buttons = 0;
        // SAFETY: plain capture query; posting to a live window.
        unsafe {
            let capture = GetCapture();
            if !capture.0.is_null() {
                let _ = PostMessageW(Some(capture), WM_CANCELMODE, WPARAM(0), LPARAM(0));
            }
        }
        self.pump(HOOK_SETTLE);
    }

    pub(super) fn screen_point(
        &self,
        window: WindowId,
        (x, y): (f32, f32),
    ) -> Result<(POINT, HWND), String> {
        let root = self
            .window_hwnd(window)
            .ok_or_else(|| format!("no window {window:?}"))?;
        let scale = self.window_scale(window);
        // Window space is the content's: below the command bar.
        let top = super::command_bar::content_top_px(&self.session.shared.state.borrow(), window);
        let mut point = POINT {
            x: (x * scale).round() as i32,
            y: (y * scale).round() as i32 + top,
        };
        // SAFETY: point is valid for reads and writes.
        unsafe {
            let _ = ClientToScreen(root, &mut point);
        }
        Ok((point, root))
    }

    /// Where `at`, in the content of `window`, is on the screen, in pixels:
    /// for a content's driver that sends the mouse's input itself. With
    /// `in_front` the window is raised over every other first and has the
    /// foreground, and the point has to be on it. From then on the pump
    /// delivers the system's own moves again. Without it, a button is held.
    ///
    /// # Errors
    ///
    /// The window is not open; or another is at that point; or another program
    /// came to the front while the button was held, which ends the press. The
    /// error names that window, or that program.
    pub fn on_screen(
        &mut self,
        window: WindowId,
        at: (f32, f32),
        in_front: bool,
    ) -> Result<(i32, i32), String> {
        let (point, root) = self.screen_point(window, at)?;
        if in_front {
            self.driving_pointer = false;
            super::driver_front::bring_to_front(root);
            // SAFETY: plain hit-test queries.
            let there = unsafe { WindowFromPoint(point) };
            // SAFETY: as above.
            if unsafe { GetAncestor(there, GA_ROOT) } != root {
                let what = super::driver_front::describe_window(there);
                return Err(format!(
                    "the point {at:?} is not over {window:?}: {what} is there"
                ));
            }
        } else if let Some(what) = super::driver_front::other_program_in_front() {
            return Err(format!(
                "another program came to the front while a button was held, and ended the press: {what}"
            ));
        }
        Ok((point.x, point.y))
    }

    fn mouse(
        &mut self,
        window: WindowId,
        at: (f32, f32),
        msg: u32,
        modifiers: Modifiers,
    ) -> Result<(), String> {
        let (screen, root) = self.screen_point(window, at)?;
        self.mouse_at(root, screen, msg, modifiers)
            .map_err(|why| format!("the point {at:?} is not over {window:?}: {why}"))
    }

    /// Post mouse message `msg` at screen point `screen` to whatever is
    /// there in top-level window `root` (or has the capture), the cursor
    /// moved there first, `root` raised above every other window and put
    /// in the foreground; `Err`, naming the window that is there instead
    /// (its class, title and process), when the point is still not over
    /// `root`.
    pub(super) fn mouse_at(
        &mut self,
        root: HWND,
        screen: POINT,
        msg: u32,
        modifiers: Modifiers,
    ) -> Result<(), String> {
        activate_root(root);
        self.driving_pointer = true;
        // Over any other window (a console, say) and in the foreground, so
        // the point is over ours as it is for a user clicking it.
        super::driver_front::bring_to_front(root);
        // SAFETY: plain cursor and hit-test calls; posting to a live window
        // of this thread.
        unsafe {
            let _ = SetCursorPos(screen.x, screen.y);
            let capture = GetCapture();
            let target = if capture.0.is_null() {
                WindowFromPoint(screen)
            } else {
                capture
            };
            let ours = GetAncestor(target, GA_ROOT) == root || !capture.0.is_null();
            if target.0.is_null() || !ours {
                return Err(format!(
                    "{} is there",
                    super::driver_front::describe_window(target)
                ));
            }
            let mut client = screen;
            let _ = ScreenToClient(target, &mut client);
            let mut flags = self.held_buttons;
            if modifiers.contains(Modifiers::SHIFT) {
                flags |= 0x0004;
            }
            if modifiers.contains(Modifiers::CONTROL) {
                flags |= 0x0008;
            }
            if msg == WM_MOUSEMOVE {
                flags |= INJECTED_MOVE;
            }
            let _ = PostMessageW(
                Some(target),
                msg,
                WPARAM(flags),
                mouse_lparam(client.x, client.y),
            );
        }
        self.pump(HOOK_SETTLE);
        Ok(())
    }

    /// Move `window` to a display with backing scale `scale`: the
    /// `WM_DPICHANGED` Windows sends, with the window's rectangle scaled
    /// as the suggested one.
    pub fn simulate_scale(&mut self, window: WindowId, scale: f32) -> Result<(), String> {
        let hwnd = self
            .window_hwnd(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        if !(scale.is_finite() && scale > 0.0) {
            return Err(format!("invalid scale {scale}"));
        }
        let dpi = (scale * 96.0).round() as usize;
        let old = {
            let st = self.session.shared.state.borrow();
            st.windows.get(&window.0).map_or(96, |w| w.dpi).max(1)
        };
        let rect = screen_rect(hwnd).ok_or("GetWindowRect failed")?;
        let mut client = RECT::default();
        // SAFETY: client is valid for writes; hwnd is live.
        unsafe { GetClientRect(hwnd, &mut client) }.map_err(|e| e.to_string())?;
        let grow = |v: i32| (v as f32 * dpi as f32 / old as f32).round() as i32;
        // The client area scales, so the window keeps its logical size;
        // the frame stays as drawn, since the window's real DPI does not
        // change in a simulation.
        let (client_w, client_h) = (client.right - client.left, client.bottom - client.top);
        let frame_w = (rect.right - rect.left) - client_w;
        let frame_h = (rect.bottom - rect.top) - client_h;
        let suggested = RECT {
            left: rect.left,
            top: rect.top,
            right: rect.left + frame_w + grow(client_w),
            bottom: rect.top + frame_h + grow(client_h),
        };
        // SAFETY: lParam points at the suggested rectangle, which outlives
        // the synchronous send (the system sends it too).
        unsafe {
            SendMessageW(
                hwnd,
                WM_DPICHANGED,
                Some(WPARAM(dpi << 16 | dpi)),
                Some(LPARAM(&suggested as *const RECT as isize)),
            );
        }
        self.pump(HOOK_SETTLE);
        Ok(())
    }

    /// [`ShellDriver::set_system_appearance`], delivered.
    pub fn simulate_system_appearance(
        &mut self,
        appearance: Option<Appearance>,
    ) -> Result<(), String> {
        self.set_system_appearance(appearance);
        self.pump(HOOK_SETTLE);
        Ok(())
    }

    /// Dismiss every open file dialog, as the user pressing Cancel would.
    /// In a driver session a dialog with no armed answer is cancelled as
    /// soon as it opens, so this only delivers what is still queued.
    pub fn cancel_file_dialogs(&mut self) -> Result<(), String> {
        self.pump(HOOK_SETTLE);
        Ok(())
    }

    /// Requests the backend refused, with the reason (each once).
    pub fn refusals(&self) -> Vec<String> {
        self.session.shared.state.borrow().notes.clone()
    }

    /// The backing scale the backend last reported to the core for
    /// `window` (`WindowScaleChanged`; a window created at 96 DPI starts at
    /// the core's default of 1.0, which goes unreported). 1.0 for a window
    /// that is not open.
    pub fn window_scale(&self, window: WindowId) -> f32 {
        let st = self.session.shared.state.borrow();
        st.windows
            .get(&window.0)
            .map_or(1.0, |w| w.dpi.max(1) as f32 / 96.0)
    }

    /// The colour `color` resolves to in `window`, through the window's
    /// palette (`appearance.rs`), as the backend paints it: for
    /// `SystemColor::Accent`, the user's accent or Windows' default.
    /// `None` for a window that is not open. For tests and visual
    /// captures, which record the accent native controls drew with.
    pub fn resolved_system_color(
        &self,
        window: WindowId,
        color: aluminium_core::protocol::SystemColor,
    ) -> Option<aluminium_core::Rgba> {
        let st = self.session.shared.state.borrow();
        let palette = st.windows.get(&window.0)?.palette;
        Some(super::palette::resolve(
            aluminium_core::protocol::ColorValue::System(color),
            palette,
        ))
    }
}

pub(super) fn screen_rect(hwnd: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    // SAFETY: rect is valid for writes.
    unsafe { GetWindowRect(hwnd, &mut rect) }
        .is_ok()
        .then_some(rect)
}

pub(super) fn post_key(hwnd: HWND, key: VIRTUAL_KEY) {
    // Repeat count 1; the key-up has the previous-state and transition
    // bits set, as the keyboard driver sends them.
    // SAFETY: posting to a live window of this thread.
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_KEYDOWN, WPARAM(key.0 as usize), LPARAM(1));
        let _ = PostMessageW(
            Some(hwnd),
            WM_KEYUP,
            WPARAM(key.0 as usize),
            LPARAM(0xC000_0001u32 as isize),
        );
    }
}

/// The down and up messages of `button`, each with its `MK_*` flag.
fn button_messages(button: PointerButton) -> ((u32, usize), (u32, usize)) {
    match button {
        PointerButton::Secondary => ((WM_RBUTTONDOWN, 0x0002), (WM_RBUTTONUP, 0x0002)),
        PointerButton::Middle => ((WM_MBUTTONDOWN, 0x0010), (WM_MBUTTONUP, 0x0010)),
        _ => ((WM_LBUTTONDOWN, 0x0001), (WM_LBUTTONUP, 0x0001)),
    }
}

/// A mouse message's packed client coordinates.
pub(super) fn mouse_lparam(x: i32, y: i32) -> LPARAM {
    LPARAM(((y as u16 as isize) << 16) | x as u16 as isize)
}

/// Make the top-level window holding `hwnd` this thread's active window.
pub(super) fn activate_root(hwnd: HWND) {
    // SAFETY: plain window-manager calls on a live window of this thread.
    unsafe {
        let root = GetAncestor(hwnd, GA_ROOT);
        if !root.0.is_null() && GetActiveWindow() != root {
            let _ = SetActiveWindow(root);
        }
    }
}

/// Whether `hwnd` is, or is inside, one of this session's windows.
fn owns(shared: &Shared, hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    // SAFETY: plain window-manager query.
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    shared
        .try_state()
        .is_ok_and(|st| st.window_ids.contains_key(&super::util::key(root)))
        || super::drawn_menu::is_popup(shared, root)
}

/// The message loop of [`ShellDriver::pump`]: until it is idle,
/// `deadline`, or the session ends.
pub(super) fn pump_loop(shared: &Rc<Shared>, driving_pointer: bool, deadline: Instant) {
    let mut msg = MSG::default();
    loop {
        // SAFETY: msg is valid for writes; None = any window of this
        // thread, plus thread messages.
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            if msg.message == WM_QUIT {
                // Always the host's: the backend never posts WM_QUIT
                // (see `wake_loop`). Put it back, with its exit code,
                // for the host's loop.
                // SAFETY: re-posts the host's quit request.
                unsafe { PostQuitMessage(msg.wParam.0 as i32) };
                return;
            }
            if msg.message == WM_MOUSEMOVE {
                if msg.wParam.0 & INJECTED_MOVE != 0 {
                    msg.wParam.0 &= !INJECTED_MOVE;
                } else if driving_pointer && owns(shared, msg.hwnd) {
                    // Generated by Windows, not the scripted input.
                    continue;
                }
            }
            process_message(shared, &msg);
            absorb_panic(shared);
            // A menu being answered ends first, as a native one does, whose
            // loop is inside the message that opened it.
            if super::drawn_menu::answering(shared) && !shared.quit.get() {
                continue;
            }
            // A message that keeps the queue busy (a timer handler
            // slower than its interval) must not hold the caller past
            // its deadline.
            if shared.quit.get() || Instant::now() >= deadline {
                return;
            }
        }
        absorb_panic(shared);
        let now = Instant::now();
        let answering = super::drawn_menu::answering(shared);
        if shared.quit.get() || (now >= deadline && !answering) {
            return;
        }
        let wait = if answering {
            IDLE
        } else {
            (deadline - now).min(IDLE)
        };
        // SAFETY: waits on this thread's queue only (no handles).
        let woke =
            unsafe { MsgWaitForMultipleObjects(None, false, wait.as_millis() as u32, QS_ALLINPUT) };
        if woke == WAIT_TIMEOUT && !answering {
            return; // idle
        }
    }
}

/// Replace an EDIT's text as typing would: select everything, then
/// replace the selection (undoable, raises `EN_CHANGE` once).
pub(super) fn type_into(hwnd: HWND, text: &str) {
    let text_w = wide(text);
    // SAFETY: hwnd is a live EDIT; the string outlives the call.
    unsafe {
        SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        SendMessageW(
            hwnd,
            EM_REPLACESEL,
            Some(WPARAM(1)),
            Some(LPARAM(text_w.as_ptr() as isize)),
        );
        // Typing marks the control modified (NumberInput commits only
        // modified text).
        SendMessageW(hwnd, EM_SETMODIFY, Some(WPARAM(1)), None);
    }
}

/// The virtual key for `key`; characters through the keyboard layout.
fn virtual_key(key: Key) -> Option<VIRTUAL_KEY> {
    let vk = match key {
        Key::Enter => 0x0D,
        Key::Tab => 0x09,
        Key::Space => 0x20,
        Key::Escape => 0x1B,
        Key::Backspace => 0x08,
        Key::Insert => 0x2D,
        Key::Delete => 0x2E,
        Key::ArrowLeft => 0x25,
        Key::ArrowRight => 0x27,
        Key::ArrowUp => 0x26,
        Key::ArrowDown => 0x28,
        Key::Home => 0x24,
        Key::End => 0x23,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::F(n @ 1..=24) => 0x70 + u16::from(n) - 1,
        Key::F(_) => return None,
        Key::Character(c) if c.is_ascii_alphanumeric() => c.to_ascii_uppercase() as u16,
        Key::Character(c) => {
            let mut buf = [0u16; 2];
            let unit = *c.encode_utf16(&mut buf).first()?;
            // SAFETY: plain keyboard-layout query.
            let scan = unsafe { VkKeyScanW(unit) };
            if scan == -1 {
                return None;
            }
            (scan as u16) & 0xFF
        }
        _ => return None,
    };
    Some(VIRTUAL_KEY(vk))
}
