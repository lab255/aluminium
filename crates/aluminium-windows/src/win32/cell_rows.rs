//! The rows of a cell grid's viewport, drawn with GDI (text, fills) and Direct2D
//! (the arcs and diagonals of box drawing).
//!
//! * **The rows' buffer** holds every viewport row, drawn at `row ×
//!   height`. A row is redrawn only when a patch changes it, the cursor
//!   blinks on it, or the focus changes (the selection's paint and the
//!   cursor's look follow it). A patch's shift moves the buffer's rows with
//!   one `BitBlt`, and their dirty marks with them.
//! * **Cells** sit on whole device pixels: the core rounds the metrics up
//!   at the window's scale. Plain characters of one face and colour go
//!   out in one `ExtTextOutW` with each glyph's advance set to its cells'
//!   width, centred in them (no ligatures, no kerning). A character the
//!   face lacks, or a cluster of several scalars (an emoji sequence, a
//!   letter with marks), is drawn with `DrawTextW`, whose Uniscribe font
//!   fallback finds a face for it, centred in the cells the patch gives it,
//!   in a smaller size when it is wider, and clipped to them: nothing it
//!   does reaches the next cells or the rows below. GDI has no colour
//!   emoji: an emoji draws as its monochrome glyph (Segoe UI Emoji's or
//!   Segoe UI Symbol's), in its cells. Box drawing and block characters
//!   (U+2500 to U+259F) are the core's geometry (`box_glyph`), so lines
//!   join with no gap at every scale.

use std::collections::HashMap;
use std::sync::Arc;

use aluminium_core::cells::patch::{Cell as GridCell, CellViewport};
use aluminium_core::cells::{box_glyph, BoxCell, BoxPart, Quarter};
use aluminium_core::inspect::CellsSnapshot;
use aluminium_core::protocol::{
    CellMetrics, CellPaint, CellPatch, CursorShape, Figures, FontFamily, Rgba, TextStyle,
    Underline, PAINT_CURSOR, PAINT_DEFAULT, PAINT_SELECTION, PAINT_SELECTION_UNFOCUSED,
};

use super::draw;
use super::line::{Shell, View};
use super::palette::{resolve, Palette};
use super::state::Shared;
use super::util::colorref;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN, D2D_RECT_F, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL,
    D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen, DeleteDC, DeleteObject,
    DrawTextW, ExtTextOutW, FillRect, GdiFlush, GetGlyphIndicesW, GetStockObject,
    GetTextExtentPoint32W, IntersectClipRect, Polyline, RestoreDC, SaveDC, SelectObject, SetBkMode,
    SetDCBrushColor, SetTextAlign, SetTextColor, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DC_BRUSH, DEFAULT_CHARSET, DEFAULT_PITCH,
    DIB_RGB_COLORS, DT_CALCRECT, DT_NOCLIP, DT_NOPREFIX, DT_SINGLELINE, ETO_CLIPPED, FF_DONTCARE,
    GGI_MARK_NONEXISTING_GLYPHS, HBITMAP, HBRUSH, HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS,
    PS_SOLID, SRCCOPY, TA_BASELINE, TA_LEFT, TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::GetCaretBlinkTime;

/// The viewport's state before a patch, for invalidation and the
/// accessibility events.
pub struct Before {
    pub size: (u16, u16),
    pub cursor: Option<u16>,
    pub caret: Option<(u16, u16)>,
    pub selection: Vec<u16>,
    pub spans: usize,
}

impl Before {
    pub fn of(v: &CellViewport) -> Self {
        Self {
            size: v.size,
            cursor: v.cursor.map(|c| c.row),
            caret: v.cursor.map(|c| (c.row, c.column)),
            selection: v.selection.iter().map(|s| s.row).collect(),
            spans: v.selection.len(),
        }
    }
}

/// The drawing caches of one grid.
#[derive(Default)]
pub struct CellRows {
    fonts: Option<Fonts>,
    pub(super) rows: Option<RowsBuffer>,
    /// Each viewport row needs drawing.
    dirty: Vec<bool>,
    all_dirty: bool,
    /// Whether the buffer's rows were drawn with the keyboard focus.
    drawn_focused: bool,
}

impl CellRows {
    pub fn fonts_changed(&mut self) {
        self.fonts = None;
        self.all_dirty = true;
    }

    pub fn dirty_all(&mut self) {
        self.all_dirty = true;
    }

    fn dirty_row(&mut self, row: u16) {
        match self.dirty.get_mut(usize::from(row)) {
            Some(d) => *d = true,
            None => self.all_dirty = true,
        }
    }

    pub fn dirty_cursor(&mut self, v: &CellViewport) {
        if let Some(c) = v.cursor {
            self.dirty_row(c.row);
        }
    }

