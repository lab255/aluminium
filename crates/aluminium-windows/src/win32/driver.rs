//! [`Win32TestDriver`]: the conformance-suite driver for the Win32 backend.
//!
//! It runs the real backend (visual styles, window classes, the message
//! loop with `IsDialogMessageW`) on the calling thread, but pumps the loop
//! in slices instead of blocking. Native state is read back from the
//! controls themselves (`GetWindowRect`, `WM_GETTEXT`, `BM_GETCHECK`,
//! `TBM_GETPOS`, ...), not from the backend's bookkeeping, and actions go
//! through the controls (`BM_CLICK`, `EM_REPLACESEL`, posted key messages),
//! so the events they raise take the same path a user's would.

use std::time::{Duration, Instant};

use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::protocol::{Event, NativeParent, Rect, TextMeasurer, WidgetId, WidgetKind};
use aluminium_core::{AluError, App, UiCore};

use super::comctl::comctl32;
use super::util::wide;
use super::widgets::get_window_text;
use super::{
    absorb_panic, process_message, Session, COMBO_LIST_PT, PROGRESS_TICKS, SLIDER_TICKS, TBM_GETPOS,
};
use crate::logic::{format_number, to_pt};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WAIT_TIMEOUT, WPARAM};
use windows::Win32::Graphics::Gdi::MapWindowPoints;
use windows::Win32::UI::Controls::{
    BST_CHECKED, EM_REPLACESEL, EM_SETMODIFY, EM_SETSEL, PBM_GETPOS, TBM_SETPOS, TB_THUMBPOSITION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, IsWindowEnabled, SetFocus, VIRTUAL_KEY, VK_DOWN, VK_RETURN, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetParent, GetWindowRect, IsChild, IsWindowVisible, MsgWaitForMultipleObjects, PeekMessageW,
    PostMessageW, SendMessageW, SetForegroundWindow, BM_CLICK, BM_GETCHECK, CBN_SELCHANGE,
    CB_GETCURSEL, CB_GETDROPPEDCONTROLRECT, CB_SETCURSEL, MSG, PM_REMOVE, QS_ALLINPUT, WM_COMMAND,
    WM_HSCROLL, WM_KEYDOWN, WM_KEYUP, WM_QUIT,
};

/// How long the queue must stay empty for [`BackendTestDriver::pump`] to
/// consider the loop idle.
const IDLE: Duration = Duration::from_millis(25);

