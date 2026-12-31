//! `WidgetKind::CellGrid` on Win32 (`WAVE6.md` §6.5 and §6.8, W6-J): one
//! child window of class `AluminiumCellGrid`, drawn by the backend.
//!
//! The core owns the screen, the history, the selection, the copy text and
//! the key table from step 2 on. This module shows the viewport the core
//! sends, does step 1 of the key table (the keyboard layout's text, dead
//! keys and the IME), and reports what the user does.
//!
//! # Scrolling
//!
//! The window scrolls through the history in device pixels: as tall as
//! every line the core keeps (`CellHistory`) plus the padding under the
//! screen's last whole row. Viewport row `r` shows line `top_line + r`, at
//! `(line - first) × height` less the scroll position, so before the core
//! answers a scroll the area its rows do not cover shows paint 0's
//! background, never a wrong line.
//!
//! **Every scroll reaches the core.** The wheel and the touchpad (each
//! `WM_MOUSEWHEEL` delta, however small, kept to the pixel), a drag or a
//! page click of the scroll indicator, and UI Automation's Scroll pattern
//! all move the position through [`scroll_to`], which reports
//! `CellScrolled` with the line at the top edge. Only the window's own
//! placing of the core's top line ([`layout`]) does not.
//!
//! **No column is lost to a scroll bar.** The window has no `WS_VSCROLL`:
//! the scroll indicator is Fluent's thin bar drawn over the last column
//! (`crate::scroll_indicator`, the table's), and the core counts columns
//! from the widget's whole frame.
//!
//! # Drawing (`paint.rs`)
//!
//! Text is GDI's, in the theme's terminal font (the owner's ruling: Win32
//! text is GDI only); box drawing and block characters are the core's
//! geometry (`box_glyph`), filled with GDI and, for arcs and diagonals,
//! Direct2D. Rows are drawn into a retained back buffer, each redrawn only
//! when a patch changes it (a shift moves the buffer's rows with one
//! `BitBlt`), and each frame is composed in a second buffer and copied to
//! the window at once, so nothing flickers.
//!
//! # Keys (`keys.rs`), accessibility (`uia.rs`)
//!
//! See those modules.

pub(super) mod driver;
pub(super) mod keys;
mod paint;
mod text;
pub(super) mod uia;

#[cfg(test)]
pub(super) mod tests;

use crate::win32::Win32Content;
pub(super) use paint::cell_metrics;

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use aluminium_core::cells::patch::{CellGridState, CellViewport, PatchError, Received};
use aluminium_core::inspect::{CellsSnapshot, FrameTime, PresentedFrame, PresentedRow};
use aluminium_core::protocol::{
    CellMetrics, CellPatch, Event, FontFamily, Modifiers, Mutation, PointerButton, PointerEvent,
    PointerPhase, Prop, WidgetId, WindowId,
};

use super::modals::Began;
use super::procs::class_proc;
use super::util::{key, signed_x, signed_y, wheel_delta};
use crate::scroll_indicator::{Axis, Extent, Press, ScrollIndicator, Track, Wheel};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, ScreenToClient, HDC, PAINTSTRUCT,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetDoubleClickTime, GetFocus, GetKeyState, ReleaseCapture, SetCapture, SetFocus,
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCaretBlinkTime, GetClientRect, GetCursorPos, GetMessageTime, GetSystemMetrics,
    GetWindowRect, IsWindowVisible, KillTimer, LoadCursorW, SetCursor, SetTimer, DLGC_WANTALLKEYS,
    DLGC_WANTARROWS, DLGC_WANTCHARS, HTCLIENT, IDC_ARROW, IDC_IBEAM, SM_CXDOUBLECLK,
    SM_CYDOUBLECLK, WM_CAPTURECHANGED, WM_CHAR, WM_DEADCHAR, WM_ERASEBKGND, WM_GETDLGCODE,
    WM_GETOBJECT, WM_IME_CHAR, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_SETCONTEXT,
    WM_IME_STARTCOMPOSITION, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_PRINTCLIENT, WM_RBUTTONDOWN,
    WM_SETCURSOR, WM_SETFOCUS, WM_SIZE, WM_TIMER,
};

/// The grid window's class.
pub(super) const GRID_CLASS: PCWSTR = w!("AluminiumCellGrid");

/// The cursor's blink timer on a grid window.
const BLINK_TIMER: usize = 0xA1C0;

/// How many presented frames a grid keeps for the test driver.
const PRESENTED_KEPT: usize = 4096;

/// How many frame times are kept for `frame_times`.
const FRAME_TIMES_KEPT: usize = 8192;

/// The blink phase when the system gives none (`GetCaretBlinkTime` is
/// `INFINITE` when the user turned blinking off, which `CursorBlink`'s
/// `Platform` cannot tell from `Always` here: see the PR's gaps).
const DEFAULT_BLINK: u32 = 530;

/// `MK_SHIFT` and `MK_CONTROL` in a mouse message's `wParam`.
const MK_SHIFT: usize = 0x4;
const MK_CONTROL: usize = 0x8;

/// Every cell grid of a session.
#[derive(Default)]
pub(super) struct Grids {
    grids: HashMap<WidgetId, Grid>,
    by_hwnd: HashMap<isize, WidgetId>,
    /// Frame times since the driver last asked (`frame_times`).
    frame_times: Vec<FrameTime>,
    /// When the session's clock started, for `FrameTime::presented`.
    started: Option<Instant>,
}