    /// Mark the rows a patch changed; a shift moves the buffer's rows.
    pub fn invalidate_patch(&mut self, v: &CellViewport, patch: &CellPatch, before: &Before) {
        if patch.is_snapshot() || !patch.paints.is_empty() || v.size != before.size {
            self.all_dirty = true;
            return;
        }
        if let Some(shift) = patch.shift {
            let (top, bottom) = (usize::from(shift.top), usize::from(shift.bottom));
            let shifted = match (&self.rows, self.all_dirty) {
                (Some(rows), false) if bottom <= self.dirty.len() && top < bottom => {
                    rows.shift(top, bottom, shift.by);
                    let span = &mut self.dirty[top..bottom];
                    let n = usize::from(shift.by.unsigned_abs()).min(span.len());
                    let len = span.len();
                    if shift.by > 0 {
                        span.rotate_left(n);
                        span[len - n..].iter_mut().for_each(|d| *d = true);
                    } else {
                        span.rotate_right(n);
                        span[..n].iter_mut().for_each(|d| *d = true);
                    }
                    true
                }
                _ => false,
            };
            if !shifted {
                for row in shift.top..shift.bottom {
                    self.dirty_row(row);
                }
            }
        }
        for run in &patch.runs {
            self.dirty_row(run.row);
        }
        if let Some(row) = before.cursor {
            self.dirty_row(row);
        }
        self.dirty_cursor(v);
        if patch.selection.is_some() {
            for row in &before.selection {
                self.dirty_row(*row);
            }
            for span in &v.selection {
                self.dirty_row(span.row);
            }
        }
    }

    /// Bring the rows up to date with `v`. Returns those that were drawn, each a
    /// row of the viewport. `marked`: the input method has text at the cursor.
    pub fn draw(
        &mut self,
        shell: &Shell,
        v: &CellViewport,
        (size, family): (f32, FontFamily),
        f: &Frame,
        colors: &Colors,
        marked: bool,
    ) -> Vec<u16> {
        let (width, height) = (i32::from(v.size.0) * f.cw, i32::from(v.size.1) * f.ch);
        let key = (size.to_bits(), family, f.dpi);
        if self.fonts.as_ref().is_none_or(|fonts| fonts.key != key) {
            self.fonts = Some(Fonts::new(size, family, f.dpi));
            self.all_dirty = true;
        }
        if self
            .rows
            .as_ref()
            .is_none_or(|r| r.width != width || r.height != height || r.row_h != f.ch)
        {
            self.rows = RowsBuffer::new(width.max(1), height.max(1), f.ch);
            self.all_dirty = true;
        }
        if self.drawn_focused != f.focused {
            self.drawn_focused = f.focused;
            self.all_dirty = true;
        }
        self.dirty.resize(usize::from(v.size.1), true);
        if std::mem::take(&mut self.all_dirty) {
            self.dirty.iter_mut().for_each(|d| *d = true);
        }
        let (Some(buffer), Some(fonts)) = (self.rows.as_ref(), self.fonts.as_mut()) else {
            return Vec::new();
        };
        let dc = buffer.dc;
        // SAFETY: the buffer's own DC.
        unsafe {
            SetBkMode(dc, TRANSPARENT);
            SetTextAlign(dc, TA_LEFT | TA_BASELINE);
        }
        let mut drawn = Vec::new();
        for row in 0..v.size.1 {
            if !std::mem::replace(&mut self.dirty[usize::from(row)], false) {
                continue;
            }
            draw_row(&shell.shared, dc, fonts, marked, v, row, f, colors, width);
            drawn.push(row);
        }
        drawn
    }

    /// The width of a row in pixels, and the pixels of row `row` of those drawn
    /// last: four bytes each (BGRA, none lets anything through), the top line
    /// first.
    pub fn pixels(&self, row: u16) -> Option<(i32, Vec<u8>)> {
        let rows = self.rows.as_ref()?;
        rows.pixels(i32::from(row) * rows.row_h, rows.row_h)
    }

    /// Draw `text`, which an input method has marked, at `x`, `y` in `dc`, each
    /// character in its cells. With no text drawn in the same font before it, there
    /// is nothing to draw it in.
    pub(super) fn draw_marked(
        &mut self,
        dc: HDC,
        text: &str,
        (x, y): (i32, i32),
        f: &Frame,
        colors: &Colors,
    ) {
        let r = rect(x, y, x + f.cw * text_cells(text), y + f.ch);
        fill(dc, &r, colors.base);
        let fg = colors.fg(PAINT_DEFAULT);
        let Some(fonts) = self.fonts.as_mut() else {
            return;
        };
        // SAFETY: plain GDI state on the caller's DC.
        unsafe {
            SetBkMode(dc, TRANSPARENT);
        }
        // Each character in its cells, as the grid will show it.
        let mut col = x;
        for c in text.chars() {
            let span = i32::from(char_cells(c));
            let cell = rect(col, y, col + span * f.cw, y + f.ch);
            draw_cluster(dc, fonts, 0, fg, &c.to_string(), &cell, f);
            col += span * f.cw;
        }
        let thick = ((fonts.height as f32 / 14.0).round() as i32).max(1);
        let under = (y + f.base + 2).min(y + f.ch - thick);
        fill(dc, &rect(r.left, under, r.right, under + thick), fg);
    }

    /// `text`, which an input method has marked, in a picture of its own: as
    /// [`CellRows::pixels`].
    pub fn marked(&mut self, text: &str, f: &Frame, colors: &Colors) -> Option<(i32, Vec<u8>)> {
        let picture = RowsBuffer::new(f.cw * text_cells(text), f.ch, f.ch)?;
        self.draw_marked(picture.dc, text, (0, 0), f, colors);
        picture.pixels(0, f.ch)
    }
}

