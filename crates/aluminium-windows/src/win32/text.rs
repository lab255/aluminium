//! Fonts and text measurement.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;

use aluminium_core::protocol::{CellMetrics, Rgba, ScrollBars, Size, TextMeasurer, TextStyle};
use aluminium_core::AluError;

use super::fonts::FontCache;
use super::util::colorref;
use crate::logic::{font_height_px, to_pt};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateFontW, DeleteDC, DeleteObject, DrawTextW, GetTextFaceW,
    GetTextMetricsW, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, DRAW_TEXT_FORMAT, DT_CALCRECT, DT_NOPREFIX, DT_WORDBREAK,
    FF_DONTCARE, HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS, TEXTMETRICW, TRANSPARENT,
};
use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowTextLengthW, GetWindowTextW, SystemParametersInfoW, NONCLIENTMETRICSW, SM_CXVSCROLL,
    SPI_GETNONCLIENTMETRICS, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

/// The face name of the system message font (`lfMessageFont`), used for all
/// controls and for text measurement.
pub(super) fn message_font_face() -> [u16; 32] {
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

/// Create a GDI font of the UI face at `size_pt` logical points for `dpi`.
///
/// Font sizes are in the same logical units as geometry (contract), so the
/// pixel height is `size × dpi / 96`, exactly like a frame: 13 pt at
/// 144 DPI is a 20 px em. (The typographic `size × dpi / 72` would draw
/// text a third larger than the frame the core measured it into.)
///
/// `weight` is the CSS-style numeric weight (400 regular, 700 bold), which
/// is also GDI's `lfWeight` scale; a variable face such as Segoe UI
/// Variable renders its named instances (Light, Semilight, Semibold) for
/// the weights between.
pub(super) fn create_font(face: &[u16; 32], size_pt: f32, weight: u16, dpi: u32) -> HFONT {
    let height = font_height_px(size_pt, dpi);
    let weight = i32::from(weight.clamp(1, 1000));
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

/// The face every control and the measurer use: Segoe UI Variable Text
/// (Windows 11's UI font, the face WinUI's type ramp is drawn in) when the
/// system message font is the stock Segoe UI and the variable face is
/// installed; otherwise the message font's face, so a user's own choice of
/// message font stands.
pub(super) fn ui_font_face() -> [u16; 32] {
    let message = message_font_face();
    if !face_is(&message, "Segoe UI") {
        return message;
    }
    let variable = face_buffer("Segoe UI Variable Text");
    if face_installed(&variable) {
        variable
    } else {
        message
    }
}

pub(super) fn face_buffer(name: &str) -> [u16; 32] {
    let mut face = [0u16; 32];
    for (slot, unit) in face.iter_mut().take(31).zip(name.encode_utf16()) {
        *slot = unit;
    }
    face
}

fn face_is(face: &[u16; 32], name: &str) -> bool {
    let len = face.iter().position(|&u| u == 0).unwrap_or(face.len());
    String::from_utf16_lossy(&face[..len]).eq_ignore_ascii_case(name)
}

/// Whether GDI maps `face` to itself rather than substituting another face.
pub(super) fn face_installed(face: &[u16; 32]) -> bool {
    let font = create_font(face, 12.0, 400, 96);
    if font.0.is_null() {
        return false;
    }
    let mut actual = [0u16; 32];
    // SAFETY: a temporary memory DC and font, both released below; the
    // previous font is restored before the font is deleted.
    let len = unsafe {
        let hdc = CreateCompatibleDC(None);
        let prev = SelectObject(hdc, HGDIOBJ::from(font));
        let len = GetTextFaceW(hdc, Some(&mut actual));
        SelectObject(hdc, prev);
        let _ = DeleteDC(hdc);
        let _ = DeleteObject(font.into());
        len
    };
    len > 0 && actual == *face
}

/// A font's metrics, read by selecting it into `hdc` (and restoring the
/// previous font, so `font` stays deletable).
pub(super) fn text_metrics(hdc: HDC, font: HFONT) -> Option<TEXTMETRICW> {
    if font.0.is_null() {
        return None;
    }
    let mut tm = TEXTMETRICW::default();
    // SAFETY: hdc is a live DC; the previous object is restored.
    let ok = unsafe {
        let prev = SelectObject(hdc, HGDIOBJ::from(font));
        let ok = GetTextMetricsW(hdc, &mut tm);
        SelectObject(hdc, prev);
        ok
    };
    ok.as_bool().then_some(tm)
}

// ---------------------------------------------------------------------------
// Text measurement
// ---------------------------------------------------------------------------

/// Measures text with `DrawTextW(DT_CALCRECT)` against a memory DC, with the
/// font created at the DPI the text will be drawn at, then converts the
/// result to logical points. GDI hinting does not scale linearly, so text
/// measured at 96 DPI and scaled up can be narrower than the same text drawn
/// at 144 DPI; measuring at the drawing DPI keeps layout and rendering in
/// step off 100%.
///
/// The DPI comes from the backend (`Shared::measure_dpi`): the DPI of the
/// most recently created or rescaled window. Measurement has no window
/// argument, so with several windows on monitors of different DPIs the
/// others measure at that DPI too.
pub(super) struct Win32Measurer {
    hdc: HDC,
    face: [u16; 32],
    dpi: Rc<Cell<u32>>,
    fonts: RefCell<FontCache>,
}

impl Win32Measurer {
    pub(super) fn new(face: [u16; 32], dpi: Rc<Cell<u32>>) -> Result<Self, AluError> {
        // SAFETY: None = a memory DC compatible with the screen.
        let hdc = unsafe { CreateCompatibleDC(None) };
        if hdc.0.is_null() {
            return Err(AluError::Backend("CreateCompatibleDC failed".into()));
        }
        Ok(Self {
            hdc,
            face,
            dpi,
            fonts: RefCell::new(FontCache::default()),
        })
    }

    /// Cached (font, line height in pixels) for a text style at `dpi`.
    fn font(&self, style: &TextStyle, dpi: u32) -> (HFONT, i32) {
        // TODO: select a tabular-figure face for MonoDigits. The built-in
        // families measure in the UI face; a registered family in its own
        // (`fonts::resolve`), as `widgets::get_font_in` draws it.
        let mut fonts = self.fonts.borrow_mut();
        if fonts.needs_sweep() {
            // No font is selected between measurements.
            fonts.sweep(&|_| false);
        }
        let resolved = super::fonts::resolve(style.family, style.weight.0, style.figures);
        let (face, weight) = resolved
            .as_ref()
            .map_or((self.face, style.weight.0), |r| (r.face, r.weight));
        let cache_key = (style.size.to_bits(), weight, dpi, face);
        if let Some(entry) = fonts.get(&cache_key) {
            return entry;
        }
        let font = create_font(&face, style.size, weight, dpi);
        let line_px = text_metrics(self.hdc, font)
            .map(|tm| tm.tmHeight)
            .unwrap_or_else(|| (style.size * 1.4 * dpi as f32 / 96.0).ceil() as i32);
        fonts.insert(cache_key, font, line_px, resolved.map(|r| r.installed));
        (font, line_px)
    }
}

impl Win32Measurer {
    /// Text with a line height: broken into lines exactly as `label_paint`
    /// breaks them, each line box `factor × line_px` tall.
    fn measure_spaced(
        &self,
        text: &str,
        font: HFONT,
        line_px: i32,
        factor: f32,
        max_width: Option<f32>,
        dpi: u32,
    ) -> Size {
        let hdc = self.hdc;
        // SAFETY: hdc is a live memory DC; the previous font is restored
        // below.
        let prev = (!font.0.is_null()).then(|| unsafe { SelectObject(hdc, font.into()) });
        let width = |s: &str| super::label_paint::text_width(hdc, s);
        let max_px = max_width.map(|w| (w * dpi as f32 / 96.0).floor() as i32);
        let fits = |s: &str| max_px.is_none_or(|m| width(s) <= m);
        let lines = super::label_paint::spaced_lines(
            text,
            max_px.is_some().then_some(&fits as &dyn Fn(&str) -> bool),
        );
        let widest = lines.iter().map(|l| width(l)).max().unwrap_or(0);
        if let Some(prev) = prev {
            // SAFETY: restores the font selected before.
            unsafe { SelectObject(hdc, prev) };
        }
        let step = super::label_paint::line_step(line_px, factor);
        Size::new(
            to_pt(widest, dpi),
            to_pt(step * lines.len().max(1) as i32, dpi),
        )
    }
}

impl TextMeasurer for Win32Measurer {
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        let dpi = self.dpi.get().max(1);
        let (font, line_px) = self.font(style, dpi);
        let line_h = match super::label_paint::spacing(style.line_height) {
            Some(factor) => to_pt(super::label_paint::line_step(line_px, factor), dpi),
            None => to_pt(line_px, dpi),
        };
        if text.is_empty() {
            return Size::new(0.0, line_h);
        }
        if let Some(factor) = super::label_paint::spacing(style.line_height) {
            return self.measure_spaced(text, font, line_px, factor, max_width, dpi);
        }
        let mut buf: Vec<u16> = text.encode_utf16().collect();
        let mut rect = RECT {
            left: 0,
            top: 0,
            // Floor, so wrapped text never measures wider than allowed.
            right: max_width.map_or(0, |w| (w * dpi as f32 / 96.0).floor() as i32),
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
            to_pt(rect.right - rect.left, dpi),
            to_pt((rect.bottom - rect.top).max(line_px), dpi),
        )
    }

    /// A cell grid's cells (W6-J): the terminal face the grid draws in
    /// (`cell_grid/paint.rs`), not the UI face the built-in families
    /// measure in, in whole device pixels at `scale`.
    fn cell_metrics(&self, style: &TextStyle, scale: f32) -> CellMetrics {
        super::cell_grid::cell_metrics(self.hdc, style, scale)
    }

    fn scrollbar_inset(&self) -> f32 {
        // Scroll views draw Fluent's overlay scroll bar
        // (`overlay_scroll.rs`), which floats over the content: no gutter
        // (R5-W12).
        0.0
    }

    fn scrollbar_inset_for(&self, bars: ScrollBars) -> f32 {
        if bars.known() != ScrollBars::Classic {
            return self.scrollbar_inset();
        }
        // The classic bar lives in the scroll window's non-client area and
        // takes client width: the core reserves it (taffy
        // `scrollbar_width`), so frames arrive pre-shrunk and the backend
        // must not compensate again.
        let dpi = self.dpi.get().max(1);
        // SAFETY: plain metric query, no pointers involved.
        to_pt(unsafe { GetSystemMetricsForDpi(SM_CXVSCROLL, dpi) }, dpi)
    }
}

impl Drop for Win32Measurer {
    fn drop(&mut self) {
        // SAFETY: hdc was created by CreateCompatibleDC and is unused now.
        unsafe {
            let _ = DeleteDC(self.hdc);
        }
    }
}

// ---------------------------------------------------------------------------
// A control's text, and text drawn as a label
// ---------------------------------------------------------------------------

/// Read a control's current text.
pub(super) fn get_window_text(hwnd: HWND) -> String {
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

/// `text` in `rect`, in `font` and an opaque `color` (a button's label,
/// `button.rs`'s too).
pub(super) fn draw_label(
    hdc: HDC,
    font: HFONT,
    text: &str,
    mut rect: RECT,
    color: Rgba,
    format: DRAW_TEXT_FORMAT,
) {
    let mut buffer: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: the control's paint DC; the font is selected back out.
    unsafe {
        let old = SelectObject(hdc, HGDIOBJ(font.0));
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, colorref(color));
        DrawTextW(hdc, &mut buffer, &mut rect, format);
        SelectObject(hdc, old);
    }
}
