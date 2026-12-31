//! Controller state: per-window and per-widget bookkeeping, and the
//! `Shared` controller every window procedure reaches.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::rc::Rc;

use aluminium_core::protocol::{
    AccessibilityRange, AccessibilityRole, Appearance, ButtonRole, ButtonStyle, ColorValue,
    CursorKind, Event, Figures, FontFamily, ImageFit, ModalToolbar, NativeParent, PointerButton,
    PointerMask, Rect, Rgba, Shortcut, Size, TextAlign, Truncation, WidgetId, WidgetKind,
    WindowActivation, WindowAppearance, WindowId, WindowInsets, WindowStyle,
};
use aluminium_core::{AluError, UiCore};

use crate::skipped::SkippedWidgets;

use windows::Win32::Foundation::{HINSTANCE, HWND};
use windows::Win32::Graphics::Gdi::{DeleteObject, HBITMAP, HBRUSH};
use windows::Win32::Graphics::Imaging::IWICImagingFactory;
use windows::Win32::UI::Accessibility::IAccPropServices;

use super::appearance::Palette;
use super::dialogs::PendingDialog;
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
    /// The window's tooltip control (`tooltip.rs`), created on first use;
    /// null until then.
    pub(super) tooltip: HWND,
    /// The requested appearance (`CreateWindow`, then `SetWindowAppearance`).
    pub(super) appearance: WindowAppearance,
    /// The effective appearance last reported; `None` before the first.
    pub(super) reported_appearance: Option<Appearance>,
    /// How the window paints (`appearance.rs`).
    pub(super) palette: Palette,
    /// The title bar style (`CreateWindow`; `chrome.rs`).
    pub(super) style: WindowStyle,
    /// The insets last reported with `WindowInsetsChanged`; `None` before
    /// the first report (`chrome.rs`).
    pub(super) insets: Option<WindowInsets>,
    /// The custom title band's caption buttons (`chrome.rs`).
    pub(super) caption_buttons: super::chrome::CaptionButtons,
    /// The caption window over the band's trailing edge (`chrome.rs`);
    /// null until a custom band needs it.
    pub(super) caption: HWND,
    /// The subtitle (`CreateWindow`, `SetWindowSubtitle`), drawn after the
    /// title in a custom title band (`chrome.rs`).
    pub(super) subtitle: String,
    /// The toolbar's command bar (`SetToolbar`; `command_bar.rs`).
    pub(super) bar: Option<super::command_bar::CommandBar>,
    /// The drawn menu bar's strip of titles (`drawn_menu_bar.rs`).
    pub(super) strip: Option<super::drawn_menu_bar::Strip>,
    /// What the user may do to the window (`CreateWindow`'s `controls`):
    /// its style bits, the system menu's Close and the `WM_SYSCOMMAND`s it
    /// takes (`procs.rs`).
    pub(super) controls: aluminium_core::protocol::WindowControls,
    /// Where it opened (`CreateWindow`'s `placement`) and the window that
    /// chose its display, for placing it again when the command bar
    /// changes its height before it is shown (`command_bar.rs`).
    pub(super) placement: (aluminium_core::protocol::WindowPlacement, HWND),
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
    /// The colour `hbitmap` was composed over: what lies behind changing
    /// (a card's fill) triggers a re-render too.
    pub(super) behind: Option<aluminium_core::protocol::Rgba>,
    /// A symbol name (`Prop::Symbol`), drawn in place of a file.
    pub(super) symbol: Option<String>,
    /// The symbol's colour (`Prop::ImageTint`); the label colour if unset.
    pub(super) tint: Option<aluminium_core::protocol::ColorValue>,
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
    /// The core's chrome around a text editor (`Prop::FieldChrome`): it
    /// draws Fluent's bottom stroke (`field_frame.rs`), and its editor's
    /// window stays inside its border (`frames.rs`).
    pub(super) field_chrome: bool,
    /// A scroll view's or text area's drawn overlay scroll bar
    /// (`overlay_scroll.rs`), made when its content first overflows.
    pub(super) indicator: HWND,
    /// `ScrollBars::Classic`: a scroll view or text area with the themed
    /// `WS_VSCROLL` bar (and, for a scroll view, its gutter) in place of
    /// the overlay one.
    pub(super) classic_bars: bool,
    /// The presentation asked for (`Prop::ScrollBars`, unknown as `Auto`):
    /// a text area keeps the one it was created with.
    pub(super) scroll_bars: aluminium_core::protocol::ScrollBars,
    /// `Prop::TextTabKey`: what Tab does in a text area.
    pub(super) tab_key: aluminium_core::protocol::TextTabKey,
    pub(super) kind: WidgetKind,
    pub(super) parent: NativeParent,
    /// Owning top-level window (DPI source), even for scroll children.
    pub(super) window: WindowId,
    pub(super) frame: Rect,
    pub(super) font_size: f32,
    /// Numeric font weight (400 regular, 700 bold).
    pub(super) weight: u16,
    /// `Prop::FontFamily`: a registered family draws in its own face
    /// (`fonts.rs`); the others in the UI face.
    pub(super) family: FontFamily,
    /// `Prop::Figures`: tabular selects a registered family's Tnum face.
    pub(super) figures: Figures,
    pub(super) color: Option<Rgba>,
    pub(super) align: TextAlign,
    pub(super) wrap: bool,
    /// Slider/progress range/value (protocol units).
    pub(super) min: f64,
    pub(super) max: f64,
    pub(super) value: f64,
    /// A Slider's `Prop::Step`; 0: every value (`procs.rs`, `WM_HSCROLL`).
    pub(super) slider_step: f64,
    /// A Select's chosen item, for a choice that is refused (`procs.rs`);
    /// -1 for none.
    pub(super) selection: isize,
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
    /// `TextColor`, `Background` and `BorderColor` as given, re-resolved
    /// when the window's appearance changes (`color`, `background` and
    /// `border_color` hold the resolved values).
    pub(super) color_value: Option<ColorValue>,
    pub(super) background_value: Option<ColorValue>,
    pub(super) border_value: Option<ColorValue>,
    /// The last `Hidden` applied.
    pub(super) hidden: bool,
    /// A Surface behind its overlapping later siblings (`Prop::Backdrop`):
    /// kept at the bottom of its siblings' z-order (`order.rs`).
    pub(super) backdrop: bool,
    /// The tooltip text; empty when the widget has none.
    pub(super) tooltip: String,
    /// A Button's `ButtonRole` and `KeyEquivalent`.
    pub(super) button_role: ButtonRole,
    /// A Button's `ButtonStyle`, which `button.rs` draws.
    pub(super) button_style: ButtonStyle,
    /// A surface's `Prop::Modal`: while it is shown, keyboard dispatch
    /// considers only its subtree (`keyboard.rs`).
    pub(super) modal: bool,
    /// What the command bar does behind it (`Prop::ModalToolbar`).
    pub(super) modal_toolbar: ModalToolbar,
    pub(super) key_equivalent: Option<Shortcut>,
    /// A Label's text policy.
    pub(super) truncation: Truncation,
    pub(super) line_limit: u32,
    /// `Prop::LineHeight`: a multiple of the natural line height.
    pub(super) line_height: Option<f32>,
    /// What the label last painted when it paints itself (a final
    /// ellipsis under a line limit; `label_paint.rs`), else `None`.
    pub(super) rendered: Option<super::label_paint::RenderedLabel>,
    /// A Surface's interaction props.
    pub(super) focusable: bool,
    pub(super) clickable: bool,
    pub(super) hoverable: bool,
    /// The app gave the widget a context menu (`Prop::ContextMenu`).
    pub(super) context_menu: bool,
    /// The pointer events a surface or shape reports (`pointer.rs`).
    pub(super) pointer_mask: PointerMask,
    /// The cursor over the widget (`Prop::Cursor`); `None` until set.
    pub(super) cursor: Option<CursorKind>,
    /// The button holding a pointer capture for the widget (`PRESS`),
    /// and the last position reported, logical points.
    pub(super) capture: Option<PointerButton>,
    pub(super) last_pointer: (f32, f32),
    /// The position of the last `WM_MOUSEMOVE`, reported or not, device
    /// pixels: Windows repeats the message for a pointer that did not move.
    pub(super) last_move: Option<(i32, i32)>,
    /// A Surface's corner radii, shadow and opacity, and a Shape's
    /// drawing props (`draw.rs`).
    pub(super) radii: aluminium_core::protocol::CornerRadii,
    pub(super) shadow: Option<aluminium_core::protocol::Shadow>,
    pub(super) opacity: f32,
    pub(super) shape: Option<Box<super::draw::ShapeData>>,
    /// The frame shown while a transaction animates it (`transactions.rs`);
    /// `frame` is already the final one.
    pub(super) presented: Option<Rect>,
    /// The widget has had a `SetFrame` (only those animate one).
    pub(super) framed: bool,
    /// Multi-click counting for the widget's presses.
    pub(super) clicks: crate::logic::ClickCounter,
    /// The pointer is over a hoverable surface (`HoverChanged` sent).
    pub(super) hovered: bool,
    /// A clickable surface saw the button go down and has the capture.
    pub(super) pressed: bool,
    /// The accessibility props as applied (`a11y.rs`).
    pub(super) a11y: A11yData,
    /// A text input's IME state: the input method has marked text, and a
    /// programmatic `Text` that arrived meanwhile (held, never applied).
    pub(super) composing: bool,
    pub(super) held_text: Option<String>,
    /// Whether the input method delivered a result string
    /// (`WM_IME_COMPOSITION` with `GCS_RESULTSTR`) during the current
    /// composition: at its end, a commit; without one, a cancel.
    pub(super) ime_result: bool,
    /// The input method has ended the marked text (a result string, or
    /// the composition string cleared by a cancel): the edit that follows
    /// is the final text, which the end reports, not a provisional one.
    pub(super) ime_ending: bool,
    /// The end of the composition is in `Shared::pending`: until the core
    /// hears it, a programmatic `Text` waits in `held_text`.
    pub(super) end_queued: bool,
    /// The same for a number the user committed: a programmatic `Value` that
    /// arrives before the core hears it is older news, and dropped.
    pub(super) value_queued: bool,
}

