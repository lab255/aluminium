//! Platform metrics (`PlatformMetrics`) measured from real Win32 controls.
//!
//! When a session starts, the body font is read from the system message
//! font (`lfMessageFont`). Hidden sample controls in that font are then
//! asked for their natural size: `BCM_GETIDEALSIZE` for check boxes and
//! radio buttons, and the closed height and `COMBOBOXINFO` item rectangle
//! for a drop-down list. The control's chrome is that size minus
//! the sample text's extent, measured the way [`super::text::Win32Measurer`]
//! measures it. The results are converted to logical points at the DPI they
//! were measured at, so they hold on every monitor. A push button is drawn
//! by the backend, so its chrome is WinUI's (`button::CHROME`). Kinds this
//! file does not measure keep the core's [`DefaultMetrics`].

use std::ffi::c_void;

use aluminium_core::metrics::{ContentPlacement, ScrollMetrics};
use aluminium_core::protocol::{
    Appearance, ControlSize, Rgba, Size, SystemColor, TableLook, TableStyle, TextStyle, WidgetKind,
};
use aluminium_core::{ControlMetrics, DefaultMetrics, LayoutMetrics, PlatformMetrics};

use super::palette::{system_rgba, Palette};
use super::text::{create_font, text_metrics};
use crate::logic::{fluent_body, to_pt};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, DrawTextW, SelectObject, DT_CALCRECT, DT_NOPREFIX,
    HFONT,
};
use windows::Win32::UI::Controls::{
    GetComboBoxInfo, BCM_GETIDEALSIZE, COMBOBOXINFO, UDM_SETBUDDY, UDS_ALIGNRIGHT, UPDOWN_CLASSW,
    WC_BUTTON, WC_COMBOBOX, WC_EDIT, WC_STATIC,
};
use windows::Win32::UI::HiDpi::{GetSystemMetricsForDpi, SystemParametersInfoForDpi};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetWindowRect, SendMessageW, BS_AUTOCHECKBOX, BS_RADIOBUTTON,
    CBS_DROPDOWNLIST, NONCLIENTMETRICSW, SM_CYEDGE, SPI_GETNONCLIENTMETRICS,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WINDOW_EX_STYLE, WINDOW_STYLE, WM_SETFONT, WS_CHILD,
    WS_POPUP, WS_VSCROLL,
};

/// The text the sample controls carry. Its extent is subtracted from each
/// control's ideal size, so any text works; this one has an ascender and a
/// descender.
const SAMPLE: &str = "Sample";

/// The value a number field always has room for.
const NUMBER_SAMPLE: &str = "100";

/// The message font's em at the default text size: Segoe UI 9pt, a 12px em
/// at 96 DPI.
const STOCK_MESSAGE_EM: f32 = 12.0;

/// Fluent's standard control height (WinUI 3's `ControlHeight`, 32), in
/// logical points.
pub(crate) const FLUENT_CONTROL_HEIGHT: f32 = 32.0;

/// WinUI's drop-down chevron column, which a select's chrome is at least.
const SELECT_CHEVRON_AREA: f32 = 32.0;

/// Metrics measured once from the system font and real controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Win32Metrics {
    /// The body font size in logical points: Fluent's 14 at the stock
    /// message font (`body_font_size`).
    pub(crate) body: f32,
    /// Check box or radio row: glyph, gap and focus margin.
    pub(crate) check: Size,
    /// A Switch: the Fluent toggle's track with room for its focus visual
    /// (`switch.rs`).
    pub(crate) switch: Size,
    /// Drop-down list: borders, arrow button and item padding.
    pub(crate) select: Size,
    /// The least width of a number field, points: its spin buttons, its
    /// padding and [`NUMBER_SAMPLE`].
    pub(crate) number: f32,
    /// Text line height per point of font size, for edit heights at other
    /// font sizes.
    pub(crate) line_per_point: f32,
}

impl Win32Metrics {
    /// Measure at `dpi` with the message font `face`. Falls back to the
    /// core's defaults for anything that cannot be measured.
    pub(crate) fn measure(hinstance: HINSTANCE, face: &[u16; 32], dpi: u32) -> Self {
        let dpi = dpi.max(1);
        let body = body_font_size(dpi);
        let font = create_font(face, body, 400, dpi);
        let defaults = Self::defaults(body);
        if font.0.is_null() {
            return defaults;
        }
        let measured = Sampler::new(hinstance, font, dpi).map(|s| s.metrics(body, defaults));
        // SAFETY: the font is owned here and every control using it is gone.
        unsafe {
            let _ = DeleteObject(font.into());
        }
        measured.unwrap_or(defaults)
    }

