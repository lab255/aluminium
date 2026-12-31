//! Drawing a table: shapes through the session's Direct2D DC render target
//! (`draw::paint_marks`), all text through GDI in the theme's fonts (the
//! owner's wave-6 ruling: Win32 text is GDI-only), each frame drawn into a
//! back buffer (`buffer::buffered`) and copied in one blit.
//!
//! The table window paints what is behind it, its background, border and
//! header; the body paints the rows over its own client area. Colours are
//! the core's `TableLook` (always sent on Win32, `theme::sends_table_look`);
//! fonts, spacing and the selection indicator come from the table's theme,
//! as the composed list's (`components/content/list.rs`, `RowLook::resolve`).

use aluminium_core::protocol::{
    CellTone, ColorValue, CornerRadii, Icon, Rgba, RowSeparators, SortDirection, TableCell,
    TableIcon, TableStyle, TextAlign, Truncation, WidgetId,
};
use aluminium_core::theme::{
    focused_row, row_inset, ControlState, FocusRow, Space, TextRole, ThemePlace, ThemeSnapshot,
};

use super::super::draw::{paint_clipped, paint_marks, Mark, Ring};
use super::super::fonts::{make_font, Font};
use super::super::palette::{resolve, Palette};
use super::super::util::colorref;
use super::Table;
use crate::scroll_indicator::{Bar, Extent, Track};
use crate::win32::Win32Content;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::{
    CreateRoundRectRgn, DrawTextW, GetTextMetricsW, InvalidateRect, MapWindowPoints, RedrawWindow,
    SelectObject, SetBkMode, SetTextColor, SetWindowRgn, DRAW_TEXT_FORMAT, DT_CALCRECT, DT_CENTER,
    DT_EDITCONTROL, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_PATH_ELLIPSIS, DT_RIGHT,
    DT_SINGLELINE, DT_WORDBREAK, HDC, HFONT, RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE,
    TEXTMETRICW, TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

/// The header's least height, points: Fluent's data grid header.
/// The sort mark's size, points.
const SORT_MARK: f32 = 12.0;

/// The theme's fonts and sizes for one table at one DPI.
pub(in super::super) struct Look {
    pub(super) dpi: u32,
    /// The header's height, points; 0 without a header.
    pub(in super::super) header_pt: f32,
    title: Font,
    title_digits: Font,
    detail: Font,
    header: Font,
    /// One line of each, pixels (the composed labels' factor-1 step).
    title_step: i32,
    detail_step: i32,
    header_step: i32,
    /// A cell's horizontal padding, an icon's gap, an icon's size, points.
    pub(super) pad: f32,
    /// How far in from an edge the focus ring reaches, pixels.
    ring: f32,
    gap: f32,
    icon: f32,
    /// The selection indicator: width, height, radius (points), and its
    /// colours for a focused and an unfocused selection.
    indicator: Option<(f32, f32, f32)>,
    indicator_selected: Option<ColorValue>,
    indicator_unfocused: Option<ColorValue>,
    /// The header's washes and its sorted title's colour.
    header_hover: Option<ColorValue>,
    header_pressed: Option<ColorValue>,
    header_sorted: Option<ColorValue>,
}

/// Make table `t`'s look for `dpi` from its theme (or keep it).
pub(super) fn ensure_look(shared: &Win32Content, t: &mut Table, dpi: u32) {
    if t.look.as_ref().is_some_and(|l| l.dpi == dpi) {
        return;
    }
    let theme = shared
        .core
        .theme_at(ThemePlace::Widget(t.id))
        .or_else(|| shared.core.theme_at(ThemePlace::Window(t.window)))
        .or_else(|| shared.core.theme_at(ThemePlace::App));
    let Some(theme) = theme else {
        return;
    };
    let sidebar = t
        .state
        .model
        .as_ref()
        .is_some_and(|m| m.style == TableStyle::Sidebar);
    t.look = Some(look_from(
        shared,
        &theme,
        dpi,
        t.state.model.as_ref().is_some_and(|m| m.header),
        sidebar,
    ));
}

fn look_from(
    shared: &Win32Content,
    theme: &ThemeSnapshot,
    dpi: u32,
    header: bool,
    sidebar: bool,
) -> Look {
    let th = theme.theme();
    let body = theme.type_style(TextRole::Body);
    let mut digits = body;
    digits.figures = aluminium_core::protocol::Figures::Tabular;
    let footnote = theme.type_style(TextRole::Footnote);
    let (title, title_digits, detail, head) = (
        make_font(&shared.kit, &body, dpi),
        make_font(&shared.kit, &digits, dpi),
        make_font(&shared.kit, &footnote, dpi),
        make_font(&shared.kit, &body, dpi),
    );
    let step = |f: HFONT| line_height(f).max(1);
    let (title_step, detail_step, header_step) =
        (step(title.font), step(detail.font), step(head.font));
    // The core's height for every backend's header, which the reference
    // takes from the rows' viewport too.
    let header_pt = if header {
        aluminium_core::theme::table_header_height(th, &body)
    } else {
        0.0
    };
    let marker = th.components.row_indicator;
    let indicator = {
        let rest = marker.rest;
        rest.width.map(|w| w.resolve(th)).map(|w| {
            let h = rest.height.map_or(w, |h| h.resolve(th));
            (w, h, rest.radius.map_or(0.0, |r| r.resolve(th)))
        })
    };
    let high = theme.high_contrast();
    let mark = |state: ControlState| {
        // A sidebar's selection keeps its indicator without the focus.
        let state = match (sidebar, state) {
            (true, ControlState::Pressed) => ControlState::Selected,
            _ => state,
        };
        marker.resolve(state).background.map(|c| {
            if high {
                theme.resolve(aluminium_core::theme::ColorToken::SelectedLabel)
            } else {
                theme.resolve(c)
            }
        })
    };
    let header_style = th.components.table_header;
    Look {
        dpi,
        header_pt,
        title,
        title_digits,
        detail,
        header: head,
        title_step,
        detail_step,
        header_step,
        pad: row_inset(th, sidebar),
        ring: crate::logic::ring_px(&th.metrics, dpi as f32 / 96.0).depth(),
        gap: th.space(Space::Control),
        icon: th.layout.row_icon_size,
        indicator,
        indicator_selected: mark(ControlState::Selected),
        indicator_unfocused: mark(ControlState::Pressed),
        header_hover: header_style.hover.background.map(|c| theme.resolve(c)),
        header_pressed: header_style.pressed.background.map(|c| theme.resolve(c)),
        header_sorted: header_style.selected.foreground.map(|c| theme.resolve(c)),
    }
}

/// `font`'s line height in pixels (`tmHeight`).
fn line_height(font: HFONT) -> i32 {
    let mut tm = TEXTMETRICW::default();
    // SAFETY: a memory DC owned here with our live font selected.
    unsafe {
        let dc = windows::Win32::Graphics::Gdi::CreateCompatibleDC(None);
        let old = SelectObject(dc, font.into());
        let _ = GetTextMetricsW(dc, &mut tm);
        SelectObject(dc, old);
        let _ = windows::Win32::Graphics::Gdi::DeleteDC(dc);
    }
    tm.tmHeight
}

/// The header's height in pixels at `dpi`; 0 without a header.
pub(super) fn header_height_px(t: &Table, dpi: u32) -> i32 {
    if !t.state.model.as_ref().is_some_and(|m| m.header) {
        return 0;
    }
    let pt = t
        .look
        .as_ref()
        .map_or(aluminium_core::theme::TABLE_HEADER_MIN, |l| l.header_pt);
    crate::logic::to_px(pt, dpi)
}

/// The table's outer border width in pixels: the table draws it round
/// the header, the body round the rows.
pub(super) fn border_px(t: &Table, dpi: u32) -> i32 {
    let w = t.state.look.as_ref().map_or(0.0, |l| l.border_width);
    if w <= 0.0 {
        return 0;
    }
    crate::logic::to_px(w, dpi).max(1)
}

/// The body's window region: rounded to the table's corners.
pub(super) fn shape_body(t: &Table, body: HWND, size: (i32, i32), dpi: u32) {
    let radius = t.state.look.as_ref().map_or(0.0, |l| l.corner_radius);
    // SAFETY: a live window of ours; the region passes to the system.
    unsafe {
        if radius <= 0.0 || size.0 <= 0 || size.1 <= 0 {
            let _ = SetWindowRgn(body, None, true);
            return;
        }
        // The body fills the table below its header, border included: it
        // draws its part of the border.
        let inner = crate::logic::to_px(radius, dpi).max(0) * 2;
        // Under a header only the bottom corners round: the region starts
        // above the body, so its top corners fall outside.
        let top = if header_height_px(t, dpi) > 0 {
            -inner
        } else {
            0
        };
        let region = CreateRoundRectRgn(0, top, size.0 + 1, size.1 + 1, inner, inner);
        let _ = SetWindowRgn(body, Some(region), true);
    }
}

fn rect_f(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

fn client(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    // SAFETY: plain query.
    unsafe {
        let _ = GetClientRect(hwnd, &mut r);
    }
    r
}

/// One piece of GDI text to draw after the shapes.
pub(super) struct Text {
    rect: RECT,
    text: String,
    color: Rgba,
    font: HFONT,
    format: DRAW_TEXT_FORMAT,
}

fn draw_texts(dc: HDC, texts: Vec<Text>) {
    // SAFETY: GDI text on the caller's DC with live fonts of the look.
    unsafe {
        SetBkMode(dc, TRANSPARENT);
        let mut current = HFONT::default();
        let mut old = None;
        for mut t in texts {
            if t.font != current {
                let was = SelectObject(dc, t.font.into());
                old.get_or_insert(was);
                current = t.font;
            }
            SetTextColor(dc, colorref(t.color));
            let mut buf: Vec<u16> = t.text.encode_utf16().collect();
            DrawTextW(dc, &mut buf, &mut t.rect, t.format);
        }
        if let Some(old) = old {
            SelectObject(dc, old);
        }
    }
}

fn align_format(align: TextAlign) -> DRAW_TEXT_FORMAT {
    match align {
        TextAlign::Center => DT_CENTER,
        TextAlign::End => DT_RIGHT,
        _ => DT_LEFT,
    }
}

/// The height `text` takes in `font` at `width` pixels, up to `lines`
/// lines of `step`.
fn wrapped_height(font: HFONT, text: &str, width: i32, lines: u8, step: i32) -> i32 {
    if lines <= 1 || text.is_empty() {
        return step;
    }
    let mut r = RECT {
        left: 0,
        top: 0,
        right: width.max(1),
        bottom: 0,
    };
    let mut buf: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: a memory DC owned here with our live font selected.
    unsafe {
        let dc = windows::Win32::Graphics::Gdi::CreateCompatibleDC(None);
        let old = SelectObject(dc, font.into());
        DrawTextW(
            dc,
            &mut buf,
            &mut r,
            DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL,
        );
        SelectObject(dc, old);
        let _ = windows::Win32::Graphics::Gdi::DeleteDC(dc);
    }
    r.bottom.clamp(step, step * i32::from(lines))
}

fn text_format(lines: u8, truncation: Truncation, align: TextAlign) -> DRAW_TEXT_FORMAT {
    let cut = match truncation {
        Truncation::None => DRAW_TEXT_FORMAT(0),
        Truncation::Middle if lines <= 1 => DT_PATH_ELLIPSIS,
        _ => DT_END_ELLIPSIS,
    };
    let lines = if lines <= 1 {
        DT_SINGLELINE
    } else {
        DT_WORDBREAK | DT_EDITCONTROL
    };
    DT_NOPREFIX | lines | cut | align_format(align)
}

/// The colours of one row's state.
struct RowColors {
    background: Rgba,
    title: Rgba,
    detail: Rgba,
}

// ---------------------------------------------------------------------------
// The table window: behind, background, border, header
// ---------------------------------------------------------------------------

/// Paint the table window into `hdc`.
pub(super) fn paint_table(shared: &Win32Content, hwnd: HWND, hdc: HDC) {
    let Some(id) = super::table_of(shared, hwnd) else {
        return;
    };
    let all = client(hwnd);
    let dpi = super::dpi_of(shared, hwnd);
    let (behind, palette) = {
        let Ok(st) = shared.state.try_borrow() else {
            return;
        };
        (
            super::super::behind::behind_whole(&st, id),
            super::super::widget_procs::palette_at(&st, hwnd),
        )
    };
    let _ = super::with(shared, id, |t| ensure_look(shared, t, dpi));
    let ring = ring(shared, id, palette, dpi);
    let Ok(tables) = shared.tables.try_borrow() else {
        return;
    };
    let Some(t) = tables.tables.get(&id) else {
        return;
    };
    let around = ring_at(t, dpi) == Some(RingAt::Table);
    let under = behind.clone().inside();
    paint_clipped(shared, hdc, &all, &behind, |dc| {
        super::super::draw::paint_layers(shared, dc, &all, &under);
        let mut marks = Vec::new();
        let mut texts = Vec::new();
        table_marks(t, &all, dpi, palette, &mut marks, &mut texts);
        paint_marks(shared, dc, &all, &marks);
        draw_texts(dc, texts);
        if around {
            let edge = rect_f(0.0, 0.0, all.right as f32, all.bottom as f32);
            paint_marks(shared, dc, &all, &[table_ring(t, edge, dpi, ring)]);
        }
        true
    });
    t.ringed.set(around);
}

pub(super) fn table_marks(
    t: &Table,
    all: &RECT,
    dpi: u32,
    palette: Palette,
    marks: &mut Vec<Mark>,
    texts: &mut Vec<Text>,
) {
    let s = dpi as f32 / 96.0;
    let (w, h) = (all.right as f32, all.bottom as f32);
    let Some(look) = t.state.look.as_ref() else {
        return;
    };
    let radius = look.corner_radius * s;
    marks.push(Mark::Fill {
        rect: rect_f(0.0, 0.0, w, h),
        radius,
        color: resolve(look.background, palette),
    });
    let header_px = header_height_px(t, dpi) as f32;
    if header_px > 0.0 {
        if let (Some(model), Some(l)) = (t.state.model.as_ref(), t.look.as_ref()) {
            let border = border_px(t, dpi) as f32;
            let header_bg = resolve(look.header.background, palette);
            // Rounded at the top only, the rows meeting it flat: one fill,
            // so a translucent background is laid once.
            let top = (radius - border).max(0.0);
            marks.push(Mark::FillCorners {
                rect: rect_f(border, border, w - border, header_px),
                radii: CornerRadii {
                    top_left: top,
                    top_right: top,
                    ..CornerRadii::default()
                },
                color: header_bg,
            });
            // The columns start where the body's do, at the table's edge.
            let mut x = -(t.state.sideways() as f32) * s;
            let sep = look.separator_width.max(1.0 / s) * s;
            let sep = sep.round().max(1.0);
            for (i, c) in model.columns.iter().enumerate() {
                let cw = t.state.width_of(i) * s;
                let (left, right) = (x, x + cw);
                x = right;
                if right <= 0.0 || left >= w {
                    continue;
                }
                let state = t.header.state_of(i);
                let wash = match state {
                    ControlState::Pressed => l.header_pressed,
                    ControlState::Hover => l.header_hover,
                    _ => None,
                };
                if let Some(wash) = wash {
                    marks.push(Mark::Fill {
                        rect: rect_f(left, border, right, header_px),
                        radius: 0.0,
                        color: resolve(wash, palette),
                    });
                }
                let sorted = model.sort.filter(|o| o.column == c.id);
                let title_color = match (sorted, l.header_sorted) {
                    (Some(_), Some(c)) => resolve(c, palette),
                    _ => resolve(look.header.title, palette),
                };
                let pad = l.pad * s;
                let mark_px = SORT_MARK * s;
                let mut text_right = right - pad;
                if let Some(order) = sorted {
                    let mx = right - pad - mark_px;
                    let my = border + (header_px - mark_px) / 2.0;
                    marks.push(Mark::Icon {
                        rect: rect_f(
                            mx.round(),
                            my.round(),
                            mx.round() + mark_px,
                            my.round() + mark_px,
                        ),
                        path: aluminium_core::view::fallback_path(match order.direction {
                            SortDirection::Descending => Icon::ChevronDown,
                            _ => Icon::ChevronUp,
                        }),
                        color: resolve(look.header.detail, palette),
                        width: (2.0 * mark_px / 24.0).max(1.0),
                    });
                    text_right = mx - l.gap * s;
                }
                let top = centred(border as i32, header_px as i32, l.header_step);
                texts.push(Text {
                    rect: RECT {
                        left: (left + pad).round() as i32,
                        top,
                        right: text_right.round() as i32,
                        bottom: top + l.header_step,
                    },
                    text: c.title.clone(),
                    color: title_color,
                    font: l.header.font,
                    format: DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS | align_format(c.align),
                });
                // Between columns.
                if i + 1 < model.columns.len() {
                    let lx = right.round() - sep / 2.0;
                    marks.push(Mark::Line {
                        from: (lx, border + header_px * 0.25),
                        to: (lx, border + header_px * 0.75),
                        color: resolve(look.separator, palette),
                        width: sep,
                    });
                }
            }
            let y = header_px - sep / 2.0;
            marks.push(Mark::Line {
                from: (border, y),
                to: (w - border, y),
                color: resolve(look.separator, palette),
                width: sep,
            });
        }
    }
    if look.border_width > 0.0 {
        marks.push(Mark::Outline {
            rect: rect_f(0.0, 0.0, w, h),
            radius,
            color: resolve(look.border, palette),
            width: (look.border_width * s).round().max(1.0),
        });
    }
}

// ---------------------------------------------------------------------------
// The body: the rows and the scroll indicators
// ---------------------------------------------------------------------------

/// Paint the body window into `hdc`.
pub(super) fn paint_body(shared: &Win32Content, hwnd: HWND, hdc: HDC) {
    let Some(id) = super::table_of(shared, hwnd) else {
        return;
    };
    let all = client(hwnd);
    let table_hwnd = super::read(shared, id, |t| t.hwnd).unwrap_or(hwnd);
    let dpi = super::dpi_of(shared, table_hwnd);
    let (mut behind, palette) = match shared.state.try_borrow() {
        Ok(st) => (
            super::super::behind::behind_whole(&st, id),
            super::super::widget_procs::palette_at(&st, hwnd),
        ),
        Err(_) => return,
    };
    // What is behind the table, from the body's origin in it: the table's
    // background may be translucent (a Fluent card's is).
    let mut at = [POINT::default()];
    // SAFETY: live windows of this thread; the point is valid for writes.
    unsafe {
        MapWindowPoints(Some(hwnd), Some(table_hwnd), &mut at);
    }
    let (x, y) = (at[0].x as f32, at[0].y as f32);
    behind.shift(-x, -y);
    let _ = super::with(shared, id, |t| ensure_look(shared, t, dpi));
    let ring = ring(shared, id, palette, dpi);
    let Ok(tables) = shared.tables.try_borrow() else {
        return;
    };
    let Some(t) = tables.tables.get(&id) else {
        return;
    };
    let at = ring_at(t, dpi);
    let table = client(table_hwnd);
    let whole = rect_f(-x, -y, table.right as f32 - x, table.bottom as f32 - y);
    let under = behind.clone().inside();
    paint_clipped(shared, hdc, &all, &behind, |dc| {
        super::super::draw::paint_layers(shared, dc, &all, &under);
        let mut marks = Vec::new();
        let mut texts = Vec::new();
        body_marks(t, &all, dpi, palette, &mut marks, &mut texts);
        paint_marks(shared, dc, &all, &marks);
        draw_texts(dc, texts);
        // The indicators over the text, and the table's border round the
        // rows (under a header, its top corners fall above the body).
        let mut bars = Vec::new();
        border_marks(t, &all, dpi, palette, &mut bars);
        // The ring over the border, and clear of the indicators.
        match at {
            Some(RingAt::Row(index)) => bars.push(row_ring(t, index, &all, dpi, ring)),
            Some(RingAt::Table) => {
                bars.push(table_ring(t, whole, dpi, ring));
            }
            None => {}
        }
        indicator_marks(t, &all, dpi, palette, &mut bars);
        paint_marks(shared, dc, &all, &bars);
        true
    });
    if t.ringed.get() != (at == Some(RingAt::Table)) {
        // The header's part of a ring round the table comes or goes too.
        // SAFETY: a live window of this thread.
        unsafe {
            let _ = InvalidateRect(Some(table_hwnd), None, false);
        }
    }
    record_fills(shared, t, palette);
    let strips = host_strips(t, at, &all, whole, dpi, ring);
    drop(tables);
    super::super::list_focus::set_host_strips(shared, id, strips);
}

/// Where a focused table shows its ring.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum RingAt {
    /// Round the row the keyboard moves from.
    Row(u32),
    /// Round the table: no such row, or not all of it in view.
    Table,
}

/// Table `id`'s ring. Its theme is read: not while tables are borrowed.
fn ring(shared: &Win32Content, id: WidgetId, palette: Palette, dpi: u32) -> Ring {
    let on = super::read(shared, id, |t| t.state.look.as_ref().map(|l| l.background)).flatten();
    let on = on.map_or(palette.face(), |c| {
        super::super::palette::composite(resolve(c, palette), palette.face())
    });
    Ring::of(shared, id, palette, dpi, on)
}

/// Where table `t`'s ring is, while it has the focus and shows it. The
/// table knows which row the keyboard moves from, so unlike a composed list
/// it need not be the only one selected.
pub(super) fn ring_at(t: &Table, dpi: u32) -> Option<RingAt> {
    if !(t.focused && t.cues) {
        return None;
    }
    let s = f64::from(dpi) / 96.0;
    let row = t.state.lead.filter(|i| *i < t.state.count).map(|index| {
        let top = ((t.state.top_of(index) - t.state.offset()) * s).round();
        let bottom = top + (f64::from(t.state.height_of(index)) * s).round();
        FocusRow {
            row: index,
            selected: true,
            enabled: t.state.row(index).is_none_or(|r| r.enabled),
            whole: top >= 0.0 && bottom <= (t.state.viewport().1 * s).round(),
        }
    });
    Some(focused_row(row).map_or(RingAt::Table, RingAt::Row))
}

/// The table's corners, pixels.
fn table_radii(t: &Table, dpi: u32) -> CornerRadii {
    let radius = t.state.look.as_ref().map_or(0.0, |l| l.corner_radius);
    CornerRadii::all(radius * dpi as f32 / 96.0)
}

/// The ring round the table, whose edge is `rect` in the painted window.
fn table_ring(t: &Table, rect: D2D_RECT_F, dpi: u32, ring: Ring) -> Mark {
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    let radii = table_radii(t, dpi).fitted(w, h);
    Mark::Focus { rect, radii, ring }
}

/// The ring round row `index`: short of the scroll indicators at their
/// widest, and rounder where the row fills a corner of the table.
pub(super) fn row_ring(t: &Table, index: u32, all: &RECT, dpi: u32, ring: Ring) -> Mark {
    let s = dpi as f32 / 96.0;
    let (w, h) = (all.right as f32, all.bottom as f32);
    let top = ((t.state.top_of(index) - t.state.offset()) * f64::from(s)) as f32;
    let (top, bottom) = (top.round(), (top + t.state.height_of(index) * s).round());
    let (ve, he) = extents(t);
    let room = super::super::overlay_scroll::room(dpi) as f32;
    let right = if ve.overflows() { w - room } else { w };
    let bottom = if he.overflows() {
        bottom.min(h - room)
    } else {
        bottom
    };
    let own = t.state.look.as_ref().map_or(0.0, |l| l.row_radius * s);
    let own = own.max(4.0 * s);
    let corner = table_radii(t, dpi).fitted(w, h).bottom_left.max(own);
    let under_header = header_height_px(t, dpi) > 0;
    let at = |touches: bool| if touches { corner } else { own };
    let (first, last) = (top <= 0.0 && !under_header, bottom >= h);
    Mark::Focus {
        rect: rect_f(0.0, top, right, bottom),
        radii: CornerRadii {
            top_left: at(first),
            top_right: at(first && right >= w),
            bottom_right: at(last && right >= w),
            bottom_left: at(last),
        },
        ring,
    }
}

/// The strips the ring needs of the body, in its pixels, which the hosted
/// cells over them leave to it. They are the ring's box: its corners too.
/// `whole` is the table in the body's pixels.
fn host_strips(
    t: &Table,
    at: Option<RingAt>,
    all: &RECT,
    whole: D2D_RECT_F,
    dpi: u32,
    ring: Ring,
) -> Vec<(i32, i32, i32, i32)> {
    let mark = match at {
        Some(RingAt::Row(index)) => row_ring(t, index, all, dpi, ring),
        Some(RingAt::Table) => table_ring(t, whole, dpi, ring),
        None => return Vec::new(),
    };
    let Mark::Focus { rect, .. } = mark else {
        return Vec::new();
    };
    let (x, y) = (rect.left as i32, rect.top as i32);
    let (w, h) = (rect.right as i32 - x, rect.bottom as i32 - y);
    super::super::list_focus::strips((x, y, w, h), ring.bands.depth() as i32)
}

/// Keep what the body painted under its hosted cells for their own
/// backgrounds (`behind.rs`), and repaint the hosts on a row whose fill
/// changed (a hover, a selection).
fn record_fills(shared: &Win32Content, t: &Table, palette: Palette) {
    use super::super::state::CellFills;
    let Some(look) = t.state.look.as_ref() else {
        return;
    };
    let mut fills = CellFills {
        background: Some(resolve(look.background, palette)),
        rows: Default::default(),
    };
    if let Some(range) = t.state.visible() {
        for index in range.first..range.first + range.count {
            let Some(row) = t.state.row(index) else {
                continue;
            };
            let colors = row_colors(t, index, row.enabled, palette);
            fills.rows.insert(row.id.0, colors.background);
        }
    }
    let Ok(mut st) = shared.state.try_borrow_mut() else {
        return;
    };
    let old = st
        .content
        .cell_fills
        .get(&t.id.0)
        .cloned()
        .unwrap_or_default();
    if old == fills {
        return;
    }
    let all = old.background != fills.background;
    let stale: Vec<HWND> = st
        .content
        .widgets
        .values()
        .filter(|w| match w.parent {
            aluminium_core::protocol::NativeParent::TableCell(k) if k.table == t.id => {
                all || old.rows.get(&k.row.0) != fills.rows.get(&k.row.0)
            }
            _ => false,
        })
        .map(|w| w.hwnd)
        .collect();
    st.content.cell_fills.insert(t.id.0, fills);
    drop(st);
    for hwnd in stale {
        // SAFETY: live child windows of this thread.
        unsafe {
            let _ = RedrawWindow(
                Some(hwnd),
                None,
                None,
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
            );
        }
    }
}

fn border_marks(t: &Table, all: &RECT, dpi: u32, palette: Palette, marks: &mut Vec<Mark>) {
    let Some(look) = t.state.look.as_ref() else {
        return;
    };
    if look.border_width <= 0.0 {
        return;
    }
    let s = dpi as f32 / 96.0;
    let radius = look.corner_radius * s;
    let top = if header_height_px(t, dpi) > 0 {
        -(radius + look.border_width * s).ceil() - 1.0
    } else {
        0.0
    };
    marks.push(Mark::Outline {
        rect: rect_f(0.0, top, all.right as f32, all.bottom as f32),
        radius,
        color: resolve(look.border, palette),
        width: (look.border_width * s).round().max(1.0),
    });
}

/// Where a block `block` tall starts, centred in a span `span` tall from
/// `top`: a half pixel rounds down the page, as the core's layout rounds
/// a composed row's label (`lists-pair`: the titles of one-line rows sat
/// a pixel above the composed list's).
pub(super) fn centred(top: i32, span: i32, block: i32) -> i32 {
    top + ((span - block) as f32 / 2.0).round() as i32
}

fn row_colors(t: &Table, index: u32, enabled: bool, palette: Palette) -> RowColors {
    let look = t.state.look.as_ref().expect("checked by the caller");
    let alternating = t
        .state
        .model
        .as_ref()
        .is_some_and(|m| m.separators == RowSeparators::Alternating);
    let base = if alternating && index % 2 == 1 {
        &look.alternate
    } else {
        &look.row
    };
    let pressed = t.press.as_ref().is_some_and(|p| p.index == index);
    let row = if !enabled {
        &look.disabled
    } else if t.state.is_selected(index) {
        if t.focused {
            &look.selected
        } else {
            &look.selected_unfocused
        }
    } else if t.state.hovered == Some(index) || pressed {
        &look.hovered
    } else {
        base
    };
    RowColors {
        background: resolve(row.background, palette),
        title: resolve(row.title, palette),
        detail: resolve(row.detail, palette),
    }
}

fn body_marks(
    t: &Table,
    all: &RECT,
    dpi: u32,
    palette: Palette,
    marks: &mut Vec<Mark>,
    texts: &mut Vec<Text>,
) {
    let s = dpi as f32 / 96.0;
    let width = all.right as f32;
    let (Some(look), Some(l), Some(model)) = (
        t.state.look.as_ref(),
        t.look.as_ref(),
        t.state.model.as_ref(),
    ) else {
        // Nothing to draw with yet: the window's face.
        marks.push(Mark::Fill {
            rect: rect_f(0.0, 0.0, width, all.bottom as f32),
            radius: 0.0,
            color: palette.face(),
        });
        return;
    };
    marks.push(Mark::Fill {
        rect: rect_f(0.0, 0.0, width, all.bottom as f32),
        radius: 0.0,
        color: resolve(look.background, palette),
    });
    let Some(range) = t.state.visible() else {
        return;
    };
    let offset = t.state.offset();
    let sideways = t.state.sideways() as f32 * s;
    let row_radius = look.row_radius * s;
    let lines = model.separators == RowSeparators::Lines;
    let sep = (look.separator_width.max(1.0 / s) * s).round().max(1.0);
    for index in range.first..range.first + range.count {
        let top = ((t.state.top_of(index) - offset) * f64::from(s)) as f32;
        let height = t.state.height_of(index) * s;
        let (top, bottom) = (top.round(), (top + height).round());
        let row = t.state.row(index);
        let enabled = row.is_none_or(|r| r.enabled);
        let colors = row_colors(t, index, enabled, palette);
        if colors.background.a > 0 {
            marks.push(Mark::Fill {
                rect: rect_f(0.0, top, width, bottom),
                radius: row_radius,
                color: colors.background,
            });
        }
        if t.state.is_selected(index) && enabled {
            let color = if t.focused {
                l.indicator_selected
            } else {
                l.indicator_unfocused
            };
            if let (Some((iw, ih, ir)), Some(color)) = (l.indicator, color) {
                let (iw, ih) = ((iw * s).round().max(1.0), (ih * s).round().max(1.0));
                let iy = ((top + bottom - ih) / 2.0).round();
                marks.push(Mark::Fill {
                    // Inside the focus ring, there or not.
                    rect: rect_f(l.ring, iy, l.ring + iw, iy + ih),
                    radius: ir * s,
                    color: resolve(color, palette),
                });
            }
        }
        if lines && index + 1 < t.state.count {
            let y = bottom - sep / 2.0;
            marks.push(Mark::Line {
                from: (0.0, y),
                to: (width, y),
                color: resolve(look.separator, palette),
                width: sep,
            });
        }
        // A placeholder has the row's height, background and selection,
        // and no text, icon or hosted view.
        let Some(row) = row else {
            continue;
        };
        let mut x = -sideways;
        for (i, (c, spec)) in row.cells.iter().zip(&model.columns).enumerate() {
            let cw = t.state.width_of(i) * s;
            let (left, right) = (x, x + cw);
            x = right;
            if right <= 0.0 || left >= width {
                continue;
            }
            cell_marks(
                c,
                spec.align,
                (left, right, top, bottom),
                l,
                s,
                &colors,
                marks,
                texts,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn cell_marks(
    cell: &TableCell,
    align: TextAlign,
    (left, right, top, bottom): (f32, f32, f32, f32),
    l: &Look,
    s: f32,
    colors: &RowColors,
    marks: &mut Vec<Mark>,
    texts: &mut Vec<Text>,
) {
    let hosted = cell.hosted;
    if hosted.is_some_and(|h| h.placement == aluminium_core::protocol::HostedPlacement::Fill) {
        // The hosted view is the whole cell.
        return;
    }
    let pad = l.pad * s;
    let mut text_left = left + pad;
    let mut text_right = right - pad;
    if let Some(h) = hosted {
        if h.width > 0.0 {
            text_right -= h.width * s + l.gap * s;
        }
    }
    if let Some(TableIcon::Icon(icon)) = &cell.icon {
        let size = (l.icon * s).round();
        let iy = ((top + bottom - size) / 2.0).round();
        let ix = text_left.round();
        marks.push(Mark::Icon {
            rect: rect_f(ix, iy, ix + size, iy + size),
            path: aluminium_core::view::fallback_path(*icon),
            color: colors.title,
            width: (2.0 * size / 24.0).max(1.0),
        });
        text_left += size + l.gap * s;
    }
    if text_right <= text_left {
        return;
    }
    let width = (text_right - text_left) as i32;
    let title_font = if cell.digits {
        l.title_digits.font
    } else {
        l.title.font
    };
    let title_h = if cell.text.is_empty() {
        0
    } else {
        wrapped_height(title_font, &cell.text, width, cell.text_lines, l.title_step)
    };
    let detail_h = if cell.detail.is_empty() {
        0
    } else {
        wrapped_height(
            l.detail.font,
            &cell.detail,
            width,
            cell.detail_lines,
            l.detail_step,
        )
    };
    let block = title_h + detail_h;
    let mut y = centred(top as i32, (bottom - top) as i32, block);
    let title_color = match cell.tone {
        CellTone::Secondary => colors.detail,
        _ => colors.title,
    };
    let (tl, tr) = (text_left.round() as i32, text_right.round() as i32);
    if title_h > 0 {
        texts.push(Text {
            rect: RECT {
                left: tl,
                top: y,
                right: tr,
                bottom: y + title_h,
            },
            text: cell.text.clone(),
            color: title_color,
            font: title_font,
            format: text_format(cell.text_lines, cell.truncation, align),
        });
        y += title_h;
    }
    if detail_h > 0 {
        texts.push(Text {
            rect: RECT {
                left: tl,
                top: y,
                right: tr,
                bottom: y + detail_h,
            },
            text: cell.detail.clone(),
            color: colors.detail,
            font: l.detail.font,
            format: text_format(cell.detail_lines, cell.detail_truncation, align),
        });
    }
}

/// The scroll indicators' track in the body, pixels: inside a ring round
/// the table.
pub(super) fn tracks(t: &Table, (w, h): (i32, i32), dpi: u32) -> (Track, Track) {
    let scale = f64::from(dpi) / 96.0;
    let ring = match (ring_at(t, dpi), t.look.as_ref()) {
        (Some(RingAt::Table), Some(l)) => f64::from(l.ring),
        _ => 0.0,
    };
    // What the ring takes beyond the indicators' own inset, at the ends of a
    // track and beside it: there no further than the clearance.
    let own = (crate::scroll_indicator::INSET * scale).round();
    let inset = (ring - own).max(0.0);
    let beside = super::super::overlay_scroll::beside(ring as i32, dpi);
    let beside = (f64::from(beside) - own).max(0.0);
    // Under a header the ring's top is on that.
    let top = if header_height_px(t, dpi) > 0 {
        0.0
    } else {
        inset
    };
    let track = |right: f64, bottom: f64| Track {
        x: inset,
        y: top,
        width: (f64::from(w) - inset - right).max(0.0),
        height: (f64::from(h) - top - bottom).max(0.0),
        scale,
    };
    (track(beside, inset), track(inset, beside))
}

/// The vertical and horizontal extents of table `t`, points.
pub(super) fn extents(t: &Table) -> (Extent, Extent) {
    let (vw, vh) = t.state.viewport();
    (
        Extent {
            offset: t.state.offset(),
            visible: vh,
            total: t.state.content_height(),
        },
        Extent {
            offset: t.state.sideways(),
            visible: vw,
            total: t.state.columns_width(),
        },
    )
}

/// The thin Fluent indicator over the rows: its mark, from the shared
/// logic's bar. Reusable by any drawn control with a `ScrollIndicator`.
pub(in super::super) fn indicator_mark(bar: Bar, color: Rgba) -> Mark {
    Mark::Fill {
        rect: rect_f(
            bar.x as f32,
            bar.y as f32,
            (bar.x + bar.width) as f32,
            (bar.y + bar.height) as f32,
        ),
        radius: bar.radius as f32,
        color,
    }
}

fn indicator_marks(t: &Table, all: &RECT, dpi: u32, palette: Palette, marks: &mut Vec<Mark>) {
    let (vt, ht) = tracks(t, (all.right, all.bottom), dpi);
    let (ve, he) = extents(t);
    // The overlay scroll bar's colour (`overlay_scroll.rs`).
    let color = super::super::overlay_scroll::color(palette);
    if let Some(bar) = t.vbar.thumb(ve, &vt) {
        marks.push(indicator_mark(bar, color));
    }
    if let Some(bar) = t.hbar.thumb(he, &ht) {
        marks.push(indicator_mark(bar, color));
    }
}