/// One cell grid's native state.
pub(super) struct Grid {
    pub(super) id: WidgetId,
    pub(super) window: WindowId,
    pub(super) hwnd: HWND,
    pub(super) grid: CellGridState,
    pub(super) metrics: Option<CellMetrics>,
    pub(super) family: FontFamily,
    /// `CellInput`: takes text and keys.
    pub(super) input: bool,
    pub(super) option_as_meta: bool,
    pub(super) enabled: bool,
    /// Whether the window has the keyboard focus.
    pub(super) focused: bool,
    /// The input method's state (`keys.rs`).
    pub(super) ime: keys::ImeState,
    /// A `CellSnapshotRequested` owed to the core (`have`).
    snapshot_owed: Option<Option<u64>>,
    /// `PasteCells` requests not yet answered.
    pastes_owed: usize,
    /// A patch that broke the contract was logged.
    warned: bool,
    /// The history's first line the scroll position was laid out with.
    laid_first: Option<u64>,
    /// The scroll position from the history's first line, device pixels.
    pub(super) value: f64,
    /// The scrollable height and the page, device pixels.
    pub(super) upper: f64,
    pub(super) page: f64,
    /// The cursor's blink phase: shown.
    blink_on: bool,
    blink_running: bool,
    /// The drawing caches (`paint.rs`).
    paint: paint::PaintState,
    /// Frames drawn, kept while the test driver reads them.
    presented: Vec<PresentedFrame>,
    /// The UI-thread time spent taking the patches not yet drawn.
    pending_work: Option<Duration>,
    /// Events the grid sent, kept while the test driver records them.
    pub(super) recorded: Option<Vec<Event>>,
    /// The cached accessibility text.
    a11y: Option<Rc<text::A11yText>>,
    clicks: crate::logic::ClickCounter,
    /// The button a press is held with, and its click count.
    pressed: Option<(PointerButton, u32)>,
    pub(super) bar: ScrollIndicator,
    pub(super) wheel: Wheel,
    /// The pointer is over the window (a `WM_MOUSELEAVE` is tracked).
    tracking: bool,
    /// How many `WM_MOUSEWHEEL` messages reached the grid, for the
    /// driver's proof that a synthetic wheel arrived.
    pub(super) wheels_seen: u64,
    /// How many key presses (`WM_KEYDOWN`, `WM_SYSKEYDOWN`) addressed to
    /// the grid's window reached the message loop's key routing
    /// ([`key_seen`]), for the same proof for keys: whoever then takes
    /// the press (the IME, the core, a button), it arrived.
    pub(super) keys_seen: u64,
}

impl Grid {
    fn new(id: WidgetId, window: WindowId, hwnd: HWND) -> Self {
        Self {
            id,
            window,
            hwnd,
            grid: CellGridState::new(),
            metrics: None,
            family: FontFamily::Mono,
            input: false,
            option_as_meta: false,
            enabled: true,
            focused: false,
            ime: keys::ImeState::default(),
            snapshot_owed: None,
            pastes_owed: 0,
            warned: false,
            laid_first: None,
            value: 0.0,
            upper: 0.0,
            page: 0.0,
            blink_on: true,
            blink_running: false,
            paint: paint::PaintState::default(),
            presented: Vec::new(),
            pending_work: None,
            recorded: None,
            a11y: None,
            clicks: Default::default(),
            pressed: None,
            bar: ScrollIndicator::new(Axis::Vertical),
            wheel: Wheel::default(),
            tracking: false,
            wheels_seen: 0,
            keys_seen: 0,
        }
    }

    /// The cell size in device pixels at `dpi` (width, height, baseline).
    pub(super) fn cell_px(&self, dpi: u32) -> Option<(i32, i32, i32)> {
        let m = self.metrics?;
        let s = dpi as f32 / 96.0;
        let w = (m.width * s).round() as i32;
        let h = (m.height * s).round() as i32;
        (w > 0 && h > 0).then_some((w, h, (m.baseline * s).round() as i32))
    }

    /// The y of viewport row `row`'s top edge in the window, pixels.
    pub(super) fn row_y(&self, row: u16, h: i32) -> f64 {
        let first = self
            .laid_first
            .unwrap_or(self.grid.viewport.history.first_line);
        let line = self.grid.viewport.top_line + u64::from(row);
        line.saturating_sub(first) as f64 * f64::from(h) - self.value
    }

    /// The line at the window's top edge.
    pub(super) fn scrolled_line(&self, h: i32) -> Option<f64> {
        let first = self.laid_first?;
        (h > 0).then(|| first as f64 + self.value / f64::from(h))
    }

    pub(super) fn extent(&self) -> Extent {
        Extent {
            offset: self.value,
            visible: self.page,
            total: self.upper,
        }
    }

    /// Keep `event` for the test driver, if it records.
    fn record(&mut self, event: &Event) {
        if let Some(recorded) = self.recorded.as_mut() {
            recorded.push(event.clone());
        }
    }

    /// The keyboard has the grid and the cursor asks to blink.
    fn wants_blink(&self) -> bool {
        self.focused && self.grid.viewport.cursor.is_some_and(|c| c.blink)
    }
}

/// Register the grid's window class.
pub(super) fn class() -> (
    PCWSTR,
    unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
) {
    (GRID_CLASS, grid_proc)
}

unsafe extern "system" fn grid_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: registered only for the grid class, whose creation params
    // are the shared state (`widgets::create_widget`).
    unsafe { class_proc(hwnd, msg, wparam, lparam, message) }
}

/// The grid `hwnd` is.
pub(super) fn grid_of(shared: &Win32Content, hwnd: HWND) -> Option<WidgetId> {
    shared
        .cell_grids
        .try_borrow()
        .ok()?
        .by_hwnd
        .get(&key(hwnd))
        .copied()
}

/// A key press addressed to `hwnd` reached the message loop's key
/// routing: counted when `hwnd` is a grid.
pub(super) fn key_seen(shared: &Win32Content, hwnd: HWND) {
    if let Some(id) = grid_of(shared, hwnd) {
        let _ = with(shared, id, |g| g.keys_seen += 1);
    }
}

