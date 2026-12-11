//! The real Win32 implementation. Windows-only (`windows` crate is
//! target-gated in Cargo.toml).
//!
//! Structure:
//!
//! * [`run`] — entry point: DPI awareness, common controls, window classes,
//!   text measurer, initial batch, show, message loop.
//! * `Shared` — the controller state. One `Rc<Shared>` is owned by `run`;
//!   every top-level window and every `Scroll` or `RadioGroup` container
//!   holds another strong reference in its `GWLP_USERDATA` (stashed during
//!   `WM_NCCREATE` from `CREATESTRUCTW.lpCreateParams`, released in
//!   `WM_NCDESTROY`), and every single-line `EDIT` subclass holds one in
//!   its `dwRefData`.
//! * Batch application (`apply_batch` and friends) — translates
//!   [`Mutation`]s to Win32 calls.
//! * Event dispatch (`dispatch_event`/`pump`) — serializes
//!   [`UiCore::handle_event`] calls: events raised re-entrantly while a
//!   batch is being applied are queued and delivered afterwards, so the
//!   core is never re-entered.
//!
//! All protocol geometry is logical points; conversion to pixels happens
//! here, at the owning top-level window's current DPI (`dpi / 96`).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::rc::Rc;

use aluminium_core::protocol::{
    ColorValue, Event, ImageFit, Mutation, NativeParent, Prop, Rect, Rgba, Size, TextAlign,
    TextMeasurer, TextStyle, WidgetId, WidgetKind, WindowId,
};
use aluminium_core::style::DEFAULT_FONT_SIZE;
use aluminium_core::{AluError, UiCore};

use crate::skipped::SkippedWidgets;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, COLORREF, ERROR_CLASS_ALREADY_EXISTS, GENERIC_READ, HINSTANCE, HWND, LPARAM,
    LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush, DeleteDC,
    DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect, GetStockObject, GetSysColor,
    GetSysColorBrush, GetTextMetricsW, InvalidateRect, SelectObject, SetBkMode, SetTextColor,
    UpdateWindow, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    COLOR_BTNFACE, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CALCRECT, DT_NOPREFIX,
    DT_WORDBREAK, FF_DONTCARE, FW_BOLD, FW_NORMAL, HBITMAP, HBRUSH, HDC, HFONT, NULL_BRUSH,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, TEXTMETRICW, TRANSPARENT,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand, WICRect,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemServices::{
    SS_BITMAP, SS_CENTER, SS_ETCHEDHORZ, SS_ETCHEDVERT, SS_LEFT, SS_LEFTNOWORDWRAP, SS_NOPREFIX,
    SS_RIGHT, SS_TYPEMASK,
};
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, SetScrollInfo, BST_CHECKED, BST_UNCHECKED, EM_GETMODIFY, EM_SETCUEBANNER,
    EM_SETMODIFY, ICC_BAR_CLASSES, ICC_PROGRESS_CLASS, ICC_STANDARD_CLASSES, ICC_UPDOWN_CLASS,
    INITCOMMONCONTROLSEX, NMHDR, NMUPDOWN, PBM_SETMARQUEE, PBM_SETPOS, PBM_SETRANGE32, PBS_MARQUEE,
    PROGRESS_CLASSW, TBM_SETPOS, TBM_SETRANGEMAX, TBM_SETRANGEMIN, TBS_HORZ, TRACKBAR_CLASSW,
    UDM_SETBUDDY, UDM_SETPOS32, UDM_SETRANGE32, UDN_DELTAPOS, UDS_ALIGNRIGHT, UDS_ARROWKEYS,
    UPDOWN_CLASSW, WC_BUTTON, WC_COMBOBOX, WC_EDIT, WC_STATIC,
};
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi,
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, VK_RETURN};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetAncestor, GetClientRect,
    GetMessageW, GetScrollInfo, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, KillTimer, LoadCursorW, MoveWindow, PostQuitMessage, RegisterClassW,
    ScrollWindowEx, SendMessageW, SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW,
    ShowWindow, SystemParametersInfoW, TranslateMessage, WindowFromPoint, BM_GETCHECK, BM_SETCHECK,
    BN_CLICKED, BS_AUTOCHECKBOX, BS_PUSHBUTTON, BS_RADIOBUTTON, CBN_SELCHANGE, CBS_DROPDOWNLIST,
    CB_ADDSTRING, CB_GETCOUNT, CB_GETCURSEL, CB_RESETCONTENT, CB_SETCURSEL, CREATESTRUCTW,
    CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, EN_CHANGE, EN_KILLFOCUS, ES_AUTOHSCROLL, ES_AUTOVSCROLL,
    ES_MULTILINE, ES_WANTRETURN, GA_ROOT, GWLP_USERDATA, GWL_STYLE, HWND_MESSAGE, IDC_ARROW,
    IMAGE_BITMAP, MINMAXINFO, MSG, NONCLIENTMETRICSW, SB_BOTTOM, SB_LINEDOWN, SB_LINEUP,
    SB_PAGEDOWN, SB_PAGEUP, SB_THUMBPOSITION, SB_THUMBTRACK, SB_TOP, SB_VERT, SCROLLBAR_COMMAND,
    SCROLLINFO, SIF_PAGE, SIF_POS, SIF_RANGE, SIF_TRACKPOS, SIZE_MINIMIZED, SM_CXVSCROLL,
    SPI_GETNONCLIENTMETRICS, STM_SETIMAGE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SW_ERASE,
    SW_INVALIDATE, SW_SCROLLCHILDREN, SW_SHOW, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WHEEL_DELTA,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_CTLCOLORSTATIC, WM_DPICHANGED,
    WM_GETMINMAXINFO, WM_HSCROLL, WM_KEYDOWN, WM_MOUSEWHEEL, WM_NCCREATE, WM_NCDESTROY, WM_NOTIFY,
    WM_PAINT, WM_SETFONT, WM_SIZE, WM_TIMER, WM_USER, WM_VSCROLL, WNDCLASSW, WS_BORDER, WS_CHILD,
    WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

/// Class name for top-level Aluminium windows.
const ALU_WINDOW_CLASS: PCWSTR = w!("AluminiumWindow");
/// Class name for `Scroll` container child windows.
const ALU_SCROLL_CLASS: PCWSTR = w!("AluminiumScroll");
/// Class name for `RadioGroup` container child windows.
const ALU_GROUP_CLASS: PCWSTR = w!("AluminiumGroup");
const ALU_SURFACE_CLASS: PCWSTR = w!("AluminiumSurface");
const ALU_ES_PASSWORD: u32 = 0x0020;

/// `TBM_GETPOS` is absent from the Win32 metadata (its value collides with
/// `WM_USER`); per CommCtrl.h it is `WM_USER + 0`.
const TBM_GETPOS: u32 = WM_USER;

/// Slider `f64` values are mapped linearly onto this many trackbar ticks.
const SLIDER_TICKS: f64 = 1000.0;

/// ProgressBar `f64` values are mapped linearly onto this integer range.
const PROGRESS_TICKS: f64 = 10_000.0;

/// Extra height (logical points) added to a combobox's window for its
/// dropped-down list. The closed control keeps its own font-derived height,
/// so the surplus only reserves room for the list to open into.
const COMBO_LIST_PT: f32 = 200.0;

/// A NumberInput up-down's internal 32-bit position range. The position is
/// parked mid-range and never moves (UDN_DELTAPOS is vetoed — the value
/// lives in `WidgetData.value`); the explicitly ascending range only fixes
/// the arrow orientation (up = positive `iDelta`, never the control's
/// inverted 100..0 default).
const UPDOWN_RANGE: isize = 1000;

/// One "line" of arrow/wheel scrolling, in logical points.
const SCROLL_LINE_PT: f32 = 20.0;

/// Wheel notches scroll this many lines.
const WHEEL_LINES: i32 = 3;

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

/// UTF-16 encode with a NUL terminator.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Map key for an HWND.
fn key(hwnd: HWND) -> isize {
    hwnd.0 as isize
}

fn loword_w(w: WPARAM) -> u32 {
    (w.0 & 0xFFFF) as u32
}

fn hiword_w(w: WPARAM) -> u32 {
    ((w.0 >> 16) & 0xFFFF) as u32
}

/// Unsigned low/high words of an LPARAM (client sizes).
fn loword_l(l: LPARAM) -> i32 {
    (l.0 & 0xFFFF) as u16 as i32
}

fn hiword_l(l: LPARAM) -> i32 {
    ((l.0 >> 16) & 0xFFFF) as u16 as i32
}

/// Signed low/high words of an LPARAM (screen coordinates).
fn signed_x(l: LPARAM) -> i32 {
    (l.0 & 0xFFFF) as u16 as i16 as i32
}

fn signed_y(l: LPARAM) -> i32 {
    ((l.0 >> 16) & 0xFFFF) as u16 as i16 as i32
}

/// Signed wheel delta from a `WM_MOUSEWHEEL` WPARAM.
fn wheel_delta(w: WPARAM) -> i32 {
    ((w.0 >> 16) & 0xFFFF) as u16 as i16 as i32
}

/// Logical points -> device pixels at `dpi`.
fn to_px(v: f32, dpi: u32) -> i32 {
    (v * dpi as f32 / 96.0).round() as i32
}

/// Device pixels at `dpi` -> logical points.
fn to_pt(px: i32, dpi: u32) -> f32 {
    px as f32 * 96.0 / dpi.max(1) as f32
}

/// Resolve a protocol colour to sRGB.
///
/// PLACEHOLDER (WS-5): `ColorValue::System` goes through the core's static
/// light-appearance table. Replace it with `GetSysColor` and the dark-mode
/// aware equivalents.
fn resolve_color(color: ColorValue) -> Rgba {
    match color {
        ColorValue::Rgba(rgba) => rgba,
        ColorValue::System(system) => system.placeholder_rgba(),
        other => {
            aluminium_core::unhandled!("win32", "ColorValue", &other);
            other.placeholder_rgba()
        }
    }
}

fn colorref(c: Rgba) -> COLORREF {
    COLORREF(c.r as u32 | (c.g as u32) << 8 | (c.b as u32) << 16)
}

/// `STATIC` style bits for a label's alignment/wrap combination. `SS_LEFT`
/// wraps by default; only left-aligned text has a no-wrap variant.
fn static_style_bits(align: TextAlign, wrap: bool) -> u32 {
    let align_bits = match align {
        TextAlign::Start => {
            if wrap {
                SS_LEFT.0
            } else {
                SS_LEFTNOWORDWRAP.0
            }
        }
        TextAlign::Center => SS_CENTER.0,
        TextAlign::End => SS_RIGHT.0,
    };
    align_bits | SS_NOPREFIX.0
}

// ---------------------------------------------------------------------------
// Controller state
// ---------------------------------------------------------------------------

/// Per-window bookkeeping.
struct WindowData {
    hwnd: HWND,
    /// Minimum content size, logical points (enforced in WM_GETMINMAXINFO).
    min_width: f32,
    min_height: f32,
    /// The window's current DPI (updated on WM_DPICHANGED).
    dpi: u32,
}

/// Extra bookkeeping for `Scroll` widgets.
struct ScrollData {
    /// Current vertical scroll offset in device pixels.
    offset_px: i32,
    /// Scrollable content extent, logical points.
    content: Size,
}

/// Extra bookkeeping for `Image` widgets.
struct ImageData {
    /// Image file path (empty until the `Source` prop arrives).
    source: String,
    fit: ImageFit,
    /// The DIB currently set on the STATIC (owned by us), null when empty.
    hbitmap: HBITMAP,
    /// Pixel size `hbitmap` was rendered at; a SetFrame that changes it
    /// (including via a DPI switch) triggers a re-render.
    size_px: (i32, i32),
}

/// Extra bookkeeping for `RadioGroup` widgets.
struct RadioData {
    items: Vec<String>,
    /// Current selection; always kept in range by the contract's silent
    /// clamping (0 while the group has no items yet).
    selected: usize,
    /// Mirrors the last `Enabled` prop so rows rebuilt by an `Items`
    /// application start in the right state.
    enabled: bool,
    /// One owner-managed `BS_RADIOBUTTON` child per item, in item order,
    /// inside the group container (`WidgetData.hwnd`).
    buttons: Vec<HWND>,
}

/// Extra bookkeeping for `NumberInput` widgets.
struct NumberData {
    /// The `msctls_updown32` aligned into the EDIT's (`WidgetData.hwnd`)
    /// right edge.
    updown: HWND,
    /// Arrow-click increment (protocol default 1.0).
    step: f64,
}

/// Per-widget bookkeeping. Frames are kept in logical points so they can be
/// re-converted when the DPI changes.
struct WidgetData {
    hwnd: HWND,
    kind: WidgetKind,
    parent: NativeParent,
    /// Owning top-level window (DPI source), even for scroll children.
    window: WindowId,
    frame: Rect,
    font_size: f32,
    bold: bool,
    color: Option<Rgba>,
    align: TextAlign,
    wrap: bool,
    /// Slider/progress range/value (protocol units).
    min: f64,
    max: f64,
    value: f64,
    /// ProgressBar marquee mode (`Value` is parked while it is on).
    indeterminate: bool,
    scroll: Option<ScrollData>,
    image: Option<ImageData>,
    radio: Option<RadioData>,
    number: Option<NumberData>,
    background: Option<Rgba>,
    border_color: Option<Rgba>,
    border_width: f32,
}

