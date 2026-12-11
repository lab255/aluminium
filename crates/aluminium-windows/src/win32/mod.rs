//! The real Win32 implementation. Windows-only (`windows` crate is
//! target-gated in Cargo.toml).
//!
//! Modules:
//!
//! * this module — [`run`]: DPI awareness, common controls, window classes,
//!   text measurer, initial batch, show, message loop.
//! * `state` — the controller state. One `Rc<Shared>` is owned by `run`;
//!   every top-level window and every `Scroll`, `RadioGroup` or `Surface`
//!   container holds another strong reference in its `GWLP_USERDATA`
//!   (stashed during `WM_NCCREATE` from `CREATESTRUCTW.lpCreateParams`,
//!   released in `WM_NCDESTROY`), and every single-line `EDIT` subclass
//!   holds one in its `dwRefData`.
//! * `dispatch` — event dispatch (`dispatch_event`/`pump`) serializes
//!   [`UiCore::handle_event`] calls: events raised re-entrantly while a
//!   batch is being applied are queued and delivered afterwards, so the
//!   core is never re-entered. Batch application (`apply_batch`)
//!   translates `Mutation`s to Win32 calls.
//! * `widgets` — widget creation, props and destruction.
//! * `frames` — frames and scrolling.
//! * `images` — WIC decoding for `Image`.
//! * `text` — fonts and the text measurer.
//! * `procs` and `subclass` — window procedures and `EDIT` subclasses.
//! * `util` — unit and string conversions.
//!
//! All protocol geometry is logical points; conversion to pixels happens
//! here, at the owning top-level window's current DPI (`dpi / 96`).

mod dispatch;
mod frames;
mod images;
mod procs;
mod state;
mod subclass;
mod text;
mod util;
mod widgets;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::rc::Rc;

use aluminium_core::{AluError, UiCore};

use crate::skipped::SkippedWidgets;
use dispatch::{apply_batch, show_created_windows};
use procs::{group_proc, scroll_proc, surface_proc, window_proc};
use state::{Shared, State};
use text::{message_font_face, Win32Measurer};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{COLOR_BTNFACE, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_BAR_CLASSES, ICC_PROGRESS_CLASS, ICC_STANDARD_CLASSES,
    ICC_UPDOWN_CLASS, INITCOMMONCONTROLSEX,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, GetMessageW, LoadCursorW, RegisterClassW, TranslateMessage,
    CS_HREDRAW, CS_VREDRAW, HWND_MESSAGE, IDC_ARROW, MSG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_USER,
    WNDCLASSW,
};

/// Class name for top-level Aluminium windows.
pub(super) const ALU_WINDOW_CLASS: PCWSTR = w!("AluminiumWindow");
/// Class name for `Scroll` container child windows.
pub(super) const ALU_SCROLL_CLASS: PCWSTR = w!("AluminiumScroll");
/// Class name for `RadioGroup` container child windows.
pub(super) const ALU_GROUP_CLASS: PCWSTR = w!("AluminiumGroup");
pub(super) const ALU_SURFACE_CLASS: PCWSTR = w!("AluminiumSurface");
pub(super) const ALU_ES_PASSWORD: u32 = 0x0020;

/// `TBM_GETPOS` is absent from the Win32 metadata (its value collides with
/// `WM_USER`); per CommCtrl.h it is `WM_USER + 0`.
pub(super) const TBM_GETPOS: u32 = WM_USER;

/// Slider `f64` values are mapped linearly onto this many trackbar ticks.
pub(super) const SLIDER_TICKS: f64 = 1000.0;

/// ProgressBar `f64` values are mapped linearly onto this integer range.
pub(super) const PROGRESS_TICKS: f64 = 10_000.0;

/// Extra height (logical points) added to a combobox's window for its
/// dropped-down list. The closed control keeps its own font-derived height,
/// so the surplus only reserves room for the list to open into.
pub(super) const COMBO_LIST_PT: f32 = 200.0;

/// A NumberInput up-down's internal 32-bit position range. The position is
/// parked mid-range and never moves (UDN_DELTAPOS is vetoed — the value
/// lives in `WidgetData.value`); the explicitly ascending range only fixes
/// the arrow orientation (up = positive `iDelta`, never the control's
/// inverted 100..0 default).
pub(super) const UPDOWN_RANGE: isize = 1000;

/// One "line" of arrow/wheel scrolling, in logical points.
pub(super) const SCROLL_LINE_PT: f32 = 20.0;

/// Wheel notches scroll this many lines.
pub(super) const WHEEL_LINES: i32 = 3;

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