/// Run `f` on grid `id`, if it exists and is not borrowed.
pub(super) fn with<R>(
    shared: &Win32Content,
    id: WidgetId,
    f: impl FnOnce(&mut Grid) -> R,
) -> Option<R> {
    let mut grids = shared.cell_grids.try_borrow_mut().ok()?;
    grids.grids.get_mut(&id).map(f)
}

/// Read grid `id`.
pub(super) fn read<R>(
    shared: &Win32Content,
    id: WidgetId,
    f: impl FnOnce(&Grid) -> R,
) -> Option<R> {
    let grids = shared.cell_grids.try_borrow().ok()?;
    grids.grids.get(&id).map(f)
}

/// The ids of every grid.
pub(super) fn ids(shared: &Win32Content) -> Vec<WidgetId> {
    shared
        .cell_grids
        .try_borrow()
        .map(|g| {
            let mut ids: Vec<WidgetId> = g.grids.keys().copied().collect();
            ids.sort();
            ids
        })
        .unwrap_or_default()
}

/// Send `event` from grid `id` to the core, keeping it for the driver.
pub(super) fn send(shared: &Rc<Win32Content>, id: WidgetId, event: Event) {
    let _ = with(shared, id, |g| g.record(&event));
    shared.shell.deliver_now(event);
}

/// The grid window was created (`widgets::create_widget`).
pub(super) fn created(shared: &Rc<Win32Content>, id: WidgetId, hwnd: HWND, window: WindowId) {
    let mut grids = shared.cell_grids.borrow_mut();
    grids.started.get_or_insert_with(Instant::now);
    grids.by_hwnd.insert(key(hwnd), id);
    grids.grids.insert(id, Grid::new(id, window, hwnd));
    drop(grids);
    // Read-only until `CellInput(true)`: no input method.
    keys::enable_ime(hwnd, false);
}

/// Grid `id` is being destroyed: its input method is reset (§6.4), its
/// state goes, and UI Automation lets go of its provider.
pub(super) fn destroyed(shared: &Rc<Win32Content>, id: WidgetId) {
    keys::reset_ime(shared, id, false);
    let removed = {
        let Ok(mut grids) = shared.cell_grids.try_borrow_mut() else {
            return;
        };
        let removed = grids.grids.remove(&id);
        grids.by_hwnd.retain(|_, g| *g != id);
        removed
    };
    if let Some(grid) = removed {
        // SAFETY: the window is live until its WM_NCDESTROY.
        unsafe {
            let _ = KillTimer(Some(grid.hwnd), BLINK_TIMER);
        }
        uia::disconnect(grid.hwnd);
    }
}

/// A cell grid prop; false if `prop` is not one (or, for `Enabled`, so
/// the window is enabled as any widget's is).
pub(super) fn prop(shared: &Rc<Win32Content>, id: WidgetId, prop: &Prop) -> bool {
    match prop {
        Prop::CellMetrics(m) => {
            let _ = with(shared, id, |g| {
                g.metrics = Some(*m);
                g.paint.fonts_changed();
            });
            layout(shared, id);
            true
        }
        Prop::CellInput(on) => {
            let was = with(shared, id, |g| std::mem::replace(&mut g.input, *on)).unwrap_or(*on);
            if let Some(hwnd) = read(shared, id, |g| g.hwnd) {
                keys::enable_ime(hwnd, *on);
            }
            if was && !on {
                // Read-only: the input method is reset, and nothing
                // composed reaches a program the user can no longer type
                // to (§6.4).
                keys::reset_ime(shared, id, true);
            }
            invalidate_all(shared, id);
            true
        }
        Prop::OptionAsMeta(on) => {
            let _ = with(shared, id, |g| g.option_as_meta = *on);
            true
        }
        Prop::FontFamily(family) => {
            let _ = with(shared, id, |g| {
                g.family = *family;
                g.paint.fonts_changed();
            });
            invalidate_all(shared, id);
            true
        }
        Prop::Enabled(on) => {
            let _ = with(shared, id, |g| g.enabled = *on);
            if !on {
                keys::reset_ime(shared, id, true);
            }
            invalidate_all(shared, id);
            // The window's own enabling as for any widget.
            false
        }
        // Pointer events are always reported by the grid itself, in the
        // viewport's coordinates.
        Prop::PointerEvents(_) => true,
        _ => false,
    }
}

/// `UpdateCells` and `PasteCells`; false for any other mutation.
pub(super) fn mutation(shared: &Rc<Win32Content>, m: &Mutation) -> bool {
    match m {
        Mutation::UpdateCells { id, patch } => {
            receive(shared, *id, patch);
            true
        }
        Mutation::PasteCells { id } => {
            let _ = with(shared, *id, |g| g.pastes_owed += 1);
            true
        }
        _ => false,
    }
}

/// The viewport's state before a patch, for invalidation and the
/// accessibility events.
struct Before {
    size: (u16, u16),
    cursor: Option<u16>,
    caret: Option<(u16, u16)>,
    selection: Vec<u16>,
    spans: usize,
}

impl Before {
    fn of(v: &CellViewport) -> Self {
        Self {
            size: v.size,
            cursor: v.cursor.map(|c| c.row),
            caret: v.cursor.map(|c| (c.row, c.column)),
            selection: v.selection.iter().map(|s| s.row).collect(),
            spans: v.selection.len(),
        }
    }
}