/// Mutable maps behind the shared controller.
struct State {
    windows: HashMap<u32, WindowData>,
    /// HWND -> WindowId reverse lookup.
    window_ids: HashMap<isize, WindowId>,
    widgets: HashMap<u64, WidgetData>,
    /// HWND -> WidgetId reverse lookup.
    widget_ids: HashMap<isize, WidgetId>,
    /// Control fonts cached by (size bits, bold, dpi).
    fonts: HashMap<(u32, bool, u32), HFONT>,
    /// UI font face name (NUL-terminated, from NONCLIENTMETRICSW).
    face: [u16; 32],
    timers: HashMap<u64, HWND>,
    timer_hwnd: HWND,
    /// Widgets that were not created natively (unknown `NativeParent`);
    /// mutations addressed to them are dropped in `apply_batch`.
    skipped: SkippedWidgets,
}

impl Drop for State {
    fn drop(&mut self) {
        for font in self.fonts.values() {
            if !font.0.is_null() {
                // SAFETY: cache-owned fonts; any control that used them is
                // already destroyed by the time the state drops.
                unsafe {
                    let _ = DeleteObject((*font).into());
                }
            }
        }
    }
}

/// State shared between `run` and the window procedures.
///
/// `run` owns one strong `Rc`; each top-level window and `Scroll` or
/// `RadioGroup` container stashes another in `GWLP_USERDATA`, and each
/// single-line `EDIT` subclass holds one in its `dwRefData`. Everything
/// runs on the one UI thread.
struct Shared {
    core: UiCore,
    hinstance: HINSTANCE,
    state: RefCell<State>,
    /// Non-zero while a programmatic `SetWindowTextW` is in flight, so the
    /// synchronous `EN_CHANGE` echo is not reported back to the core.
    suppress: Cell<u32>,
    /// True while an event is being handled / a batch applied; events raised
    /// re-entrantly during that time are queued in `pending`.
    dispatching: Cell<bool>,
    pending: RefCell<VecDeque<Event>>,
    /// Windows created by the batch currently being applied. They are
    /// created hidden and shown only after the whole batch (including their
    /// first layout) has been applied — for every batch, not just `init`.
    pending_show: RefCell<Vec<WindowId>>,
    quit: Cell<bool>,
    /// First fatal error hit inside the message loop; returned by `run`.
    error: RefCell<Option<AluError>>,
    /// WIC factory for `Image` decoding, created on first use (COM is
    /// initialized then too — nothing else here needs it).
    wic: RefCell<Option<IWICImagingFactory>>,
}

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

/// The face name of the system message font (`lfMessageFont`), used for all
/// controls and for text measurement.
fn message_font_face() -> [u16; 32] {
    let mut ncm = NONCLIENTMETRICSW {
        cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    // SAFETY: ncm.cbSize is set and ncm is valid for writes of its own size.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETNONCLIENTMETRICS,
            ncm.cbSize,
            Some(&mut ncm as *mut NONCLIENTMETRICSW as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    match ok {
        Ok(()) => ncm.lfMessageFont.lfFaceName,
        Err(_) => {
            // Extremely unlikely; fall back to the stock Windows UI font.
            let mut face = [0u16; 32];
            for (slot, unit) in face.iter_mut().zip("Segoe UI".encode_utf16()) {
                *slot = unit;
            }
            face
        }
    }
}

/// Create a GDI font of the UI face at `size_pt` points for `dpi`.
fn create_font(face: &[u16; 32], size_pt: f32, bold: bool, dpi: u32) -> HFONT {
    // Negative lfHeight selects by character (em) height: -pt * dpi / 72.
    let height = -((size_pt * dpi as f32 / 72.0).round() as i32);
    let weight = if bold {
        FW_BOLD.0 as i32
    } else {
        FW_NORMAL.0 as i32
    };
    // SAFETY: face is a NUL-terminated buffer that outlives the call.
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            PCWSTR(face.as_ptr()),
        )
    }
}

// ---------------------------------------------------------------------------
// Text measurement
// ---------------------------------------------------------------------------

/// Measures text with `DrawTextW(DT_CALCRECT)` against a memory DC. Fonts
/// are created at 96 dpi, so measured pixels are logical points directly.
struct Win32Measurer {
    hdc: HDC,
    face: [u16; 32],
    /// (size bits, bold) -> (font, line height in points).
    fonts: RefCell<HashMap<(u32, bool), (HFONT, f32)>>,
}

impl Win32Measurer {
    fn new(face: [u16; 32]) -> Result<Self, AluError> {
        // SAFETY: None = a memory DC compatible with the screen.
        let hdc = unsafe { CreateCompatibleDC(None) };
        if hdc.0.is_null() {
            return Err(AluError::Backend("CreateCompatibleDC failed".into()));
        }
        Ok(Self {
            hdc,
            face,
            fonts: RefCell::new(HashMap::new()),
        })
    }

    /// Cached (font, line height) for a text style, at the 96-dpi reference.
    fn font(&self, style: &TextStyle) -> (HFONT, f32) {
        // TODO: select a tabular-figure face for MonoDigits. Omitting family
        // from this cache/path deliberately falls back to the System face.
        let cache_key = (style.size.to_bits(), style.bold);
        if let Some(entry) = self.fonts.borrow().get(&cache_key) {
            return *entry;
        }
        let font = create_font(&self.face, style.size, style.bold, 96);
        let mut tm = TEXTMETRICW::default();
        // SAFETY: hdc is a live memory DC; the previous font is restored so
        // the cached font is never left selected (it must stay deletable).
        let line_h = unsafe {
            let prev = if font.0.is_null() {
                None
            } else {
                Some(SelectObject(self.hdc, font.into()))
            };
            let ok = GetTextMetricsW(self.hdc, &mut tm);
            if let Some(prev) = prev {
                SelectObject(self.hdc, prev);
            }
            if ok.as_bool() {
                tm.tmHeight as f32
            } else {
                (style.size * 1.4).ceil()
            }
        };
        self.fonts.borrow_mut().insert(cache_key, (font, line_h));
        (font, line_h)
    }
}

impl TextMeasurer for Win32Measurer {
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        let (font, line_h) = self.font(style);
        if text.is_empty() {
            return Size::new(0.0, line_h);
        }
        let mut buf: Vec<u16> = text.encode_utf16().collect();
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: max_width.map_or(0, |w| w.ceil() as i32),
            bottom: 0,
        };
        let format = if max_width.is_some() {
            DT_CALCRECT | DT_NOPREFIX | DT_WORDBREAK
        } else {
            DT_CALCRECT | DT_NOPREFIX
        };
        // SAFETY: hdc is a live memory DC; buf and rect outlive the call;
        // the previous font is restored after measuring.
        let ok = unsafe {
            let prev = if font.0.is_null() {
                None
            } else {
                Some(SelectObject(self.hdc, font.into()))
            };
            let res = DrawTextW(self.hdc, &mut buf, &mut rect, format);
            if let Some(prev) = prev {
                SelectObject(self.hdc, prev);
            }
            res != 0
        };
        if !ok {
            return Size::new(0.0, line_h);
        }
        Size::new(
            (rect.right - rect.left) as f32,
            ((rect.bottom - rect.top) as f32).max(line_h),
        )
    }

    fn scrollbar_inset(&self) -> f32 {
        // Classic Win32 scrollbars live in the scroll window's non-client
        // area and steal client width. The core reserves this gutter during
        // layout (taffy `scrollbar_width`), so frames arrive pre-shrunk and
        // the backend must not compensate again. 96-dpi metrics are logical
        // points directly, matching the measurer's 96-dpi reference.
        // SAFETY: plain metric query, no pointers involved.
        unsafe { GetSystemMetricsForDpi(SM_CXVSCROLL, 96) as f32 }
    }
}

impl Drop for Win32Measurer {
    fn drop(&mut self) {
        for (font, _) in self.fonts.borrow().values() {
            if !font.0.is_null() {
                // SAFETY: cache-owned fonts, never left selected in hdc.
                unsafe {
                    let _ = DeleteObject((*font).into());
                }
            }
        }
        // SAFETY: hdc was created by CreateCompatibleDC and is unused now.
        unsafe {
            let _ = DeleteDC(self.hdc);
        }
    }
}

// ---------------------------------------------------------------------------
// Event dispatch
// ---------------------------------------------------------------------------

/// Queue `event` and deliver it (plus anything else queued) unless a
/// dispatch is already in progress, in which case the outer `pump` loop
/// picks it up. This keeps `UiCore::handle_event` non-reentrant even when
/// applying a batch raises synchronous window messages.
fn dispatch_event(shared: &Rc<Shared>, event: Event) {
    if shared.quit.get() {
        return;
    }
    shared.pending.borrow_mut().push_back(event);
    pump(shared);
}

/// Drain the pending event queue, one `handle_event` + batch at a time.
fn pump(shared: &Rc<Shared>) {
    if shared.dispatching.get() {
        return;
    }
    shared.dispatching.set(true);
    while !shared.quit.get() {
        let next = shared.pending.borrow_mut().pop_front();
        let Some(event) = next else { break };
        let batch = shared.core.handle_event(event);
        match apply_batch(shared, batch) {
            Ok(()) => show_created_windows(shared),
            Err(err) => {
                *shared.error.borrow_mut() = Some(err);
                shared.quit.set(true);
                // SAFETY: posts WM_QUIT to this thread's message queue.
                unsafe { PostQuitMessage(0) };
            }
        }
    }
    if shared.quit.get() {
        shared.pending.borrow_mut().clear();
    }
    shared.dispatching.set(false);
}

// ---------------------------------------------------------------------------
// Batch application
// ---------------------------------------------------------------------------

fn apply_batch(shared: &Rc<Shared>, batch: Vec<Mutation>) -> Result<(), AluError> {
    let mut cancelled_dialogs = Vec::new();
    for mutation in batch {
        if !shared.state.borrow_mut().skipped.admit(&mutation) {
            continue;
        }
        match mutation {
            Mutation::CreateWindow {
                window,
                title,
                width,
                height,
                min_width,
                min_height,
                ..
            } => create_window(shared, window, &title, width, height, min_width, min_height)?,
            Mutation::SetWindowTitle { window, title } => {
                let hwnd = shared.state.borrow().windows.get(&window.0).map(|w| w.hwnd);
                match hwnd {
                    Some(hwnd) => set_text(shared, hwnd, &title),
                    None => debug_assert!(false, "SetWindowTitle for unknown {window:?}"),
                }
            }
            Mutation::Create {
                id,
                kind,
                parent,
                props,
                ..
            } => create_widget(shared, id, kind, parent, props)?,
            Mutation::SetProp { id, prop } => apply_prop(shared, id, prop),
            Mutation::SetFrame { id, frame } => apply_frame(shared, id, frame),
            Mutation::SetScrollContentSize { id, width, height } => {
                apply_scroll_content(shared, id, width, height)
            }
            Mutation::Destroy { id } => destroy_widget(shared, id),
            Mutation::CloseWindow { window } => close_window(shared, window),
            Mutation::Quit => {
                shared.quit.set(true);
                let ids = shared
                    .state
                    .borrow()
                    .timers
                    .keys()
                    .copied()
                    .collect::<Vec<_>>();
                for id in ids {
                    stop_win_timer(shared, id);
                }
                let timer_hwnd = shared.state.borrow().timer_hwnd;
                if !timer_hwnd.0.is_null() {
                    unsafe {
                        let _ = DestroyWindow(timer_hwnd);
                    }
                    shared.state.borrow_mut().timer_hwnd = HWND::default();
                }
                // SAFETY: posts WM_QUIT to this thread's message queue.
                unsafe { PostQuitMessage(0) };
            }
            Mutation::SetWindowAppearance { .. } => {
                // Win32 has no per-window appearance override in this backend.
            }
            Mutation::StartTimer { id, ms } => {
                stop_win_timer(shared, id);
                let hwnd = shared.state.borrow().timer_hwnd;
                if !hwnd.0.is_null() {
                    // SAFETY: hwnd is live and WM_TIMER is handled on this
                    // same UI thread. A zero interval uses USER_TIMER_MINIMUM;
                    // SetTimer clamps anything above USER_TIMER_MAXIMUM, so
                    // saturate instead of truncating (2^32 ms must not become 0).
                    let ms = u32::try_from(ms).unwrap_or(u32::MAX);
                    let native = unsafe { SetTimer(Some(hwnd), id as usize, ms, None) };
                    if native != 0 {
                        shared.state.borrow_mut().timers.insert(id, hwnd);
                    }
                }
            }
            Mutation::StopTimer { id } => {
                stop_win_timer(shared, id);
            }
            Mutation::ShowFileDialog { id, .. } => {
                // TODO: implement IFileOpenDialog/IFileSaveDialog and queue
                // FileDialogCompleted through the normal event pump.
                cancelled_dialogs.push(id);
            }
            other => aluminium_core::unhandled!("win32", "Mutation", &other),
        }
    }
    for id in cancelled_dialogs {
        dispatch_event(shared, Event::FileDialogCompleted { id, path: None });
    }
    Ok(())
}