/// Drive `core` with the Win32 event loop until the core sends `Quit`.
pub fn run(core: UiCore) -> Result<(), AluError> {
    // Per-monitor DPI awareness must be set before any window is created.
    // It fails when awareness was already set (e.g. via manifest) — fine.
    // SAFETY: process-level flag, no pointers involved.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let icc = INITCOMMONCONTROLSEX {
        dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_BAR_CLASSES | ICC_PROGRESS_CLASS | ICC_STANDARD_CLASSES | ICC_UPDOWN_CLASS,
    };
    // SAFETY: icc is fully initialized and outlives the call. On failure the
    // classic control classes remain; any real problem surfaces at control
    // creation, which is checked.
    unsafe {
        let _ = InitCommonControlsEx(&icc);
    }

    // SAFETY: NULL module name = handle of the current executable.
    let module = unsafe { GetModuleHandleW(None) }
        .map_err(|e| AluError::Backend(format!("GetModuleHandleW failed: {e}")))?;
    let hinstance = HINSTANCE::from(module);
    register_classes(hinstance)?;

    let face = message_font_face();
    core.set_measurer(Win32Measurer::new(face)?);

    let shared = Rc::new(Shared {
        core: core.clone(),
        hinstance,
        state: RefCell::new(State {
            windows: HashMap::new(),
            window_ids: HashMap::new(),
            widgets: HashMap::new(),
            widget_ids: HashMap::new(),
            fonts: HashMap::new(),
            face,
            timers: HashMap::new(),
            timer_hwnd: HWND::default(),
            skipped: SkippedWidgets::default(),
        }),
        suppress: Cell::new(0),
        dispatching: Cell::new(false),
        pending: RefCell::new(VecDeque::new()),
        pending_show: RefCell::new(Vec::new()),
        quit: Cell::new(false),
        error: RefCell::new(None),
        wic: RefCell::new(None),
    });

    // A message-only owner lets timers exist before window creation and
    // survive closing window 1 (or every visible window).
    let timer_hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            ALU_WINDOW_CLASS,
            PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(hinstance),
            Some(Rc::into_raw(shared.clone()) as *const c_void),
        )
    }
    .map_err(|e| AluError::Backend(format!("timer window creation failed: {e}")))?;
    shared.state.borrow_mut().timer_hwnd = timer_hwnd;

    // Initial batch; `show_created_windows` reveals the windows only after
    // the whole batch (including the first layout) has been applied.
    shared.dispatching.set(true);
    let init_result = apply_batch(&shared, shared.core.init());
    shared.dispatching.set(false);
    init_result?;
    show_created_windows(&shared);

    let mut msg = MSG::default();
    while !shared.quit.get() {
        if let Some(err) = shared.error.borrow_mut().take() {
            return Err(err);
        }
        // SAFETY: msg is valid for writes; None = messages for any window on
        // this thread.
        let got = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        match got.0 {
            0 => break, // WM_QUIT
            -1 => {
                return Err(AluError::Backend(format!(
                    "GetMessageW failed: {}",
                    windows::core::Error::from_thread()
                )))
            }
            _ => {
                // SAFETY: msg was filled in by GetMessageW.
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }
    if let Some(err) = shared.error.borrow_mut().take() {
        return Err(err);
    }
    Ok(())
}

/// Register the top-level, scroll-container, and radio-group-container
/// window classes. Idempotent within a process.
fn register_classes(hinstance: HINSTANCE) -> Result<(), AluError> {
    // SAFETY: IDC_ARROW is a stock cursor resource id.
    let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }
        .map_err(|e| AluError::Backend(format!("LoadCursorW failed: {e}")))?;
    // The `COLOR_* + 1` convention selects a system-color class background.
    let background = HBRUSH((COLOR_BTNFACE.0 + 1) as isize as *mut c_void);
    let register = |name: PCWSTR,
                    wndproc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT|
     -> Result<(), AluError> {
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance,
            hCursor: cursor,
            hbrBackground: background,
            lpszClassName: name,
            ..Default::default()
        };
        // SAFETY: wc is fully initialized and outlives the call.
        if unsafe { RegisterClassW(&wc) } == 0 {
            // SAFETY: reads the calling thread's last-error slot.
            if unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS {
                return Err(AluError::Backend(format!(
                    "RegisterClassW failed: {}",
                    windows::core::Error::from_thread()
                )));
            }
        }
        Ok(())
    };
    register(ALU_WINDOW_CLASS, window_proc)?;
    register(ALU_SCROLL_CLASS, scroll_proc)?;
    register(ALU_GROUP_CLASS, group_proc)?;
    register(ALU_SURFACE_CLASS, surface_proc)?;
    Ok(())
}
