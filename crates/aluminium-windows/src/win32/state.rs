//! Controller state: per-window and per-widget bookkeeping, and the
//! `Shared` controller every window procedure reaches.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use aluminium_core::protocol::{
    Event, ImageFit, NativeParent, Rect, Rgba, Size, TextAlign, WidgetId, WidgetKind, WindowId,
};
use aluminium_core::{AluError, UiCore};

use crate::skipped::SkippedWidgets;

use windows::Win32::Foundation::{HINSTANCE, HWND};
use windows::Win32::Graphics::Gdi::{DeleteObject, HBITMAP, HBRUSH, HFONT};
use windows::Win32::Graphics::Imaging::IWICImagingFactory;

use super::images::CachedImage;
use crate::logic::WheelAccumulator;

// ---------------------------------------------------------------------------
// Controller state
// ---------------------------------------------------------------------------

/// Per-window bookkeeping.
pub(super) struct WindowData {
    pub(super) hwnd: HWND,
    /// Minimum content size, logical points (enforced in WM_GETMINMAXINFO).
    pub(super) min_width: f32,
    pub(super) min_height: f32,
    /// The window's current DPI (updated on WM_DPICHANGED).
    pub(super) dpi: u32,
    /// The descendant that had keyboard focus when the window was last
    /// deactivated; focus returns to it on reactivation.
    pub(super) last_focus: HWND,
}

/// Extra bookkeeping for `Scroll` widgets.
pub(super) struct ScrollData {
    /// Current vertical scroll offset in device pixels.
    pub(super) offset_px: i32,
    /// Scrollable content extent, logical points.
    pub(super) content: Size,
    /// Sub-pixel wheel scrolling carried between wheel messages.
    pub(super) wheel: WheelAccumulator,
}

/// Extra bookkeeping for `Image` widgets.
pub(super) struct ImageData {
    /// Image file path (empty until the `Source` prop arrives).
    pub(super) source: String,
    pub(super) fit: ImageFit,
    /// The DIB currently set on the STATIC (owned by us), null when empty.
    pub(super) hbitmap: HBITMAP,
    /// Pixel size `hbitmap` was rendered at; a SetFrame that changes it
    /// (including via a DPI switch) triggers a re-render.
    pub(super) size_px: (i32, i32),
}

/// Extra bookkeeping for `RadioGroup` widgets.
pub(super) struct RadioData {
    pub(super) items: Vec<String>,
    /// Current selection; always kept in range by the contract's silent
    /// clamping (0 while the group has no items yet).
    pub(super) selected: usize,
    /// Mirrors the last `Enabled` prop so rows rebuilt by an `Items`
    /// application start in the right state.
    pub(super) enabled: bool,
    /// One owner-managed `BS_RADIOBUTTON` child per item, in item order,
    /// inside the group container (`WidgetData.hwnd`).
    pub(super) buttons: Vec<HWND>,
}

/// Extra bookkeeping for `NumberInput` widgets.
pub(super) struct NumberData {
    /// The `msctls_updown32` aligned into the EDIT's (`WidgetData.hwnd`)
    /// right edge.
    pub(super) updown: HWND,
    /// Arrow-click increment (protocol default 1.0).
    pub(super) step: f64,
}

/// Per-widget bookkeeping. Frames are kept in logical points so they can be
/// re-converted when the DPI changes.
pub(super) struct WidgetData {
    pub(super) hwnd: HWND,
    pub(super) kind: WidgetKind,
    pub(super) parent: NativeParent,
    /// Owning top-level window (DPI source), even for scroll children.
    pub(super) window: WindowId,
    pub(super) frame: Rect,
    pub(super) font_size: f32,
    pub(super) bold: bool,
    pub(super) color: Option<Rgba>,
    pub(super) align: TextAlign,
    pub(super) wrap: bool,
    /// Slider/progress range/value (protocol units).
    pub(super) min: f64,
    pub(super) max: f64,
    pub(super) value: f64,
    /// ProgressBar marquee mode (`Value` is parked while it is on).
    pub(super) indeterminate: bool,
    pub(super) scroll: Option<ScrollData>,
    pub(super) image: Option<ImageData>,
    pub(super) radio: Option<RadioData>,
    pub(super) number: Option<NumberData>,
    /// A Surface's applied background, as given (alpha included).
    pub(super) background: Option<Rgba>,
    /// A Surface's opaque paint colour (its background composited over its
    /// parent's) and a brush of it, which also paints the backgrounds of
    /// the controls inside it (`WM_CTLCOLOR*`). The brush is owned; null
    /// while the surface paints the default window colour.
    pub(super) surface_fill: Option<Rgba>,
    pub(super) surface_brush: HBRUSH,
    /// A Surface's client size in pixels as of its last `WM_SIZE`, so a
    /// resize can invalidate where the border used to be.
    pub(super) surface_px: (i32, i32),
    pub(super) border_color: Option<Rgba>,
    pub(super) border_width: f32,
}