fn create_window(
    shared: &Rc<Shared>,
    id: WindowId,
    title: &str,
    width: f32,
    height: f32,
    min_width: f32,
    min_height: f32,
) -> Result<(), AluError> {
    let title_w = wide(title);
    // SAFETY: plain query.
    let sys_dpi = unsafe { GetDpiForSystem() }.max(1);
    // `width`/`height` are the desired *content* size; grow to the outer
    // window size for the WS_OVERLAPPEDWINDOW frame.
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: to_px(width, sys_dpi),
        bottom: to_px(height, sys_dpi),
    };
    // SAFETY: rect is valid for reads/writes.
    unsafe {
        let _ = AdjustWindowRectExForDpi(
            &mut rect,
            WS_OVERLAPPEDWINDOW,
            false,
            WINDOW_EX_STYLE(0),
            sys_dpi,
        );
    }
    let raw = Rc::into_raw(shared.clone()) as *const c_void;
    // SAFETY: the class is registered; title_w outlives the call; `raw` is
    // stashed in GWLP_USERDATA during WM_NCCREATE and released in
    // WM_NCDESTROY. If creation fails before WM_NCCREATE the Rc leaks, but
    // we abort the run right after, so nothing dangles.
    let created = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            ALU_WINDOW_CLASS,
            PCWSTR(title_w.as_ptr()),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rect.right - rect.left,
            rect.bottom - rect.top,
            None,
            None,
            Some(shared.hinstance),
            Some(raw),
        )
    };
    let hwnd =
        created.map_err(|e| AluError::Backend(format!("CreateWindowExW(window) failed: {e}")))?;

    // The window may have landed on a monitor whose DPI differs from the
    // system DPI; re-derive the outer size so the content area is exact.
    // SAFETY: hwnd is live.
    let dpi = match unsafe { GetDpiForWindow(hwnd) } {
        0 => sys_dpi,
        d => d,
    };
    if dpi != sys_dpi {
        let mut r = RECT {
            left: 0,
            top: 0,
            right: to_px(width, dpi),
            bottom: to_px(height, dpi),
        };
        // SAFETY: r is valid; hwnd is live.
        unsafe {
            let _ = AdjustWindowRectExForDpi(
                &mut r,
                WS_OVERLAPPEDWINDOW,
                false,
                WINDOW_EX_STYLE(0),
                dpi,
            );
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    {
        let mut st = shared.state.borrow_mut();
        st.windows.insert(
            id.0,
            WindowData {
                hwnd,
                min_width,
                min_height,
                dpi,
            },
        );
        st.window_ids.insert(key(hwnd), id);
    }
    shared.pending_show.borrow_mut().push(id);
    Ok(())
}

/// Show every window created by the batch that just finished applying, then
/// report the content size the OS actually granted (contract: send
/// WindowResized after showing; the core diffs, so an equal size is a
/// no-op). Windows are created hidden so the first layout is already in
/// place when they appear.
fn show_created_windows(shared: &Rc<Shared>) {
    if shared.quit.get() {
        return;
    }
    let created: Vec<WindowId> = shared.pending_show.borrow_mut().drain(..).collect();
    for id in created {
        let hwnd = {
            let st = shared.state.borrow();
            match st.windows.get(&id.0) {
                Some(w) => w.hwnd,
                None => continue, // closed within its creating batch
            }
        };
        // SAFETY: hwnd is a live window created by the batch.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = UpdateWindow(hwnd);
        }
        let mut rect = RECT::default();
        // SAFETY: rect is valid for writes.
        if unsafe { GetClientRect(hwnd, &mut rect) }.is_ok() {
            let dpi = shared
                .state
                .borrow()
                .windows
                .get(&id.0)
                .map(|w| w.dpi)
                .unwrap_or(96);
            dispatch_event(
                shared,
                Event::WindowResized {
                    window: id,
                    width: to_pt(rect.right - rect.left, dpi),
                    height: to_pt(rect.bottom - rect.top, dpi),
                },
            );
        }
    }
}

fn create_widget(
    shared: &Rc<Shared>,
    id: WidgetId,
    kind: WidgetKind,
    parent: NativeParent,
    props: Vec<Prop>,
) -> Result<(), AluError> {
    let resolved = {
        let st = shared.state.borrow();
        match parent {
            NativeParent::Window(w) => st.windows.get(&w.0).map(|d| (d.hwnd, w)),
            NativeParent::ScrollContent(s) => st.widgets.get(&s.0).map(|d| (d.hwnd, d.window)),
            NativeParent::SurfaceContent(s) => st.widgets.get(&s.0).map(|d| (d.hwnd, d.window)),
            other => {
                // No parent HWND to attach to: the widget is not created,
                // and every later mutation for it (or for children of its
                // content area) is dropped by `SkippedWidgets`.
                aluminium_core::unhandled!("win32", "NativeParent", &other);
                drop(st);
                shared.state.borrow_mut().skipped.skip(id);
                return Ok(());
            }
        }
    };
    let Some((parent_hwnd, window)) = resolved else {
        debug_assert!(false, "Create {id} under unknown parent {parent:?}");
        return Ok(());
    };

    let (class, style) = match kind {
        WidgetKind::Label => (
            WC_STATIC,
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(static_style_bits(TextAlign::Start, false)),
        ),
        WidgetKind::Button => (
            WC_BUTTON,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
        ),
        WidgetKind::TextInput => (
            WC_EDIT,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
        ),
        WidgetKind::SecureInput => (
            WC_EDIT,
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | WS_BORDER
                | WINDOW_STYLE(ES_AUTOHSCROLL as u32 | ALU_ES_PASSWORD),
        ),
        WidgetKind::Checkbox => (
            WC_BUTTON,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
        ),
        WidgetKind::Slider => (
            TRACKBAR_CLASSW,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(TBS_HORZ),
        ),
        WidgetKind::Scroll => (
            ALU_SCROLL_CLASS,
            WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_CLIPCHILDREN,
        ),
        WidgetKind::TextArea => (
            WC_EDIT,
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | WS_BORDER
                | WS_VSCROLL
                | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32),
        ),
        WidgetKind::Image => (WC_STATIC, WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_BITMAP.0)),
        WidgetKind::ProgressBar => (PROGRESS_CLASSW, WS_CHILD | WS_VISIBLE),
        WidgetKind::Select => (
            WC_COMBOBOX,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
        ),
        // Documented fallback: Win32 has no native switch control, so a
        // bare auto-checkbox with no text stands in.
        WidgetKind::Switch => (
            WC_BUTTON,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
        ),
        // A dedicated container for the owner-managed BS_RADIOBUTTON rows
        // (created by `apply_radio_items` when the Items prop arrives).
        WidgetKind::RadioGroup => (ALU_GROUP_CLASS, WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN),
        WidgetKind::NumberInput => (
            WC_EDIT,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
        ),
        // The etched type bit is re-derived from the frame's orientation at
        // every SetFrame (`update_divider_style`).
        WidgetKind::Divider => (
            WC_STATIC,
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_ETCHEDHORZ.0),
        ),
        // Painted surface class (GDI fill + border). Material is intentionally
        // ignored below; native blur has no faithful Win32 equivalent.
        WidgetKind::Surface => (ALU_SURFACE_CLASS, WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN),
        // An empty STATIC keeps the id valid for the frames, props and
        // destroy the core will still send for it.
        other => {
            aluminium_core::unhandled!("win32", "WidgetKind", &other);
            (WC_STATIC, WS_CHILD | WS_VISIBLE)
        }
    };

    // Scroll and radio-group containers use our own classes and need the
    // shared state pointer (same WM_NCCREATE/WM_NCDESTROY protocol as
    // top-level windows).
    let create_params = if matches!(
        kind,
        WidgetKind::Scroll | WidgetKind::RadioGroup | WidgetKind::Surface
    ) {
        Some(Rc::into_raw(shared.clone()) as *const c_void)
    } else {
        None
    };
    // SAFETY: class names are registered or stock control classes;
    // parent_hwnd is live. The frame arrives via SetFrame in the same batch,
    // so the control starts at 0,0 with zero size.
    let created = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            PCWSTR::null(),
            style,
            0,
            0,
            0,
            0,
            Some(parent_hwnd),
            None,
            Some(shared.hinstance),
            create_params,
        )
    };
    let hwnd = match created {
        Ok(hwnd) => hwnd,
        Err(e) => {
            // A scroll's create-params Rc leaks if WM_NCCREATE never ran; we
            // are about to abort the run, so nothing will dereference it.
            return Err(AluError::Backend(format!(
                "CreateWindowExW({kind:?}) failed: {e}"
            )));
        }
    };

    {
        let mut st = shared.state.borrow_mut();
        st.widgets.insert(
            id.0,
            WidgetData {
                hwnd,
                kind,
                parent,
                window,
                frame: Rect::default(),
                font_size: DEFAULT_FONT_SIZE,
                bold: false,
                color: None,
                align: TextAlign::Start,
                wrap: false,
                min: 0.0,
                max: 1.0,
                value: 0.0,
                indeterminate: false,
                scroll: (kind == WidgetKind::Scroll).then(|| ScrollData {
                    offset_px: 0,
                    content: Size::default(),
                }),
                image: (kind == WidgetKind::Image).then(|| ImageData {
                    source: String::new(),
                    fit: ImageFit::default(),
                    hbitmap: HBITMAP::default(),
                    size_px: (0, 0),
                }),
                radio: (kind == WidgetKind::RadioGroup).then(|| RadioData {
                    items: Vec::new(),
                    selected: 0,
                    enabled: true,
                    buttons: Vec::new(),
                }),
                number: (kind == WidgetKind::NumberInput).then(|| NumberData {
                    updown: HWND::default(), // created just below
                    step: 1.0,
                }),
                background: None,
                border_color: None,
                border_width: 0.0,
            },
        );
        st.widget_ids.insert(key(hwnd), id);
    }

    match kind {
        WidgetKind::Slider => {
            // Fixed 0..=SLIDER_TICKS tick range; f64 values map onto it.
            // SAFETY: hwnd is a live trackbar; these messages do not raise
            // WM_HSCROLL notifications.
            unsafe {
                SendMessageW(hwnd, TBM_SETRANGEMIN, Some(WPARAM(0)), Some(LPARAM(0)));
                SendMessageW(
                    hwnd,
                    TBM_SETRANGEMAX,
                    Some(WPARAM(1)),
                    Some(LPARAM(SLIDER_TICKS as isize)),
                );
            }
        }
        WidgetKind::ProgressBar => {
            // Fixed 0..=PROGRESS_TICKS integer range; f64 values map onto
            // it. SAFETY: hwnd is a live progress bar; these messages raise
            // no notifications.
            unsafe {
                SendMessageW(
                    hwnd,
                    PBM_SETRANGE32,
                    Some(WPARAM(0)),
                    Some(LPARAM(PROGRESS_TICKS as isize)),
                );
            }
        }
        WidgetKind::TextInput => {
            // Subclass to catch Enter (VK_RETURN -> Event::Submitted).
            // TextArea deliberately keeps the stock proc: it has no
            // Submitted event, and Enter must insert a newline instead
            // (ES_WANTRETURN).
            let raw = Rc::into_raw(shared.clone());
            // SAFETY: edit_proc is 'static; `raw` stays valid until the
            // subclass releases it in WM_NCDESTROY.
            let installed =
                unsafe { SetWindowSubclass(hwnd, Some(edit_proc), id.0 as usize, raw as usize) };
            if !installed.as_bool() {
                // Subclass not installed: Enter-submit is unavailable but the
                // control still works. Reclaim the reference.
                // SAFETY: `raw` came from Rc::into_raw above and was not
                // handed to the subclass.
                unsafe { drop(Rc::from_raw(raw)) };
            }
        }
        WidgetKind::NumberInput => {
            // The spin half: an up-down aligned into the EDIT's right edge.
            // Deliberately NOT UDS_SETBUDDYINT (integer-only): the value
            // lives in `WidgetData.value`, and UDN_DELTAPOS applies
            // fractional steps to it, rewriting the text itself.
            // SAFETY: stock comctl32 class; parent_hwnd is live.
            let created = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    UPDOWN_CLASSW,
                    PCWSTR::null(),
                    WS_CHILD | WS_VISIBLE | WINDOW_STYLE(UDS_ALIGNRIGHT | UDS_ARROWKEYS),
                    0,
                    0,
                    0,
                    0,
                    Some(parent_hwnd),
                    None,
                    Some(shared.hinstance),
                    None,
                )
            };
            let updown = match created {
                Ok(updown) => updown,
                Err(e) => {
                    return Err(AluError::Backend(format!(
                        "CreateWindowExW(msctls_updown32) failed: {e}"
                    )))
                }
            };
            {
                let mut st = shared.state.borrow_mut();
                if let Some(n) = st.widgets.get_mut(&id.0).and_then(|w| w.number.as_mut()) {
                    n.updown = updown;
                }
                st.widget_ids.insert(key(updown), id);
            }
            // Park the control's own position mid-range (see UPDOWN_RANGE).
            // SAFETY: updown is live; these messages raise no notifications.
            unsafe {
                SendMessageW(
                    updown,
                    UDM_SETRANGE32,
                    Some(WPARAM(0)),
                    Some(LPARAM(UPDOWN_RANGE)),
                );
                SendMessageW(updown, UDM_SETPOS32, None, Some(LPARAM(UPDOWN_RANGE / 2)));
                SendMessageW(updown, UDM_SETBUDDY, Some(WPARAM(hwnd.0 as usize)), None);
            }
            // Enter commits the typed value (focus loss commits via the
            // EN_KILLFOCUS notification; same subclass protocol as
            // TextInput's edit_proc).
            let raw = Rc::into_raw(shared.clone());
            // SAFETY: number_edit_proc is 'static; `raw` stays valid until
            // the subclass releases it in WM_NCDESTROY.
            let installed = unsafe {
                SetWindowSubclass(hwnd, Some(number_edit_proc), id.0 as usize, raw as usize)
            };
            if !installed.as_bool() {
                // Enter-commit unavailable; focus-loss commits still work.
                // SAFETY: `raw` came from Rc::into_raw above and was not
                // handed to the subclass.
                unsafe { drop(Rc::from_raw(raw)) };
            }
        }
        _ => {}
    }

    for prop in props {
        apply_prop(shared, id, prop);
    }
    if kind == WidgetKind::NumberInput {
        // Whatever Value/Range did (or did not) arrive, the EDIT starts
        // out showing the committed value.
        update_number_display(shared, id);
    }
    apply_font(shared, id);
    Ok(())
}