    /// The core's defaults, at `body`.
    fn defaults(body: f32) -> Self {
        let d = |kind| DefaultMetrics.control_metrics(kind, ControlSize::Regular);
        let edit = d(WidgetKind::TextInput);
        Self {
            body,
            check: d(WidgetKind::Checkbox).chrome,
            switch: fluent_switch(),
            select: d(WidgetKind::Select).chrome,
            number: number_width(SPIN_WIDTH, 2.0 * body),
            line_per_point: edit.height_per_font_point,
        }
    }
}

impl PlatformMetrics for Win32Metrics {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        // Win32 controls come in one size (`control_sizes` is unsupported).
        let base = DefaultMetrics.control_metrics(kind, size);
        let chrome = |s: Size| ControlMetrics::chrome(s.width, s.height);
        // One line of body text, as the measurer gives it.
        let line = self.line_per_point * self.body;
        // Fluent's control height (WinUI 3's 32): push buttons, drop-downs,
        // text and number fields and sliders are drawn at it, the text
        // centred in it (R5-W3). The chrome is what the frame adds to the
        // line, so a text-measured control lands on 32 at the body size.
        let fluent = |m: ControlMetrics| {
            m.with_default_size(m.default_width, Some(FLUENT_CONTROL_HEIGHT))
                .with_text_inset(((FLUENT_CONTROL_HEIGHT - line) / 2.0).max(0.0))
                .with_content_placement(ContentPlacement::Center)
        };
        match kind {
            // A STATIC draws exactly the DrawTextW extent the measurer
            // returns; one pixel each side absorbs rounding between logical
            // points and pixels, so SS_ENDELLIPSIS never fires on text that
            // fits.
            WidgetKind::Label => ControlMetrics::chrome(2.0, 0.0),
            WidgetKind::Button => fluent(chrome(Size::new(
                super::button::CHROME.width,
                (FLUENT_CONTROL_HEIGHT - line).max(super::button::CHROME.height),
            ))),
            WidgetKind::Checkbox | WidgetKind::RadioGroup => chrome(self.check),
            // WinUI's drop-down reserves 32 for its chevron area (R5-W2);
            // the combobox's own arrow and borders measure less, and the
            // rest is room between the text and the arrow.
            WidgetKind::Select => fluent(chrome(Size::new(
                self.select.width.max(SELECT_CHEVRON_AREA),
                (FLUENT_CONTROL_HEIGHT - line).max(self.select.height),
            ))),
            WidgetKind::Switch => ControlMetrics::fixed(self.switch.width, self.switch.height),
            WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::NumberInput => {
                // A text field can be any width; a number needs its arrows
                // and a short value.
                let least = if kind == WidgetKind::NumberInput {
                    self.number
                } else {
                    0.0
                };
                // The EDIT centres its line in the field (`subclass.rs`).
                let width = base.default_width.unwrap_or(180.0);
                fluent(
                    ControlMetrics::fixed(width, FLUENT_CONTROL_HEIGHT)
                        .with_chrome(base.chrome.width, (FLUENT_CONTROL_HEIGHT - line).max(0.0))
                        .with_height_per_font_point(self.line_per_point)
                        .with_min_size(least, FLUENT_CONTROL_HEIGHT),
                )
            }
            // The trackbar centres its channel and thumb in the frame.
            WidgetKind::Slider => base
                .with_default_size(base.default_width, Some(FLUENT_CONTROL_HEIGHT))
                .with_min_size(
                    base.min_size.map_or(24.0, |s| s.width),
                    FLUENT_CONTROL_HEIGHT,
                ),
            _ => base,
        }
    }

    fn body_font(&self) -> TextStyle {
        TextStyle::new(self.body)
    }

    /// The drawn overlay scroll bar (`overlay_scroll.rs`): no gutter, and
    /// clear of texts and controls at its widest. A `ScrollBars::Classic`
    /// view has a gutter of its own (`scrollbar_inset`), and the core then
    /// leaves the clearance out.
    fn scroll_metrics(&self) -> ScrollMetrics {
        ScrollMetrics::OVERLAY.with_clearance(super::overlay_scroll::CLEARANCE)
    }

    /// A table's scroll indicator lies over the rows, and the focus ring of
    /// a row stops short of it: the columns end there too, or the ring runs
    /// into the last one's text. Also while the rows fit, so the columns do
    /// not move as rows come and go.
    fn table_inset(&self, _: TableStyle, _: Option<&TableLook>) -> f32 {
        super::overlay_scroll::CLEARANCE
    }

    fn calendar_locale(&self) -> aluminium_core::metrics::CalendarLocale {
        super::locale::current()
    }

    fn local_now(&self) -> aluminium_core::protocol::DateTime {
        super::locale::now().unwrap_or_else(|| DefaultMetrics.local_now())
    }

    /// Fluent's spacing (`LayoutMetrics::windows`), on every Windows host
    /// (the trait's default would follow the compile target). The values
    /// are logical points, so each monitor's DPI scales them like any
    /// frame.
    fn layout_metrics(&self) -> LayoutMetrics {
        LayoutMetrics::windows()
    }

    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        // The trait must be pure, so this ignores high contrast (a live
        // system setting); the backend resolves colours it paints itself
        // with the high-contrast palette.
        let palette = if appearance == Appearance::Dark {
            Palette::Dark
        } else {
            Palette::Light
        };
        system_rgba(color, palette)
    }
}