/// Fonts keyed by (size in points as `f32` bits, bold, dpi), each with its
/// line height (`tmHeight`) in pixels.
pub(super) type FontCache = HashMap<(u32, bool, u32), (HFONT, i32)>;

/// Mutable maps behind the shared controller.
pub(super) struct State {
    pub(super) windows: HashMap<u32, WindowData>,
    /// HWND -> WindowId reverse lookup.
    pub(super) window_ids: HashMap<isize, WindowId>,
    pub(super) widgets: HashMap<u64, WidgetData>,
    /// HWND -> WidgetId reverse lookup.
    pub(super) widget_ids: HashMap<isize, WidgetId>,
    /// Control fonts cached by (size bits, bold, dpi), each with its line
    /// height (`tmHeight`) in pixels.
    pub(super) fonts: FontCache,
    /// UI font face name (NUL-terminated, from NONCLIENTMETRICSW).
    pub(super) face: [u16; 32],
    pub(super) timers: HashMap<u64, HWND>,
    pub(super) timer_hwnd: HWND,
    /// Widgets that were not created natively (unknown `NativeParent`);
    /// mutations addressed to them are dropped in `apply_batch`.
    pub(super) skipped: SkippedWidgets,
    /// Widgets whose frame changed in the batch being applied. Their native
    /// windows move together in one `BeginDeferWindowPos` pass per parent
    /// when the batch ends (`frames::flush_frames`).
    pub(super) pending_frames: Vec<WidgetId>,
}

impl Drop for State {
    fn drop(&mut self) {
        for (font, _) in self.fonts.values() {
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
/// `run` owns one strong `Rc`; each top-level window and `Scroll`,
/// `RadioGroup` or `Surface` container stashes another in `GWLP_USERDATA`, and each
/// single-line `EDIT` subclass holds one in its `dwRefData`. Everything
/// runs on the one UI thread.
pub(super) struct Shared {
    /// Unique among this process's sessions; tags the `WM_QUIT` this
    /// session posts (`procs::post_own_quit`), so a loop can tell its own
    /// quit request from another session's or the host's.
    pub(super) id: u32,
    pub(super) core: UiCore,
    pub(super) hinstance: HINSTANCE,
    pub(super) state: RefCell<State>,
    /// Non-zero while a programmatic `SetWindowTextW` is in flight, so the
    /// synchronous `EN_CHANGE` echo is not reported back to the core.
    pub(super) suppress: Cell<u32>,
    /// True while an event is being handled / a batch applied; events raised
    /// re-entrantly during that time are queued in `pending`.
    pub(super) dispatching: Cell<bool>,
    pub(super) pending: RefCell<VecDeque<Event>>,
    /// Windows whose DPI changed while the core was busy (`dispatching`):
    /// their measurement invalidation runs from `dispatch::pump`, in turn
    /// with `pending`, once the core is free.
    pub(super) pending_scale: RefCell<VecDeque<WindowId>>,
    /// Windows created by the batch currently being applied. They are
    /// created hidden and shown only after the whole batch (including their
    /// first layout) has been applied — for every batch, not just `init`.
    pub(super) pending_show: RefCell<Vec<WindowId>>,
    pub(super) quit: Cell<bool>,
    /// The first panic caught in one of this session's window or subclass
    /// procedures, until its loop (or the test driver) takes it. Per
    /// session, so another session on the thread neither consumes it nor
    /// stops for it.
    pub(super) panic: RefCell<Option<String>>,
    /// A `WM_QUIT` this session posted that no loop has retrieved yet.
    pub(super) quit_posted: Cell<bool>,
    /// First fatal error hit inside the message loop; returned by `run`.
    pub(super) error: RefCell<Option<AluError>>,
    /// WIC factory for `Image` decoding, created on first use (COM is
    /// initialized then too — nothing else here needs it).
    pub(super) wic: RefCell<Option<IWICImagingFactory>>,
    /// Decoded images by path, shared by every `Image` showing that file
    /// and reused when a frame changes size (`images.rs`).
    pub(super) images: RefCell<HashMap<String, CachedImage>>,
    /// The DPI the text measurer measures at, shared with it: the DPI of the
    /// most recently created or rescaled window.
    pub(super) measure_dpi: Rc<Cell<u32>>,
    /// When `Some`, every event delivered to the core is recorded here (the
    /// test driver reads it).
    pub(super) event_log: RefCell<Option<Vec<Event>>>,
}
