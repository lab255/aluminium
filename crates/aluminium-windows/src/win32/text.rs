//! Fonts and text measurement.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;

use aluminium_core::protocol::{Size, TextMeasurer, TextStyle};
use aluminium_core::AluError;

use windows::core::PCWSTR;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateFontW, DeleteDC, DeleteObject, DrawTextW, GetTextMetricsW,
    SelectObject, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    DT_CALCRECT, DT_NOPREFIX, DT_WORDBREAK, FF_DONTCARE, FW_BOLD, FW_NORMAL, HDC, HFONT,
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

/// Create a GDI font of the UI face at `size_pt` points for `dpi`.
pub(super) fn create_font(face: &[u16; 32], size_pt: f32, bold: bool, dpi: u32) -> HFONT {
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
pub(super) struct Win32Measurer {
    hdc: HDC,
    face: [u16; 32],
    /// (size bits, bold) -> (font, line height in points).
    fonts: RefCell<HashMap<(u32, bool), (HFONT, f32)>>,
}

impl Win32Measurer {
    pub(super) fn new(face: [u16; 32]) -> Result<Self, AluError> {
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
    pub(super) fn font(&self, style: &TextStyle) -> (HFONT, f32) {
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