/// The body font size at `dpi`, in logical points: Fluent's 14, scaled by
/// how far the user's message font is from the stock 9pt, so a larger
/// system text size still enlarges it.
pub(super) fn body_font_size(dpi: u32) -> f32 {
    fluent_body(message_em(dpi))
}

/// The message font's em at `dpi`, in logical points.
fn message_em(dpi: u32) -> f32 {
    let mut ncm = NONCLIENTMETRICSW {
        cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    // SAFETY: ncm.cbSize is set and ncm is valid for writes of its own size.
    let ok = unsafe {
        SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            ncm.cbSize,
            Some(&mut ncm as *mut NONCLIENTMETRICSW as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0).0,
            dpi,
        )
    };
    let height = ncm.lfMessageFont.lfHeight;
    if ok.is_err() || height == 0 {
        return STOCK_MESSAGE_EM;
    }
    // A negative lfHeight is the em height; a positive one is the cell
    // height, which includes internal leading. Either way it is in pixels
    // at `dpi`.
    to_pt(height.abs(), dpi)
}

/// Hidden sample controls under a hidden popup, destroyed on drop.
struct Sampler {
    parent: HWND,
    hinstance: HINSTANCE,
    font: HFONT,
    dpi: u32,
}

impl Sampler {
    fn new(hinstance: HINSTANCE, font: HFONT, dpi: u32) -> Option<Self> {
        // SAFETY: STATIC is a system class; the window is never shown and
        // is destroyed by Drop.
        let parent = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                WC_STATIC,
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                400,
                400,
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .ok()?;
        Some(Self {
            parent,
            hinstance,
            font,
            dpi,
        })
    }