/// Take a patch from the core.
fn receive(shared: &Rc<Win32Content>, id: WidgetId, patch: &CellPatch) {
    let started = Instant::now();
    let outcome = with(shared, id, |g| {
        let before = Before::of(&g.grid.viewport);
        match g.grid.receive(patch) {
            Ok(Received::Applied) => {
                g.snapshot_owed = None;
                *g.pending_work.get_or_insert(Duration::ZERO) += started.elapsed();
                g.a11y = None;
                g.paint.invalidate_patch(&g.grid.viewport, patch, &before);
                let v = &g.grid.viewport;
                let caret = v.cursor.map(|c| (c.row, c.column));
                let selection: Vec<u16> = v.selection.iter().map(|s| s.row).collect();
                let caret_moved = caret != before.caret;
                let selection_changed =
                    selection != before.selection || v.selection.len() != before.spans;
                Some((caret_moved, selection_changed))
            }
            Ok(Received::RequestSnapshot { have }) | Err(PatchError::MissingBase { have }) => {
                g.snapshot_owed = Some(have);
                None
            }
            Ok(Received::Ignored) => None,
            Err(PatchError::Invalid(why)) => {
                if !std::mem::replace(&mut g.warned, true) {
                    eprintln!(
                        "aluminium-windows: ignoring an invalid cell patch for {id} (a core \
                         bug): {why}"
                    );
                }
                None
            }
        }
    })
    .flatten();
    let Some((caret_moved, selection_changed)) = outcome else {
        return;
    };
    layout(shared, id);
    update_blink(shared, id);
    keys::place_candidates(shared, id);
    if caret_moved || selection_changed {
        uia::text_changed(shared, id, selection_changed);
    }
    invalidate(shared, id);
}

/// What the grids owe the core, as events for the pump's queue: a snapshot
/// request (once until a snapshot comes, §2.4), then each paste with the
/// clipboard's text. Runs in `pump` with its queue empty, so after the
/// batch that asked.
pub(super) fn take_requests(shared: &Rc<Win32Content>) -> Vec<Event> {
    let mut out = Vec::new();
    for id in ids(shared) {
        let (snapshot, pastes) = with(shared, id, |g| {
            let snapshot = g.snapshot_owed.take().inspect(|_| {
                g.grid.awaiting_snapshot = true;
            });
            (snapshot, std::mem::take(&mut g.pastes_owed))
        })
        .unwrap_or((None, 0));
        if let Some(have) = snapshot {
            out.push((id, Event::CellSnapshotRequested { id, have }));
        }
        for _ in 0..pastes {
            // Behind a dialog the answer is empty.
            let reached = read(shared, id, |g| g.hwnd)
                .is_some_and(|hwnd| super::set_aside::may_change(shared, hwnd));
            let text = match reached {
                true => clipboard_text(shared, id),
                false => String::new(),
            };
            out.push((id, Event::CellPaste { id, text }));
        }
    }
    out.into_iter()
        .map(|(id, event)| {
            let _ = with(shared, id, |g| g.record(&event));
            event
        })
        .collect()
}