fn apply_prop(shared: &Rc<Shared>, id: WidgetId, prop: Prop) {
    let (hwnd, kind) = {
        let st = shared.state.borrow();
        match st.widgets.get(&id.0) {
            Some(w) => (w.hwnd, w.kind),
            None => {
                debug_assert!(false, "SetProp for unknown widget {id}");
                return;
            }
        }
    };
    use WidgetKind as K;
    match prop {
        Prop::Text(text) => match kind {
            K::Label => set_text(shared, hwnd, &text),
            // BUTTON-class controls always treat '&' as a mnemonic prefix
            // (there is no SS_NOPREFIX equivalent), so double it to render
            // literally; the measurer uses DT_NOPREFIX on the unescaped
            // text, which matches what the control then draws.
            K::Button | K::Checkbox => set_text(shared, hwnd, &text.replace('&', "&&")),
            // Controlled-input rule: writing a value the control already
            // holds must not move the caret — skip entirely (guard).
            K::TextInput | K::SecureInput if get_window_text(hwnd) != text => {
                set_text(shared, hwnd, &text)
            }
            // Same controlled-input rule; multi-line EDITs store CRLF line
            // breaks while the protocol carries LF, so compare and write in
            // the control's own convention.
            K::TextArea if get_window_text(hwnd).replace("\r\n", "\n") != text => {
                set_text(
                    shared,
                    hwnd,
                    &text.replace("\r\n", "\n").replace('\n', "\r\n"),
                );
            }
            _ => {}
        },
        Prop::Placeholder(text) => {
            if matches!(kind, K::TextInput | K::SecureInput) {
                let placeholder = wide(&text);
                // SAFETY: the edit copies the string during the call;
                // wParam 1 keeps the cue banner visible while focused.
                unsafe {
                    SendMessageW(
                        hwnd,
                        EM_SETCUEBANNER,
                        Some(WPARAM(1)),
                        Some(LPARAM(placeholder.as_ptr() as isize)),
                    );
                }
            }
        }
        Prop::Checked(checked) => {
            if matches!(kind, K::Checkbox | K::Switch) {
                let value = if checked { BST_CHECKED } else { BST_UNCHECKED };
                // SAFETY: BM_SETCHECK does not raise BN_CLICKED (no echo).
                unsafe {
                    SendMessageW(hwnd, BM_SETCHECK, Some(WPARAM(value.0 as usize)), None);
                }
            }
        }
        Prop::Value(value) => {
            if matches!(kind, K::Slider | K::ProgressBar) {
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.value = value;
                }
                if kind == K::Slider {
                    update_trackbar_pos(shared, id);
                } else {
                    update_progress_pos(shared, id);
                }
            } else if kind == K::NumberInput {
                // Clamped to the range on application (reference behavior);
                // the display write is EN_CHANGE-suppressed, so nothing
                // echoes.
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.value = clamp_range(value, w.min, w.max);
                }
                update_number_display(shared, id);
            }
        }
        Prop::Range { min, max } => {
            if matches!(kind, K::Slider | K::ProgressBar) {
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.min = min;
                    w.max = max;
                }
                if kind == K::Slider {
                    update_trackbar_pos(shared, id);
                } else {
                    update_progress_pos(shared, id);
                }
            } else if kind == K::NumberInput {
                // A narrowed range re-clamps the current value — silently.
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.min = min;
                    w.max = max;
                    w.value = clamp_range(w.value, min, max);
                }
                update_number_display(shared, id);
            }
        }
        Prop::Enabled(enabled) => {
            if matches!(
                kind,
                K::Button
                    | K::TextInput
                    | K::SecureInput
                    | K::Checkbox
                    | K::Slider
                    | K::TextArea
                    | K::Select
                    | K::Switch
                    | K::RadioGroup
                    | K::NumberInput
            ) {
                // Composites also toggle their satellite HWNDs: the radio
                // rows must gray out (a disabled container alone blocks
                // input but doesn't repaint them) and the up-down must stop
                // spinning.
                let satellites = {
                    let mut st = shared.state.borrow_mut();
                    match st.widgets.get_mut(&id.0) {
                        Some(w) => {
                            if let Some(r) = w.radio.as_mut() {
                                r.enabled = enabled;
                                r.buttons.clone()
                            } else if let Some(n) = w.number.as_ref() {
                                vec![n.updown]
                            } else {
                                Vec::new()
                            }
                        }
                        None => Vec::new(),
                    }
                };
                // SAFETY: all HWNDs are live; raises no core-visible events.
                unsafe {
                    let _ = EnableWindow(hwnd, enabled);
                    for satellite in satellites {
                        let _ = EnableWindow(satellite, enabled);
                    }
                }
            }
        }
        Prop::FontSize(size) => {
            if matches!(
                kind,
                K::Label
                    | K::Button
                    | K::Checkbox
                    | K::TextInput
                    | K::SecureInput
                    | K::TextArea
                    | K::RadioGroup
                    | K::NumberInput
            ) {
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.font_size = size;
                }
                apply_font(shared, id);
            }
        }
        Prop::Bold(bold) => {
            if matches!(kind, K::Label | K::Button) {
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.bold = bold;
                }
                apply_font(shared, id);
            }
        }
        Prop::TextColor(color) => {
            if kind == K::Label {
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.color = color.map(resolve_color);
                }
                // The color takes effect in WM_CTLCOLORSTATIC; repaint now.
                // SAFETY: hwnd is live.
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, true);
                }
            }
        }
        Prop::Wrap(wrap) => {
            if kind == K::Label {
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.wrap = wrap;
                }
                update_label_style(shared, id);
            }
        }
        Prop::Align(align) => {
            if kind == K::Label {
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.align = align;
                }
                update_label_style(shared, id);
            }
        }
        Prop::Source(source) => {
            if kind == K::Image {
                let changed = match shared
                    .state
                    .borrow_mut()
                    .widgets
                    .get_mut(&id.0)
                    .and_then(|w| w.image.as_mut())
                {
                    Some(img) if img.source != source => {
                        img.source = source;
                        true
                    }
                    _ => false,
                };
                if changed {
                    refresh_image(shared, id, true);
                }
            }
        }
        Prop::Symbol(_) => {
            // TODO: render a native symbolic-image source on Win32.
            if kind == K::Image {
                let changed = match shared
                    .state
                    .borrow_mut()
                    .widgets
                    .get_mut(&id.0)
                    .and_then(|w| w.image.as_mut())
                {
                    Some(img) if !img.source.is_empty() => {
                        img.source.clear();
                        true
                    }
                    _ => false,
                };
                if changed {
                    refresh_image(shared, id, true);
                }
            }
        }
        Prop::ImageTint(_) => {
            // TODO: apply when Win32 gains a symbolic-image source.
        }
        Prop::Fit(fit) => {
            // An unknown fit is never stored, so the current one stays.
            let known = matches!(fit, ImageFit::Contain | ImageFit::Cover | ImageFit::Stretch);
            if !known {
                aluminium_core::unhandled!("win32", "ImageFit", &fit);
            }
            if known && kind == K::Image {
                let changed = match shared
                    .state
                    .borrow_mut()
                    .widgets
                    .get_mut(&id.0)
                    .and_then(|w| w.image.as_mut())
                {
                    Some(img) if img.fit != fit => {
                        img.fit = fit;
                        true
                    }
                    _ => false,
                };
                if changed {
                    refresh_image(shared, id, true);
                }
            }
        }
        Prop::Indeterminate(on) => {
            if kind == K::ProgressBar {
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.indeterminate = on;
                }
                set_progress_marquee(shared, id, on);
            }
        }
        Prop::Items(items) => match kind {
            K::Select => apply_select_items(hwnd, &items),
            K::RadioGroup => apply_radio_items(shared, id, items),
            _ => {}
        },
        Prop::Selected(index) => match kind {
            K::Select => {
                // Clamp to the current item count — silently (contract);
                // CB_SETCURSEL raises no CBN_SELCHANGE, so no echo either.
                // SAFETY: hwnd is a live combobox.
                unsafe {
                    let count = SendMessageW(hwnd, CB_GETCOUNT, None, None).0;
                    if count > 0 {
                        let sel = index.min(count as usize - 1);
                        SendMessageW(hwnd, CB_SETCURSEL, Some(WPARAM(sel)), None);
                    }
                }
            }
            K::RadioGroup => {
                let picked = {
                    let mut st = shared.state.borrow_mut();
                    let Some(r) = st.widgets.get_mut(&id.0).and_then(|w| w.radio.as_mut()) else {
                        return;
                    };
                    // Clamp to the current item count — silently (contract).
                    let sel = if r.items.is_empty() {
                        0
                    } else {
                        index.min(r.items.len() - 1)
                    };
                    r.selected = sel;
                    (sel, r.buttons.clone())
                };
                // SAFETY: rows are live; BM_SETCHECK raises no BN_CLICKED,
                // so the core never sees an echo.
                unsafe {
                    for (i, button) in picked.1.iter().enumerate() {
                        let check = if i == picked.0 {
                            BST_CHECKED
                        } else {
                            BST_UNCHECKED
                        };
                        SendMessageW(*button, BM_SETCHECK, Some(WPARAM(check.0 as usize)), None);
                    }
                }
            }
            _ => {}
        },
        Prop::Step(step) => {
            if kind == K::NumberInput {
                if let Some(n) = shared
                    .state
                    .borrow_mut()
                    .widgets
                    .get_mut(&id.0)
                    .and_then(|w| w.number.as_mut())
                {
                    n.step = step;
                }
            }
        }
        Prop::Background(color) => {
            if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                if w.kind == K::Surface {
                    w.background = Some(resolve_color(color));
                    unsafe {
                        let _ = InvalidateRect(Some(w.hwnd), None, true);
                    }
                }
            }
        }
        Prop::BorderColor(color) => {
            if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                if w.kind == K::Surface {
                    w.border_color = Some(resolve_color(color));
                    unsafe {
                        let _ = InvalidateRect(Some(w.hwnd), None, true);
                    }
                }
            }
        }
        Prop::BorderWidth(width) => {
            if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                if w.kind == K::Surface {
                    w.border_width = width.max(0.0);
                    unsafe {
                        let _ = InvalidateRect(Some(w.hwnd), None, true);
                    }
                }
            }
        }
        Prop::CornerRadius(_) | Prop::Material(_) => {
            // GDI fallback is rectangular and has no native material blur.
        }
        Prop::FontFamily(_) => {
            // TODO: implement MonoDigits; all families currently fall back
            // to the System face on Win32.
        }
        Prop::Clickable(_) | Prop::Hoverable(_) => {
            // Capability hints are consumed by AppKit; explicit no-op keeps
            // this cfg-gated match exhaustive.
        }
        other => aluminium_core::unhandled!("win32", "Prop", &other),
    }
}

/// Programmatic text set with the EN_CHANGE echo suppressed.
fn set_text(shared: &Shared, hwnd: HWND, text: &str) {
    let text_w = wide(text);
    // EDIT controls send EN_CHANGE synchronously from inside SetWindowTextW;
    // the suppress counter keeps that echo away from the core.
    shared.suppress.set(shared.suppress.get() + 1);
    // SAFETY: text_w is NUL-terminated and outlives the call.
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(text_w.as_ptr()));
    }
    shared.suppress.set(shared.suppress.get() - 1);
}

/// Read a control's current text.
fn get_window_text(hwnd: HWND) -> String {
    // SAFETY: hwnd is a live control owned by this backend.
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    // SAFETY: the wrapper passes the slice length (which includes the NUL
    // slot) as the buffer capacity.
    let copied = unsafe { GetWindowTextW(hwnd, &mut buf) };
    let copied = copied.clamp(0, len) as usize;
    String::from_utf16_lossy(&buf[..copied])
}