/// How many cells marked text takes: one at least.
fn text_cells(text: &str) -> i32 {
    let cells: i32 = text.chars().map(|c| i32::from(char_cells(c))).sum();
    cells.max(1)
}

/// How many cells a character of marked text takes: two for the wide
/// ranges of East Asian scripts and emoji, one otherwise. Only for placing
/// marked text and the candidate window; the grid's own cells come from
/// the core.
pub fn char_cells(c: char) -> u16 {
    let code = c as u32;
    let wide = matches!(code,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6 | 0x1F300..=0x1F64F | 0x1F900..=0x1F9FF | 0x20000..=0x3FFFD);
    if wide {
        2
    } else {
        1
    }
}

/// The blink phase when the system gives none (`GetCaretBlinkTime` is
/// `INFINITE` when the user turned blinking off, which `CursorBlink`'s
/// `Platform` cannot tell from `Always` here: see the PR's gaps).
const DEFAULT_BLINK: u32 = 530;

/// How long the cursor shows, and how long it does not, in milliseconds.
pub fn blink_period() -> u32 {
    // SAFETY: plain query.
    let ms = unsafe { GetCaretBlinkTime() };
    if ms == 0 || ms == u32::MAX {
        DEFAULT_BLINK
    } else {
        ms.max(100)
    }
}

// ---------------------------------------------------------------------------
// Fonts
// ---------------------------------------------------------------------------

thread_local! {
    static MONO_FACE: [u16; 32] = {
        let cascadia = super::text::face_buffer("Cascadia Mono");
        if super::text::face_installed(&cascadia) {
            cascadia
        } else {
            super::text::face_buffer("Consolas")
        }
    };
}

/// The GDI face a grid of `family` draws in, its weight for regular text,
/// and what keeps a registered face installed: the registered family's
/// face, else the system's monospaced one (Cascadia Mono, else Consolas).
fn terminal_face(family: FontFamily) -> ([u16; 32], u16, Option<Arc<super::fonts::Installed>>) {
    match super::fonts::resolve(family, 400, Figures::default()) {
        Some(r) => (r.face, r.weight, Some(r.installed)),
        None => (MONO_FACE.with(|f| *f), 400, None),
    }
}