    /// A hidden child of `class` with `style` and the sample text.
    fn control(&self, class: PCWSTR, style: u32, text: PCWSTR, height: i32) -> Option<HWND> {
        // SAFETY: parent is live; the child dies with it.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                text,
                WS_CHILD | WINDOW_STYLE(style),
                0,
                0,
                200,
                height,
                Some(self.parent),
                None,
                Some(self.hinstance),
                None,
            )
        }
        .ok()?;
        // SAFETY: the font outlives the control (Win32Metrics::measure).
        unsafe {
            SendMessageW(
                hwnd,
                WM_SETFONT,
                Some(WPARAM(self.font.0 as usize)),
                Some(LPARAM(0)),
            );
        }
        Some(hwnd)
    }

    /// `BCM_GETIDEALSIZE` of a button-class control, in pixels.
    fn ideal(&self, style: u32, text: PCWSTR) -> Option<SIZE> {
        let hwnd = self.control(WC_BUTTON, style, text, 30)?;
        let mut size = SIZE::default();
        // SAFETY: size is valid for writes; cx = 0 asks for a one-line fit.
        let ok = unsafe {
            SendMessageW(
                hwnd,
                BCM_GETIDEALSIZE,
                None,
                Some(LPARAM(&mut size as *mut SIZE as isize)),
            )
        };
        (ok.0 != 0 && size.cx > 0 && size.cy > 0).then_some(size)
    }

    /// The sample text's extent, in pixels.
    fn text_extent(&self) -> Option<SIZE> {
        self.extent_of(SAMPLE)
    }

    /// The least width of a number field, points: its spin buttons measured
    /// on a real one.
    fn number_width(&self) -> Option<f32> {
        let field = self.control(WC_EDIT, 0, PCWSTR::null(), 30)?;
        let buttons = self.control(UPDOWN_CLASSW, UDS_ALIGNRIGHT, PCWSTR::null(), 0)?;
        let mut rect = RECT::default();
        // SAFETY: live windows of this thread; rect is valid for writes.
        unsafe {
            SendMessageW(buttons, UDM_SETBUDDY, Some(WPARAM(field.0 as usize)), None);
            GetWindowRect(buttons, &mut rect).ok()?;
        }
        let digits = self.extent_of(NUMBER_SAMPLE)?.cx;
        let width = |px: i32| to_pt(px, self.dpi);
        (rect.right > rect.left).then(|| number_width(width(rect.right - rect.left), width(digits)))
    }

    /// `text`'s extent in the font, in pixels.
    fn extent_of(&self, text: &str) -> Option<SIZE> {
        // SAFETY: a memory DC, released below; the previous font restored.
        unsafe {
            let hdc = CreateCompatibleDC(None);
            if hdc.0.is_null() {
                return None;
            }
            let prev = SelectObject(hdc, self.font.into());
            let mut buf: Vec<u16> = text.encode_utf16().collect();
            let mut rect = RECT::default();
            let ok = DrawTextW(hdc, &mut buf, &mut rect, DT_CALCRECT | DT_NOPREFIX) != 0;
            SelectObject(hdc, prev);
            let line = text_metrics(hdc, self.font).map(|tm| tm.tmHeight);
            let _ = DeleteDC(hdc);
            let height = line
                .unwrap_or(rect.bottom - rect.top)
                .max(rect.bottom - rect.top);
            ok.then_some(SIZE {
                cx: rect.right - rect.left,
                cy: height,
            })
        }
    }

    /// Chrome (`ideal - text`) in logical points, never negative.
    fn chrome(&self, ideal: SIZE, text: SIZE) -> Size {
        Size::new(
            to_pt((ideal.cx - text.cx).max(0), self.dpi),
            to_pt((ideal.cy - text.cy).max(0), self.dpi),
        )
    }

    fn metrics(&self, body: f32, defaults: Win32Metrics) -> Win32Metrics {
        let Some(text) = self.text_extent() else {
            return defaults;
        };
        let sample = w!("Sample");
        let checkbox = self.ideal(BS_AUTOCHECKBOX as u32, sample);
        let radio = self.ideal(BS_RADIOBUTTON as u32, sample);
        // A check box and a radio button share one chrome (RadioGroup rows
        // use it per row); take the larger so neither clips.
        let check = match (checkbox, radio) {
            (Some(c), Some(r)) => {
                let (c, r) = (self.chrome(c, text), self.chrome(r, text));
                Size::new(c.width.max(r.width), c.height.max(r.height))
            }
            (Some(one), None) | (None, Some(one)) => self.chrome(one, text),
            (None, None) => defaults.check,
        };
        let switch = fluent_switch();
        let select = self.select_chrome(text).unwrap_or(defaults.select);
        let line = to_pt(text.cy, self.dpi);
        Win32Metrics {
            body,
            check,
            switch,
            select,
            number: self.number_width().unwrap_or(defaults.number),
            line_per_point: if body > 0.0 {
                line / body
            } else {
                defaults.line_per_point
            },
        }
    }

    /// A drop-down list's closed size around its item text.
    fn select_chrome(&self, text: SIZE) -> Option<Size> {
        let hwnd = self.control(
            WC_COMBOBOX,
            CBS_DROPDOWNLIST as u32 | WS_VSCROLL.0,
            PCWSTR::null(),
            200,
        )?;
        let mut info = COMBOBOXINFO {
            cbSize: std::mem::size_of::<COMBOBOXINFO>() as u32,
            ..Default::default()
        };
        let mut rect = RECT::default();
        // SAFETY: both out-params are valid for writes; hwnd is live.
        unsafe {
            GetComboBoxInfo(hwnd, &mut info).ok()?;
            GetWindowRect(hwnd, &mut rect).ok()?;
        }
        // The closed height ignores the 200px requested (that is the
        // drop-down list's height).
        let height = rect.bottom - rect.top;
        let width = rect.right - rect.left;
        let item = info.rcItem.right - info.rcItem.left;
        if height <= 0 || item <= 0 {
            return None;
        }
        // Everything but the item rectangle is chrome; the item itself pads
        // its text by the 3D edge on each side.
        // SAFETY: plain metric query.
        let edge = unsafe { GetSystemMetricsForDpi(SM_CYEDGE, self.dpi) };
        let ideal = SIZE {
            cx: width - item + text.cx + 2 * edge,
            cy: height,
        };
        Some(self.chrome(ideal, text))
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        // SAFETY: the popup was created by Sampler::new; children go too.
        unsafe {
            let _ = DestroyWindow(self.parent);
        }
    }
}

/// The up-down's width at 100% if it cannot be measured, points.
const SPIN_WIDTH: f32 = 17.0;

/// A number field's width round `digits` points of text and `buttons` of
/// spin buttons, points: its frame and its text's padding on each side.
fn number_width(buttons: f32, digits: f32) -> f32 {
    let (left, right) = super::field_frame::LINE_PADDING;
    (2.0 + left + digits + right + buttons).ceil()
}

/// A Fluent toggle switch's size, the focus visual's room included.
fn fluent_switch() -> Size {
    use super::draw::{TOGGLE_MARGIN, TOGGLE_TRACK, TOGGLE_WIDTH};
    Size::new(TOGGLE_WIDTH, TOGGLE_TRACK.1 + 2.0 * TOGGLE_MARGIN)
}
