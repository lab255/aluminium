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
use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use aluminium_core::inspect::{
    AlertResponse, BackendTestDriver, DriverResult, NativeAction, PointerPress, WidgetSnapshot,
    WindowCapture, WindowSnapshot,
};
use aluminium_core::protocol::{
    Appearance, CursorKind, Environment, Key, Modifiers, PointerButton, StatusItemId, TextMeasurer,
    ToolbarItemId, WidgetId, WidgetKind, WindowId,
};
use aluminium_core::{AluError, App, UiCore};

use super::alerts::ArmedAlert;
use super::comctl::comctl32;
use super::content::Win32Content;
use super::driver_shell::{
    activate_root, mouse_lparam, post_key, screen_rect, type_into, ShellDriver, HOOK_SETTLE,
    INJECTED_MOVE,
};
use super::line::Measuring;
use super::text::get_window_text;
use super::util::key;
use super::{Content, PROGRESS_TICKS, SLIDER_TICKS, TBM_GETPOS};
use crate::logic::format_number;

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Controls::{
    BST_CHECKED, PBM_GETPOS, TBM_SETPOS, TB_THUMBPOSITION, WM_MOUSELEAVE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetFocus, IsWindowEnabled, SetFocus, VIRTUAL_KEY, VK_DOWN, VK_LEFT, VK_RETURN,
    VK_RIGHT, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClientRect, GetParent, IsWindowVisible, PostMessageW, SendMessageW,
    SetCursorPos, SetWindowPos, WindowFromPoint, BM_GETCHECK, CBN_SELCHANGE, CB_GETCURSEL,
    CB_SETCURSEL, GA_ROOT, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WM_COMMAND,
    WM_HSCROLL, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
};

/// The content that the session was started with, and by way of that all of it.
pub(super) struct Driven {
    pub(super) shared: Rc<Win32Content>,
}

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
    pub(super) session: Driven,
    /// Each composing input's text before its composition began, for
    /// [`Win32TestDriver::cancel_composition`].
    pub(super) composition_base: HashMap<WidgetId, String>,
    /// The shell's half, and the session, which ends with it.
    pub(super) shell: ShellDriver,
}

/// The driver of the shell, whose methods are this driver's too.
impl Deref for Win32TestDriver {
    type Target = ShellDriver;
    fn deref(&self) -> &ShellDriver {
        &self.shell
    }
}

impl DerefMut for Win32TestDriver {
    fn deref_mut(&mut self) -> &mut ShellDriver {
        &mut self.shell
    }
}

impl Win32TestDriver {
    /// Start `app` on the Win32 backend with the platform text measurer,
    /// apply its initial batch and show its windows.
    pub fn new(app: App) -> Result<Self, AluError> {
        Self::start(UiCore::new(app), true)
    }