fn create_font(face: &[u16; 32], height_px: i32, weight: u16, italic: bool) -> HFONT {
    // SAFETY: face is a NUL-terminated buffer that outlives the call.
    unsafe {
        CreateFontW(
            height_px,
            0,
            0,
            0,
            i32::from(weight),
            u32::from(italic),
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

/// The cell metrics of a grid in `style` at `scale` (`TextMeasurer::
/// cell_metrics` on Win32): the terminal face's `0` advance, line height
/// and ascent at the scale's DPI, in whole device pixels, as the grid draws
/// them.
pub(super) fn cell_metrics(hdc: HDC, style: &TextStyle, scale: f32) -> CellMetrics {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let dpi = (96.0 * scale).round().max(1.0) as u32;
    let (face, weight, _installed) = terminal_face(style.family);
    let height = crate::logic::font_height_px(style.size, dpi);
    let font = create_font(&face, height, weight, false);
    let mut size = SIZE::default();
    let tm = super::text::text_metrics(hdc, font);
    // SAFETY: a live memory DC and font; the previous font is restored and
    // the font deleted.
    unsafe {
        let old = SelectObject(hdc, font.into());
        let zero: Vec<u16> = "0".encode_utf16().collect();
        let _ = GetTextExtentPoint32W(hdc, &zero, &mut size);
        SelectObject(hdc, old);
        let _ = DeleteObject(font.into());
    }
    let (line, ascent) = tm.map_or((height, height * 4 / 5), |tm| (tm.tmHeight, tm.tmAscent));
    let px = |v: i32| v.max(1) as f32 / scale;
    CellMetrics::new(px(size.cx), px(line), px(ascent), style.size)
}

/// `cell_metrics`, for a measurer with no DC of its own.
pub fn measure(style: &TextStyle, scale: f32) -> Option<CellMetrics> {
    // SAFETY: a memory DC that is deleted here.
    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.0.is_null() {
            return None;
        }
        let metrics = cell_metrics(dc, style, scale);
        let _ = DeleteDC(dc);
        Some(metrics)
    }
}

/// The faces a grid draws in at one size: regular, bold, italic, bold
/// italic; with each character's advance (`None`: the face lacks it).
struct Fonts {
    pub(super) key: (u32, FontFamily, u32),
    faces: [HFONT; 4],
    face: [u16; 32],
    weight: u16,
    /// The em in pixels (positive; GDI is given its negative, a
    /// character height).
    pub(super) height: i32,
    advances: HashMap<(usize, char), Option<i32>>,
    /// Smaller sizes for text wider than its cells, by face and height.
    scaled: HashMap<(usize, i32), HFONT>,
    _installed: Option<Arc<super::fonts::Installed>>,
}

impl Fonts {
    fn new(size: f32, family: FontFamily, dpi: u32) -> Self {
        let (face, weight, installed) = terminal_face(family);
        // `font_height_px` is GDI's negative character height.
        let gdi = crate::logic::font_height_px(size, dpi);
        let height = gdi.abs();
        let bold = weight.max(700);
        Self {
            key: (size.to_bits(), family, dpi),
            faces: [
                create_font(&face, gdi, weight, false),
                create_font(&face, gdi, bold, false),
                create_font(&face, gdi, weight, true),
                create_font(&face, gdi, bold, true),
            ],
            face,
            weight,
            height,
            advances: HashMap::new(),
            scaled: HashMap::new(),
            _installed: installed,
        }
    }

    fn index(paint: &CellPaint) -> usize {
        usize::from(paint.bold) + 2 * usize::from(paint.italic)
    }

    /// The advance of `c` in face `face`, if the face has a glyph for it.
    fn advance(&mut self, hdc: HDC, face: usize, c: char) -> Option<i32> {
        if let Some(found) = self.advances.get(&(face, c)) {
            return *found;
        }
        let mut units = [0u16; 2];
        let units = c.encode_utf16(&mut units);
        let found = if units.len() != 1 {
            None
        } else {
            let mut glyph = [0u16; 1];
            let mut size = SIZE::default();
            // SAFETY: a live DC; the face is selected and restored.
            unsafe {
                let old = SelectObject(hdc, self.faces[face].into());
                let ok = GetGlyphIndicesW(
                    hdc,
                    PCWSTR(units.as_ptr()),
                    1,
                    glyph.as_mut_ptr(),
                    GGI_MARK_NONEXISTING_GLYPHS,
                ) != u32::MAX
                    && glyph[0] != 0xFFFF;
                let measured = ok && GetTextExtentPoint32W(hdc, units, &mut size).as_bool();
                SelectObject(hdc, old);
                measured.then_some(size.cx)
            }
        };
        self.advances.insert((face, c), found);
        found
    }

    /// Face `face` at an em of `height` pixels.
    fn sized(&mut self, face: usize, height: i32) -> HFONT {
        if height == self.height {
            return self.faces[face];
        }
        let (name, weight) = (self.face, self.weight);
        *self.scaled.entry((face, height)).or_insert_with(|| {
            let weight = if face & 1 == 1 {
                weight.max(700)
            } else {
                weight
            };
            create_font(&name, -height, weight, face >= 2)
        })
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        // SAFETY: fonts created here and selected into no DC now.
        unsafe {
            for font in self.faces.iter().chain(self.scaled.values()) {
                if !font.0.is_null() {
                    let _ = DeleteObject((*font).into());
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The rows' buffer
// ---------------------------------------------------------------------------

/// A memory DC holding a 32-bit DIB section the size of every viewport
/// row.
pub(super) struct RowsBuffer {
    pub(super) dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    /// The section's pixels (BGRA, top row first).
    bits: *mut std::ffi::c_void,
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) row_h: i32,
}

impl RowsBuffer {
    pub(super) fn new(width: i32, height: i32, row_h: i32) -> Option<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        // SAFETY: info and bits are valid; the section and DC are owned
        // by the buffer and released in its drop.
        unsafe {
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let dc = CreateCompatibleDC(None);
            if dc.0.is_null() {
                let _ = DeleteObject(bitmap.into());
                return None;
            }
            let old = SelectObject(dc, bitmap.into());
            Some(Self {
                dc,
                bitmap,
                old,
                bits,
                width,
                height,
                row_h,
            })
        }
    }

    /// The width, and `height` lines of pixels from `top` on.
    pub(super) fn pixels(&self, top: i32, height: i32) -> Option<(i32, Vec<u8>)> {
        if top < 0 || height < 0 || top + height > self.height {
            return None;
        }
        let line = self.width as usize * 4;
        // SAFETY: the section has `width` by `height` pixels of four bytes, and the
        // lines are in it. GDI has done what it was told.
        let mut pixels = unsafe {
            let _ = GdiFlush();
            let first = self.bits.cast::<u8>().add(top as usize * line);
            std::slice::from_raw_parts(first, height as usize * line).to_vec()
        };
        // GDI leaves the fourth byte as it likes.
        pixels.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
        Some((self.width, pixels))
    }

    /// Move rows `top..bottom` by `by`: up when positive.
    fn shift(&self, top: usize, bottom: usize, by: i16) {
        let h = self.row_h;
        let n = usize::from(by.unsigned_abs()).min(bottom - top);
        if n == 0 || n == bottom - top {
            return;
        }
        let (src, dst) = if by > 0 {
            (top + n, top)
        } else {
            (top, top + n)
        };
        let count = (bottom - top - n) as i32;
        // SAFETY: a blit within this buffer's own DC; GDI handles overlap.
        unsafe {
            let _ = BitBlt(
                self.dc,
                0,
                dst as i32 * h,
                self.width,
                count * h,
                Some(self.dc),
                0,
                src as i32 * h,
                SRCCOPY,
            );
        }
    }
}

impl Drop for RowsBuffer {
    fn drop(&mut self) {
        // SAFETY: owned DC and bitmap; the bitmap is deselected first.
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

// ---------------------------------------------------------------------------
// Colours
// ---------------------------------------------------------------------------

fn blend(fg: Rgba, bg: Rgba, alpha: f32) -> Rgba {
    let a = (f32::from(fg.a) / 255.0 * alpha).clamp(0.0, 1.0);
    let mix = |f: u8, b: u8| (f32::from(f) * a + f32::from(b) * (1.0 - a)).round() as u8;
    Rgba {
        r: mix(fg.r, bg.r),
        g: mix(fg.g, bg.g),
        b: mix(fg.b, bg.b),
        a: 255,
    }
}

pub(super) fn fill(dc: HDC, r: &RECT, color: Rgba) {
    if r.right <= r.left || r.bottom <= r.top {
        return;
    }
    // SAFETY: the stock DC brush on a live DC.
    unsafe {
        SetDCBrushColor(dc, colorref(color));
        FillRect(dc, r, HBRUSH(GetStockObject(DC_BRUSH).0));
    }
}

pub(super) fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

/// The colours of a viewport's paints, final over paint 0's background.
pub struct Colors {
    /// Behind the cells.
    pub base: Rgba,
    paints: HashMap<u32, (Rgba, Option<Rgba>)>,
}

impl Colors {
    pub(super) fn new(v: &CellViewport, palette: Palette, behind: Rgba) -> Self {
        let base_bg = v
            .paints
            .get(&PAINT_DEFAULT)
            .and_then(|p| p.background)
            .map_or(behind, |c| blend(resolve(c, palette), behind, 1.0));
        let paints = v
            .paints
            .iter()
            .map(|(id, p)| {
                let bg = p
                    .background
                    .map(|c| blend(resolve(c, palette), base_bg, 1.0));
                let under = bg.unwrap_or(base_bg);
                (*id, (blend(resolve(p.foreground, palette), under, 1.0), bg))
            })
            .collect();
        Self {
            base: base_bg,
            paints,
        }
    }

    /// Those of `v` in the window that `view` is of, over `behind`.
    pub fn of(v: &CellViewport, view: &View, behind: Rgba) -> Self {
        Self::new(v, view.palette, behind)
    }

    pub(super) fn fg(&self, paint: u32) -> Rgba {
        self.paints.get(&paint).map_or(Rgba::rgb(0, 0, 0), |p| p.0)
    }

    fn bg(&self, paint: u32) -> Option<Rgba> {
        self.paints.get(&paint).and_then(|p| p.1)
    }
}

// ---------------------------------------------------------------------------
// Painting
// ---------------------------------------------------------------------------

/// What a frame is drawn with, read once per paint.
pub struct Frame {
    /// A cell, in pixels, and where its text sits.
    pub cw: i32,
    pub ch: i32,
    pub base: i32,
    pub dpi: u32,
    /// The grid has the keyboard.
    pub focused: bool,
    /// The cursor is not at the dark half of a blink.
    pub blink_on: bool,
}

/// A box part, from the core's points to pixels in the row.
enum BoxPx {
    Arc {
        cx: f32,
        cy: f32,
        radius: f32,
        quarter: Quarter,
        width: f32,
    },
    Line {
        from: (f32, f32),
        to: (f32, f32),
        width: f32,
    },
}

/// One row, drawn at `row × height` in the buffer.
#[allow(clippy::too_many_arguments)]
fn draw_row(
    shared: &Shared,
    dc: HDC,
    fonts: &mut Fonts,
    marked: bool,
    v: &CellViewport,
    row: u16,
    f: &Frame,
    colors: &Colors,
    width: i32,
) {
    let top = i32::from(row) * f.ch;
    let bottom = top + f.ch;
    let selection = if f.focused {
        PAINT_SELECTION
    } else {
        PAINT_SELECTION_UNFOCUSED
    };
    let cells = v.row(row);
    // The row's background in paint 0, so a row never shows through.
    fill(dc, &rect(0, top, width, bottom), colors.base);
    let selected: Vec<(u16, u16)> = v
        .selection
        .iter()
        .filter(|s| s.row == row)
        .map(|s| (s.first, s.first + s.count))
        .collect();
    let is_selected = |col: u16| selected.iter().any(|(a, b)| col >= *a && col < *b);
    // The paint each cell's colours come from, and the one its style does:
    // the selection's replaces the colours; the cell's own keeps the style.
    let look = |col: u16, paint: u32| -> (u32, u32) {
        if is_selected(col) {
            (selection, paint)
        } else {
            (paint, paint)
        }
    };
    // Backgrounds: one fill per run of cells with the same paint.
    let mut col = 0usize;
    while col < cells.len() {
        let (paint, _) = look(col as u16, cells[col].paint());
        let mut end = col + 1;
        while end < cells.len() && look(end as u16, cells[end].paint()).0 == paint {
            end += 1;
        }
        if paint != PAINT_DEFAULT {
            if let Some(bg) = colors.bg(paint) {
                fill(
                    dc,
                    &rect(col as i32 * f.cw, top, end as i32 * f.cw, bottom),
                    bg,
                );
            }
        }
        col = end;
    }
    // Text.
    let mut batch = Batch::default();
    let mut boxes: Vec<(Rgba, BoxPx, RECT)> = Vec::new();
    for (col, cell) in cells.iter().enumerate() {
        let col = col as u16;
        let (text, span) = match cell {
            GridCell::Text { text, .. } => (text.as_str(), 1),
            GridCell::Wide { text, .. } => (text.as_str(), 2),
            _ => continue,
        };
        let (colour_paint, style_paint) = look(col, cell.paint());
        let Some(paint) = v.paints.get(&style_paint) else {
            continue;
        };
        let fg = colors.fg(colour_paint);
        let under = colors.bg(colour_paint).unwrap_or(colors.base);
        let face = Fonts::index(paint);
        let cell_rect = rect(
            i32::from(col) * f.cw,
            top,
            (i32::from(col) + span) * f.cw,
            bottom,
        );
        let single = single_char(text);
        let plain = single
            .filter(|c| !is_box(*c) && !c.is_control())
            .and_then(|c| fonts.advance(dc, face, c).map(|a| (c, a)))
            .filter(|(_, a)| *a <= cell_rect.right - cell_rect.left);
        if let Some((c, advance)) = plain {
            batch.push(dc, fonts, face, fg, c, advance, &cell_rect, f.base);
        } else {
            batch.flush(dc, fonts, f.base);
            match single.filter(|c| is_box(*c)) {
                Some(c) => draw_box(dc, fg, under, c, &cell_rect, f, &mut boxes),
                None => draw_cluster(dc, fonts, face, fg, text, &cell_rect, f),
            }
        }
        if paint.underline != Underline::None || paint.strikethrough {
            batch.flush(dc, fonts, f.base);
            draw_lines(dc, fg, paint, &cell_rect, f, fonts.height);
        }
    }
    batch.flush(dc, fonts, f.base);
    // The cursor, over the selection.
    if let Some(c) = v.cursor.filter(|c| c.row == row) {
        let span = if c.wide { 2 } else { 1 };
        let x = i32::from(c.column) * f.cw;
        let r = rect(x, top, x + span * f.cw, bottom);
        let cfg = colors.fg(PAINT_CURSOR);
        let cbg = colors.bg(PAINT_CURSOR).unwrap_or(cfg);
        let px = (f.dpi as f32 / 96.0).max(1.0);
        if !f.focused {
            // An outline while unfocused.
            let line = px.round() as i32;
            fill(dc, &rect(r.left, r.top, r.right, r.top + line), cbg);
            fill(dc, &rect(r.left, r.bottom - line, r.right, r.bottom), cbg);
            fill(dc, &rect(r.left, r.top, r.left + line, r.bottom), cbg);
            fill(dc, &rect(r.right - line, r.top, r.right, r.bottom), cbg);
        } else if f.blink_on && !marked {
            match c.shape {
                CursorShape::Block => {
                    fill(dc, &r, cbg);
                    let index = usize::from(c.column).min(cells.len().saturating_sub(1));
                    if let Some(GridCell::Text { text, paint } | GridCell::Wide { text, paint }) =
                        cells.get(index)
                    {
                        let face = v.paints.get(paint).map_or(0, Fonts::index);
                        match single_char(text).filter(|c| is_box(*c)) {
                            Some(ch) => draw_box(dc, cfg, cbg, ch, &r, f, &mut boxes),
                            None => draw_cluster(dc, fonts, face, cfg, text, &r, f),
                        }
                    }
                }
                CursorShape::Bar => {
                    let bar = (2.0 * px).max((f.cw as f32 / 4.0).min(px)).round() as i32;
                    fill(dc, &rect(r.left, r.top, r.left + bar.max(1), r.bottom), cbg);
                }
                _ => {
                    let line = (2.0 * px).max((f.ch as f32 / 8.0).min(px)).round() as i32;
                    fill(
                        dc,
                        &rect(r.left, r.bottom - line.max(1), r.right, r.bottom),
                        cbg,
                    );
                }
            }
        }
    }
    if !boxes.is_empty() {
        draw_box_strokes(shared, dc, width, f.ch * i32::from(v.size.1), &boxes);
    }
}

/// Plain glyphs of one face and colour, in one `ExtTextOutW`: each glyph
/// is centred in its cells, and its advance reaches the next glyph's place,
/// so every glyph sits on its cells whatever the face's own advances.
#[derive(Default)]
struct Batch {
    face: usize,
    color: Option<Rgba>,
    /// The first glyph's x, the last glyph's, and where its cells end.
    x: i32,
    last: i32,
    next: i32,
    top: i32,
    bottom: i32,
    text: Vec<u16>,
    dx: Vec<i32>,
}

impl Batch {
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        dc: HDC,
        fonts: &mut Fonts,
        face: usize,
        color: Rgba,
        c: char,
        advance: i32,
        cell: &RECT,
        base: i32,
    ) {
        let origin = cell.left + (cell.right - cell.left - advance) / 2;
        let same = self.color == Some(color)
            && self.face == face
            && cell.left == self.next
            && cell.top == self.top
            && !self.text.is_empty();
        if !same {
            self.flush(dc, fonts, base);
            self.face = face;
            self.color = Some(color);
            self.x = origin;
            self.top = cell.top;
            self.bottom = cell.bottom;
        } else if let Some(last) = self.dx.last_mut() {
            *last = origin - self.last;
        }
        // One UTF-16 unit: `Fonts::advance` refuses the others.
        let mut units = [0u16; 2];
        if let Some(unit) = c.encode_utf16(&mut units).first() {
            self.text.push(*unit);
            self.dx.push(cell.right - origin);
        }
        self.last = origin;
        self.next = cell.right;
    }

    fn flush(&mut self, dc: HDC, fonts: &Fonts, base: i32) {
        let color = self.color.take();
        if let (Some(color), false) = (color, self.text.is_empty()) {
            let start = self.x.min(self.next);
            let clip = rect(start, self.top, self.next, self.bottom);
            // SAFETY: a live DC; the face is selected and restored; text
            // and dx have the same length.
            unsafe {
                let old = SelectObject(dc, fonts.faces[self.face].into());
                SetTextColor(dc, colorref(color));
                let _ = ExtTextOutW(
                    dc,
                    self.x,
                    self.top + base,
                    ETO_CLIPPED,
                    Some(&clip),
                    PCWSTR(self.text.as_ptr()),
                    self.text.len() as u32,
                    Some(self.dx.as_ptr()),
                );
                SelectObject(dc, old);
            }
        }
        self.text.clear();
        self.dx.clear();
    }
}

/// Text that is not a plain glyph (a cluster, a character the face lacks,
/// a glyph wider than its cells): `DrawTextW` with Uniscribe's fallback,
/// centred in `cell`, smaller when wider, clipped to `cell`.
fn draw_cluster(
    dc: HDC,
    fonts: &mut Fonts,
    face: usize,
    color: Rgba,
    text: &str,
    cell: &RECT,
    f: &Frame,
) {
    if text.is_empty() || text.chars().all(char::is_control) {
        return;
    }
    let mut units: Vec<u16> = text.encode_utf16().collect();
    let width = cell.right - cell.left;
    let measure = |dc: HDC, font: HFONT, units: &mut Vec<u16>| -> i32 {
        let mut r = rect(0, 0, 0, 0);
        // SAFETY: a live DC; the font is selected and restored.
        unsafe {
            let old = SelectObject(dc, font.into());
            DrawTextW(dc, units, &mut r, DT_CALCRECT | DT_NOPREFIX | DT_SINGLELINE);
            SelectObject(dc, old);
        }
        r.right - r.left
    };
    let mut font = fonts.faces[face];
    let mut advance = measure(dc, font, &mut units);
    if advance > width && advance > 0 {
        let height = ((fonts.height as f32) * width as f32 / advance as f32).floor() as i32;
        font = fonts.sized(face, height.max(1));
        advance = measure(dc, font, &mut units);
    }
    let x = cell.left + ((width - advance) / 2).max(0);
    // SAFETY: a live DC; its clip, font and alignment are saved and
    // restored around the drawing.
    unsafe {
        let saved = SaveDC(dc);
        IntersectClipRect(dc, cell.left, cell.top, cell.right, cell.bottom);
        let old = SelectObject(dc, font.into());
        SetTextColor(dc, colorref(color));
        // DrawTextW lays out from the top: its baseline is the font's
        // ascent below `y`. Put that on the cell's baseline.
        let tm = super::text::text_metrics(dc, font);
        let ascent = tm.map_or(f.base, |tm| tm.tmAscent);
        SetTextAlign(dc, TA_LEFT);
        let mut r = rect(
            x,
            cell.top + f.base - ascent,
            x + advance.max(width),
            cell.bottom + f.ch,
        );
        DrawTextW(
            dc,
            &mut units,
            &mut r,
            DT_NOPREFIX | DT_SINGLELINE | DT_NOCLIP,
        );
        SelectObject(dc, old);
        let _ = RestoreDC(dc, saved);
    }
}

/// Underline and strikethrough across `cell`.
fn draw_lines(dc: HDC, color: Rgba, paint: &CellPaint, cell: &RECT, f: &Frame, em: i32) {
    let thick = ((em as f32 / 14.0).round() as i32).max(1);
    let px = ((f.dpi as f32 / 96.0).round() as i32).max(1);
    let under = (cell.top + f.base + 2 * px).min(cell.bottom - thick);
    match paint.underline {
        Underline::None => {}
        Underline::Double => {
            let second = (under + 2 * thick).min(cell.bottom - thick);
            fill(
                dc,
                &rect(cell.left, under - thick, cell.right, under),
                color,
            );
            fill(
                dc,
                &rect(cell.left, second, cell.right, second + thick),
                color,
            );
        }
        Underline::Curly => {
            let amp = (thick * 3 / 2).max(1);
            let step = ((cell.right - cell.left) / 4).max(1);
            let mut points = Vec::new();
            let mut x = cell.left;
            let mut up = false;
            points.push(windows::Win32::Foundation::POINT { x, y: under + amp });
            while x < cell.right {
                x += step;
                points.push(windows::Win32::Foundation::POINT {
                    x,
                    y: if up { under + amp } else { under - amp },
                });
                up = !up;
            }
            // SAFETY: a pen created, selected, restored and deleted here.
            unsafe {
                let pen = CreatePen(PS_SOLID, thick, colorref(color));
                let old = SelectObject(dc, pen.into());
                let saved = SaveDC(dc);
                IntersectClipRect(dc, cell.left, cell.top, cell.right, cell.bottom);
                let _ = Polyline(dc, &points);
                let _ = RestoreDC(dc, saved);
                SelectObject(dc, old);
                let _ = DeleteObject(pen.into());
            }
        }
        _ => {
            fill(
                dc,
                &rect(cell.left, under, cell.right, under + thick),
                color,
            );
        }
    }
    if paint.strikethrough {
        let middle = cell.top + f.base - (em as f32 * 0.3).round() as i32;
        fill(
            dc,
            &rect(cell.left, middle, cell.right, middle + thick),
            color,
        );
    }
}

/// A box drawing or block character from the core's geometry: rectangles
/// filled with GDI (a shade's alpha blended over the cell's background),
/// arcs and diagonals kept for Direct2D.
fn draw_box(
    dc: HDC,
    color: Rgba,
    under: Rgba,
    c: char,
    cell: &RECT,
    f: &Frame,
    strokes: &mut Vec<(Rgba, BoxPx, RECT)>,
) {
    let s = f.dpi as f32 / 96.0;
    let w = f.cw as f32 / s;
    let h = f.ch as f32 / s;
    let px = |v: f32| (v * s).round() as i32;
    let one = rect(cell.left, cell.top, cell.left + f.cw, cell.bottom);
    for part in box_glyph(c, BoxCell::new(w, h, s)) {
        match part {
            BoxPart::Rect {
                x,
                y,
                width,
                height,
                alpha,
            } => {
                let r = rect(
                    (one.left + px(x)).max(one.left),
                    (one.top + px(y)).max(one.top),
                    (one.left + px(x + width)).min(one.right),
                    (one.top + px(y + height)).min(one.bottom),
                );
                fill(dc, &r, blend(color, under, alpha));
            }
            BoxPart::Arc {
                cx,
                cy,
                radius,
                quarter,
                width,
            } => strokes.push((
                color,
                BoxPx::Arc {
                    cx: one.left as f32 + cx * s,
                    cy: one.top as f32 + cy * s,
                    radius: radius * s,
                    quarter,
                    width: width * s,
                },
                one,
            )),
            BoxPart::Diagonal {
                x0,
                y0,
                x1,
                y1,
                width,
            } => strokes.push((
                color,
                BoxPx::Line {
                    from: (one.left as f32 + x0 * s, one.top as f32 + y0 * s),
                    to: (one.left as f32 + x1 * s, one.top as f32 + y1 * s),
                    width: width * s,
                },
                one,
            )),
        }
    }
}

/// The arcs and diagonals of a row's box characters, with Direct2D, each
/// clipped to its cell.
fn draw_box_strokes(
    shared: &Shared,
    dc: HDC,
    width: i32,
    height: i32,
    strokes: &[(Rgba, BoxPx, RECT)],
) {
    let all = rect(0, 0, width, height);
    draw::with_target(shared, dc, &all, |factory, target| {
        // SAFETY: drawing between BeginDraw and EndDraw on this thread.
        unsafe {
            for (color, stroke, clip) in strokes {
                target.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: clip.left as f32,
                        top: clip.top as f32,
                        right: clip.right as f32,
                        bottom: clip.bottom as f32,
                    },
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                let brush = target.CreateSolidColorBrush(&draw::color(*color, 1.0), None)?;
                match stroke {
                    BoxPx::Line { from, to, width } => {
                        target.DrawLine(
                            draw::point(from.0, from.1),
                            draw::point(to.0, to.1),
                            &brush,
                            *width,
                            None,
                        );
                    }
                    BoxPx::Arc {
                        cx,
                        cy,
                        radius,
                        quarter,
                        width,
                    } => {
                        let (r, cx, cy) = (*radius, *cx, *cy);
                        // From the start to the end, clockwise in y-down.
                        let (start, end) = match quarter {
                            Quarter::TopLeft => ((cx - r, cy), (cx, cy - r)),
                            Quarter::TopRight => ((cx, cy - r), (cx + r, cy)),
                            Quarter::BottomRight => ((cx + r, cy), (cx, cy + r)),
                            Quarter::BottomLeft => ((cx, cy + r), (cx - r, cy)),
                        };
                        let path = factory.CreatePathGeometry()?;
                        let sink = path.Open()?;
                        sink.BeginFigure(draw::point(start.0, start.1), D2D1_FIGURE_BEGIN_HOLLOW);
                        sink.AddArc(&D2D1_ARC_SEGMENT {
                            point: draw::point(end.0, end.1),
                            size: D2D_SIZE_F {
                                width: r,
                                height: r,
                            },
                            rotationAngle: 0.0,
                            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                            arcSize: D2D1_ARC_SIZE_SMALL,
                        });
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        sink.Close()?;
                        target.DrawGeometry(&path, &brush, *width, None);
                    }
                }
                target.PopAxisAlignedClip();
            }
        }
        Ok(())
    });
}

fn is_box(c: char) -> bool {
    (0x2500..=0x259F).contains(&(c as u32))
}

/// The one character of `text`, if it has one.
fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let c = chars.next()?;
    chars.next().is_none().then_some(c)
}

/// What a grid shows, for a test driver.
pub fn snapshot(v: &CellViewport) -> CellsSnapshot {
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
}