/// (Re-)send WM_SETFONT with the widget's effective font at its window DPI.
/// A radio group's rows render the text, so they receive the font too.
fn apply_font(shared: &Rc<Shared>, id: WidgetId) {
    let (targets, size, bold, dpi) = {
        let st = shared.state.borrow();
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        let dpi = st.windows.get(&w.window.0).map(|d| d.dpi).unwrap_or(96);
        let mut targets = vec![w.hwnd];
        if let Some(r) = w.radio.as_ref() {
            targets.extend(r.buttons.iter().copied());
        }
        (targets, w.font_size, w.bold, dpi)
    };
    let Some(font) = get_font(shared, size, bold, dpi) else {
        return; // font creation failed; the control keeps the system font
    };
    for hwnd in targets {
        // SAFETY: hwnd and font are live; lParam 1 = redraw.
        unsafe {
            SendMessageW(
                hwnd,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
    }
}

/// Cached control font for (size, bold) at `dpi`.
fn get_font(shared: &Rc<Shared>, size: f32, bold: bool, dpi: u32) -> Option<HFONT> {
    let mut st = shared.state.borrow_mut();
    let cache_key = (size.to_bits(), bold, dpi);
    if let Some(font) = st.fonts.get(&cache_key) {
        return Some(*font);
    }
    let font = create_font(&st.face, size, bold, dpi);
    if font.0.is_null() {
        return None;
    }
    st.fonts.insert(cache_key, font);
    Some(font)
}

/// Re-derive a label's STATIC style bits after Wrap/Align changes.
fn update_label_style(shared: &Rc<Shared>, id: WidgetId) {
    let (hwnd, align, wrap) = {
        let st = shared.state.borrow();
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        (w.hwnd, w.align, w.wrap)
    };
    let style = WS_CHILD | WS_VISIBLE | WINDOW_STYLE(static_style_bits(align, wrap));
    // SAFETY: hwnd is a live STATIC control; SS_* bits may be swapped after
    // creation, followed by a repaint.
    unsafe {
        SetWindowLongPtrW(hwnd, GWL_STYLE, style.0 as isize);
        let _ = InvalidateRect(Some(hwnd), None, true);
    }
}

/// Push the stored slider value to the trackbar as a tick position.
fn update_trackbar_pos(shared: &Rc<Shared>, id: WidgetId) {
    let (hwnd, tick) = {
        let st = shared.state.borrow();
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        let tick = if w.max > w.min {
            (((w.value - w.min) / (w.max - w.min)) * SLIDER_TICKS)
                .round()
                .clamp(0.0, SLIDER_TICKS)
        } else {
            0.0
        };
        (w.hwnd, tick as isize)
    };
    // SAFETY: TBM_SETPOS does not raise WM_HSCROLL (no echo).
    unsafe {
        SendMessageW(hwnd, TBM_SETPOS, Some(WPARAM(1)), Some(LPARAM(tick)));
    }
}

/// Push the stored progress value to the bar as a tick position. A no-op in
/// marquee mode; `set_progress_marquee` re-sends the value on the way out.
fn update_progress_pos(shared: &Rc<Shared>, id: WidgetId) {
    let (hwnd, tick) = {
        let st = shared.state.borrow();
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        if w.indeterminate {
            return;
        }
        let tick = if w.max > w.min {
            (((w.value - w.min) / (w.max - w.min)) * PROGRESS_TICKS)
                .round()
                .clamp(0.0, PROGRESS_TICKS)
        } else {
            0.0
        };
        (w.hwnd, tick as usize)
    };
    // SAFETY: hwnd is a live progress bar; raises no notifications.
    unsafe {
        SendMessageW(hwnd, PBM_SETPOS, Some(WPARAM(tick)), None);
    }
}

/// Switch a progress bar in or out of marquee mode. The PBS_MARQUEE style
/// bit must be present before PBM_SETMARQUEE starts the animation; leaving
/// marquee restores the most recent determinate value.
fn set_progress_marquee(shared: &Rc<Shared>, id: WidgetId, on: bool) {
    let hwnd = {
        let st = shared.state.borrow();
        match st.widgets.get(&id.0) {
            Some(w) => w.hwnd,
            None => return,
        }
    };
    // SAFETY: hwnd is a live progress bar; PBS_* bits may be swapped after
    // creation. Raises no core-visible events.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let with_marquee = if on {
            style | PBS_MARQUEE as isize
        } else {
            style & !(PBS_MARQUEE as isize)
        };
        if with_marquee != style {
            SetWindowLongPtrW(hwnd, GWL_STYLE, with_marquee);
        }
        SendMessageW(
            hwnd,
            PBM_SETMARQUEE,
            Some(WPARAM(on as usize)),
            Some(LPARAM(0)),
        );
    }
    if !on {
        update_progress_pos(shared, id);
    }
}

/// Replace a combobox's option list. The current selection is kept when its
/// index is still in range, clamped to the last item otherwise, and falls
/// back to the first item when there was no selection — all silently:
/// CB_SETCURSEL raises no CBN_SELCHANGE, so the core never sees an echo.
fn apply_select_items(hwnd: HWND, items: &[String]) {
    // SAFETY: hwnd is a live combobox; the added strings are copied by the
    // control during CB_ADDSTRING.
    unsafe {
        let old = SendMessageW(hwnd, CB_GETCURSEL, None, None).0;
        SendMessageW(hwnd, CB_RESETCONTENT, None, None);
        for item in items {
            let item_w = wide(item);
            SendMessageW(
                hwnd,
                CB_ADDSTRING,
                None,
                Some(LPARAM(item_w.as_ptr() as isize)),
            );
        }
        if !items.is_empty() {
            let sel = if old < 0 {
                0
            } else {
                (old as usize).min(items.len() - 1)
            };
            SendMessageW(hwnd, CB_SETCURSEL, Some(WPARAM(sel)), None);
        }
    }
}

/// Rebuild a radio group's owner-managed rows for a new item list. The
/// current selection is kept when its index is still in range, clamped to
/// the last item otherwise (the first when the list empties) — silently:
/// BM_SETCHECK raises no BN_CLICKED, so the core never sees an echo.
fn apply_radio_items(shared: &Rc<Shared>, id: WidgetId, items: Vec<String>) {
    let (group_hwnd, old_buttons, selected, enabled) = {
        let mut st = shared.state.borrow_mut();
        let Some(w) = st.widgets.get_mut(&id.0) else {
            return;
        };
        let group_hwnd = w.hwnd;
        let Some(r) = w.radio.as_mut() else {
            return;
        };
        let selected = if items.is_empty() {
            0
        } else {
            r.selected.min(items.len() - 1)
        };
        r.selected = selected;
        r.items = items.clone();
        (
            group_hwnd,
            std::mem::take(&mut r.buttons),
            selected,
            r.enabled,
        )
    };
    // SAFETY: old rows are live children of the group container.
    unsafe {
        for button in old_buttons {
            let _ = DestroyWindow(button);
        }
    }
    let mut buttons = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        // Same '&' mnemonic escaping as Button/Checkbox text.
        let text_w = wide(&item.replace('&', "&&"));
        // Owner-managed BS_RADIOBUTTON (not AUTO): WS_GROUP tab-order
        // grouping is unreliable with interleaved siblings, so `group_proc`
        // sets the check states itself. SAFETY: stock BUTTON class;
        // group_hwnd is live; text_w outlives the call.
        let created = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                WC_BUTTON,
                PCWSTR(text_w.as_ptr()),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_RADIOBUTTON as u32),
                0,
                0,
                0,
                0,
                Some(group_hwnd),
                None,
                Some(shared.hinstance),
                None,
            )
        };
        let Ok(button) = created else {
            continue; // a missing row degrades the group but breaks nothing
        };
        let check = if i == selected {
            BST_CHECKED
        } else {
            BST_UNCHECKED
        };
        // SAFETY: button is live; BM_SETCHECK/EnableWindow raise no
        // core-visible events.
        unsafe {
            SendMessageW(button, BM_SETCHECK, Some(WPARAM(check.0 as usize)), None);
            let _ = EnableWindow(button, enabled);
        }
        buttons.push(button);
    }
    if let Some(r) = shared
        .state
        .borrow_mut()
        .widgets
        .get_mut(&id.0)
        .and_then(|w| w.radio.as_mut())
    {
        r.buttons = buttons;
    }
    layout_radio_rows(shared, id);
    apply_font(shared, id);
}

/// Position a radio group's rows inside its frame: pitch = height / n with
/// the remainder spread by integer division (mechanical, per the contract —
/// the backend holds no layout logic). Row coordinates are relative to the
/// group container, so scroll offsets never apply.
fn layout_radio_rows(shared: &Rc<Shared>, id: WidgetId) {
    let (buttons, frame, dpi) = {
        let st = shared.state.borrow();
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        let Some(r) = w.radio.as_ref() else {
            return;
        };
        let dpi = st.windows.get(&w.window.0).map(|d| d.dpi).unwrap_or(96);
        (r.buttons.clone(), w.frame, dpi)
    };
    let n = buttons.len() as i32;
    if n == 0 {
        return;
    }
    let width = to_px(frame.width, dpi);
    let height = to_px(frame.height, dpi);
    for (i, button) in buttons.iter().enumerate() {
        let i = i as i32;
        let y0 = height * i / n;
        let y1 = height * (i + 1) / n;
        // SAFETY: button is a live child of the group container.
        unsafe {
            let _ = MoveWindow(*button, 0, y0, width, y1 - y0, true);
        }
    }
}

/// Re-derive a divider's etched type bit from its frame's orientation:
/// width >= height is a horizontal rule, otherwise vertical (contract).
fn update_divider_style(shared: &Rc<Shared>, id: WidgetId) {
    let (hwnd, horizontal) = {
        let st = shared.state.borrow();
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        (w.hwnd, w.frame.width >= w.frame.height)
    };
    let bits = if horizontal {
        SS_ETCHEDHORZ
    } else {
        SS_ETCHEDVERT
    };
    // SAFETY: hwnd is a live STATIC; the SS_TYPE bits may be swapped after
    // creation, followed by a repaint.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let with_type = (style & !(SS_TYPEMASK.0 as isize)) | bits.0 as isize;
        if with_type != style {
            SetWindowLongPtrW(hwnd, GWL_STYLE, with_type);
            let _ = InvalidateRect(Some(hwnd), None, true);
        }
    }
}

/// Clamp to an inclusive range, tolerating a degenerate `max <= min` (the
/// min wins, mirroring the trackbar's `max > min` guards).
fn clamp_range(value: f64, min: f64, max: f64) -> f64 {
    if max > min {
        value.max(min).min(max)
    } else {
        min
    }
}

/// Push a NumberInput's committed value into its EDIT. The write is
/// EN_CHANGE-suppressed and skipped when the text already matches (caret
/// safety, same guard as the controlled-input rule). Rust's `f64` Display
/// is shortest-round-trip, so the text stays trailing-zero-free.
fn update_number_display(shared: &Rc<Shared>, id: WidgetId) {
    let (hwnd, value) = {
        let st = shared.state.borrow();
        match st.widgets.get(&id.0) {
            Some(w) => (w.hwnd, w.value),
            None => return,
        }
    };
    let text = format!("{value}");
    if get_window_text(hwnd) != text {
        set_text(shared, hwnd, &text);
    }
}

/// Commit a NumberInput's typed text (Enter or focus loss): parseable input
/// is clamped to the range, stored, redisplayed, and emitted; unparsable
/// input reverts the display to the last committed value with no event.
/// The EDIT's modify flag gates the whole thing, so focus churn without an
/// actual edit stays silent (programmatic rewrites clear the flag — a
/// WM_SETTEXT resets it).
fn commit_number_edit(shared: &Rc<Shared>, id: WidgetId) {
    let hwnd = {
        let st = shared.state.borrow();
        match st.widgets.get(&id.0) {
            Some(w) if w.kind == WidgetKind::NumberInput => w.hwnd,
            _ => return,
        }
    };
    // SAFETY: hwnd is a live EDIT; these messages raise no notifications.
    let modified = unsafe { SendMessageW(hwnd, EM_GETMODIFY, None, None) }.0 != 0;
    if !modified {
        return;
    }
    // SAFETY: as above.
    unsafe {
        SendMessageW(hwnd, EM_SETMODIFY, Some(WPARAM(0)), None);
    }
    match get_window_text(hwnd).trim().parse::<f64>() {
        Ok(value) if value.is_finite() => {
            let value = {
                let mut st = shared.state.borrow_mut();
                let Some(w) = st.widgets.get_mut(&id.0) else {
                    return;
                };
                w.value = clamp_range(value, w.min, w.max);
                w.value
            };
            update_number_display(shared, id);
            dispatch_event(shared, Event::ValueChanged { id, value });
        }
        _ => update_number_display(shared, id), // revert, no event
    }
}

/// Apply an up-down arrow click: absorb any uncommitted typed text first
/// (so the arrows step what the user sees), then step the committed value
/// by `delta * step`, clamped to the range. A click that lands where the
/// value already is (at a bound) emits nothing, matching the reference
/// backend's `spin`.
fn spin_number(shared: &Rc<Shared>, id: WidgetId, delta: i32) {
    commit_number_edit(shared, id);
    let stepped = {
        let mut st = shared.state.borrow_mut();
        let Some(w) = st.widgets.get_mut(&id.0) else {
            return;
        };
        let Some(n) = w.number.as_ref() else {
            return;
        };
        let value = clamp_range(w.value + f64::from(delta) * n.step, w.min, w.max);
        if value == w.value {
            None
        } else {
            w.value = value;
            Some(value)
        }
    };
    if let Some(value) = stepped {
        update_number_display(shared, id);
        dispatch_event(shared, Event::ValueChanged { id, value });
    }
}

/// Position + size a widget (logical points -> pixels at its window's DPI).
fn apply_frame(shared: &Rc<Shared>, id: WidgetId, frame: Rect) {
    let (hwnd, kind, dpi, scroll_offset_px) = {
        let mut st = shared.state.borrow_mut();
        let Some(w) = st.widgets.get_mut(&id.0) else {
            debug_assert!(false, "SetFrame for unknown widget {id}");
            return;
        };
        w.frame = frame;
        let (hwnd, kind, window, parent) = (w.hwnd, w.kind, w.window, w.parent);
        let dpi = st.windows.get(&window.0).map(|d| d.dpi).unwrap_or(96);
        // Frames inside a scroll are relative to the (unscrolled) content
        // origin; subtract the parent's current scroll offset.
        let scroll_offset_px = match parent {
            NativeParent::Window(_) => 0,
            NativeParent::SurfaceContent(_) => 0,
            NativeParent::ScrollContent(s) => st
                .widgets
                .get(&s.0)
                .and_then(|p| p.scroll.as_ref())
                .map(|sc| sc.offset_px)
                .unwrap_or(0),
            other => {
                aluminium_core::unhandled!("win32", "NativeParent", &other);
                0
            }
        };
        (hwnd, kind, dpi, scroll_offset_px)
    };
    // A combobox's window height must include room for the dropped-down
    // list; the closed control keeps its own font-derived height regardless
    // of what MoveWindow asks for.
    let height = if kind == WidgetKind::Select {
        frame.height + COMBO_LIST_PT
    } else {
        frame.height
    };
    // SAFETY: hwnd is live; repaint for crisp live-resize updates.
    unsafe {
        let _ = MoveWindow(
            hwnd,
            to_px(frame.x, dpi),
            to_px(frame.y, dpi) - scroll_offset_px,
            to_px(frame.width, dpi),
            to_px(height, dpi),
            true,
        );
    }
    if kind == WidgetKind::Scroll {
        update_scroll_metrics(shared, id);
    }
    if kind == WidgetKind::Image {
        // Re-render only when the frame's pixel size actually changed (a
        // pure move keeps the bitmap).
        refresh_image(shared, id, false);
    }
    if kind == WidgetKind::RadioGroup {
        layout_radio_rows(shared, id);
    }
    if kind == WidgetKind::Divider {
        update_divider_style(shared, id);
    }
    if kind == WidgetKind::NumberInput {
        // Re-attach the buddy: UDM_SETBUDDY re-tiles the up-down into the
        // (just moved) EDIT's right edge; a plain MoveWindow of the EDIT
        // leaves the up-down behind.
        let updown = shared
            .state
            .borrow()
            .widgets
            .get(&id.0)
            .and_then(|w| w.number.as_ref().map(|n| n.updown));
        if let Some(updown) = updown {
            // SAFETY: both HWNDs are live; raises no notifications.
            unsafe {
                SendMessageW(updown, UDM_SETBUDDY, Some(WPARAM(hwnd.0 as usize)), None);
            }
        }
    }
}