    /// Like [`Win32TestDriver::new`], with a core that has what an ops client
    /// made before the start, as the bindings do.
    pub fn from_core(core: UiCore) -> Result<Self, AluError> {
        Self::start(core, true)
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
        let measuring = match platform_measurer {
            true => Measuring::Platform,
            false => Measuring::Given,
        };
        let mut content = None;
        let start = |shell, measuring| -> Result<Rc<dyn Content>, AluError> {
            let made = Win32Content::make(shell, measuring)?;
            content = Some(made.clone());
            Ok(made)
        };
        let shell = ShellDriver::start(core, start, measuring)?;
        let session = Driven {
            shared: content.expect("the session made its content"),
        };
        // Pages report what they receive (`page_messages`). Web views get
        // their page API once WebView2's controller is ready, through the
        // message loop, which has not run yet.
        session.shared.web.borrow_mut().log_received = true;
        Ok(Win32TestDriver {
            session,
            composition_base: HashMap::new(),
            shell,
        })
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
        let shell = self.session.shared.shell_state();
        let st = self.session.shared.state.borrow();
        while !hwnd.0.is_null() {
            if let Some(id) = st.widget_ids.get(&key(hwnd)) {
                return Some(*id);
            }
            if shell.window_ids.contains_key(&key(hwnd)) {
                // The top-level window: none, or one behind a dialog.
                return super::set_aside::focused(&self.session.shared, &st, hwnd);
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

    /// For this crate's tests: the channels still animating, and whether
    /// the animation timer runs.
    #[cfg(test)]
    pub(super) fn animating(&self) -> (usize, bool) {
        super::transactions::animating(&self.session.shared)
    }

    /// The window widget `id` is in.
    pub fn window_of(&self, id: WidgetId) -> Option<WindowId> {
        let st = self.session.shared.state.borrow();
        st.widgets.get(&id.0).map(|w| w.window)
    }

    pub(super) fn session(&self) -> &Driven {
        &self.session
    }
}

/// Methods of the shell's that [`BackendTestDriver`] has by the same name, with
/// other arguments: what a caller gets who uses that trait too.
impl Win32TestDriver {
    /// See [`ShellDriver::choose_menu_item`].
    pub fn choose_menu_item(&mut self, window: WindowId, path: &[&str]) -> Result<(), String> {
        self.shell.choose_menu_item(window, path)
    }

    /// See [`ShellDriver::respond_to_next_context_menu`].
    pub fn respond_to_next_context_menu(&mut self, path: Option<&[&str]>) {
        self.shell.respond_to_next_context_menu(path);
    }

    /// See [`ShellDriver::respond_to_next_alert`].
    pub fn respond_to_next_alert(&mut self, button: Option<usize>) {
        self.shell.respond_to_next_alert(button);
    }

    /// See [`ShellDriver::simulate_environment`].
    pub fn simulate_environment(&mut self, environment: Option<Environment>) {
        self.shell.simulate_environment(environment);
    }

    /// See [`ShellDriver::pointer_down`].
    pub fn pointer_down(
        &mut self,
        window: WindowId,
        at: (f32, f32),
        button: PointerButton,
        modifiers: Modifiers,
    ) -> Result<(), String> {
        self.shell.pointer_down(window, at, button, modifiers)
    }

    /// See [`ShellDriver::pointer_up`].
    pub fn pointer_up(
        &mut self,
        window: WindowId,
        at: (f32, f32),
        button: PointerButton,
        modifiers: Modifiers,
    ) -> Result<(), String> {
        self.shell.pointer_up(window, at, button, modifiers)
    }

    /// See [`ShellDriver::pointer_move`].
    pub fn pointer_move(
        &mut self,
        window: WindowId,
        at: (f32, f32),
        modifiers: Modifiers,
    ) -> Result<(), String> {
        self.shell.pointer_move(window, at, modifiers)
    }

    /// See [`ShellDriver::key_press`].
    pub fn key_press(
        &mut self,
        window: WindowId,
        key: Key,
        modifiers: Modifiers,
    ) -> Result<(), String> {
        let composing = super::offer::composing(&self.session.shared);
        self.shell.key_press(window, key, modifiers, composing)
    }

    /// See [`ShellDriver::url_handler`].
    pub fn url_handler(url: &str) -> Option<String> {
        ShellDriver::url_handler(url)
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

impl BackendTestDriver for Win32TestDriver {
    fn pump(&mut self, max: Duration) {
        self.shell.pump(max);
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

    /// `Invoke`, or a method of `SelectionItem`, asked of the provider UIA
    /// gets, and the message it posts.
    fn perform_accessibility(
        &mut self,
        id: WidgetId,
        action: aluminium_core::AccessibilityAction,
    ) -> DriverResult {
        let shared = self.session.shared.clone();
        let hwnd = self.hwnd(id).ok_or_else(|| format!("{id} is gone"))?;
        super::uia_actions::perform(&shared, hwnd, action)
            .map_err(|e| format!("{id}: {action:?} refused: {:?} {}", e.code(), e.message()))?;
        self.pump(Duration::from_millis(200));
        Ok(())
    }

    /// The press a client of UI Automation makes, of the row's own pattern.
    fn press_table_row(&mut self, id: WidgetId, index: u32) -> DriverResult {
        let shared = self.session.shared.clone();
        super::table::uia::press(&shared, id, index).map_err(|e| {
            let (code, why) = (e.code(), e.message());
            format!("row {index} of {id}: its press is refused: {code:?} {why}")
        })?;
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
        self.shell.window_snapshot(window)
    }

    fn resize_window(&mut self, window: WindowId, width: f32, height: f32) -> DriverResult {
        self.shell.resize_window(window, width, height)
    }

    fn request_window_close(&mut self, window: WindowId) -> DriverResult {
        self.shell.request_window_close(window)
    }

    fn capture(&self, window: WindowId) -> Option<WindowCapture> {
        self.shell.capture(window)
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
                self.press_button(hwnd);
            }
            (NativeAction::SetText(text), K::TextInput | K::SecureInput | K::NumberInput) => {
                type_into(hwnd, &text);
            }
            // A cell grid takes the text as an input method commits it:
            // one `CellText` (`cell_grid/driver.rs`).
            (NativeAction::SetText(text), K::CellGrid) => {
                let _ = self.type_cells(id, &text);
            }
            (NativeAction::SetText(text), K::TextArea) => {
                type_into(hwnd, &text.replace("\r\n", "\n").replace('\n', "\r\n"));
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
                type_into(hwnd, &format_number(value));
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
                super::dispatch::pump(&self.session.shared.shell.shared);
            }
            (other, _) => aluminium_core::unhandled!("win32 driver", "NativeAction", &other),
        }
    }
}

/// The conformance suite's driver hooks (`aluminium_testkit::native::hooks`).
/// Each sends its input through the message queue the way Windows
/// delivers the real thing, and returns once it has been delivered.
impl Win32TestDriver {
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
            .shell_state()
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
        point.y -= super::command_bar::content_top_px(&self.session.shared.shell_state(), window);
        Ok((window, (point.x as f32 / scale, point.y as f32 / scale)))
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
}

/// `text` as an EDIT of `kind` holds it (CRLF line breaks in a TextArea).
pub(super) fn edit_text(kind: Option<WidgetKind>, text: &str) -> String {
    if kind == Some(WidgetKind::TextArea) {
        text.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        text.to_string()
    }
}