/// The accessibility props of one widget, as applied.
#[derive(Clone, Default, Debug, PartialEq)]
pub(super) struct A11yData {
    pub(super) label: String,
    pub(super) help: String,
    pub(super) identifier: String,
    pub(super) hidden: bool,
    pub(super) role: Option<AccessibilityRole>,
    /// `AccessibilitySelected` (any kind).
    pub(super) selected: bool,
    /// `AccessibilityRequired` (any kind).
    pub(super) required: bool,
    /// A themed control's state, carried by its outer surface's
    /// `Enabled`, `Checked`, `Value`, `Range`, `Items` and `Selected`.
    pub(super) themed: ThemedState,
}

/// A themed control's state as a surface carries it (`a11y.rs`).
#[derive(Clone, PartialEq, Debug)]
pub(super) struct ThemedState {
    pub(super) enabled: bool,
    pub(super) checked: bool,
    pub(super) value: Option<f64>,
    pub(super) range: Option<(f64, f64)>,
    /// `AccessibilityRange`: in the place of `value` and `range` while set,
    /// and what an assistive client can set.
    pub(super) adjustable: Option<Box<AccessibilityRange>>,
    pub(super) items: Vec<String>,
    pub(super) selected: usize,
    /// A group's value in words (a date picker's date).
    pub(super) text: String,
}