fn apply_scroll_content(shared: &Rc<Shared>, id: WidgetId, width: f32, height: f32) {
    {
        let mut st = shared.state.borrow_mut();
        let Some(sc) = st.widgets.get_mut(&id.0).and_then(|w| w.scroll.as_mut()) else {
            debug_assert!(false, "SetScrollContentSize for non-scroll widget {id}");
            return;
        };
        sc.content = Size::new(width, height);
    }
    update_scroll_metrics(shared, id);
}

fn destroy_widget(shared: &Rc<Shared>, id: WidgetId) {
    let (hwnd, image_bitmap, updown) = {
        let mut st = shared.state.borrow_mut();
        match st.widgets.remove(&id.0) {
            Some(w) => {
                st.widget_ids.remove(&key(w.hwnd));
                let updown = w.number.as_ref().map(|n| n.updown);
                if let Some(u) = updown {
                    st.widget_ids.remove(&key(u));
                }
                (w.hwnd, w.image.map(|img| img.hbitmap), updown)
            }
            None => {
                debug_assert!(false, "Destroy for unknown widget {id}");
                return;
            }
        }
    };
    // SAFETY: hwnd is a child window owned by this backend. WM_NCDESTROY
    // releases any Rc the window holds (scroll/group class / edit subclass).
    // Radio rows are children of the group container and die with it; a
    // NumberInput's up-down is a *sibling* of the EDIT and must go
    // explicitly. The image DIB stays ours (the STATIC only ever owns its
    // own alpha copy), so it is deleted once the control no longer
    // references it.
    unsafe {
        if let Some(updown) = updown {
            let _ = DestroyWindow(updown);
        }
        let _ = DestroyWindow(hwnd);
        if let Some(hbitmap) = image_bitmap {
            if !hbitmap.0.is_null() {
                let _ = DeleteObject(hbitmap.into());
            }
        }
    }
}

fn close_window(shared: &Rc<Shared>, id: WindowId) {
    let hwnd = {
        let mut st = shared.state.borrow_mut();
        match st.windows.remove(&id.0) {
            Some(w) => {
                st.window_ids.remove(&key(w.hwnd));
                w.hwnd
            }
            None => {
                debug_assert!(false, "CloseWindow for unknown {id:?}");
                return;
            }
        }
    };
    let timer_ids = shared
        .state
        .borrow()
        .timers
        .iter()
        .filter_map(|(&timer, &owner)| (owner == hwnd).then_some(timer))
        .collect::<Vec<_>>();
    for timer in timer_ids {
        stop_win_timer(shared, timer);
    }
    // SAFETY: hwnd is a live top-level window; the core has already
    // destroyed all widgets parented to it (leaf-first contract).
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

fn stop_win_timer(shared: &Rc<Shared>, id: u64) {
    if let Some(hwnd) = shared.state.borrow_mut().timers.remove(&id) {
        // SAFETY: the timer was created for this hwnd and id by StartTimer.
        unsafe {
            let _ = KillTimer(Some(hwnd), id as usize);
        }
    }
}

// ---------------------------------------------------------------------------
// Images
// ---------------------------------------------------------------------------

/// The shared WIC factory, created on first use. COM is initialized here
/// too; S_FALSE / RPC_E_CHANGED_MODE both leave it usable, and any real
/// problem surfaces at CoCreateInstance.
fn wic_factory(shared: &Rc<Shared>) -> Option<IWICImagingFactory> {
    if let Some(factory) = shared.wic.borrow().as_ref() {
        return Some(factory.clone());
    }
    // SAFETY: first use, on the one UI thread.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    // SAFETY: standard in-process WIC factory activation.
    let created: windows::core::Result<IWICImagingFactory> =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) };
    match created {
        Ok(factory) => {
            *shared.wic.borrow_mut() = Some(factory.clone());
            Some(factory)
        }
        Err(e) => {
            eprintln!("aluminium: creating the WIC factory failed: {e}");
            None
        }
    }
}

/// (Re-)decode an `Image` widget's source into a DIB matching its frame in
/// device pixels and hand it to the STATIC. `force` re-renders even at an
/// unchanged pixel size (Source/Fit changes); SetFrame passes `false` so
/// pure moves keep the bitmap. A source that fails to load renders empty.
fn refresh_image(shared: &Rc<Shared>, id: WidgetId, force: bool) {
    let (hwnd, source, fit, w_px, h_px) = {
        let st = shared.state.borrow();
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        let Some(img) = w.image.as_ref() else {
            return;
        };
        let dpi = st.windows.get(&w.window.0).map(|d| d.dpi).unwrap_or(96);
        let (w_px, h_px) = (to_px(w.frame.width, dpi), to_px(w.frame.height, dpi));
        if !force && (w_px, h_px) == img.size_px {
            return;
        }
        (w.hwnd, img.source.clone(), img.fit, w_px, h_px)
    };
    let hbitmap = if !source.is_empty() && w_px > 0 && h_px > 0 {
        wic_factory(shared)
            .and_then(|factory| render_image_pixels(&factory, &source, fit, w_px, h_px))
            .and_then(|pixels| create_frame_dib(w_px, h_px, &pixels))
            .unwrap_or_default()
    } else {
        HBITMAP::default()
    };
    let old = {
        let mut st = shared.state.borrow_mut();
        let Some(img) = st.widgets.get_mut(&id.0).and_then(|w| w.image.as_mut()) else {
            return;
        };
        img.size_px = (w_px, h_px);
        std::mem::replace(&mut img.hbitmap, hbitmap)
    };
    // SAFETY: STM_SETIMAGE swaps the displayed bitmap and raises no
    // core-visible events. The handle it returns is either our previous DIB
    // or — when comctl32 v6 pre-multiplied its own copy of an alpha bitmap —
    // that control-owned copy; each distinct handle is deleted exactly once,
    // and the control auto-destroys any copy it made itself.
    unsafe {
        let prev = SendMessageW(
            hwnd,
            STM_SETIMAGE,
            Some(WPARAM(IMAGE_BITMAP.0 as usize)),
            Some(LPARAM(hbitmap.0 as isize)),
        );
        let prev = HBITMAP(prev.0 as *mut c_void);
        if !prev.0.is_null() && prev != hbitmap {
            let _ = DeleteObject(prev.into());
        }
        if !old.0.is_null() && old != prev && old != hbitmap {
            let _ = DeleteObject(old.into());
        }
    }
}

/// Decode `source` and produce a top-down 32bpp PBGRA buffer of exactly
/// `w_px` x `h_px`: scaled per `fit` (Cover is clipped to the frame) and
/// composed over the button-face window background, which fills both the
/// Contain letterbox bars and any source alpha.
fn render_image_pixels(
    factory: &IWICImagingFactory,
    source: &str,
    fit: ImageFit,
    w_px: i32,
    h_px: i32,
) -> Option<Vec<u8>> {
    let attempt = || -> windows::core::Result<Vec<u8>> {
        let path_w = wide(source);
        // SAFETY: path_w is NUL-terminated and outlives the call; all WIC
        // objects are reference-counted COM pointers used on this thread.
        unsafe {
            let decoder = factory.CreateDecoderFromFilename(
                PCWSTR(path_w.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )?;
            let frame = decoder.GetFrame(0)?;
            let (mut iw, mut ih) = (0u32, 0u32);
            frame.GetSize(&mut iw, &mut ih)?;
            let (iw, ih) = (iw.max(1) as f64, ih.max(1) as f64);

            // Scaled size, clip rect (Cover), and destination offset
            // (Contain), all in device pixels.
            let (sw, sh, clip, ox, oy) = match fit {
                ImageFit::Stretch => (w_px, h_px, None, 0, 0),
                ImageFit::Cover => {
                    let scale = (w_px as f64 / iw).max(h_px as f64 / ih);
                    let sw = ((iw * scale).round() as i32).max(w_px);
                    let sh = ((ih * scale).round() as i32).max(h_px);
                    let clip = WICRect {
                        X: (sw - w_px) / 2,
                        Y: (sh - h_px) / 2,
                        Width: w_px,
                        Height: h_px,
                    };
                    (sw, sh, Some(clip), 0, 0)
                }
                // Contain. `Prop::Fit` never stores an unknown fit, so this
                // arm only sees Contain in practice.
                _ => {
                    let scale = (w_px as f64 / iw).min(h_px as f64 / ih);
                    let sw = ((iw * scale).round() as i32).clamp(1, w_px);
                    let sh = ((ih * scale).round() as i32).clamp(1, h_px);
                    (sw, sh, None, (w_px - sw) / 2, (h_px - sh) / 2)
                }
            };
            let scaler = factory.CreateBitmapScaler()?;
            scaler.Initialize(&frame, sw as u32, sh as u32, WICBitmapInterpolationModeFant)?;
            let converter = factory.CreateFormatConverter()?;
            match &clip {
                Some(rect) => {
                    let clipper = factory.CreateBitmapClipper()?;
                    clipper.Initialize(&scaler, rect)?;
                    converter.Initialize(
                        &clipper,
                        &GUID_WICPixelFormat32bppPBGRA,
                        WICBitmapDitherTypeNone,
                        None,
                        0.0,
                        WICBitmapPaletteTypeCustom,
                    )?;
                }
                None => converter.Initialize(
                    &scaler,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )?,
            }
            let (cw, ch) = match clip {
                Some(_) => (w_px, h_px), // already clipped to the frame
                None => (sw, sh),
            };
            let stride = cw as usize * 4;
            let mut pixels = vec![0u8; stride * ch as usize];
            converter.CopyPixels(std::ptr::null(), stride as u32, &mut pixels)?;

            // Compose over the window background (DIB byte order B,G,R,A;
            // COLORREF is 0x00bbggrr with red in the low byte).
            let bg = GetSysColor(COLOR_BTNFACE);
            let bg_b = (bg >> 16) & 0xFF;
            let bg_g = (bg >> 8) & 0xFF;
            let bg_r = bg & 0xFF;
            let mut out =
                [bg_b as u8, bg_g as u8, bg_r as u8, 255].repeat(w_px as usize * h_px as usize);
            for row in 0..ch as usize {
                for col in 0..cw as usize {
                    let s = (row * cw as usize + col) * 4;
                    let d = ((row + oy as usize) * w_px as usize + col + ox as usize) * 4;
                    let alpha = pixels[s + 3] as u32;
                    if alpha == 0 {
                        continue;
                    }
                    // PBGRA is premultiplied: out = src + bg * (1 - alpha).
                    let inv = 255 - alpha;
                    out[d] = (pixels[s] as u32 + bg_b * inv / 255).min(255) as u8;
                    out[d + 1] = (pixels[s + 1] as u32 + bg_g * inv / 255).min(255) as u8;
                    out[d + 2] = (pixels[s + 2] as u32 + bg_r * inv / 255).min(255) as u8;
                    out[d + 3] = 255;
                }
            }
            Ok(out)
        }
    };
    match attempt() {
        Ok(pixels) => Some(pixels),
        Err(e) => {
            eprintln!("aluminium: loading image {source:?} failed: {e}");
            None
        }
    }
}

/// Wrap a pixel buffer from `render_image_pixels` in a DIB section.
fn create_frame_dib(w_px: i32, h_px: i32, pixels: &[u8]) -> Option<HBITMAP> {
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w_px,
            biHeight: -h_px, // negative = top-down, matching the buffer
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    // SAFETY: bmi and bits are valid; the DIB owns its pixel memory.
    let hbitmap = unsafe { CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) };
    let hbitmap = match hbitmap {
        Ok(h) if !bits.is_null() => h,
        _ => return None,
    };
    debug_assert_eq!(pixels.len(), w_px as usize * h_px as usize * 4);
    // SAFETY: the section is exactly w_px * h_px * 4 bytes, as is `pixels`.
    unsafe {
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
    }
    Some(hbitmap)
}

// ---------------------------------------------------------------------------
// Scrolling
// ---------------------------------------------------------------------------

/// (offset px, line px, viewport px, max offset px) for a scroll widget.
fn snapshot_scroll(shared: &Rc<Shared>, id: WidgetId) -> Option<(i32, i32, i32, i32)> {
    let st = shared.state.borrow();
    let w = st.widgets.get(&id.0)?;
    let sc = w.scroll.as_ref()?;
    let dpi = st.windows.get(&w.window.0).map(|d| d.dpi).unwrap_or(96);
    let viewport = to_px(w.frame.height, dpi);
    let content = to_px(sc.content.height, dpi);
    Some((
        sc.offset_px,
        to_px(SCROLL_LINE_PT, dpi),
        viewport,
        (content - viewport).max(0),
    ))
}

