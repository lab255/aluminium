//! [`Win32TestDriver`]: the conformance-suite driver for the Win32 backend.
//!
//! It runs the real backend (visual styles, window classes, the message
//! loop with `IsDialogMessageW`) on the calling thread, but pumps the loop
//! in slices instead of blocking. Native state is read back from the
//! controls themselves (`GetWindowRect`, `WM_GETTEXT`, `BM_GETCHECK`,
//! `TBM_GETPOS`, ...), not from the backend's bookkeeping, and actions go
//! through the controls (`BM_CLICK`, `EM_REPLACESEL`, posted key messages),
//! so the events they raise take the same path a user's would.

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::{
    AlertResponse, BackendTestDriver, DriverResult, NativeAction, PointerPress, WidgetSnapshot,
    WindowCapture, WindowSnapshot,
};
use aluminium_core::protocol::{
    Appearance, ButtonStyle, ControlSize, CursorKind, Environment, Event, Key, Modifiers,
    NativeParent, PointerButton, Rect, StatusItemId, TextMeasurer, ToolbarItemId, Truncation,
    WidgetId, WidgetKind, WindowId,
};
use aluminium_core::{AluError, App, UiCore};

use super::alerts::ArmedAlert;
use super::appearance::IMMERSIVE_COLOR_SET;
use super::comctl::comctl32;
use super::driver_fiber::PumpFiber;
use super::driver_place::Place;
use super::menus::ArmedMenu;
use super::state::Shared;
use super::util::{key, wide};
use super::widgets::get_window_text;
use super::{absorb_panic, process_message, Session, PROGRESS_TICKS, SLIDER_TICKS, TBM_GETPOS};
use crate::logic::format_number;

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WAIT_TIMEOUT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, MapWindowPoints, ScreenToClient};
use windows::Win32::System::SystemServices::{SS_ELLIPSISMASK, SS_ENDELLIPSIS, SS_PATHELLIPSIS};
use windows::Win32::UI::Controls::{
    BST_CHECKED, EM_REPLACESEL, EM_SETMODIFY, EM_SETSEL, PBM_GETPOS, PBS_MARQUEE, TBM_SETPOS,
    TB_THUMBPOSITION, WM_MOUSELEAVE,
};
use windows::Win32::UI::Input::Ime::GCS_RESULTSTR;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, GetCapture, GetFocus, GetKeyboardState, IsWindowEnabled, SetActiveWindow,
    SetFocus, SetKeyboardState, VkKeyScanW, VIRTUAL_KEY, VK_CONTROL, VK_DOWN, VK_LCONTROL, VK_LEFT,
    VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_PROCESSKEY, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClientRect, GetParent, GetWindowLongW, GetWindowRect, IsWindowVisible,
    MsgWaitForMultipleObjects, PeekMessageW, PostMessageW, PostQuitMessage, SendMessageW,
    SetCursorPos, SetForegroundWindow, WindowFromPoint, BM_CLICK, BM_GETCHECK, CBN_SELCHANGE,
    CB_GETCURSEL, CB_SETCURSEL, GA_ROOT, GWL_STYLE, MSG, PM_REMOVE, QS_ALLINPUT, WM_CANCELMODE,
    WM_COMMAND, WM_DPICHANGED, WM_ENTERMENULOOP, WM_EXITMENULOOP, WM_HSCROLL, WM_IME_COMPOSITION,
    WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE, WM_QUIT, WM_RBUTTONDOWN,
    WM_RBUTTONUP, WM_SETTINGCHANGE, WM_SYSKEYDOWN, WM_SYSKEYUP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetDlgCtrlID, SetWindowPos, BN_CLICKED, HWND_TOPMOST, SC_CLOSE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, WM_SYSCOMMAND,
};

/// How long the queue must stay empty for [`BackendTestDriver::pump`] to
/// consider the loop idle.
const IDLE: Duration = Duration::from_millis(25);

/// Drives the Win32 backend for tests.
///
/// It runs the real backend (visual styles, window classes, the message
/// loop with `IsDialogMessageW`) on the calling thread, but pumps the loop
/// in slices instead of blocking. Native state is read back from the
/// controls themselves, not from the backend's bookkeeping, and actions go
/// through the controls (`BM_CLICK`, `EM_REPLACESEL`, posted key messages),
/// so the events they raise take the same path a user's would.
///
/// Like the backend itself it is single-threaded: create, use and drop it
/// on one thread.
pub struct Win32TestDriver {
    session: Session,
    /// Each composing input's text before its composition began, for
    /// [`Win32TestDriver::cancel_composition`].
    composition_base: HashMap<WidgetId, String>,
    /// The `MK_*` button flags the pointer hooks hold down.
    pub(super) held_buttons: usize,
    /// Set once a pointer hook or a hover action has moved the pointer:
    /// from then on [`BackendTestDriver::pump`] delivers only the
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
    /// Goes last, after the windows.
    _place: Place,
}

/// A bit outside the `MK_*` flags that marks a `WM_MOUSEMOVE` posted by the
/// driver (see `Win32TestDriver::driving_pointer`). The pump clears it
/// before the message is dispatched, so the backend never sees it.
const INJECTED_MOVE: usize = 1 << 30;

impl Win32TestDriver {
    /// Start `app` on the Win32 backend with the platform text measurer,
    /// apply its initial batch and show its windows.
    pub fn new(app: App) -> Result<Self, AluError> {
        Self::start(UiCore::new(app), true)
    }

    /// Like [`Win32TestDriver::new`], but measure text with `measurer`. With
    /// the headless backend's `HeuristicMeasurer` the core computes the
    /// same frames as `HeadlessUi`, so native and headless snapshots can be
    /// compared field by field.
    pub fn with_measurer(
        app: App,
        measurer: impl TextMeasurer + 'static,
    ) -> Result<Self, AluError> {
        let core = UiCore::new(app);
        core.set_measurer(measurer);
        Self::start(core, false)
    }

