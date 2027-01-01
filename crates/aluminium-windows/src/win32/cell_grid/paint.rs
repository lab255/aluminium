//! Painting a cell grid's window: the rows of `cell_rows.rs`, which are drawn
//! into a buffer that stays.
//!
//! * **Each frame** is composed in a second buffer (`buffer::buffered`):
//!   paint 0's background, the rows' buffer at viewport row 0's place, the
//!   marked text, the scroll indicator; then copied to the window at once.

use aluminium_core::protocol::WidgetId;

use super::super::cell_rows::{fill, Colors, Frame};
use super::super::draw::{self, Mark};
use super::Grid;
use crate::win32::Win32Content;

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::{BitBlt, HDC, SRCCOPY};

/// Draw every row of grid `id` as at `dpi` (the tests' scales) and read
/// them back: the cell's width and height in pixels, then the rows'
/// buffer's width, height and BGRA pixels. The next paint redraws at the
/// window's own DPI.
#[cfg(test)]
pub(super) fn rows_at(
    shared: &Win32Content,
    id: WidgetId,
    dpi: u32,
) -> Option<(i32, i32, i32, i32, Vec<u8>)> {
    let hwnd = super::read(shared, id, |g| g.hwnd)?;
    let (palette, behind) = {
        let st = shared.try_state().ok()?;
        (
            super::super::widget_procs::palette_at(&st, hwnd),
            super::super::behind::color_behind(&st, id),
        )
    };
    let mut grids = shared.cell_grids.try_borrow_mut().ok()?;
    let g = grids.grids.get_mut(&id)?;
    let colors = Colors::new(&g.grid.viewport, palette, behind);
    let (cw, ch, base) = g.cell_px(dpi)?;
    let frame = Frame {
        cw,
        ch,
        base,
        dpi,
        focused: g.focused,
        blink_on: true,
    };
    g.paint.dirty_all();
    draw_rows(shared, g, &frame, &colors);
    let rows = g.paint.rows.as_ref()?;
    let pixels = rows.pixels(0, rows.height)?.1;
    let out = (cw, ch, rows.width, rows.height, pixels);
    g.paint.dirty_all();
    Some(out)
}

/// Paint grid `id` into `hdc` (its window's client area). `window` is a
/// real `WM_PAINT`, whose frame is recorded for the driver.
pub(super) fn paint(shared: &Win32Content, id: WidgetId, hdc: HDC, window: bool) {
    let dpi = super::dpi(shared, id);
    let Some(hwnd) = super::read(shared, id, |g| g.hwnd) else {
        return;
    };
    let client = super::client(hwnd);
    let (palette, behind) = match shared.try_state() {
        Ok(st) => (
            super::super::widget_procs::palette_at(&st, hwnd),
            super::super::behind::behind_whole(&st, id),
        ),
        Err(_) => return,
    };
    let colors_over = behind.color(palette.face());
    let held = shared.shell.timers_held();
    let Ok(mut grids) = shared.cell_grids.try_borrow_mut() else {
        return;
    };
    let Some(g) = grids.grids.get_mut(&id) else {
        return;
    };
    let colors = Colors::new(&g.grid.viewport, palette, colors_over);
    let cells = g.cell_px(dpi);
    let ready = cells.is_some() && g.grid.viewport.size.0 > 0 && g.grid.viewport.size.1 > 0;
    if ready {
        let (cw, ch, base) = cells.unwrap_or((1, 1, 1));
        let frame = Frame {
            cw,
            ch,
            base,
            dpi,
            focused: g.focused,
            blink_on: g.blink_on || held,
        };
        draw_rows(shared, g, &frame, &colors);
    }
    draw::paint_clipped(shared, hdc, &client, &behind, |dc| {
        fill(dc, &client, colors.base);
        if let (Some((cw, ch, base)), true) = (cells, ready) {
            if let Some(rows) = &g.paint.rows {
                let y = g.row_y(0, ch).round() as i32;
                // SAFETY: blits between live DCs.
                unsafe {
                    let _ = BitBlt(
                        dc,
                        0,
                        y,
                        rows.width,
                        rows.height,
                        Some(rows.dc),
                        0,
                        0,
                        SRCCOPY,
                    );
                }
                // The rows past the screen's columns (a frame wider than
                // the columns) and above row 0 stay paint 0's.
            }
            draw_marked(dc, g, (cw, ch, base), &colors);
        }
        // The scroll indicator, over the cells.
        let track = super::track(hwnd, dpi);
        if let Some(bar) = g.bar.thumb(g.extent(), &track) {
            let mark = Mark::Fill {
                rect: D2D_RECT_F {
                    left: bar.x as f32,
                    top: bar.y as f32,
                    right: (bar.x + bar.width) as f32,
                    bottom: (bar.y + bar.height) as f32,
                },
                radius: bar.radius as f32,
                color: super::super::overlay_scroll::color(palette),
            };
            draw::paint_marks(shared, dc, &client, &[mark]);
        }
        true
    });
    if window && ready {
        let ch = cells.map_or(1, |c| c.1);
        super::record_frame(g, ch);
    }
}

/// Bring the rows' buffer up to date.
fn draw_rows(shared: &Win32Content, g: &mut Grid, f: &Frame, colors: &Colors) {
    let Some(metrics) = g.metrics else { return };
    let (font, marked) = ((metrics.font_size, g.family), g.ime.marked.is_some());
    (g.paint).draw(&shared.shell, &g.grid.viewport, font, f, colors, marked);
}

/// Marked text, at the cursor, underlined, over the cells.
fn draw_marked(dc: HDC, g: &mut Grid, (cw, ch, base): (i32, i32, i32), colors: &Colors) {
    let (Some((text, _)), Some(cursor)) = (g.ime.marked.clone(), g.grid.viewport.cursor) else {
        return;
    };
    let at = (
        i32::from(cursor.column) * cw,
        g.row_y(cursor.row, ch).round() as i32,
    );
    let frame = Frame {
        cw,
        ch,
        base,
        dpi: 96,
        focused: true,
        blink_on: true,
    };
    g.paint.draw_marked(dc, &text, at, &frame, colors);
}