/// Publish a scroll widget's range/page/pos to its scroll bar and re-clamp
/// the offset when the content or viewport shrank.
fn update_scroll_metrics(shared: &Rc<Shared>, id: WidgetId) {
    let Some((offset, _line, viewport, max_off)) = snapshot_scroll(shared, id) else {
        return;
    };
    let hwnd = {
        let st = shared.state.borrow();
        match st.widgets.get(&id.0) {
            Some(w) => w.hwnd,
            None => return,
        }
    };
    let content = viewport + max_off; // == content_px when it overflows
    let si = SCROLLINFO {
        cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
        fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
        nMin: 0,
        nMax: content.max(1) - 1,
        nPage: viewport.max(0) as u32,
        nPos: offset,
        nTrackPos: 0,
    };
    // SAFETY: si is valid; the bar hides itself when the page covers the
    // range. Raises no core-visible events.
    unsafe {
        SetScrollInfo(hwnd, SB_VERT, &si, true);
    }
    if offset > max_off {
        scroll_to(shared, id, max_off);
    }
}

/// Scroll a `Scroll` widget to `target_px` (clamped), moving its children
/// with `ScrollWindowEx` and updating the scroll bar position.
fn scroll_to(shared: &Rc<Shared>, id: WidgetId, target_px: i32) {
    let Some((old, _line, _viewport, max_off)) = snapshot_scroll(shared, id) else {
        return;
    };
    let hwnd = {
        let st = shared.state.borrow();
        match st.widgets.get(&id.0) {
            Some(w) => w.hwnd,
            None => return,
        }
    };
    let new = target_px.clamp(0, max_off);
    if new == old {
        return;
    }
    // SAFETY: hwnd is live; SW_SCROLLCHILDREN moves the child controls
    // (all children of a scroll container belong to its content).
    unsafe {
        ScrollWindowEx(
            hwnd,
            0,
            old - new,
            None,
            None,
            None,
            None,
            SW_SCROLLCHILDREN | SW_INVALIDATE | SW_ERASE,
        );
    }
    {
        let mut st = shared.state.borrow_mut();
        if let Some(sc) = st.widgets.get_mut(&id.0).and_then(|w| w.scroll.as_mut()) {
            sc.offset_px = new;
        }
    }
    let si = SCROLLINFO {
        cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
        fMask: SIF_POS,
        nPos: new,
        ..Default::default()
    };
    // SAFETY: si is valid.
    unsafe {
        SetScrollInfo(hwnd, SB_VERT, &si, true);
    }
}

// ---------------------------------------------------------------------------
// Window procedures
// ---------------------------------------------------------------------------

/// Recover the shared state stashed in a window's GWLP_USERDATA as an owned
/// `Rc` (strong count bumped), so it stays valid even if handling this very
/// message destroys the window.
unsafe fn shared_from(hwnd: HWND) -> Option<Rc<Shared>> {
    // SAFETY: caller guarantees hwnd belongs to one of our classes; the slot
    // holds either null or a live `Rc<Shared>` raw pointer.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Shared;
    if ptr.is_null() {
        return None;
    }
    // SAFETY: ptr came from Rc::into_raw and its strong count is > 0 (the
    // window itself holds one reference until WM_NCDESTROY).
    unsafe {
        Rc::increment_strong_count(ptr);
        Some(Rc::from_raw(ptr))
    }
}

/// Stash/release the `Rc<Shared>` carried in `CREATESTRUCTW.lpCreateParams`
/// on WM_NCCREATE / WM_NCDESTROY. Shared by both registered classes; the
/// caller forwards the message to `DefWindowProcW` afterwards either way.
unsafe fn handle_lifecycle(hwnd: HWND, msg: u32, lparam: LPARAM) {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const CREATESTRUCTW;
        if !cs.is_null() {
            // SAFETY: for WM_NCCREATE, lparam points at this window's
            // CREATESTRUCTW; lpCreateParams is the raw Rc<Shared> that
            // create_window/create_widget passed to CreateWindowExW.
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
            }
        }
    } else if msg == WM_NCDESTROY {
        // SAFETY: take back the pointer stored at WM_NCCREATE (if any).
        let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *const Shared;
        if !ptr.is_null() {
            // SAFETY: ptr came from Rc::into_raw; this releases the
            // window's strong reference.
            unsafe { drop(Rc::from_raw(ptr)) };
        }
    }
}

/// Window procedure for top-level Aluminium windows.
unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE || msg == WM_NCDESTROY {
        // SAFETY: hwnd belongs to our class (this proc is only registered
        // for it).
        unsafe { handle_lifecycle(hwnd, msg, lparam) };
        // SAFETY: standard forwarding.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    // SAFETY: hwnd belongs to our class.
    let Some(shared) = (unsafe { shared_from(hwnd) }) else {
        // SAFETY: standard forwarding.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    match handle_top_level(&shared, hwnd, msg, wparam, lparam) {
        Some(result) => result,
        // SAFETY: standard forwarding.
        None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Window procedure for `Scroll` container windows.
unsafe extern "system" fn scroll_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE || msg == WM_NCDESTROY {
        // SAFETY: hwnd belongs to our class.
        unsafe { handle_lifecycle(hwnd, msg, lparam) };
        // SAFETY: standard forwarding.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    // SAFETY: hwnd belongs to our class.
    let Some(shared) = (unsafe { shared_from(hwnd) }) else {
        // SAFETY: standard forwarding.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    match handle_scroll_message(&shared, hwnd, msg, wparam, lparam) {
        Some(result) => result,
        // SAFETY: standard forwarding.
        None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Window procedure for `RadioGroup` container windows.
unsafe extern "system" fn group_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE || msg == WM_NCDESTROY {
        // SAFETY: hwnd belongs to our class.
        unsafe { handle_lifecycle(hwnd, msg, lparam) };
        // SAFETY: standard forwarding.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    // SAFETY: hwnd belongs to our class.
    let Some(shared) = (unsafe { shared_from(hwnd) }) else {
        // SAFETY: standard forwarding.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    match handle_group_message(&shared, hwnd, msg, wparam, lparam) {
        Some(result) => result,
        // SAFETY: standard forwarding.
        None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Layerless GDI fallback for Surface: solid fill plus a simple inset border.
unsafe extern "system" fn surface_proc(
    hwnd: HWND,
    msg: u32,
    _wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE || msg == WM_NCDESTROY {
        unsafe { handle_lifecycle(hwnd, msg, lparam) };
        return unsafe { DefWindowProcW(hwnd, msg, _wparam, lparam) };
    }
    let Some(shared) = (unsafe { shared_from(hwnd) }) else {
        return unsafe { DefWindowProcW(hwnd, msg, _wparam, lparam) };
    };
    if msg == WM_CTLCOLORSTATIC {
        let hdc = HDC(_wparam.0 as *mut c_void);
        unsafe {
            SetBkMode(hdc, TRANSPARENT);
        }
        let brush = unsafe { GetStockObject(NULL_BRUSH) };
        return LRESULT(brush.0 as isize);
    }
    if msg != WM_PAINT {
        return unsafe { DefWindowProcW(hwnd, msg, _wparam, lparam) };
    }
    let visual = {
        let st = shared.state.borrow();
        st.widget_ids
            .get(&key(hwnd))
            .and_then(|id| st.widgets.get(&id.0))
            .map(|w| (w.background, w.border_color, w.border_width))
    };
    let mut paint = PAINTSTRUCT::default();
    let hdc = unsafe { BeginPaint(hwnd, &mut paint) };
    let mut rect = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rect) };
    let (background, border, width) = visual.unwrap_or((None, None, 0.0));
    let bg = unsafe { CreateSolidBrush(colorref(background.unwrap_or(Rgba::rgb(240, 240, 240)))) };
    unsafe {
        FillRect(hdc, &rect, bg);
        let _ = DeleteObject(bg.into());
    }
    if width > 0.0 {
        let brush =
            unsafe { CreateSolidBrush(colorref(border.unwrap_or(Rgba::rgb(128, 128, 128)))) };
        for _ in 0..width.round().max(1.0) as i32 {
            unsafe {
                FrameRect(hdc, &rect, brush);
            }
            rect.left += 1;
            rect.top += 1;
            rect.right -= 1;
            rect.bottom -= 1;
        }
        unsafe {
            let _ = DeleteObject(brush.into());
        }
    }
    let _ = unsafe { EndPaint(hwnd, &paint) };
    LRESULT(0)
}

/// Radio-group container messages: row clicks and row text colors. Rows are
/// internal to the group (never in `widget_ids`), so nothing here goes
/// through `control_message`.
fn handle_group_message(
    shared: &Rc<Shared>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        WM_COMMAND => {
            if lparam.0 == 0 || hiword_w(wparam) != BN_CLICKED {
                return Some(LRESULT(0));
            }
            let control = HWND(lparam.0 as *mut c_void);
            let (id, index, buttons) = {
                let mut st = shared.state.borrow_mut();
                let id = st.widget_ids.get(&key(hwnd)).copied()?;
                let r = st.widgets.get_mut(&id.0)?.radio.as_mut()?;
                let index = r.buttons.iter().position(|b| *b == control)?;
                r.selected = index;
                (id, index, r.buttons.clone())
            };
            // Owner-managed selection: reflect the pick explicitly, then
            // report it. BM_SETCHECK raises no BN_CLICKED, so no echo.
            // SAFETY: rows are live.
            unsafe {
                for (i, button) in buttons.iter().enumerate() {
                    let check = if i == index {
                        BST_CHECKED
                    } else {
                        BST_UNCHECKED
                    };
                    SendMessageW(*button, BM_SETCHECK, Some(WPARAM(check.0 as usize)), None);
                }
            }
            dispatch_event(shared, Event::SelectionChanged { id, index });
            Some(LRESULT(0))
        }
        WM_CTLCOLORSTATIC => {
            // Radio rows draw their label over the container's button-face
            // background.
            let hdc = HDC(wparam.0 as *mut c_void);
            // SAFETY: hdc is the row's paint DC for this message; the
            // returned system brush is owned by the OS (never deleted).
            unsafe {
                SetBkMode(hdc, TRANSPARENT);
                Some(LRESULT(GetSysColorBrush(COLOR_BTNFACE).0 as isize))
            }
        }
        _ => None,
    }
}

/// Top-level window messages. `None` falls through to `DefWindowProcW`.
fn handle_top_level(
    shared: &Rc<Shared>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        WM_CLOSE => {
            let id = shared.state.borrow().window_ids.get(&key(hwnd)).copied()?;
            // The core decides whether the window actually closes; do NOT
            // let DefWindowProcW destroy it.
            dispatch_event(shared, Event::WindowCloseRequested { window: id });
            Some(LRESULT(0))
        }
        WM_SIZE => {
            if wparam.0 as u32 == SIZE_MINIMIZED {
                return Some(LRESULT(0));
            }
            let (id, dpi) = {
                let st = shared.state.borrow();
                let id = st.window_ids.get(&key(hwnd)).copied()?;
                (id, st.windows.get(&id.0).map(|w| w.dpi).unwrap_or(96))
            };
            dispatch_event(
                shared,
                Event::WindowResized {
                    window: id,
                    width: to_pt(loword_l(lparam), dpi),
                    height: to_pt(hiword_l(lparam), dpi),
                },
            );
            Some(LRESULT(0))
        }
        WM_GETMINMAXINFO => on_minmax(shared, hwnd, lparam),
        WM_DPICHANGED => on_dpi_changed(shared, hwnd, wparam, lparam),
        WM_MOUSEWHEEL => on_top_level_wheel(shared, wparam, lparam),
        WM_TIMER => {
            let id = wparam.0 as u64;
            if shared.state.borrow().timers.contains_key(&id) {
                dispatch_event(shared, Event::Tick { id });
            }
            Some(LRESULT(0))
        }
        _ => control_message(shared, msg, wparam, lparam),
    }
}

/// Scroll-container messages. `None` falls through to `DefWindowProcW`
/// (which also bubbles unhandled WM_MOUSEWHEEL up the parent chain).
fn handle_scroll_message(
    shared: &Rc<Shared>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        // lParam == 0 means "from this window's own scroll bar" (a scroll
        // control would pass its HWND).
        WM_VSCROLL if lparam.0 == 0 => {
            let id = shared.state.borrow().widget_ids.get(&key(hwnd)).copied()?;
            let (offset, line, viewport, max_off) = snapshot_scroll(shared, id)?;
            let code = SCROLLBAR_COMMAND(loword_w(wparam) as i32);
            let target = if code == SB_LINEUP {
                offset - line
            } else if code == SB_LINEDOWN {
                offset + line
            } else if code == SB_PAGEUP {
                offset - viewport
            } else if code == SB_PAGEDOWN {
                offset + viewport
            } else if code == SB_TOP {
                0
            } else if code == SB_BOTTOM {
                max_off
            } else if code == SB_THUMBTRACK || code == SB_THUMBPOSITION {
                let mut si = SCROLLINFO {
                    cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
                    fMask: SIF_TRACKPOS,
                    ..Default::default()
                };
                // SAFETY: si is valid; hwnd is live. SIF_TRACKPOS gives the
                // full 32-bit drag position (the wParam word is 16-bit).
                if unsafe { GetScrollInfo(hwnd, SB_VERT, &mut si) }.is_err() {
                    return Some(LRESULT(0));
                }
                si.nTrackPos
            } else {
                return Some(LRESULT(0)); // SB_ENDSCROLL etc.
            };
            scroll_to(shared, id, target);
            Some(LRESULT(0))
        }
        // WM_MOUSEWHEEL deliberately falls through: focus-routed wheel
        // messages must bubble to the top-level window, where
        // `on_top_level_wheel` does the full under-cursor, innermost-first
        // routing. Handling it here would scroll a container the cursor is
        // not over.
        _ => control_message(shared, msg, wparam, lparam),
    }
}

/// Notifications from child controls; shared by the top-level and scroll
/// procs since controls notify their *immediate* parent.
fn control_message(
    shared: &Rc<Shared>,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        WM_COMMAND => {
            if lparam.0 == 0 {
                return None; // menu/accelerator; we install neither
            }
            let control = HWND(lparam.0 as *mut c_void);
            let (id, kind) = {
                let st = shared.state.borrow();
                let id = st.widget_ids.get(&key(control)).copied()?;
                (id, st.widgets.get(&id.0)?.kind)
            };
            let code = hiword_w(wparam);
            match kind {
                WidgetKind::Button if code == BN_CLICKED => {
                    dispatch_event(shared, Event::Clicked { id });
                }
                WidgetKind::Checkbox | WidgetKind::Switch if code == BN_CLICKED => {
                    // BS_AUTOCHECKBOX already flipped the state; report it.
                    // (A Switch is the same control minus the label.)
                    // SAFETY: control is live.
                    let checked = unsafe { SendMessageW(control, BM_GETCHECK, None, None) }.0
                        == BST_CHECKED.0 as isize;
                    dispatch_event(shared, Event::Toggled { id, value: checked });
                }
                WidgetKind::NumberInput if code == EN_KILLFOCUS => {
                    // Focus loss commits the typed value (Enter commits via
                    // the `number_edit_proc` subclass).
                    commit_number_edit(shared, id);
                }
                // The suppress guard skips programmatic echoes
                // (SetWindowTextW during batch application fires EN_CHANGE
                // synchronously).
                WidgetKind::TextInput | WidgetKind::TextArea
                    if code == EN_CHANGE && shared.suppress.get() == 0 =>
                {
                    let mut text = get_window_text(control);
                    if kind == WidgetKind::TextArea {
                        // Multi-line EDITs store CRLF; the protocol
                        // carries LF.
                        text = text.replace("\r\n", "\n");
                    }
                    dispatch_event(shared, Event::TextChanged { id, text });
                }
                WidgetKind::Select if code == CBN_SELCHANGE => {
                    // Only real user picks land here: CB_SETCURSEL (all
                    // programmatic selection paths) raises no CBN_SELCHANGE.
                    // SAFETY: control is a live combobox.
                    let index = unsafe { SendMessageW(control, CB_GETCURSEL, None, None) }.0;
                    if index >= 0 {
                        let index = index as usize;
                        dispatch_event(shared, Event::SelectionChanged { id, index });
                    }
                }
                _ => {}
            }
            Some(LRESULT(0))
        }
        WM_NOTIFY => {
            let hdr = lparam.0 as *const NMHDR;
            if hdr.is_null() {
                return None;
            }
            // SAFETY: for WM_NOTIFY, lparam points at a live NMHDR for the
            // duration of the message.
            let (from, code) = unsafe { ((*hdr).hwndFrom, (*hdr).code) };
            if code != UDN_DELTAPOS {
                return None;
            }
            let id = {
                let st = shared.state.borrow();
                let id = st.widget_ids.get(&key(from)).copied()?;
                match st.widgets.get(&id.0) {
                    Some(w) if w.kind == WidgetKind::NumberInput => id,
                    _ => return None,
                }
            };
            // SAFETY: the code was checked above, so this NMHDR heads an
            // NMUPDOWN.
            let delta = unsafe { (*(lparam.0 as *const NMUPDOWN)).iDelta };
            spin_number(shared, id, delta);
            // Nonzero vetoes the position change: the control's parked
            // position never moves — the value lives in `WidgetData.value`.
            Some(LRESULT(1))
        }
        WM_HSCROLL => {
            if lparam.0 == 0 {
                return None; // not from a control
            }
            let control = HWND(lparam.0 as *mut c_void);
            let (id, min, max) = {
                let st = shared.state.borrow();
                let id = st.widget_ids.get(&key(control)).copied()?;
                let w = st.widgets.get(&id.0)?;
                if w.kind != WidgetKind::Slider {
                    return None;
                }
                (id, w.min, w.max)
            };
            // SAFETY: control is a live trackbar.
            let tick = unsafe { SendMessageW(control, TBM_GETPOS, None, None) }.0 as f64;
            let value = if max > min {
                min + (tick / SLIDER_TICKS) * (max - min)
            } else {
                min
            };
            // The stored value must track the drag: a later Range re-send
            // recomputes the tick from it, and the SetProp(Value) echo only
            // arrives when the app binds the value signal back.
            if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                w.value = value;
            }
            dispatch_event(shared, Event::ValueChanged { id, value });
            Some(LRESULT(0))
        }
        WM_CTLCOLORSTATIC => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let control = HWND(lparam.0 as *mut c_void);
            let color = {
                let st = shared.state.borrow();
                let id = st.widget_ids.get(&key(control)).copied()?;
                st.widgets.get(&id.0)?.color
            };
            // SAFETY: hdc is the control's paint DC for this message; the
            // returned system brush is owned by the OS (never deleted).
            unsafe {
                SetBkMode(hdc, TRANSPARENT);
                if let Some(c) = color {
                    SetTextColor(hdc, colorref(c));
                }
                Some(LRESULT(GetSysColorBrush(COLOR_BTNFACE).0 as isize))
            }
        }
        _ => None,
    }
}