    fn start(core: UiCore, platform_measurer: bool) -> Result<Self, AluError> {
        let place = Place::keep();
        // Stubs the clipboard and URLs before the initial batch (WS-5E).
        let session = Session::start(core, platform_measurer, true, true)?;
        // A file dialog nobody armed an answer for is cancelled (through
        // its own Cancel button), never left blocking the pump. Dialogs
        // open from the message loop, which has not run yet.
        *session.shared.dialog_responses.borrow_mut() = Some(Default::default());
        // Likewise a context menu nobody armed an answer for is dismissed.
        *session.shared.context_responses.borrow_mut() = Some(Default::default());
        *session.shared.bar_menu_responses.borrow_mut() = Some(Default::default());
        // And an alert nobody armed an answer for is dismissed.
        *session.shared.alert_responses.borrow_mut() = Some(Default::default());
        // Pages report what they receive (`page_messages`). Web views get
        // their page API once WebView2's controller is ready, through the
        // message loop, which has not run yet.
        session.shared.appliance.web.borrow_mut().log_received = true;
        let driver = Win32TestDriver {
            session,
            composition_base: HashMap::new(),
            held_buttons: 0,
            driving_pointer: false,
            fiber: None,
            _place: place,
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

    /// Every widget that currently has a native window, in id order.
    pub fn widgets(&self) -> Vec<WidgetId> {
        let mut ids: Vec<WidgetId> = self
            .session
            .shared
            .state
            .borrow()
            .widgets
            .keys()
            .map(|id| WidgetId(*id))
            .collect();
        ids.sort();
        ids
    }

    /// The widget whose native control has keyboard focus: the nearest
    /// widget window at or above the focused window (so a control inside a
    /// Surface is reported, not the Surface; a composite's inner control
    /// counts as the composite).
    pub fn focused(&self) -> Option<WidgetId> {
        // SAFETY: plain query.
        let mut hwnd = unsafe { GetFocus() };
        let st = self.session.shared.state.borrow();
        while !hwnd.0.is_null() {
            if let Some(id) = st.widget_ids.get(&key(hwnd)) {
                return Some(*id);
            }
            if st.window_ids.contains_key(&key(hwnd)) {
                return None; // reached the top-level window
            }
            // SAFETY: plain window-manager query.
            hwnd = unsafe { GetParent(hwnd) }.unwrap_or_default();
        }
        None
    }

    /// The `(major, minor)` version of the comctl32 the backend loaded.
    pub fn comctl32_version(&self) -> Option<(u32, u32)> {
        comctl32().version()
    }

    /// Post a key press (`WM_KEYDOWN` then `WM_KEYUP`) for the virtual key
    /// code `virtual_key` to a widget's control, as the keyboard would.
    /// Call [`BackendTestDriver::pump`] to deliver it.
    pub fn press_key(&mut self, id: WidgetId, virtual_key: u16) {
        if let Some(hwnd) = self.hwnd(id) {
            post_key(hwnd, VIRTUAL_KEY(virtual_key));
        }
    }

    /// A UI Automation dump of every open window, in the form of
    /// `HeadlessUi::a11y_tree`, for comparison with it. The tree, its
    /// order and almost every field come from UI Automation's control
    /// view; see the backend's `uia` module for the exceptions.
    pub fn a11y_tree(&self) -> Result<String, String> {
        let value_of = |id: WidgetId| self.snapshot(id).and_then(|s| s.value);
        super::uia::dump(&self.session.shared, &value_of)
            .map_err(|e| format!("UI Automation dump failed: {e}"))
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
    /// opens for real, modally inside [`BackendTestDriver::pump`], and a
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
    /// nothing is posted for one. Call [`BackendTestDriver::pump`] to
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
    /// [`BackendTestDriver::pump`] returns.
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
    /// [`BackendTestDriver::pump`], and the answer is clicked through the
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

    /// For this crate's tests: the channels still animating, and whether
    /// the animation timer runs.
    #[cfg(test)]
    pub(super) fn animating(&self) -> (usize, bool) {
        super::transactions::animating(&self.session.shared)
    }

    /// The task dialog of the alert on screen, if one is.
    pub fn alert_dialog(&self) -> Option<HWND> {
        self.session.shared.alerts.borrow().dialog
    }

    /// The tooltip text the widget's window has, read back from the
    /// window's tooltip control (`TTM_GETTEXTW`); `None` without one.
    pub fn tooltip(&self, id: WidgetId) -> Option<String> {
        super::tooltip::tooltip_text(&self.session.shared, id)
    }

    /// The window widget `id` is in.
    pub fn window_of(&self, id: WidgetId) -> Option<WindowId> {
        let st = self.session.shared.state.borrow();
        st.widgets.get(&id.0).map(|w| w.window)
    }

    pub(super) fn hwnd(&self, id: WidgetId) -> Option<HWND> {
        self.session
            .shared
            .state
            .borrow()
            .widgets
            .get(&id.0)
            .map(|w| w.hwnd)
    }

    pub(super) fn session(&self) -> &Session {
        &self.session
    }

    fn first_window(&self) -> Option<HWND> {
        let st = self.session.shared.state.borrow();
        let mut ids: Vec<&u32> = st.windows.keys().collect();
        ids.sort();
        ids.first()
            .and_then(|id| st.windows.get(id))
            .map(|w| w.hwnd)
    }

    /// A widget's native rectangle in logical points, relative to its
    /// protocol parent's coordinate space (the space of `SetFrame`).
    fn native_frame(&self, id: WidgetId) -> Option<Rect> {
        self.placed_frame(id, false)
    }

    /// Where a widget shows in its window's client area, in logical points
    /// (the space of top-level frames, where a pointer press lands):
    /// mapped by `MapWindowPoints`, so a scroll view's offset and a split
    /// pane's position are counted as Win32 placed them.
    pub fn window_frame(&self, id: WidgetId) -> Option<Rect> {
        self.placed_frame(id, true)
    }

    /// Whether any of the widget shows through every scroll view around
    /// it: its window rectangle, cut to each enclosing scroll view's
    /// viewport in turn (`GetWindowRect`, so the scroll offset Win32 moved
    /// the content by is counted), is not empty. `None`: not a widget.
    pub fn scrolled_into_view(&self, id: WidgetId) -> Option<bool> {
        let st = self.session.shared.state.borrow();
        let w = st.widgets.get(&id.0)?;
        let mut shown = screen_rect(w.hwnd)?;
        let mut parent = w.parent;
        loop {
            let above = match parent {
                NativeParent::ScrollContent(s) => {
                    let scroll = st.widgets.get(&s.0)?;
                    let view = screen_rect(scroll.hwnd)?;
                    shown = RECT {
                        left: shown.left.max(view.left),
                        top: shown.top.max(view.top),
                        right: shown.right.min(view.right),
                        bottom: shown.bottom.min(view.bottom),
                    };
                    if shown.right <= shown.left || shown.bottom <= shown.top {
                        return Some(false);
                    }
                    scroll
                }
                NativeParent::SurfaceContent(s) | NativeParent::SplitPane { split: s, .. } => {
                    st.widgets.get(&s.0)?
                }
                // The window, which does not scroll.
                _ => return Some(true),
            };
            parent = above.parent;
        }
    }

    /// [`Self::native_frame`], or with `in_window` [`Self::window_frame`].
    fn placed_frame(&self, id: WidgetId, in_window: bool) -> Option<Rect> {
        let st = self.session.shared.state.borrow();
        let w = st.widgets.get(&id.0)?;
        let dpi = st.windows.get(&w.window.0).map_or(96, |d| d.dpi);
        let window = st.windows.get(&w.window.0)?;
        // The parent's origin in its own client pixels: its content's
        // origin is that far up (a scroll offset) or in (a table cell).
        let mut cell_x_px = 0;
        let (parent, scroll_offset_px) = match w.parent {
            // The window's content starts below its command bar.
            NativeParent::Window(win) => (
                st.windows.get(&win.0)?.hwnd,
                -super::command_bar::content_top_px(&st, win),
            ),
            NativeParent::SurfaceContent(s) => (st.widgets.get(&s.0)?.hwnd, 0),
            NativeParent::ScrollContent(s) => {
                let p = st.widgets.get(&s.0)?;
                (p.hwnd, p.scroll.as_ref().map_or(0, |sc| sc.offset_px))
            }
            // A hosted cell's root is placed from its cell's content box
            // in the table's body.
            NativeParent::TableCell(cell) if !in_window => {
                let (body, x, y) = super::table::host_origin(&self.session.shared, cell, dpi)?;
                cell_x_px = x;
                (body, -y)
            }
            // In the window's space the protocol parent is not needed.
            _ if in_window => (window.hwnd, 0),
            _ => return None,
        };
        let mut rect = screen_rect(w.hwnd)?;
        if let Some(n) = w.number.as_ref() {
            // A NumberInput is the EDIT plus the up-down tiled into its
            // right edge.
            if let Some(updown) = screen_rect(n.updown) {
                rect.left = rect.left.min(updown.left);
                rect.top = rect.top.min(updown.top);
                rect.right = rect.right.max(updown.right);
                rect.bottom = rect.bottom.max(updown.bottom);
            }
        }
        let mut corners = [
            POINT {
                x: rect.left,
                y: rect.top,
            },
            POINT {
                x: rect.right,
                y: rect.bottom,
            },
            // The protocol parent's origin.
            POINT::default(),
        ];
        // SAFETY: corners is valid for reads and writes; the windows are
        // live.
        unsafe {
            MapWindowPoints(None, Some(window.hwnd), &mut corners[..2]);
            MapWindowPoints(Some(parent), Some(window.hwnd), &mut corners[2..]);
        }
        // Edges in window space, converted as the core snaps them (a device
        // pixel over the scale, in f64), and the frame taken from them as
        // the core takes it: the size is far edge minus near edge in f32,
        // which a size converted on its own can miss by an ulp.
        let scale = f64::from(dpi as f32 / 96.0);
        let edge = |px: i32| (f64::from(px) / scale) as f32;
        let (left, top) = (edge(corners[0].x), edge(corners[0].y));
        let (origin_x, origin_y) = if in_window {
            (0.0, edge(super::command_bar::content_top_px(&st, w.window)))
        } else {
            (
                edge(corners[2].x + cell_x_px),
                edge(corners[2].y - scroll_offset_px),
            )
        };
        Some(Rect::new(
            left - origin_x,
            top - origin_y,
            edge(corners[1].x) - left,
            edge(corners[1].y) - top,
        ))
    }

    /// Replace an EDIT's text as typing would: select everything, then
    /// replace the selection (undoable, raises `EN_CHANGE` once).
    pub(super) fn type_into(&self, hwnd: HWND, text: &str) {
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
}

fn screen_rect(hwnd: HWND) -> Option<RECT> {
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

/// `key` pressed and released, as `hwnd` itself receives it (sent, not
/// queued, so keyboard dispatch doesn't redirect it to the focus).
fn send_key(hwnd: HWND, key: VIRTUAL_KEY) {
    // SAFETY: messages to a live control of this thread.
    unsafe {
        SendMessageW(
            hwnd,
            WM_KEYDOWN,
            Some(WPARAM(key.0 as usize)),
            Some(LPARAM(1)),
        );
        SendMessageW(
            hwnd,
            WM_KEYUP,
            Some(WPARAM(key.0 as usize)),
            Some(LPARAM(0xC000_0001u32 as isize)),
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
fn mouse_lparam(x: i32, y: i32) -> LPARAM {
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
        .state
        .try_borrow()
        .is_ok_and(|st| st.window_ids.contains_key(&super::util::key(root)))
        || super::drawn_menu::is_popup(shared, root)
}

/// The message loop of [`BackendTestDriver::pump`]: until it is idle,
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

impl BackendTestDriver for Win32TestDriver {
    fn pump(&mut self, max: Duration) {
        self.pump_under_alerts(max);
    }

    // ---- tables (W6-F, `table/driver.rs`) --------------------------------

    fn table_rows(
        &self,
        id: WidgetId,
    ) -> DriverResult<Vec<aluminium_core::inspect::TableRowSnapshot>> {
        super::table::driver::rows(&self.session.shared, id)
    }

    fn table_selection(
        &self,
        id: WidgetId,
    ) -> DriverResult<aluminium_core::inspect::TableSelectionSnapshot> {
        super::table::driver::selection(&self.session.shared, id)
    }

    /// `RangeValue`'s `SetValue`, asked of the provider UIA gets, and the
    /// message it posts.
    fn adjust_accessibility(&mut self, id: WidgetId, value: f64) -> DriverResult {
        let shared = self.session.shared.clone();
        let hwnd = self.hwnd(id).ok_or_else(|| format!("{id} is gone"))?;
        super::uia_provider::set_range_value(&shared, hwnd, value)
            .map_err(|e| format!("{id}: SetValue refused: {}", e.message()))?;
        self.pump(Duration::from_millis(200));
        Ok(())
    }

    fn table_rows_in_view(&self, id: WidgetId) -> DriverResult<Vec<u32>> {
        super::table::driver::rows_in_view(&self.session.shared, id)
    }

    /// The wheel, through the platform's delivery (the message goes to the
    /// table's body and on to the window, as a wheel's does), a share of a
    /// notch at a time until row `top` is at the top edge.
    fn scroll_table(&mut self, id: WidgetId, top: u32) -> DriverResult {
        let shared = self.session.shared.clone();
        let before = super::table::driver::scrolled(&shared, id)?;
        // Over any other window: a wheel goes to the one under the pointer.
        if let Some(hwnd) = self.hwnd(id) {
            // SAFETY: a plain query of a live window of this thread.
            super::driver_front::bring_to_front(unsafe { GetAncestor(hwnd, GA_ROOT) });
        }
        for _ in 0..64 {
            if super::table::driver::at_top(&shared, id, top)? {
                return Ok(());
            }
            if !super::table::driver::wheel_toward(&shared, id, top)? {
                break;
            }
            self.pump(HOOK_SETTLE);
        }
        if super::table::driver::at_top(&shared, id, top)? {
            return Ok(());
        }
        let after = super::table::driver::scrolled(&shared, id)?;
        let to = super::table::driver::wheel_goes_to(&shared, id)?;
        Err(format!(
            "table {} did not scroll to row {top}: it was {before}, and is {after}; {to}",
            id.0
        ))
    }

    /// A press and a release on the row, with `modifiers` in the messages'
    /// key flags and the keyboard state, as the mouse delivers them.
    fn click_table_row(&mut self, id: WidgetId, index: u32, modifiers: Modifiers) -> DriverResult {
        let (screen, root) = super::table::driver::row_point(&self.session.shared, id, index)?;
        self.held_buttons |= 0x0001;
        let down = self.mouse_at(root, screen, WM_LBUTTONDOWN, modifiers);
        self.held_buttons &= !0x0001;
        down?;
        self.mouse_at(root, screen, WM_LBUTTONUP, modifiers)?;
        self.pump(HOOK_SETTLE);
        Ok(())
    }

    fn presented(
        &mut self,
        id: WidgetId,
    ) -> DriverResult<Vec<aluminium_core::inspect::PresentedFrame>> {
        // A cell grid's frames (`cell_grid/`), else a table's.
        if let Some(frames) = super::cell_grid::driver::presented(self, id) {
            return Ok(frames);
        }
        super::table::driver::presented(&self.session.shared, id)
    }

    fn frame_times(&mut self) -> DriverResult<Vec<aluminium_core::inspect::FrameTime>> {
        let mut times = super::table::take_frame_times(&self.session.shared);
        times.extend(super::cell_grid::take_frame_times(&self.session.shared));
        times.sort_by_key(|t| t.presented);
        Ok(times)
    }

    // ---- cell grids (W6-J, `cell_grid/driver.rs`) ------------------------

    fn cells(&self, id: WidgetId) -> DriverResult<aluminium_core::inspect::CellsSnapshot> {
        super::cell_grid::driver::cells(self, id)
    }

    fn cell_text(&self, id: WidgetId) -> DriverResult<String> {
        super::cell_grid::driver::cell_text(self, id)
    }

    // ---- WS-1D's unified methods, over the inherent ones -----------------

    fn window_snapshot(&self, window: WindowId) -> Option<WindowSnapshot> {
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

    fn resize_window(&mut self, window: WindowId, width: f32, height: f32) -> DriverResult {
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

    fn request_window_close(&mut self, window: WindowId) -> DriverResult {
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
    fn capture(&self, window: WindowId) -> Option<WindowCapture> {
        let hwnd = self.window_hwnd(window)?;
        super::capture::capture(&self.session.shared, window, hwnd)
    }

    fn send_key(&mut self, window: WindowId, key: Key, modifiers: Modifiers) -> DriverResult {
        self.key_press(window, key, modifiers)
    }

    fn ime_compose(&mut self, id: WidgetId, text: &str) -> DriverResult {
        self.compose_text(id, text)
    }

    fn ime_commit(&mut self, id: WidgetId, text: &str) -> DriverResult {
        self.commit_composition(id, text)
    }

    fn ime_cancel(&mut self, id: WidgetId) -> DriverResult {
        self.cancel_composition(id)
    }

    /// Windows counts clicks itself (`GetDoubleClickTime` and the
    /// double-click rectangle), so a second press soon after the first at
    /// the same point is the second click; `press.click_count` is not
    /// forced.
    fn pointer_down(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        press: PointerPress,
    ) -> DriverResult {
        Win32TestDriver::pointer_down(self, window, (x, y), press.button, press.modifiers)
    }

    fn pointer_move(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        modifiers: Modifiers,
    ) -> DriverResult {
        Win32TestDriver::pointer_move(self, window, (x, y), modifiers)
    }

    fn pointer_up(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        press: PointerPress,
    ) -> DriverResult {
        Win32TestDriver::pointer_up(self, window, (x, y), press.button, press.modifiers)
    }

    fn pointer_cancel(&mut self, window: WindowId) -> DriverResult {
        let hwnd = self
            .window_hwnd(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        // Only a capture in this window: another window's drag goes on.
        // SAFETY: plain capture and ancestry queries.
        let ours = unsafe {
            let capture = GetCapture();
            !capture.0.is_null() && GetAncestor(capture, GA_ROOT) == hwnd
        };
        if ours {
            self.cancel_pointer();
        }
        Ok(())
    }

    /// A right button press and release at `(x, y)` in `id`'s frame,
    /// through the window under that point: the button-up's default
    /// handling sends the `WM_CONTEXTMENU` a user's click does.
    fn secondary_click(&mut self, id: WidgetId, x: f32, y: f32) -> DriverResult {
        let (window, at) = self.window_point(id, (x, y))?;
        let press = PointerButton::Secondary;
        Win32TestDriver::pointer_down(self, window, at, press, Modifiers::NONE)?;
        Win32TestDriver::pointer_up(self, window, at, press, Modifiers::NONE)
    }

    fn choose_menu_item(&mut self, window: WindowId, path: &[&str]) -> DriverResult {
        Win32TestDriver::choose_menu_item(self, window, path)
    }

    fn respond_to_next_context_menu(&mut self, path: Option<Vec<String>>) -> DriverResult {
        let path: Option<Vec<&str>> = path
            .as_ref()
            .map(|p| p.iter().map(String::as_str).collect());
        Win32TestDriver::respond_to_next_context_menu(self, path.as_deref());
        Ok(())
    }

    fn respond_to_next_alert(&mut self, response: AlertResponse) -> DriverResult {
        let armed = match response {
            AlertResponse::Button(index) => ArmedAlert::Button(index),
            AlertResponse::Key(Key::Enter) => ArmedAlert::Return,
            AlertResponse::Key(Key::Escape) | AlertResponse::Dismiss => ArmedAlert::Escape,
            other => {
                return Err(format!(
                    "Win32TestDriver cannot answer an alert with {other:?}"
                ))
            }
        };
        self.arm_alert(armed);
        Ok(())
    }

    fn respond_to_next_file_panel(&mut self, paths: Option<Vec<PathBuf>>) -> DriverResult {
        self.respond_to_next_file_dialog(paths)
    }

    fn simulate_backing_scale(&mut self, window: WindowId, scale: f32) -> DriverResult {
        self.simulate_scale(window, scale)
    }

    fn simulate_appearance(&mut self, appearance: Option<Appearance>) -> DriverResult {
        self.simulate_system_appearance(appearance)
    }

    fn simulate_environment(&mut self, environment: Option<Environment>) -> DriverResult {
        Win32TestDriver::simulate_environment(self, environment);
        self.pump(HOOK_SETTLE);
        Ok(())
    }

    fn click_status_item(&mut self, id: StatusItemId, button: PointerButton) -> DriverResult {
        self.click_status_item_with(id, button)
    }

    fn click_toolbar_item(&mut self, window: WindowId, item: ToolbarItemId) -> DriverResult {
        self.click_toolbar(window, item)
    }

    fn simulate_quit_request(&mut self) -> DriverResult<bool> {
        Ok(self.quit_request())
    }

    fn clipboard_text(&self) -> DriverResult<Option<String>> {
        self.read_clipboard()
    }

    fn accessibility_tree(&self) -> DriverResult<String> {
        self.a11y_tree()
    }

    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        let (kind, min, max, radio_buttons, value) = {
            let st = self.session.shared.state.borrow();
            let w = st.widgets.get(&id.0)?;
            (
                w.kind,
                w.min,
                w.max,
                w.radio.as_ref().map(|r| r.buttons.clone()),
                w.value,
            )
        };
        let hwnd = self.hwnd(id)?;
        let mut snap = WidgetSnapshot::new(kind, self.native_frame(id)?);
        // SAFETY: plain queries on a live control of this thread.
        unsafe {
            snap.enabled = IsWindowEnabled(hwnd).as_bool();
            snap.hidden = !IsWindowVisible(hwnd).as_bool();
        }
        snap.focused = self.focused() == Some(id);
        let checked =
            |h: HWND| unsafe { SendMessageW(h, BM_GETCHECK, None, None) }.0 == BST_CHECKED.0 as isize;
        let scaled = |tick: f64, ticks: f64| {
            if max > min {
                min + tick / ticks * (max - min)
            } else {
                min
            }
        };
        match kind {
            WidgetKind::Label | WidgetKind::TextInput | WidgetKind::SecureInput => {
                snap.text = Some(get_window_text(hwnd));
            }
            // BUTTON-class text has '&' doubled to escape mnemonics.
            WidgetKind::Button => snap.text = Some(get_window_text(hwnd).replace("&&", "&")),
            WidgetKind::Checkbox => {
                snap.text = Some(get_window_text(hwnd).replace("&&", "&"));
                snap.checked = Some(checked(hwnd));
            }
            WidgetKind::Switch => snap.checked = Some(checked(hwnd)),
            WidgetKind::TextArea | WidgetKind::LogView => {
                snap.text = Some(get_window_text(hwnd).replace("\r\n", "\n"));
            }
            WidgetKind::Slider => {
                // SAFETY: hwnd is a live trackbar.
                let tick = unsafe { SendMessageW(hwnd, TBM_GETPOS, None, None) }.0 as f64;
                // The trackbar holds 1,000 ticks, so a value reads back
                // rounded to one (127 as 126.99). While the control shows
                // the committed value's tick, report that value exactly;
                // a control at another tick reports what it shows.
                let committed = super::widgets::slider_tick(value, min, max) == tick;
                snap.value = Some(if committed {
                    value
                } else {
                    scaled(tick, SLIDER_TICKS)
                });
            }
            WidgetKind::ProgressBar => {
                // SAFETY: hwnd is a live progress bar.
                let tick = unsafe { SendMessageW(hwnd, PBM_GETPOS, None, None) }.0 as f64;
                snap.value = Some(scaled(tick, PROGRESS_TICKS));
            }
            WidgetKind::NumberInput => {
                let text = get_window_text(hwnd);
                snap.value = text.trim().parse().ok();
                snap.text = Some(text);
            }
            WidgetKind::Select => {
                // SAFETY: hwnd is a live combobox.
                let index = unsafe { SendMessageW(hwnd, CB_GETCURSEL, None, None) }.0;
                snap.selected = usize::try_from(index).ok();
            }
            WidgetKind::RadioGroup => {
                snap.selected = radio_buttons.and_then(|b| b.iter().position(|h| checked(*h)));
            }
            _ => {}
        }
        Some(snap)
    }

    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        let Some(hwnd) = self.hwnd(id) else {
            return;
        };
        let (kind, min, max, rows) = {
            let st = self.session.shared.state.borrow();
            let Some(w) = st.widgets.get(&id.0) else {
                return;
            };
            (
                w.kind,
                w.min,
                w.max,
                w.radio
                    .as_ref()
                    .map(|r| r.buttons.clone())
                    .unwrap_or_default(),
            )
        };
        use WidgetKind as K;
        match (action, kind) {
            (NativeAction::Click, K::Button)
            | (NativeAction::Toggle, K::Checkbox | K::Switch)
            | (NativeAction::Click, K::Checkbox | K::Switch) => {
                // A user's click activates the window first
                // (WM_MOUSEACTIVATE); BM_CLICK does not, and is lost in an
                // inactive dialog-style window (one created later is
                // active).
                activate_root(hwnd);
                if kind == K::Button && self.composes() {
                    self.press_without_focus(hwnd);
                } else {
                    self.press_button(hwnd);
                }
            }
            (NativeAction::SetText(text), K::TextInput | K::SecureInput | K::NumberInput) => {
                self.type_into(hwnd, &text);
            }
            // A cell grid takes the text as an input method commits it:
            // one `CellText` (`cell_grid/driver.rs`).
            (NativeAction::SetText(text), K::CellGrid) => {
                let _ = self.type_cells(id, &text);
            }
            (NativeAction::SetText(text), K::TextArea) => {
                self.type_into(hwnd, &text.replace("\r\n", "\n").replace('\n', "\r\n"));
            }
            (NativeAction::Submit, K::TextInput | K::SecureInput | K::NumberInput) => {
                // Return as the input itself receives it. Through the
                // queue, a Return for an input without focus is resolved
                // by keyboard dispatch (no focused widget takes it), as the
                // contract asks; Submit, like the headless reference, acts
                // on the input whether or not it has focus.
                send_key(hwnd, VK_RETURN);
            }
            (NativeAction::SetValue(value), K::Slider) => {
                let tick = if max > min {
                    ((value - min) / (max - min) * SLIDER_TICKS)
                        .round()
                        .clamp(0.0, SLIDER_TICKS)
                } else {
                    0.0
                } as usize;
                // A drag ends with the trackbar at its new position and a
                // WM_HSCROLL to its parent; send the same.
                // SAFETY: hwnd is a live trackbar; its parent is live.
                unsafe {
                    SendMessageW(
                        hwnd,
                        TBM_SETPOS,
                        Some(WPARAM(1)),
                        Some(LPARAM(tick as isize)),
                    );
                    if let Ok(parent) = GetParent(hwnd) {
                        SendMessageW(
                            parent,
                            WM_HSCROLL,
                            Some(WPARAM(TB_THUMBPOSITION as usize | tick << 16)),
                            Some(LPARAM(hwnd.0 as isize)),
                        );
                    }
                }
            }
            (NativeAction::SetValue(value), K::NumberInput) => {
                self.type_into(hwnd, &format_number(value));
                // Committed as Submit is, whether or not the input has
                // focus: through the queue, keyboard dispatch would give
                // the Return to the focused widget.
                send_key(hwnd, VK_RETURN);
            }
            (NativeAction::Step(up), K::Slider) => {
                // The trackbar's own arrow-key handling: one line along,
                // and a WM_HSCROLL (TB_LINEDOWN or TB_LINEUP) to its
                // parent. Sent, so it is the trackbar's whatever has focus.
                send_key(hwnd, if up { VK_RIGHT } else { VK_LEFT });
            }
            (NativeAction::Step(up), K::NumberInput) => {
                // The up-down (UDS_ARROWKEYS) handles arrow keys in its
                // buddy EDIT and notifies UDN_DELTAPOS, as a click would.
                post_key(hwnd, if up { VK_UP } else { VK_DOWN });
            }
            (NativeAction::Select(index), K::Select) => {
                // A pick from the list sets the selection, then notifies.
                // SAFETY: hwnd is a live combobox; its parent is live.
                unsafe {
                    SendMessageW(hwnd, CB_SETCURSEL, Some(WPARAM(index)), None);
                    if let Ok(parent) = GetParent(hwnd) {
                        SendMessageW(
                            parent,
                            WM_COMMAND,
                            Some(WPARAM((CBN_SELCHANGE as usize) << 16)),
                            Some(LPARAM(hwnd.0 as isize)),
                        );
                    }
                }
            }
            (NativeAction::Select(index), K::RadioGroup) => {
                if let Some(row) = rows.get(index) {
                    activate_root(*row); // as for Click: see there
                    self.press_button(*row);
                }
            }
            (NativeAction::Click, K::Surface) => {
                // A press and release at the surface's centre, through the
                // queue as the mouse would deliver them.
                activate_root(hwnd);
                let mut rect = RECT::default();
                // SAFETY: rect is valid for writes; posting to a live
                // window of this thread.
                unsafe {
                    let _ = GetClientRect(hwnd, &mut rect);
                    let at = mouse_lparam(rect.right / 2, rect.bottom / 2);
                    let _ = PostMessageW(
                        Some(hwnd),
                        WM_LBUTTONDOWN,
                        WPARAM(0x0001), /* MK_LBUTTON */
                        at,
                    );
                    let _ = PostMessageW(Some(hwnd), WM_LBUTTONUP, WPARAM(0), at);
                }
            }
            (NativeAction::Hover(inside), K::Surface) => {
                // Move the real cursor (into the surface's centre, or well
                // outside its window), then post the message the move
                // produces, in case the desktop delivers no input (a
                // locked or headless session).
                let Some(rect) = screen_rect(hwnd) else {
                    return;
                };
                let root = screen_rect(unsafe { GetAncestor(hwnd, GA_ROOT) }).unwrap_or(rect);
                let (x, y) = if inside {
                    ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2)
                } else {
                    (root.left - 40, root.top - 40)
                };
                self.driving_pointer = true;
                // SAFETY: plain cursor call; posting to a live window.
                unsafe {
                    let _ = SetCursorPos(x, y);
                    if inside {
                        let client = mouse_lparam(
                            (rect.right - rect.left) / 2,
                            (rect.bottom - rect.top) / 2,
                        );
                        let _ =
                            PostMessageW(Some(hwnd), WM_MOUSEMOVE, WPARAM(INJECTED_MOVE), client);
                    } else {
                        let _ = PostMessageW(Some(hwnd), WM_MOUSELEAVE, WPARAM(0), LPARAM(0));
                    }
                }
            }
            (NativeAction::Focus, _) => {
                // SAFETY: hwnd is a live control of this thread.
                unsafe {
                    let _ = SetFocus(Some(hwnd));
                }
                // Focus moved from outside the app (UI Automation's
                // SetFocus) arrives in a message, after which the loop
                // reports it. Moved directly, with nothing queued, it would
                // wait for whatever message came next: report it now.
                super::dispatch::pump(&self.session.shared);
            }
            (other, _) => aluminium_core::unhandled!("win32 driver", "NativeAction", &other),
        }
    }
}

impl Win32TestDriver {
    /// Whether a composition is open in some text field.
    fn composes(&self) -> bool {
        let st = self.session.shared.state.borrow();
        st.widgets.values().any(|w| w.composing)
    }

    /// Tell the app of a press on a live button that leaves the focus where
    /// it is. A pointer's would take it, and end the composition that a
    /// scenario goes on with; the reference's takes none either.
    fn press_without_focus(&self, hwnd: HWND) {
        // SAFETY: the button's own notification, to its live parent.
        unsafe {
            if let Ok(parent) = GetParent(hwnd) {
                let what = (BN_CLICKED as usize) << 16 | (GetDlgCtrlID(hwnd) as usize & 0xFFFF);
                let from = LPARAM(hwnd.0 as isize);
                SendMessageW(parent, WM_COMMAND, Some(WPARAM(what)), Some(from));
            }
        }
        super::dispatch::pump(&self.session.shared);
    }

    /// Press and release a live button with `BM_CLICK`, as a pointer click:
    /// the focus the press gives it is reported as a press's, which does
    /// not scroll it into view (R5-W1), as a real click delivered through
    /// the message loop is.
    fn press_button(&self, hwnd: HWND) {
        let shared = &self.session.shared;
        let _press = super::focus::PointerPress::enter(shared, true);
        // SAFETY: BM_CLICK synthesizes a press and release on a live
        // button, which notifies its parent with BN_CLICKED.
        unsafe {
            SendMessageW(hwnd, BM_CLICK, None, None);
        }
        super::dispatch::pump(shared);
    }
}

/// How long a hook pumps to deliver what it posted.
pub(super) const HOOK_SETTLE: Duration = Duration::from_millis(100);

/// The conformance suite's driver hooks (`aluminium_testkit::native::hooks`).
/// Each sends its input through the message queue the way Windows
/// delivers the real thing, and returns once it has been delivered.
impl Win32TestDriver {
    /// The top-level window of `window`, while it is open.
    /// The window holding widget `id`, and the point `(x, y)` of `id`'s
    /// frame in that window's content coordinates (logical points).
    fn window_point(
        &self,
        id: WidgetId,
        (x, y): (f32, f32),
    ) -> Result<(WindowId, (f32, f32)), String> {
        let hwnd = self.hwnd(id).ok_or_else(|| format!("no widget {id}"))?;
        // SAFETY: plain window-manager query.
        let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
        let window = self
            .session
            .shared
            .state
            .borrow()
            .window_ids
            .get(&key(root))
            .copied()
            .ok_or_else(|| format!("{id} is in no window of this session"))?;
        let scale = self.window_scale(window);
        let rect = screen_rect(hwnd).ok_or("GetWindowRect failed")?;
        let mut point = POINT {
            x: rect.left + (x * scale).round() as i32,
            y: rect.top + (y * scale).round() as i32,
        };
        // SAFETY: point is valid for reads and writes; root is live.
        unsafe {
            let _ = ScreenToClient(root, &mut point);
        }
        // Window space is the content's: below the command bar.
        point.y -= super::command_bar::content_top_px(&self.session.shared.state.borrow(), window);
        Ok((window, (point.x as f32 / scale, point.y as f32 / scale)))
    }

    /// A Surface's or Shape's opacity as the window presents it: the
    /// layered window's alpha (`GetLayeredWindowAttributes`) for a surface,
    /// 1 for a surface that is not layered, and the opacity the shape last
    /// drew its layer with; `None` for other kinds. Two decimals, as the
    /// conformance suite compares it.
    pub fn opacity(&self, id: WidgetId) -> Option<f32> {
        let hwnd = self.hwnd(id)?;
        match self.kind(id)? {
            WidgetKind::Surface => Some(super::draw::presented_opacity(hwnd)),
            WidgetKind::Shape => {
                let st = self.session.shared.state.borrow();
                st.widgets.get(&id.0).map(|w| w.opacity)
            }
            _ => None,
        }
    }

    /// The scroll bar presentation a scroll view or text area shows
    /// (`Field::ScrollBars`): `Classic` when its window has `WS_VSCROLL`,
    /// otherwise the overlay one it was given (`Auto` or `Overlay`, which
    /// look the same on Windows); `None` for other kinds.
    pub fn scroll_bars(&self, id: WidgetId) -> Option<aluminium_core::protocol::ScrollBars> {
        use aluminium_core::protocol::ScrollBars;
        use windows::Win32::UI::WindowsAndMessaging::{GetWindowLongW, GWL_STYLE, WS_VSCROLL};
        let hwnd = self.hwnd(id)?;
        if !matches!(self.kind(id)?, WidgetKind::Scroll | WidgetKind::TextArea) {
            return None;
        }
        // SAFETY: a plain query on a live window.
        let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
        if style & WS_VSCROLL.0 != 0 {
            return Some(ScrollBars::Classic);
        }
        let st = self.session.shared.state.borrow();
        Some(match st.widgets.get(&id.0)?.scroll_bars {
            ScrollBars::Classic => ScrollBars::Auto,
            asked => asked,
        })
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
    /// the composition hooks).
    pub fn key_press(
        &mut self,
        window: WindowId,
        key: Key,
        modifiers: Modifiers,
    ) -> Result<(), String> {
        let top = self
            .window_hwnd(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        let mut vk = virtual_key(key).ok_or_else(|| format!("{key:?} has no virtual key"))?;
        if super::keyboard::composing_focus(&self.session.shared) {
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

    /// Set the input method's provisional text in `id`: the composition
    /// starts (`WM_IME_STARTCOMPOSITION`) if it has not, then the edit's
    /// text becomes `text` while composing.
    pub fn compose_text(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        if self.kind(id) == Some(WidgetKind::CellGrid) {
            return self.compose_cells(id, text);
        }
        let hwnd = self.text_hwnd(id)?;
        if !self.composing(id) {
            self.composition_base.insert(id, get_window_text(hwnd));
            // SAFETY: posting to a live control of this thread.
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_IME_STARTCOMPOSITION, WPARAM(0), LPARAM(0));
            }
            self.pump(HOOK_SETTLE);
        }
        self.type_into(hwnd, &edit_text(self.kind(id), text));
        self.pump(HOOK_SETTLE);
        Ok(())
    }

    /// The input method commits `text`: the result string replaces the
    /// provisional text, then the composition ends
    /// (`WM_IME_ENDCOMPOSITION`).
    pub fn commit_composition(&mut self, id: WidgetId, text: &str) -> Result<(), String> {
        if self.kind(id) == Some(WidgetKind::CellGrid) {
            return self.commit_cells(id, text);
        }
        self.end_composition(id, Some(text))
    }

    /// The user cancels the composition: the provisional text goes and the
    /// text from before the composition is back, then the composition
    /// ends.
    pub fn cancel_composition(&mut self, id: WidgetId) -> Result<(), String> {
        if self.kind(id) == Some(WidgetKind::CellGrid) {
            return self.cancel_cells(id);
        }
        self.end_composition(id, None)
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
    /// [`Win32TestDriver::pointer_move`] for how the press is delivered.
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

    /// Release `button` at `(x, y)` (see [`Win32TestDriver::pointer_down`]).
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

    /// The cursor the backend shows over `(x, y)` (logical points in
    /// `window`): the widget `WindowFromPoint` finds there, or its nearest
    /// ancestor, that set one; `None` leaves the window's own.
    pub fn cursor_at(&mut self, window: WindowId, at: (f32, f32)) -> Option<CursorKind> {
        let (screen, _) = self.screen_point(window, at).ok()?;
        // SAFETY: plain hit-test query.
        let under = unsafe {
            let _ = SetWindowPos(
                self.window_hwnd(window)?,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            WindowFromPoint(screen)
        };
        super::pointer::cursor_for(&self.session.shared, under)
    }

    fn screen_point(&self, window: WindowId, (x, y): (f32, f32)) -> Result<(POINT, HWND), String> {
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

    /// [`Win32TestDriver::set_system_appearance`], delivered.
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

    /// Whether a Label's text can be selected: never on Win32 (a STATIC);
    /// `None` for other kinds.
    pub fn selectable(&self, id: WidgetId) -> Option<bool> {
        (self.kind(id)? == WidgetKind::Label).then_some(false)
    }

    /// A Label's line limit (0: none). Win32 has no native limit. A label
    /// that paints itself (a multi-line limit with `End` truncation)
    /// reports the limit its painted lines were laid out to; otherwise one
    /// line is a single-line STATIC style, and more are clipped at the
    /// frame the core sizes to the limit, so this reports the limit
    /// applied.
    pub fn line_limit(&self, id: WidgetId) -> Option<u32> {
        if let Some(rendered) = self.rendered(id) {
            return Some(rendered.limit);
        }
        let st = self.session.shared.state.borrow();
        let w = st.widgets.get(&id.0)?;
        (w.kind == WidgetKind::Label).then_some(w.line_limit)
    }

    /// The lines a Label that paints itself (a multi-line limit with `End`
    /// truncation, or a line height) drew, top to bottom, the last ending with `…` when text
    /// was left over; `None` for any other label or kind. Repaints first.
    pub fn rendered_lines(&self, id: WidgetId) -> Option<Vec<String>> {
        self.rendered(id).map(|r| r.lines)
    }

    /// Each painted line's top, in the label's client pixels, for a label
    /// that paints itself ([`Win32TestDriver::rendered_lines`]).
    pub fn rendered_line_tops(&self, id: WidgetId) -> Option<Vec<i32>> {
        self.rendered(id).map(|r| r.tops)
    }

    /// Requests the backend refused, with the reason (each once).
    pub fn refusals(&self) -> Vec<String> {
        self.session.shared.state.borrow().notes.clone()
    }

    fn rendered(&self, id: WidgetId) -> Option<super::label_paint::RenderedLabel> {
        if self.kind(id)? != WidgetKind::Label {
            return None;
        }
        let hwnd = self.hwnd(id)?;
        // SAFETY: a live label of this thread; UpdateWindow paints it now.
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, true);
            let _ = windows::Win32::Graphics::Gdi::UpdateWindow(hwnd);
        }
        let st = self.session.shared.state.borrow();
        st.widgets.get(&id.0)?.rendered.clone()
    }

    /// A Label's truncation: `End` for a label that painted its own final
    /// ellipsis, else read from its STATIC style: `SS_ENDELLIPSIS` is
    /// `End`, `SS_PATHELLIPSIS` is `Middle`.
    pub fn truncation(&self, id: WidgetId) -> Option<Truncation> {
        if self.rendered(id).is_some() {
            return Some(Truncation::End);
        }
        if self.kind(id)? != WidgetKind::Label {
            return None;
        }
        let hwnd = self.hwnd(id)?;
        // SAFETY: plain query on a live window.
        let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
        // The ellipsis styles share bits with each other (SS_ELLIPSISMASK).
        Some(match style & SS_ELLIPSISMASK.0 {
            x if x == SS_ENDELLIPSIS.0 => Truncation::End,
            x if x == SS_PATHELLIPSIS.0 => Truncation::Middle,
            _ => Truncation::None,
        })
    }

    /// Whether a ProgressBar is indeterminate, read from its native style
    /// (`PBS_MARQUEE`); `None` for other kinds.
    pub fn indeterminate(&self, id: WidgetId) -> Option<bool> {
        if self.kind(id)? != WidgetKind::ProgressBar {
            return None;
        }
        let hwnd = self.hwnd(id)?;
        // SAFETY: plain query on a live window.
        let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
        Some(style & PBS_MARQUEE != 0)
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
        Some(super::appearance::resolve(
            aluminium_core::protocol::ColorValue::System(color),
            palette,
        ))
    }

    /// A control's size class: Win32 controls come in one size, so every
    /// sized control reads `Regular`; `None` for kinds without sizes.
    pub fn control_size(&self, id: WidgetId) -> Option<ControlSize> {
        use WidgetKind as K;
        matches!(
            self.kind(id)?,
            K::Button
                | K::Checkbox
                | K::RadioGroup
                | K::Switch
                | K::TextInput
                | K::SecureInput
                | K::NumberInput
                | K::Select
                | K::Slider
                | K::ProgressBar
        )
        .then_some(ControlSize::Regular)
    }

    /// The style a Button is drawn in (`button.rs`): `Bordered`, comctl32's
    /// only look, when the renderer is not installed on it. `None` for
    /// other kinds.
    pub fn button_style(&self, id: WidgetId) -> Option<ButtonStyle> {
        let st = self.session.shared.state.borrow();
        let w = st.widgets.get(&id.0)?;
        (w.kind == WidgetKind::Button).then(|| {
            if super::button::installed(w.hwnd, id) {
                w.button_style
            } else {
                ButtonStyle::Bordered
            }
        })
    }

    fn kind(&self, id: WidgetId) -> Option<WidgetKind> {
        let st = self.session.shared.state.borrow();
        st.widgets.get(&id.0).map(|w| w.kind)
    }

    fn composing(&self, id: WidgetId) -> bool {
        let st = self.session.shared.state.borrow();
        st.widgets.get(&id.0).is_some_and(|w| w.composing)
    }

    /// The EDIT of a text widget, refusing what a user could not type into.
    fn text_hwnd(&self, id: WidgetId) -> Result<HWND, String> {
        match self.kind(id) {
            Some(WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::TextArea) => {}
            Some(other) => return Err(format!("{id} is a {other:?}, not a text input")),
            None => return Err(format!("no widget {id}")),
        }
        let hwnd = self
            .hwnd(id)
            .ok_or_else(|| format!("{id} has no control"))?;
        // SAFETY: plain query.
        if !unsafe { IsWindowEnabled(hwnd) }.as_bool() {
            return Err(format!("{id} is disabled"));
        }
        Ok(hwnd)
    }

    fn end_composition(&mut self, id: WidgetId, committed: Option<&str>) -> Result<(), String> {
        let hwnd = self.text_hwnd(id)?;
        if !self.composing(id) {
            return Err(format!("no composition in progress in {id}"));
        }
        let base = self.composition_base.remove(&id).unwrap_or_default();
        let text = committed.map_or(base, str::to_string);
        // As an input method ends marked text: a commit delivers its result
        // string, a cancel clears the composition string (neither flag),
        // and the control then holds the final text.
        let flags = if committed.is_some() {
            GCS_RESULTSTR.0 as isize
        } else {
            0
        };
        // SAFETY: a message to a live control of this thread.
        unsafe {
            SendMessageW(
                hwnd,
                WM_IME_COMPOSITION,
                Some(WPARAM(0)),
                Some(LPARAM(flags)),
            );
        }
        if get_window_text(hwnd) != edit_text(self.kind(id), &text) {
            self.type_into(hwnd, &edit_text(self.kind(id), &text));
        }
        // SAFETY: posting to a live control of this thread.
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_IME_ENDCOMPOSITION, WPARAM(0), LPARAM(0));
        }
        self.pump(HOOK_SETTLE);
        Ok(())
    }
}

/// `text` as an EDIT of `kind` holds it (CRLF line breaks in a TextArea).
fn edit_text(kind: Option<WidgetKind>, text: &str) -> String {
    if kind == Some(WidgetKind::TextArea) {
        text.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        text.to_string()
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

/// `MN_GETHMENU` (WinUser.h): a popup menu window's `HMENU`.
const MN_GETHMENU: u32 = 0x01E1;

/// Answer the context menu about to open, from another thread, as the
/// keyboard would: arrow down to each item of `path` in turn (Right opens
/// a submenu), then Return; `None` presses Escape. For test drivers: the
/// menu runs a modal loop on the UI thread, so only another thread can
/// drive it. An item that cannot be reached (a disabled one, which the
/// keyboard skips) dismisses the menu instead, so the loop always ends.
pub(super) fn answer_context_menu(path: Option<Vec<String>>) {
    answer_popup(path.map(|p| p.into_iter().map(MenuPick::Title).collect()));
}

/// One step of a path through a popup menu: an item by its title, or by
/// its command id (which tells apart items with the same title).
pub(super) enum MenuPick {
    Title(String),
    Command(u32),
}

/// Run `answer`, which chooses from a menu that is on screen, on a thread
/// of its own.
pub(super) fn on_answering_thread(answer: impl FnOnce() + Send + 'static) {
    #[cfg(test)]
    let before = BEFORE_MENU_ANSWER.with(|b| b.borrow_mut().take());
    std::thread::spawn(move || {
        #[cfg(test)]
        if let Some(before) = before {
            before();
        }
        answer();
    });
}

/// As [`answer_context_menu`], each step by title or command id.
pub(super) fn answer_popup(path: Option<Vec<MenuPick>>) {
    #[cfg(test)]
    let before = BEFORE_MENU_ANSWER.with(|b| b.borrow_mut().take());
    std::thread::spawn(move || {
        #[cfg(test)]
        if let Some(before) = before {
            let deadline = Instant::now() + Duration::from_secs(10);
            while popup_menus().is_empty() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(30));
            }
            before();
            if popup_menus().is_empty() {
                return false; // it took the menu down
            }
        }
        answer_menu(path.as_deref(), Duration::from_secs(10))
    });
}

#[cfg(test)]
type BeforeAnswer = Box<dyn FnOnce() + Send>;

#[cfg(test)]
thread_local! {
    static BEFORE_MENU_ANSWER: std::cell::RefCell<Option<BeforeAnswer>> =
        const { std::cell::RefCell::new(None) };
}

/// For this crate's tests: run `f` on the helper thread that answers the
/// next menu, once the menu is on screen and before it is answered.
#[cfg(test)]
pub(super) fn before_next_menu_answer(f: impl FnOnce() + Send + 'static) {
    BEFORE_MENU_ANSWER.with(|b| *b.borrow_mut() = Some(Box::new(f)));
}

/// The items popup menu window `popup` shows: separators left out, a
/// submenu's title followed by ` ▸`.
pub(super) fn popup_menu_items(popup: HWND) -> Vec<String> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetMenuItemCount, GetMenuState, GetMenuStringW, GetSubMenu, HMENU, MF_BYPOSITION,
        MF_SEPARATOR,
    };
    // SAFETY: queries on this thread's live menu; the buffer is valid for
    // writes.
    unsafe {
        let menu = HMENU(SendMessageW(popup, MN_GETHMENU, None, None).0 as *mut _);
        let count = GetMenuItemCount(Some(menu)).max(0);
        let mut items = Vec::new();
        for i in 0..count as u32 {
            let submenu = !GetSubMenu(menu, i as i32).0.is_null();
            // A submenu's state has its item count in the high bytes.
            if !submenu && GetMenuState(menu, i, MF_BYPOSITION) & MF_SEPARATOR.0 != 0 {
                continue;
            }
            let mut buf = [0u16; 256];
            let len = GetMenuStringW(menu, i, Some(&mut buf), MF_BYPOSITION).max(0) as usize;
            let label = String::from_utf16_lossy(&buf[..len]);
            let title = label.split('\t').next().unwrap_or("").replace("&&", "&");
            items.push(format!("{title}{}", if submenu { " ▸" } else { "" }));
        }
        items
    }
}

fn answer_menu(path: Option<&[MenuPick]>, timeout: Duration) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetMenuItemCount, GetMenuItemID, GetMenuState, GetMenuStringW, GetSubMenu, HMENU,
        MF_BYPOSITION, MF_HILITE,
    };
    let deadline = Instant::now() + timeout;
    let menu_of = |hwnd: HWND| {
        // SAFETY: a cross-thread query the menu loop answers.
        let raw = unsafe { SendMessageW(hwnd, MN_GETHMENU, None, None) }.0;
        HMENU(raw as *mut std::ffi::c_void)
    };
    let wait_for = |want: Option<HMENU>| -> Option<HWND> {
        while Instant::now() < deadline {
            if let Some(hwnd) = popup_menus()
                .into_iter()
                .find(|h| want.is_none_or(|m| menu_of(*h) == m))
            {
                return Some(hwnd);
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        None
    };
    let Some(mut window) = wait_for(None) else {
        return false;
    };
    let escape = |window: HWND| {
        for _ in 0..4 {
            post_key(window, VK_ESCAPE);
            std::thread::sleep(Duration::from_millis(50));
            if popup_menus().is_empty() {
                break;
            }
        }
    };
    let Some(path) = path else {
        escape(window);
        return true;
    };
    let mut hmenu = menu_of(window);
    for (level, pick) in path.iter().enumerate() {
        // SAFETY: menu queries on a live menu of this process.
        let count = unsafe { GetMenuItemCount(Some(hmenu)) }.max(0) as u32;
        let position = (0..count).find(|&i| match pick {
            MenuPick::Title(title) => {
                let mut buf = [0u16; 256];
                let len = unsafe { GetMenuStringW(hmenu, i, Some(&mut buf), MF_BYPOSITION) }.max(0);
                crate::menu_logic::title_of_label(&String::from_utf16_lossy(&buf[..len as usize]))
                    == *title
            }
            MenuPick::Command(command) => (unsafe { GetMenuItemID(hmenu, i as i32) }) == *command,
        });
        let Some(position) = position else {
            escape(window);
            return false;
        };
        let hilited = || unsafe { GetMenuState(hmenu, position, MF_BYPOSITION) } & MF_HILITE.0 != 0;
        let mut reached = hilited();
        for _ in 0..=count {
            if reached {
                break;
            }
            post_key(window, VK_DOWN);
            std::thread::sleep(Duration::from_millis(40));
            reached = hilited();
        }
        if !reached {
            escape(window);
            return false;
        }
        if level + 1 == path.len() {
            post_key(window, VK_RETURN);
            // Return on a disabled item leaves the menu open: dismiss it,
            // so the loop always ends.
            let until = Instant::now() + Duration::from_millis(500);
            while Instant::now() < until && !popup_menus().is_empty() {
                std::thread::sleep(Duration::from_millis(30));
            }
            if let Some(open) = popup_menus().first() {
                escape(*open);
                return false;
            }
            return true;
        }
        // SAFETY: as above.
        let sub = unsafe { GetSubMenu(hmenu, position as i32) };
        if sub.0.is_null() {
            escape(window);
            return false;
        }
        post_key(window, VK_RIGHT);
        match wait_for(Some(sub)) {
            Some(next) => {
                window = next;
                hmenu = sub;
            }
            None => {
                escape(window);
                return false;
            }
        }
    }
    // An empty path names no item: the menu is dismissed, as for `None`,
    // so its loop ends.
    escape(window);
    path.is_empty()
}

/// The visible popup menu windows of this process: native ones (`#32768`)
/// and those the backend draws.
pub(super) fn popup_menus() -> Vec<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindowThreadProcessId,
    };
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
        // SAFETY: data is the Vec passed below, alive for the call; the
        // rest are plain queries with valid buffers.
        unsafe {
            let found = &mut *(data.0 as *mut Vec<HWND>);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == std::process::id() && IsWindowVisible(hwnd).as_bool() {
                let mut buf = [0u16; 16];
                let len = GetClassNameW(hwnd, &mut buf).max(0) as usize;
                let class = String::from_utf16_lossy(&buf[..len]);
                if class == "#32768" || class == "AluminiumMenu" {
                    found.push(hwnd);
                }
            }
        }
        true.into()
    }
    let mut found: Vec<HWND> = Vec::new();
    // SAFETY: the callback only reads window state; `found` outlives it.
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut found as *mut Vec<HWND> as isize));
    }
    found
}