/// Drives the Win32 backend for tests: see the [module docs](self).
///
/// Like the backend itself it is single-threaded: create, use and drop it
/// on one thread.
pub struct Win32TestDriver {
    session: Session,
}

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
        let session = Session::start(core, platform_measurer, true)?;
        let driver = Win32TestDriver { session };
        // Best effort: keyboard focus behaves as for a user when the window
        // is in the foreground.
        if let Some(hwnd) = driver.first_window() {
            // SAFETY: hwnd is a live top-level window of this thread.
            unsafe {
                let _ = SetForegroundWindow(hwnd);
            }
        }
        Ok(driver)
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

    /// The widget whose native control has keyboard focus (a composite's
    /// inner control counts as the composite).
    pub fn focused(&self) -> Option<WidgetId> {
        // SAFETY: plain query.
        let focus = unsafe { GetFocus() };
        if focus.0.is_null() {
            return None;
        }
        self.widgets().into_iter().find(|id| {
            self.hwnd(*id).is_some_and(|hwnd| {
                // SAFETY: plain window-manager query.
                hwnd == focus || unsafe { IsChild(hwnd, focus) }.as_bool()
            })
        })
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

    pub(super) fn hwnd(&self, id: WidgetId) -> Option<HWND> {
        self.session
            .shared
            .state
            .borrow()
            .widgets
            .get(&id.0)
            .map(|w| w.hwnd)
    }

    #[cfg(test)]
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
        let st = self.session.shared.state.borrow();
        let w = st.widgets.get(&id.0)?;
        let dpi = st.windows.get(&w.window.0).map_or(96, |d| d.dpi);
        let (parent, scroll_offset_px) = match w.parent {
            NativeParent::Window(win) => (st.windows.get(&win.0)?.hwnd, 0),
            NativeParent::SurfaceContent(s) => (st.widgets.get(&s.0)?.hwnd, 0),
            NativeParent::ScrollContent(s) => {
                let p = st.widgets.get(&s.0)?;
                (p.hwnd, p.scroll.as_ref().map_or(0, |sc| sc.offset_px))
            }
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
        let mut height_pt = None;
        if w.kind == WidgetKind::Select {
            // The window rect of a drop-down combobox is its closed
            // selection field; the frame the core set is the dropped-down
            // height minus the list allowance.
            let mut dropped = RECT::default();
            // SAFETY: CB_GETDROPPEDCONTROLRECT writes a RECT through the
            // pointer, which outlives the call.
            unsafe {
                SendMessageW(
                    w.hwnd,
                    CB_GETDROPPEDCONTROLRECT,
                    None,
                    Some(LPARAM(&mut dropped as *mut RECT as isize)),
                );
            }
            height_pt = Some(to_pt(dropped.bottom - dropped.top, dpi) - COMBO_LIST_PT);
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
        ];
        // SAFETY: corners is valid for reads and writes.
        unsafe {
            MapWindowPoints(None, Some(parent), &mut corners);
        }
        let y = corners[0].y + scroll_offset_px;
        Some(Rect::new(
            to_pt(corners[0].x, dpi),
            to_pt(y, dpi),
            to_pt(corners[1].x - corners[0].x, dpi),
            height_pt.unwrap_or_else(|| to_pt(corners[1].y - corners[0].y, dpi)),
        ))
    }

    /// Replace an EDIT's text as typing would: select everything, then
    /// replace the selection (undoable, raises `EN_CHANGE` once).
    fn type_into(&self, hwnd: HWND, text: &str) {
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

fn post_key(hwnd: HWND, key: VIRTUAL_KEY) {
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

impl BackendTestDriver for Win32TestDriver {
    fn pump(&mut self, max: Duration) {
        let shared = self.session.shared.clone();
        let deadline = Instant::now() + max;
        let mut msg = MSG::default();
        loop {
            // SAFETY: msg is valid for writes; None = any window of this
            // thread, plus thread messages.
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                if msg.message == WM_QUIT {
                    shared.quit.set(true);
                    break;
                }
                process_message(&shared, &msg);
            }
            absorb_panic(&shared);
            let now = Instant::now();
            if shared.quit.get() || now >= deadline {
                return;
            }
            let wait = (deadline - now).min(IDLE);
            // SAFETY: waits on this thread's queue only (no handles).
            let woke = unsafe {
                MsgWaitForMultipleObjects(None, false, wait.as_millis() as u32, QS_ALLINPUT)
            };
            if woke == WAIT_TIMEOUT {
                return; // idle
            }
        }
    }

    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        let (kind, min, max, radio_buttons) = {
            let st = self.session.shared.state.borrow();
            let w = st.widgets.get(&id.0)?;
            (
                w.kind,
                w.min,
                w.max,
                w.radio.as_ref().map(|r| r.buttons.clone()),
            )
        };
        let hwnd = self.hwnd(id)?;
        let mut snap = WidgetSnapshot::new(kind, self.native_frame(id)?);
        // SAFETY: plain queries on a live control of this thread.
        unsafe {
            snap.enabled = IsWindowEnabled(hwnd).as_bool();
            snap.hidden = !IsWindowVisible(hwnd).as_bool();
            let focus = GetFocus();
            snap.focused = !focus.0.is_null() && (focus == hwnd || IsChild(hwnd, focus).as_bool());
        }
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
            WidgetKind::TextArea => {
                snap.text = Some(get_window_text(hwnd).replace("\r\n", "\n"));
            }
            WidgetKind::Slider => {
                // SAFETY: hwnd is a live trackbar.
                let tick = unsafe { SendMessageW(hwnd, TBM_GETPOS, None, None) }.0 as f64;
                snap.value = Some(scaled(tick, SLIDER_TICKS));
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
        let (kind, min, max, step, rows) = {
            let st = self.session.shared.state.borrow();
            let Some(w) = st.widgets.get(&id.0) else {
                return;
            };
            (
                w.kind,
                w.min,
                w.max,
                w.number.as_ref().map_or(1.0, |n| n.step),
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
                // SAFETY: BM_CLICK synthesizes a press and release on a
                // live button, which notifies its parent with BN_CLICKED.
                unsafe {
                    SendMessageW(hwnd, BM_CLICK, None, None);
                }
            }
            (NativeAction::SetText(text), K::TextInput | K::SecureInput | K::NumberInput) => {
                self.type_into(hwnd, &text);
            }
            (NativeAction::SetText(text), K::TextArea) => {
                self.type_into(hwnd, &text.replace("\r\n", "\n").replace('\n', "\r\n"));
            }
            (NativeAction::Submit, K::TextInput | K::SecureInput | K::NumberInput) => {
                post_key(hwnd, VK_RETURN);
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
                self.type_into(hwnd, &format_number(value, step));
                post_key(hwnd, VK_RETURN);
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
                    // SAFETY: row is a live radio button.
                    unsafe {
                        SendMessageW(*row, BM_CLICK, None, None);
                    }
                }
            }
            (NativeAction::Focus, _) => {
                // SAFETY: hwnd is a live control of this thread.
                unsafe {
                    let _ = SetFocus(Some(hwnd));
                }
            }
            (other, _) => aluminium_core::unhandled!("win32 driver", "NativeAction", &other),
        }
    }
}