/// Enforce the window's minimum *content* size (plus frame) during resize.
fn on_minmax(shared: &Rc<Shared>, hwnd: HWND, lparam: LPARAM) -> Option<LRESULT> {
    if lparam.0 == 0 {
        return None;
    }
    let (min_w, min_h, dpi) = {
        let st = shared.state.borrow();
        let id = st.window_ids.get(&key(hwnd)).copied()?;
        let w = st.windows.get(&id.0)?;
        (w.min_width, w.min_height, w.dpi)
    };
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: to_px(min_w, dpi),
        bottom: to_px(min_h, dpi),
    };
    // SAFETY: rect is valid.
    unsafe {
        let _ = AdjustWindowRectExForDpi(
            &mut rect,
            WS_OVERLAPPEDWINDOW,
            false,
            WINDOW_EX_STYLE(0),
            dpi,
        );
    }
    // SAFETY: for WM_GETMINMAXINFO, lparam points at a mutable MINMAXINFO.
    unsafe {
        let mmi = lparam.0 as *mut MINMAXINFO;
        (*mmi).ptMinTrackSize = POINT {
            x: rect.right - rect.left,
            y: rect.bottom - rect.top,
        };
    }
    Some(LRESULT(0))
}

/// The window moved to a monitor with a different DPI: adopt the suggested
/// rect, then re-convert every widget frame and font from logical points.
fn on_dpi_changed(
    shared: &Rc<Shared>,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    let id = shared.state.borrow().window_ids.get(&key(hwnd)).copied()?;
    let new_dpi = loword_w(wparam).max(1);
    {
        let mut st = shared.state.borrow_mut();
        let old_dpi = st.windows.get(&id.0).map(|w| w.dpi).unwrap_or(96).max(1);
        if let Some(w) = st.windows.get_mut(&id.0) {
            w.dpi = new_dpi;
        }
        // Keep scroll positions stable across the DPI switch.
        for w in st.widgets.values_mut().filter(|w| w.window == id) {
            if let Some(sc) = w.scroll.as_mut() {
                sc.offset_px = (sc.offset_px as i64 * new_dpi as i64 / old_dpi as i64) as i32;
            }
        }
    }
    if lparam.0 != 0 {
        // SAFETY: for WM_DPICHANGED, lparam points at the suggested new
        // window rectangle.
        let rect = unsafe { *(lparam.0 as *const RECT) };
        // SAFETY: hwnd is live. The nested WM_SIZE dispatches WindowResized
        // at the new DPI (state already updated above).
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
    refresh_window_widgets(shared, id);
    Some(LRESULT(0))
}

/// Re-apply every widget frame + font of `window` at its current DPI.
fn refresh_window_widgets(shared: &Rc<Shared>, window: WindowId) {
    let ids: Vec<u64> = {
        let st = shared.state.borrow();
        st.widgets
            .iter()
            .filter(|(_, w)| w.window == window)
            .map(|(id, _)| *id)
            .collect()
    };
    for raw_id in ids {
        let id = WidgetId(raw_id);
        let frame = {
            let st = shared.state.borrow();
            match st.widgets.get(&raw_id) {
                Some(w) => w.frame,
                None => continue,
            }
        };
        apply_frame(shared, id, frame); // also refreshes scroll metrics
        apply_font(shared, id);
    }
}

/// Wheel messages reach the focused window; when the cursor is over a scroll
/// container that doesn't have focus, route the scroll to it by hit-testing.
/// Only scrolls of the top-level window actually under the cursor are
/// candidates (an occluded window must not scroll invisibly), tried
/// innermost-first so a pinned inner scroll defers to its enclosing one.
fn on_top_level_wheel(shared: &Rc<Shared>, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    // Cursor position in screen coordinates.
    let (px, py) = (signed_x(lparam), signed_y(lparam));
    // SAFETY: plain window-manager queries, no messages sent. WindowFromPoint
    // respects z-order (and skips hidden windows), so the resolved root is
    // the visible top-level window at the cursor; a null/foreign result
    // simply fails the id lookup below.
    let root = unsafe { GetAncestor(WindowFromPoint(POINT { x: px, y: py }), GA_ROOT) };
    let window = shared.state.borrow().window_ids.get(&key(root)).copied()?;
    let scrolls: Vec<(u64, HWND)> = {
        let st = shared.state.borrow();
        st.widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::Scroll && w.window == window)
            .map(|(id, w)| (*id, w.hwnd))
            .collect()
    };
    let mut hits: Vec<(u64, i64)> = Vec::new();
    for (raw_id, hwnd) in scrolls {
        let mut rect = RECT::default();
        // SAFETY: rect is valid; GetWindowRect only reads window-manager
        // state (no messages are sent).
        if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
            continue;
        }
        if px >= rect.left && px < rect.right && py >= rect.top && py < rect.bottom {
            let area = (rect.right - rect.left) as i64 * (rect.bottom - rect.top) as i64;
            hits.push((raw_id, area));
        }
    }
    // Innermost (smallest) first; nested scroll frames strictly contain each
    // other, so area orders them by depth.
    hits.sort_by_key(|&(_, area)| area);
    let delta = wheel_delta(wparam);
    for (raw_id, _) in hits {
        let id = WidgetId(raw_id);
        let Some((offset, line, _viewport, max_off)) = snapshot_scroll(shared, id) else {
            continue;
        };
        if max_off <= 0 {
            continue; // nothing to scroll here; try the enclosing scroll
        }
        scroll_to(
            shared,
            id,
            offset - delta * WHEEL_LINES * line / WHEEL_DELTA as i32,
        );
        return Some(LRESULT(0));
    }
    None
}

// ---------------------------------------------------------------------------
// EDIT subclass (Enter -> Submitted)
// ---------------------------------------------------------------------------

/// comctl32 subclass procedure installed on every single-line `EDIT`
/// (multi-line `TextArea`s keep the stock proc so Enter inserts a newline).
/// `uidsubclass` is the widget id; `dwrefdata` is a raw `Rc<Shared>`
/// released on WM_NCDESTROY.
unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uidsubclass: usize,
    dwrefdata: usize,
) -> LRESULT {
    match msg {
        WM_KEYDOWN if wparam.0 as u16 == VK_RETURN.0 => {
            if dwrefdata != 0 {
                let ptr = dwrefdata as *const Shared;
                // SAFETY: dwrefdata came from Rc::into_raw at subclass
                // install time and is released only in WM_NCDESTROY below;
                // bump the count so the Rc survives anything dispatch does.
                let shared = unsafe {
                    Rc::increment_strong_count(ptr);
                    Rc::from_raw(ptr)
                };
                dispatch_event(
                    &shared,
                    Event::Submitted {
                        id: WidgetId(uidsubclass as u64),
                    },
                );
            }
            LRESULT(0)
        }
        // Swallow the matching WM_CHAR so the edit doesn't beep on Enter.
        WM_CHAR if wparam.0 == '\r' as usize => LRESULT(0),
        WM_NCDESTROY => {
            // SAFETY: uninstall ourselves and release the Rc taken at
            // install time, then let the chain see WM_NCDESTROY.
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(edit_proc), uidsubclass);
                if dwrefdata != 0 {
                    drop(Rc::from_raw(dwrefdata as *const Shared));
                }
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
        }
        // SAFETY: standard forwarding along the subclass chain.
        _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
    }
}

/// comctl32 subclass on a NumberInput's EDIT half: Enter commits the typed
/// value (focus loss commits via EN_KILLFOCUS in `control_message`).
/// `uidsubclass` is the widget id; `dwrefdata` is a raw `Rc<Shared>`
/// released on WM_NCDESTROY.
unsafe extern "system" fn number_edit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uidsubclass: usize,
    dwrefdata: usize,
) -> LRESULT {
    match msg {
        WM_KEYDOWN if wparam.0 as u16 == VK_RETURN.0 => {
            if dwrefdata != 0 {
                let ptr = dwrefdata as *const Shared;
                // SAFETY: dwrefdata came from Rc::into_raw at subclass
                // install time and is released only in WM_NCDESTROY below;
                // bump the count so the Rc survives anything commit does.
                let shared = unsafe {
                    Rc::increment_strong_count(ptr);
                    Rc::from_raw(ptr)
                };
                commit_number_edit(&shared, WidgetId(uidsubclass as u64));
            }
            LRESULT(0)
        }
        // Swallow the matching WM_CHAR so the edit doesn't beep on Enter.
        WM_CHAR if wparam.0 == '\r' as usize => LRESULT(0),
        WM_NCDESTROY => {
            // SAFETY: uninstall ourselves and release the Rc taken at
            // install time, then let the chain see WM_NCDESTROY.
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(number_edit_proc), uidsubclass);
                if dwrefdata != 0 {
                    drop(Rc::from_raw(dwrefdata as *const Shared));
                }
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
        }
        // SAFETY: standard forwarding along the subclass chain.
        _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
    }
}