impl ThemedState {
    /// The value a range control reports.
    pub(super) fn current(&self) -> Option<f64> {
        self.adjustable.as_ref().map(|r| r.value).or(self.value)
    }

    /// Its least and greatest.
    pub(super) fn limits(&self) -> Option<(f64, f64)> {
        self.adjustable
            .as_ref()
            .map(|r| (r.min, r.max))
            .or(self.range)
    }

    /// The words an `AccessibilityRange` gives its value.
    pub(super) fn words(&self) -> Option<&str> {
        self.adjustable.as_ref()?.words()
    }
}

impl Default for ThemedState {
    fn default() -> Self {
        Self {
            enabled: true,
            checked: false,
            value: None,
            range: None,
            adjustable: None,
            items: Vec::new(),
            selected: 0,
            text: String::new(),
        }
    }
}

/// Mutable maps behind the shared controller.
pub(super) struct State {
    pub(super) windows: HashMap<u32, WindowData>,
    /// HWND -> WindowId reverse lookup.
    pub(super) window_ids: HashMap<isize, WindowId>,
    pub(super) widgets: HashMap<u64, WidgetData>,
    /// HWND -> WidgetId reverse lookup.
    pub(super) widget_ids: HashMap<isize, WidgetId>,
    /// The surfaces with `Prop::Modal`, shown or not.
    pub(super) modals: std::collections::HashSet<u64>,
    /// The controls' fonts, deleted when the state drops: any control that
    /// used them is destroyed by then.
    pub(super) fonts: super::fonts::FontCache,
    /// UI font face name (NUL-terminated, from NONCLIENTMETRICSW).
    pub(super) face: [u16; 32],
    pub(super) timers: HashMap<u64, HWND>,
    pub(super) timer_hwnd: HWND,
    /// The session's hidden top-level window, which receives the
    /// broadcasts a message-only window does not (`lifecycle.rs`); null if
    /// it could not be created.
    pub(super) broadcast_hwnd: HWND,
    /// Widgets that were not created natively (unknown `NativeParent`);
    /// mutations addressed to them are dropped in `apply_batch`.
    pub(super) skipped: SkippedWidgets,
    /// Widgets whose frame changed in the batch being applied. Their native
    /// windows move together in one `BeginDeferWindowPos` pass per parent
    /// when the batch ends (`frames::flush_frames`).
    pub(super) pending_frames: Vec<WidgetId>,
    /// The backdrop widgets (`Prop::Backdrop`) under each native parent,
    /// so placing a widget looks at its siblings' backdrops only rather
    /// than at every widget (`order::place`). Kept in step with
    /// `WidgetData::backdrop` by `set_backdrop` and `destroy_widget`.
    pub(super) backdrops: HashMap<NativeParent, BTreeSet<u64>>,
    /// `ScrollToVisible` requests of the batch being applied, revealed
    /// once its frames are flushed (`frames::scroll_to_visible`).
    pub(super) reveal: Vec<WidgetId>,
    /// Widgets that overlap earlier siblings, and so paint over them
    /// (`order::stack_overlaps`).
    pub(super) lifted: std::collections::HashSet<u64>,
    /// The parts of their windows that widgets leave to lifted siblings
    /// after them (their window regions' holes, in their own pixels).
    pub(super) cuts: HashMap<u64, Vec<(i32, i32, i32, i32)>>,
    /// The widgets under each native parent in document (core) order, kept
    /// by `order::place`; their z-order may differ once overlaps are
    /// lifted.
    pub(super) top_order: HashMap<NativeParent, Vec<WidgetId>>,
    /// Native parents whose children's geometry, visibility or order changed since
    /// overlaps were last stacked (`order::stack_overlaps`).
    pub(super) restack: std::collections::HashSet<NativeParent>,
    /// How many times a parent's overlaps were recomputed (for tests).
    pub(super) stack_passes: u64,
    /// Requests the backend refused, with the reason, each logged once
    /// (`chrome::note`).
    pub(super) notes: Vec<String>,
    /// Windows this session created and has since closed.
    pub(super) closed_windows: std::collections::HashSet<u32>,
    /// Owned brushes of the light and dark window colours and the dark
    /// control colour (`appearance.rs`).
    pub(super) light_face_brush: HBRUSH,
    pub(super) dark_face_brush: HBRUSH,
    pub(super) dark_control_brush: HBRUSH,
    /// Brushes of other colours controls lie on, by `COLORREF`
    /// (`behind::brush_behind`). Owned.
    pub(super) brushes: std::cell::RefCell<HashMap<u32, HBRUSH>>,
    /// The surfaces with a shadow under each native parent.
    pub(super) shadowed: HashMap<NativeParent, BTreeSet<u64>>,
    /// What the surfaces shown over other content cover (`behind.rs`).
    pub(super) snapshots: super::behind::Snapshots,
    /// What each drawn table paints behind its hosted cells, by table
    /// (`behind.rs`): written as its body paints.
    pub(super) cell_fills: HashMap<u64, CellFills>,
}

