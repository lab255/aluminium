//! Fonts and text measurement.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::rc::Rc;

use aluminium_core::protocol::{Size, TextMeasurer, TextStyle};
use aluminium_core::AluError;

use super::state::FontCache;
use crate::logic::{font_height_px, to_pt};

use windows::core::PCWSTR;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateFontW, DeleteDC, DeleteObject, DrawTextW, GetTextMetricsW,
    SelectObject, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    DT_CALCRECT, DT_NOPREFIX, DT_WORDBREAK, FF_DONTCARE, FW_BOLD, FW_NORMAL, HDC, HFONT, HGDIOBJ,
    OUT_DEFAULT_PRECIS, TEXTMETRICW,
};
use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, NONCLIENTMETRICSW, SM_CXVSCROLL, SPI_GETNONCLIENTMETRICS,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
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
pub(super) fn create_font(face: &[u16; 32], size_pt: f32, bold: bool, dpi: u32) -> HFONT {
    let height = font_height_px(size_pt, dpi);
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
    /// (size bits, bold, dpi) -> (font, line height in pixels).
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
            fonts: RefCell::new(HashMap::new()),
        })
    }

    /// Cached (font, line height in pixels) for a text style at `dpi`.
    fn font(&self, style: &TextStyle, dpi: u32) -> (HFONT, i32) {
        // TODO: select a tabular-figure face for MonoDigits. Omitting family
        // from this cache/path deliberately falls back to the System face.
        let cache_key = (style.size.to_bits(), style.is_bold(), dpi);
        if let Some(entry) = self.fonts.borrow().get(&cache_key) {
            return *entry;
        }
        let font = create_font(&self.face, style.size, style.is_bold(), dpi);
        let line_px = text_metrics(self.hdc, font)
            .map(|tm| tm.tmHeight)
            .unwrap_or_else(|| (style.size * 1.4 * dpi as f32 / 96.0).ceil() as i32);
        self.fonts.borrow_mut().insert(cache_key, (font, line_px));
        (font, line_px)
    }
}

impl TextMeasurer for Win32Measurer {
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        let dpi = self.dpi.get().max(1);
        let (font, line_px) = self.font(style, dpi);
        let line_h = to_pt(line_px, dpi);
        if text.is_empty() {
            return Size::new(0.0, line_h);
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

    fn scrollbar_inset(&self) -> f32 {
        // Classic Win32 scrollbars live in the scroll window's non-client
        // area and steal client width. The core reserves this gutter during
        // layout (taffy `scrollbar_width`), so frames arrive pre-shrunk and
        // the backend must not compensate again.
        let dpi = self.dpi.get().max(1);
        // SAFETY: plain metric query, no pointers involved.
        to_pt(unsafe { GetSystemMetricsForDpi(SM_CXVSCROLL, dpi) }, dpi)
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