/// The clipboard's text for a paste: the driver's stub, or the system's.
fn clipboard_text(shared: &Win32Content, id: WidgetId) -> String {
    let stubbed = shared
        .appliance
        .services
        .borrow()
        .stub
        .as_ref()
        .map(|stub| stub.clipboard.clone().unwrap_or_default());
    if let Some(text) = stubbed {
        return text;
    }
    let owner = read(shared, id, |g| g.hwnd).unwrap_or_default();
    super::clipboard::read_system_clipboard(owner)
        .ok()
        .flatten()
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Layout and scrolling
// ---------------------------------------------------------------------------

/// The DPI grid `id` draws at: its window's.
pub(super) fn dpi(shared: &Win32Content, id: WidgetId) -> u32 {
    let window = read(shared, id, |g| g.window);
    shared
        .state
        .try_borrow()
        .ok()
        .and_then(|st| {
            window
                .and_then(|w| st.shell.windows.get(&w.0))
                .map(|d| d.dpi)
        })
        .unwrap_or(96)
}

fn client(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    // SAFETY: plain query.
    unsafe {
        let _ = GetClientRect(hwnd, &mut r);
    }
    r
}

/// Size the scroll range to the history and keep where the user scrolled
/// when it still shows the core's top line; otherwise go to the core's top
/// line (see the module docs).
pub(super) fn layout(shared: &Rc<Win32Content>, id: WidgetId) {
    let dpi = dpi(shared, id);
    let Some(hwnd) = read(shared, id, |g| g.hwnd) else {
        return;
    };
    let page = f64::from(client(hwnd).bottom.max(0));
    let _ = with(shared, id, |g| {
        let Some((_, h, _)) = g.cell_px(dpi) else {
            return;
        };
        let v = &g.grid.viewport;
        if v.size.1 == 0 {
            return;
        }
        let h = f64::from(h);
        let (first, end, top) = (v.history.first_line, v.history.end_line, v.top_line);
        // The screen is the viewport less its extra row; what is left of
        // the page under it is padding.
        let screen_rows = f64::from(v.size.1.saturating_sub(1));
        let padding = (page - screen_rows * h).max(0.0);
        let lines = end.saturating_sub(first) as f64;
        let upper = (lines * h + padding).max(page);
        let current = g.laid_first.map(|f| f as f64 + g.value / h);
        let keep = current.filter(|c| c.is_finite() && c.floor() as u64 == top);
        let target = keep.unwrap_or(top as f64);
        let value = ((target - first as f64) * h).clamp(0.0, (upper - page).max(0.0));
        g.laid_first = Some(first);
        g.value = value;
        g.upper = upper;
        g.page = page;
    });
    invalidate(shared, id);
}

/// Scroll grid `id` to `value` device pixels from the history's first
/// line (clamped); when it moved, the core hears the line at the top edge.
/// Every user scroll comes here (see the module docs).
pub(super) fn scroll_to(shared: &Rc<Win32Content>, id: WidgetId, value: f64) -> bool {
    let dpi = dpi(shared, id);
    let moved = with(shared, id, |g| {
        let (_, h, _) = g.cell_px(dpi)?;
        let first = g.laid_first?;
        let to = value.clamp(0.0, (g.upper - g.page).max(0.0));
        if (to - g.value).abs() < 0.01 {
            return None;
        }
        g.value = to;
        Some(first as f64 + to / f64::from(h))
    })
    .flatten();
    let Some(line) = moved else {
        return false;
    };
    invalidate(shared, id);
    send(shared, id, Event::CellScrolled { id, line });
    uia::scrolled(shared, id);
    true
}

/// Whether nothing modal is over grid `id` (`set_aside.rs`).
pub(super) fn in_reach(shared: &Win32Content, id: WidgetId) -> bool {
    let hwnd = read(shared, id, |g| g.hwnd);
    hwnd.is_some_and(|hwnd| super::set_aside::in_reach(shared, hwnd))
}

/// A wheel or touchpad `delta` over grid `id`: to the pixel, the rest kept
/// for the next one (a precision touchpad's small deltas add up). A notch
/// is the system's lines, each a row.
pub(super) fn wheel(shared: &Rc<Win32Content>, id: WidgetId, delta: i32) {
    if !in_reach(shared, id) {
        return;
    }
    let dpi = dpi(shared, id);
    let lines = super::widget_procs::wheel_scroll_lines();
    let by = with(shared, id, |g| {
        g.wheels_seen += 1;
        let (_, h, _) = g.cell_px(dpi)?;
        let page = g.page.max(f64::from(h));
        Some((g.value, g.wheel.scroll(delta, lines, f64::from(h), page)))
    })
    .flatten();
    if let Some((value, by)) = by {
        if by != 0 {
            scroll_to(shared, id, value + by as f64);
        }
    }
}

/// The wheel over a grid at screen point `(x, y)`, from the top-level
/// window (`widget_procs::on_top_level_wheel`): `None` when no grid is under it.
pub(super) fn wheel_at(
    shared: &Rc<Win32Content>,
    (x, y): (i32, i32),
    wparam: WPARAM,
) -> Option<LRESULT> {
    let windows: Vec<(WidgetId, HWND)> = shared
        .cell_grids
        .try_borrow()
        .ok()?
        .grids
        .values()
        .map(|g| (g.id, g.hwnd))
        .collect();
    let mut hit: Option<(WidgetId, i64)> = None;
    for (id, hwnd) in windows {
        let mut r = RECT::default();
        // SAFETY: plain queries.
        let visible =
            unsafe { GetWindowRect(hwnd, &mut r).is_ok() && IsWindowVisible(hwnd).as_bool() };
        let visible = visible && super::widget_procs::is_in_window_at((x, y), hwnd);
        let visible = visible && super::set_aside::in_reach(shared, hwnd);
        if visible && x >= r.left && x < r.right && y >= r.top && y < r.bottom {
            let area = i64::from(r.right - r.left) * i64::from(r.bottom - r.top);
            if hit.is_none_or(|h| area < h.1) {
                hit = Some((id, area));
            }
        }
    }
    let (id, _) = hit?;
    wheel(shared, id, wheel_delta(wparam));
    Some(LRESULT(0))
}

/// The scroll indicator's track: the whole window, pixels.
pub(super) fn track(hwnd: HWND, dpi: u32) -> Track {
    let r = client(hwnd);
    Track {
        x: 0.0,
        y: 0.0,
        width: f64::from(r.right),
        height: f64::from(r.bottom),
        scale: f64::from(dpi) / 96.0,
    }
}

// ---------------------------------------------------------------------------
// Invalidation, blinking, focus
// ---------------------------------------------------------------------------

/// Repaint grid `id`'s window (its rows' buffer keeps what did not change).
pub(super) fn invalidate(shared: &Win32Content, id: WidgetId) {
    if let Some(hwnd) = read(shared, id, |g| g.hwnd) {
        // SAFETY: a live window of this thread.
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

/// Redraw every row of grid `id`.
pub(super) fn invalidate_all(shared: &Win32Content, id: WidgetId) {
    let _ = with(shared, id, |g| g.paint.dirty_all());
    invalidate(shared, id);
}

fn blink_period() -> u32 {
    // SAFETY: plain query.
    let ms = unsafe { GetCaretBlinkTime() };
    if ms == 0 || ms == u32::MAX {
        DEFAULT_BLINK
    } else {
        ms.max(100)
    }
}

/// Start or stop the blink timer as the cursor asks for it.
pub(super) fn update_blink(shared: &Win32Content, id: WidgetId) {
    let change = with(shared, id, |g| {
        let wants = g.wants_blink();
        if wants == g.blink_running {
            return None;
        }
        g.blink_running = wants;
        if !wants {
            g.blink_on = true;
            g.paint.dirty_cursor(&g.grid.viewport);
        }
        Some((g.hwnd, wants))
    })
    .flatten();
    let Some((hwnd, wants)) = change else {
        return;
    };
    // SAFETY: a live window of this thread.
    unsafe {
        if wants {
            SetTimer(Some(hwnd), BLINK_TIMER, blink_period(), None);
        } else {
            let _ = KillTimer(Some(hwnd), BLINK_TIMER);
        }
    }
    invalidate(shared, id);
}

/// A blink: the phase flips, unless the driver holds the timers (captures
/// stay steady).
fn blink(shared: &Win32Content, id: WidgetId) {
    let held = shared.timers_held.get();
    let _ = with(shared, id, |g| {
        let on = if held { true } else { !g.blink_on };
        if on != g.blink_on {
            g.blink_on = on;
            g.paint.dirty_cursor(&g.grid.viewport);
        }
    });
    update_blink(shared, id);
    invalidate(shared, id);
}

fn focus_changed(shared: &Rc<Win32Content>, id: WidgetId, focused: bool) {
    let _ = with(shared, id, |g| {
        g.focused = focused;
        g.blink_on = true;
        // The selection's paint and the cursor's look follow the focus.
        g.paint.dirty_all();
    });
    if !focused {
        // The input method is reset and marked text dropped (§6.4):
        // nothing reaches a program the user has left.
        keys::reset_ime(shared, id, true);
    } else {
        keys::place_candidates(shared, id);
    }
    update_blink(shared, id);
    invalidate(shared, id);
}

/// Whether grid `id` has the keyboard focus.
pub(super) fn has_focus(shared: &Win32Content, id: WidgetId) -> bool {
    // SAFETY: plain query.
    let focus = unsafe { GetFocus() };
    read(shared, id, |g| g.hwnd == focus).unwrap_or(false)
}

// ---------------------------------------------------------------------------
// The window procedure
// ---------------------------------------------------------------------------

fn message(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    let id = grid_of(shared, hwnd)?;
    match msg {
        WM_ERASEBKGND => Some(LRESULT(1)),
        WM_PAINT | WM_PRINTCLIENT => {
            let started = Instant::now();
            if msg == WM_PRINTCLIENT {
                paint::paint(shared, id, HDC(wparam.0 as *mut _), false);
            } else {
                let mut ps = PAINTSTRUCT::default();
                // SAFETY: this window's WM_PAINT; EndPaint releases the DC.
                unsafe {
                    let hdc = BeginPaint(hwnd, &mut ps);
                    paint::paint(shared, id, hdc, true);
                    let _ = EndPaint(hwnd, &ps);
                }
                painted(shared, id, started);
            }
            Some(LRESULT(0))
        }
        WM_SIZE => {
            let _ = with(shared, id, |g| g.paint.dirty_all());
            layout(shared, id);
            Some(LRESULT(0))
        }
        WM_GETDLGCODE => {
            // An interactive grid takes every key, Tab and Return
            // included (`keys.rs` routes them); a read-only one only the
            // arrows and characters, so Tab and Return go on.
            let input = read(shared, id, |g| g.input && g.enabled).unwrap_or(false);
            let code = if input {
                DLGC_WANTALLKEYS | DLGC_WANTCHARS
            } else {
                DLGC_WANTARROWS | DLGC_WANTCHARS
            };
            Some(LRESULT(code as isize))
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            focus_changed(shared, id, msg == WM_SETFOCUS);
            Some(LRESULT(0))
        }
        WM_TIMER if wparam.0 == BLINK_TIMER => {
            blink(shared, id);
            Some(LRESULT(0))
        }
        WM_GETOBJECT => uia::get_object(shared, hwnd, wparam, lparam),
        WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT => {
            let over_bar = cursor_over_bar(shared, id, hwnd);
            // SAFETY: stock cursors.
            unsafe {
                if let Ok(cursor) = LoadCursorW(None, if over_bar { IDC_ARROW } else { IDC_IBEAM })
                {
                    SetCursor(Some(cursor));
                }
            }
            Some(LRESULT(1))
        }
        WM_MOUSEWHEEL => {
            wheel(shared, id, wheel_delta(wparam));
            Some(LRESULT(0))
        }
        WM_LBUTTONDOWN | WM_MBUTTONDOWN => {
            let button = if msg == WM_LBUTTONDOWN {
                PointerButton::Primary
            } else {
                PointerButton::Middle
            };
            press(shared, id, hwnd, button, wparam, lparam);
            Some(LRESULT(0))
        }
        WM_MOUSEMOVE => {
            moved(
                shared,
                id,
                hwnd,
                wparam,
                Some((signed_x(lparam), signed_y(lparam))),
            );
            Some(LRESULT(0))
        }
        WM_MOUSELEAVE => {
            let _ = with(shared, id, |g| g.tracking = false);
            moved(shared, id, hwnd, wparam, None);
            Some(LRESULT(0))
        }
        WM_LBUTTONUP | WM_MBUTTONUP => {
            let button = match msg {
                WM_LBUTTONUP => PointerButton::Primary,
                _ => PointerButton::Middle,
            };
            release(shared, id, hwnd, button, wparam, lparam);
            Some(LRESULT(0))
        }
        WM_CAPTURECHANGED => {
            let (dragged, pressed) =
                with(shared, id, |g| (g.bar.release(), g.pressed.take())).unwrap_or((false, None));
            if pressed.is_some() {
                // Capture lost mid-press (an alert, another window).
                let event = PointerEvent::new(id, PointerPhase::Cancel, 0.0, 0.0);
                send(shared, id, Event::Pointer(event));
            }
            if dragged {
                invalidate(shared, id);
            }
            Some(LRESULT(0))
        }
        WM_RBUTTONDOWN => {
            // The context menu (`WM_CONTEXTMENU`, sent by the default
            // handling of the release, which goes up to the window) acts on
            // the focused grid.
            // SAFETY: a live window of this thread.
            unsafe {
                let _ = SetFocus(Some(hwnd));
            }
            None
        }
        WM_CHAR | WM_DEADCHAR => {
            keys::character(shared, id, msg == WM_DEADCHAR, wparam.0 as u16);
            Some(LRESULT(0))
        }
        WM_IME_SETCONTEXT => {
            // The grid draws its marked text itself: no composition window.
            const ISC_SHOWUICOMPOSITIONWINDOW: isize = 0x8000_0000_u32 as i32 as isize;
            let lparam = LPARAM(lparam.0 & !ISC_SHOWUICOMPOSITIONWINDOW);
            // SAFETY: the default handling of this window's message.
            Some(unsafe {
                windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, msg, wparam, lparam)
            })
        }
        WM_IME_STARTCOMPOSITION => {
            keys::ime_started(shared, id);
            Some(LRESULT(0))
        }
        WM_IME_COMPOSITION => {
            keys::ime_composition(shared, id, lparam.0 as u32);
            Some(LRESULT(0))
        }
        WM_IME_ENDCOMPOSITION => {
            keys::ime_ended(shared, id);
            Some(LRESULT(0))
        }
        // The result string came with WM_IME_COMPOSITION: no second copy.
        WM_IME_CHAR => Some(LRESULT(0)),
        _ => None,
    }
}

/// A frame of grid `id` was painted: its frame time is recorded.
fn painted(shared: &Win32Content, id: WidgetId, started: Instant) {
    let Ok(mut grids) = shared.cell_grids.try_borrow_mut() else {
        return;
    };
    let origin = *grids.started.get_or_insert_with(Instant::now);
    let now = Instant::now();
    let Some(g) = grids.grids.get_mut(&id) else {
        return;
    };
    let Some(work) = g.pending_work.take() else {
        return;
    };
    let render = work + now.saturating_duration_since(started);
    grids.frame_times.push(FrameTime::new(render, now - origin));
    if grids.frame_times.len() > FRAME_TIMES_KEPT {
        grids.frame_times.drain(..FRAME_TIMES_KEPT / 4);
    }
}

/// The frame times since the last call.
pub(super) fn take_frame_times(shared: &Win32Content) -> Vec<FrameTime> {
    shared
        .cell_grids
        .try_borrow_mut()
        .map(|mut g| std::mem::take(&mut g.frame_times))
        .unwrap_or_default()
}

/// Record the frame just drawn of grid `g` (`paint.rs`): its revision and
/// each presented row, by line number, with its text.
fn record_frame(g: &mut Grid, h: i32) {
    let v = &g.grid.viewport;
    let mut frame = PresentedFrame::default();
    frame.revision = v.revision;
    let page = g.page;
    for row in 0..v.size.1 {
        let y = g.row_y(row, h);
        if y + f64::from(h) <= 0.0 || y >= page {
            continue;
        }
        // A row past the history's end (the viewport's extra row before
        // its line is written) stands for nothing and is not presented.
        let line = v.top_line + u64::from(row);
        if line < v.history.end_line {
            let index = u32::try_from(line).unwrap_or(u32::MAX);
            frame
                .rows
                .push(PresentedRow::new(index, None, y, h as f32, v.row_text(row)));
        }
    }
    if g.presented.len() == PRESENTED_KEPT {
        g.presented.remove(0);
    }
    g.presented.push(frame);
}

// ---------------------------------------------------------------------------
// The pointer
// ---------------------------------------------------------------------------

fn modifiers_of(wparam: WPARAM) -> Modifiers {
    let mut m = Modifiers::NONE;
    if wparam.0 & MK_SHIFT != 0 {
        m |= Modifiers::SHIFT;
    }
    if wparam.0 & MK_CONTROL != 0 {
        m |= Modifiers::CONTROL;
    }
    // SAFETY: plain query of this thread's key state.
    if unsafe { GetKeyState(i32::from(VK_MENU.0)) } < 0 {
        m |= Modifiers::ALT;
    }
    m
}

/// Window pixel `(x, y)` in the viewport's coordinates, points: x from the
/// left edge, y from the top of viewport row 0 (the line `top_line`).
fn viewport_point(g: &Grid, (x, y): (i32, i32), dpi: u32) -> (f32, f32) {
    let h = g.cell_px(dpi).map_or(1, |c| c.1);
    let row0 = g.row_y(0, h);
    let s = dpi as f32 / 96.0;
    (x as f32 / s, (f64::from(y) - row0) as f32 / s)
}

fn track_leave(hwnd: HWND) {
    let mut track = TRACKMOUSEEVENT {
        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    // SAFETY: a valid, sized TRACKMOUSEEVENT.
    unsafe {
        let _ = TrackMouseEvent(&mut track);
    }
}

fn cursor_over_bar(shared: &Win32Content, id: WidgetId, hwnd: HWND) -> bool {
    let mut p = POINT::default();
    // SAFETY: plain queries.
    unsafe {
        if GetCursorPos(&mut p).is_err() {
            return false;
        }
        let _ = ScreenToClient(hwnd, &mut p);
    }
    let dpi = dpi(shared, id);
    let t = track(hwnd, dpi);
    read(shared, id, |g| {
        g.bar
            .takes(g.extent(), &t, (f64::from(p.x), f64::from(p.y)))
    })
    .unwrap_or(false)
}

fn press(
    shared: &Rc<Win32Content>,
    id: WidgetId,
    hwnd: HWND,
    button: PointerButton,
    wparam: WPARAM,
    lparam: LPARAM,
) {
    if !in_reach(shared, id) {
        return;
    }
    let began = Began::now(shared);
    let (x, y) = (signed_x(lparam), signed_y(lparam));
    let dpi = dpi(shared, id);
    let t = track(hwnd, dpi);
    // The scroll indicator takes a press near its edge first.
    let bar = if button == PointerButton::Primary {
        with(shared, id, |g| {
            match g.bar.press(g.extent(), &t, (f64::from(x), f64::from(y))) {
                Press::Missed => None,
                Press::Grabbed => Some(None),
                Press::Paged(to) => Some(Some(to)),
            }
        })
        .flatten()
    } else {
        None
    };
    if let Some(paged) = bar {
        // SAFETY: a live window of this thread.
        unsafe {
            SetCapture(hwnd);
        }
        if let Some(to) = paged.filter(|_| began.goes_on(shared, hwnd)) {
            scroll_to(shared, id, to);
        }
        invalidate(shared, id);
        return;
    }
    // Another button while one is held is none.
    let free = |g: &Grid| g.enabled && g.pressed.is_none() && !g.bar.dragging();
    let enabled = read(shared, id, free).unwrap_or(false);
    if !enabled {
        return;
    }
    {
        let _press = shared.shell.by_pointer();
        // SAFETY: a live window of this thread.
        unsafe {
            let _ = SetFocus(Some(hwnd));
        }
    }
    if !began.goes_on(shared, hwnd) {
        return;
    }
    // SAFETY: plain queries.
    let (time, limits) = unsafe {
        (
            GetMessageTime() as u32,
            (
                GetDoubleClickTime(),
                GetSystemMetrics(SM_CXDOUBLECLK),
                GetSystemMetrics(SM_CYDOUBLECLK),
            ),
        )
    };
    let code = if button == PointerButton::Primary {
        0
    } else {
        2
    };
    shared.unheard_press.set(Some(id));
    let Some((at, clicks)) = with(shared, id, |g| {
        let clicks = g.clicks.press(time, (x, y), code, limits);
        g.pressed = Some((button, clicks));
        (viewport_point(g, (x, y), dpi), clicks)
    }) else {
        return;
    };
    // SAFETY: a live window of this thread.
    unsafe {
        SetCapture(hwnd);
    }
    // As a surface's (`pointer.rs`): it may be taken away again already.
    if !read(shared, id, |g| g.pressed.is_some()).unwrap_or(false) {
        shared.unheard_press.set(None);
        return;
    }
    send_pointer(
        shared,
        id,
        PointerPhase::Down,
        at,
        Some(button),
        modifiers_of(wparam),
        clicks,
    );
}

fn moved(
    shared: &Rc<Win32Content>,
    id: WidgetId,
    hwnd: HWND,
    wparam: WPARAM,
    at: Option<(i32, i32)>,
) {
    let dpi = dpi(shared, id);
    let t = track(hwnd, dpi);
    let mut scroll = None;
    let state = with(shared, id, |g| {
        let p = at.map(|(x, y)| (f64::from(x), f64::from(y)));
        if let Some(p) = p {
            scroll = g.bar.drag(g.extent(), &t, p);
        }
        let changed = g.bar.pointer_moved(g.extent(), &t, p);
        let track = at.is_some() && !g.tracking;
        if track {
            g.tracking = true;
        }
        let pointer = match (g.pressed, at) {
            // A press on the indicator holds no button of the grid's.
            (Some((button, clicks)), Some(at)) => {
                Some((viewport_point(g, at, dpi), button, clicks))
            }
            _ => None,
        };
        (changed, track, pointer)
    });
    let Some((changed, track, pointer)) = state else {
        return;
    };
    if track {
        track_leave(hwnd);
    }
    if let Some(to) = scroll {
        scroll_to(shared, id, to);
    }
    if let Some((at, button, clicks)) = pointer {
        send_pointer(
            shared,
            id,
            PointerPhase::Move,
            at,
            Some(button),
            modifiers_of(wparam),
            clicks,
        );
    }
    if changed || scroll.is_some() {
        invalidate(shared, id);
    }
}

/// `button` was let go. Another one than is held ends nothing.
fn release(
    shared: &Rc<Win32Content>,
    id: WidgetId,
    hwnd: HWND,
    button: PointerButton,
    wparam: WPARAM,
    lparam: LPARAM,
) {
    let (x, y) = (signed_x(lparam), signed_y(lparam));
    let dpi = dpi(shared, id);
    let state = with(shared, id, |g| {
        // The indicator is dragged by the primary button only.
        let dragged = button == PointerButton::Primary && g.bar.release();
        let pressed = g.pressed.take_if(|(held, _)| *held == button);
        let holds = g.pressed.is_some() || g.bar.dragging();
        (dragged, pressed, holds, viewport_point(g, (x, y), dpi))
    });
    let holds = matches!(state, Some((_, _, true, _)));
    // SAFETY: this thread's capture.
    unsafe {
        if !holds && GetCapture() == hwnd {
            let _ = ReleaseCapture();
        }
    }
    let Some((dragged, pressed, _, at)) = state else {
        return;
    };
    if let Some((button, clicks)) = pressed {
        send_pointer(
            shared,
            id,
            PointerPhase::Up,
            at,
            Some(button),
            modifiers_of(wparam),
            clicks,
        );
    }
    if dragged {
        invalidate(shared, id);
    }
}

fn send_pointer(
    shared: &Rc<Win32Content>,
    id: WidgetId,
    phase: PointerPhase,
    (x, y): (f32, f32),
    button: Option<PointerButton>,
    modifiers: Modifiers,
    clicks: u32,
) {
    let event = PointerEvent::new(id, phase, x, y)
        .button(button)
        .modifiers(modifiers)
        .click_count(clicks.max(1));
    send(shared, id, Event::Pointer(event));
}

// ---------------------------------------------------------------------------
// Readbacks
// ---------------------------------------------------------------------------

/// What grid `id` holds, as the driver's `cells` reads it.
pub(super) fn snapshot_cells(shared: &Win32Content, id: WidgetId) -> Option<CellsSnapshot> {
    read(shared, id, |g| {
        let v = &g.grid.viewport;
        let mut snapshot = CellsSnapshot::default();
        snapshot.revision = v.revision;
        snapshot.size = v.size;
        snapshot.top_line = v.top_line;
        snapshot.rows = v.rows_text();
        snapshot.paints = v.rows_paints();
        snapshot.paint_table = v.paints_in_use();
        snapshot.cursor = v.cursor;
        snapshot.selection = v.selection.clone();
        snapshot
    })
}

/// The published text of grid `id`, cached until it changes. Read from the
/// core without the screen's lock (§6.8).
pub(super) fn a11y(shared: &Win32Content, id: WidgetId) -> Option<Rc<text::A11yText>> {
    let text = shared.core.cell_text(id)?;
    with(shared, id, |g| {
        let fresh = g
            .a11y
            .as_ref()
            .is_none_or(|cached| !Arc::ptr_eq(cached.text(), &text));
        if fresh {
            g.a11y = Some(Rc::new(text::A11yText::new(text.clone())));
        }
        g.a11y.clone()
    })
    .flatten()
    .or_else(|| Some(Rc::new(text::A11yText::new(text))))
}

/// The presented frames since the last call.
pub(super) fn take_presented(shared: &Win32Content, id: WidgetId) -> Option<Vec<PresentedFrame>> {
    with(shared, id, |g| std::mem::take(&mut g.presented))
}