/// A table's fills under its hosted cells: its background, and over it
/// each drawn row's own background, by row id (a row not yet drawn has
/// only the table's).
#[derive(Clone, Default, PartialEq, Debug)]
pub(super) struct CellFills {
    pub(super) background: Option<Rgba>,
    pub(super) rows: HashMap<u64, Rgba>,
}

impl Drop for State {
    fn drop(&mut self) {
        for (_, brush) in self.brushes.borrow_mut().drain() {
            // SAFETY: as below.
            unsafe {
                let _ = DeleteObject(brush.into());
            }
        }
        for brush in [
            self.light_face_brush,
            self.dark_face_brush,
            self.dark_control_brush,
        ] {
            if !brush.0.is_null() {
                // SAFETY: owned brushes; every window that painted with
                // them is gone.
                unsafe {
                    let _ = DeleteObject(brush.into());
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
    pub(super) core: UiCore,
    pub(super) hinstance: HINSTANCE,
    pub(super) state: RefCell<State>,
    /// Non-zero while a programmatic `SetWindowTextW` is in flight, so the
    /// synchronous `EN_CHANGE` echo is not reported back to the core.
    pub(super) suppress: Cell<u32>,
    /// The widgets, and the windows of theirs, that a curve cut when they last
    /// painted (`clipping.rs`).
    pub(super) cut: RefCell<std::collections::HashSet<(u64, isize)>>,
    /// Windows are being printed into a snapshot (`behind.rs`).
    pub(super) printing: Cell<bool>,
    /// True while an event is being handled / a batch applied; events raised
    /// re-entrantly during that time are queued in `pending`.
    pub(super) dispatching: Cell<bool>,
    /// Above zero while a field handles `WM_KILLFOCUS`
    /// ([`Leaving`](super::dispatch::Leaving)): events only go to `pending`.
    pub(super) leaving: Cell<u32>,
    /// The events to deliver, each with when it was queued.
    pub(super) pending: RefCell<VecDeque<(super::set_aside::Began, Event)>>,
    /// Windows created by the batch currently being applied. They are
    /// created hidden and shown only after the whole batch (including their
    /// first layout) has been applied — for every batch, not just `init`.
    pub(super) pending_show: RefCell<Vec<(WindowId, WindowActivation)>>,
    pub(super) quit: Cell<bool>,
    /// The test driver holds the core's timers (`hold_timers`): what they
    /// tick meanwhile is dropped.
    pub(super) timers_held: Cell<bool>,
    /// The first panic caught in one of this session's window or subclass
    /// procedures, until its loop (or the test driver) takes it. Per
    /// session, so another session on the thread neither consumes it nor
    /// stops for it.
    pub(super) panic: RefCell<Option<String>>,
    /// First fatal error hit inside the message loop; returned by `run`.
    pub(super) error: RefCell<Option<AluError>>,
    /// WIC factory for `Image` decoding, created on first use (COM is
    /// initialized then too — nothing else here needs it).
    pub(super) wic: RefCell<Option<IWICImagingFactory>>,
    /// Decoded images by path, shared by every `Image` showing that file
    /// and reused when a frame changes size (`images.rs`).
    pub(super) images: RefCell<HashMap<String, CachedImage>>,
    /// The batch's transaction and the running animations.
    pub(super) transactions: RefCell<super::transactions::Transactions>,
    /// Direct2D, created on first use (`draw.rs`).
    pub(super) d2d: RefCell<Option<super::draw::D2d>>,
    /// The DPI the text measurer measures at, shared with it: the DPI of the
    /// most recently created or rescaled window.
    pub(super) measure_dpi: Rc<Cell<u32>>,
    /// When `Some`, every event delivered to the core is recorded here (the
    /// test driver reads it).
    pub(super) event_log: RefCell<Option<Vec<Event>>>,
    /// The batch's last `Focus` request, applied once the batch is done
    /// (`focus.rs`).
    pub(super) focus_request: Cell<Option<WidgetId>>,
    /// `FocusWindow` requests of the batch being applied, for
    /// [`apply_window_focus_requests`](super::focus::apply_window_focus_requests).
    pub(super) window_focus_requests: RefCell<Vec<WindowId>>,
    /// The widget last reported focused with `FocusChanged` (`focus.rs`).
    pub(super) reported_focus: Cell<Option<WidgetId>>,
    /// What had the focus behind the modal surfaces shown (`set_aside.rs`).
    pub(super) set_aside: RefCell<Vec<super::set_aside::SetAside>>,
    /// The modal surfaces that came (`set_aside.rs`).
    pub(super) came: super::set_aside::Came,
    /// The widget whose press the app did not hear of, as a dialog came over
    /// it first: nor does it hear that the press is taken away.
    pub(super) unheard_press: Cell<Option<WidgetId>>,
    /// The window with the focus that `set_aside::keep_in_reach` found in
    /// order, until the next batch.
    pub(super) focus_seen: Cell<Option<isize>>,
    /// Where the focused list shows its focus visual (`list_focus.rs`).
    pub(super) list_focus: Cell<Option<super::list_focus::ListFocus>>,
    /// The window of a checkbox's, switch's or radio button's focus ring, while
    /// one shows.
    pub(super) ring_window: RefCell<Option<super::ring_window::Shown>>,
    /// The strips of hosted cells' windows that the ring of their row needs
    /// (`list_focus::set_host_strips`), by widget.
    pub(super) host_strips: RefCell<HashMap<u64, Vec<super::list_focus::Px>>>,
    /// What the curves they lie in cut from the windows of the editors
    /// (`clipping::cut_editors`), by widget and window.
    pub(super) curves: RefCell<HashMap<(u64, isize), Vec<super::list_focus::Px>>>,
    /// The focus ring last painted from a theme (`draw::Ring::of`).
    pub(super) last_ring: Cell<Option<(WidgetId, super::draw::Ring)>>,
    /// A pointer press is being delivered (`focus::PointerPress`): the
    /// focus it moves is not revealed (R5-W1).
    pub(super) pointer_press: Cell<bool>,
    /// The size of the font the core measures text with when a widget sets
    /// none: the installed metrics' body font. Widgets start with it.
    pub(super) body_size: f32,
    /// The accessibility annotation service, created on first use
    /// (`a11y.rs`).
    pub(super) acc_props: RefCell<Option<IAccPropServices>>,
    /// COM, initialized for the session's long-lived interfaces (`wic`,
    /// `acc_props`) on first use and uninitialized after they are released
    /// when the session ends.
    pub(super) com: RefCell<Option<super::util::ComGuard>>,
    /// The system appearance the test driver stands in for the setting
    /// (`appearance.rs`); `None` reads the system's.
    pub(super) system_override: Cell<Option<Appearance>>,
    /// `ShowFileDialog` requests waiting for the loop (`dialogs.rs`).
    pub(super) pending_dialogs: RefCell<VecDeque<PendingDialog>>,
    /// A file dialog is open: later requests wait in `pending_dialogs`
    /// until it closes, so dialogs open one at a time and complete in
    /// request order.
    pub(super) showing_dialog: Cell<bool>,
    /// Test driver sessions only: the answers armed for the next file
    /// dialogs, in order (`None` cancels). Each dialog takes the next one,
    /// or a cancel when none is armed, and a helper thread gives it
    /// through the dialog's own controls.
    pub(super) dialog_responses: RefCell<Option<VecDeque<Option<Vec<std::path::PathBuf>>>>>,
    /// The menu bar and context menus (`menus.rs`).
    pub(super) menus: RefCell<super::menus::MenuState>,
    /// The menu drawn by the backend that is open (`drawn_menu.rs`).
    pub(super) drawn_menus: RefCell<super::drawn_menu::DrawnMenus>,
    /// Test driver sessions only: the answers armed for the next context
    /// menus, in order. A menu that opens with none armed is dismissed.
    pub(super) context_responses: RefCell<Option<VecDeque<super::menus::ArmedMenu>>>,
    /// Test driver sessions only: the items armed for the next command bar
    /// overflow menus, in order, by title (`None` dismisses). A menu that
    /// opens with none armed is dismissed.
    pub(super) bar_menu_responses: RefCell<Option<super::command_bar::OverflowAnswers>>,
    /// Alerts waiting or on screen (`alerts.rs`).
    pub(super) alerts: RefCell<super::alerts::AlertState>,
    /// Test driver sessions only: the buttons armed for the next alerts,
    /// in order (`None` dismisses). An alert that opens with none armed is
    /// dismissed.
    pub(super) alert_responses: RefCell<Option<VecDeque<super::alerts::ArmedAlert>>>,
    /// The environment last reported (`environment.rs`), and a test
    /// driver's stand-in for the system's.
    pub(super) environment: Cell<aluminium_core::protocol::Environment>,
    pub(super) environment_override: Cell<Option<aluminium_core::protocol::Environment>>,
    /// The Appliance kinds: web views, log views, tray icons and the app
    /// services (`appliance.rs`).
    pub(super) appliance: super::appliance::Appliance,
    /// The tables (`table/`).
    pub(super) tables: RefCell<super::table::Tables>,
    /// The cell grids (`cell_grid/`).
    pub(super) cell_grids: RefCell<super::cell_grid::Grids>,
}

impl WidgetData {
    /// A calendar's day keeps the keyboard while it cannot be chosen, so
    /// the arrows pass through it; every other disabled surface is
    /// disabled natively and takes no focus.
    pub(super) fn reachable_disabled(&self) -> bool {
        self.kind == WidgetKind::Surface
            && self.focusable
            && self.a11y.role == Some(AccessibilityRole::Cell)
    }
}
