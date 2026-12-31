//! The test driver's table hooks on Win32: readbacks of what a table
//! holds and draws, and where the driver's real input goes (`driver.rs`
//! posts it through the platform's message delivery).

use std::rc::Rc;

use aluminium_core::inspect::{PresentedFrame, TableRowSnapshot, TableSelectionSnapshot};
use aluminium_core::protocol::WidgetId;

use super::{read, table_dpi, with};
use crate::logic::to_px;
use crate::win32::Win32Content;

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClientRect, PeekMessageW, PostMessageW, SetCursorPos, GA_ROOT, MSG,
    PM_NOREMOVE, WM_MOUSEWHEEL,
};

fn missing(id: WidgetId) -> String {
    format!("widget {} is not a table", id.0)
}

pub(in super::super) fn rows(
    shared: &Win32Content,
    id: WidgetId,
) -> Result<Vec<TableRowSnapshot>, String> {
    read(shared, id, |t| t.state.snapshot_rows()).ok_or_else(|| missing(id))
}

pub(in super::super) fn selection(
    shared: &Win32Content,
    id: WidgetId,
) -> Result<TableSelectionSnapshot, String> {
    read(shared, id, |t| {
        TableSelectionSnapshot::new(t.state.revision, t.state.selection.clone(), t.state.lead)
    })
    .ok_or_else(|| missing(id))
}

pub(in super::super) fn rows_in_view(
    shared: &Win32Content,
    id: WidgetId,
) -> Result<Vec<u32>, String> {
    read(shared, id, |t| t.state.rows_in_view()).ok_or_else(|| missing(id))
}

pub(in super::super) fn presented(
    shared: &Win32Content,
    id: WidgetId,
) -> Result<Vec<PresentedFrame>, String> {
    with(shared, id, |t| t.state.take_frames()).ok_or_else(|| missing(id))
}

/// Where table `id` is scrolled to, for an error: its offset, how far it
/// goes and its height, points, and the rows in view.
pub(in super::super) fn scrolled(shared: &Win32Content, id: WidgetId) -> Result<String, String> {
    read(shared, id, |t| {
        let rows = t.state.rows_in_view();
        format!(
            "at {:.1} of 0..{:.1}, {:.1} high, showing rows {:?}..={:?}",
            t.state.offset(),
            t.state.max_offset(),
            t.state.viewport().1,
            rows.first(),
            rows.last(),
        )
    })
    .ok_or_else(|| missing(id))
}

/// The windows that decide where a wheel over table `id` goes, for an error:
/// the one under the middle of its rows, and the one in the foreground.
pub(in super::super) fn wheel_goes_to(
    shared: &Win32Content,
    id: WidgetId,
) -> Result<String, String> {
    use super::super::driver_front::describe_window;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, WindowFromPoint};
    let body = read(shared, id, |t| t.body).ok_or_else(|| missing(id))?;
    let mut r = RECT::default();
    // SAFETY: plain queries about a live window of this thread and the desktop.
    let (at, under, front) = unsafe {
        let _ = GetClientRect(body, &mut r);
        let mut at = POINT {
            x: r.right / 2,
            y: r.bottom / 2,
        };
        let _ = ClientToScreen(body, &mut at);
        (at, WindowFromPoint(at), GetForegroundWindow())
    };
    Ok(format!(
        "at ({}, {}) is {}; in the foreground is {}",
        at.x,
        at.y,
        describe_window(under),
        describe_window(front)
    ))
}

/// The top-level window of table `id` and the screen point of row
/// `index`'s middle, a little in from its leading edge (clear of the
/// selection indicator and any hosted view); `Err` when the row is not in
/// view.
pub(in super::super) fn row_point(
    shared: &Win32Content,
    id: WidgetId,
    index: u32,
) -> Result<(POINT, HWND), String> {
    let dpi = table_dpi(shared, id);
    let (body, y) = read(shared, id, |t| {
        if index >= t.state.count {
            return Err(format!(
                "table {} has {} rows, not row {index}",
                id.0, t.state.count
            ));
        }
        if !t.state.rows_in_view().contains(&index) {
            return Err(format!("row {index} of table {} is not in view", id.0));
        }
        // The visible part of the row, its middle.
        let (_, viewport) = t.state.viewport();
        let top = (t.state.top_of(index) - t.state.offset()).max(0.0);
        let bottom = (t.state.top_of(index) + f64::from(t.state.height_of(index))
            - t.state.offset())
        .min(viewport);
        Ok((t.body, ((top + bottom) / 2.0) as f32))
    })
    .ok_or_else(|| missing(id))??;
    let mut p = POINT {
        x: to_px(12.0, dpi),
        y: to_px(y, dpi),
    };
    // SAFETY: plain queries on a live window.
    let root = unsafe {
        let _ = ClientToScreen(body, &mut p);
        GetAncestor(body, GA_ROOT)
    };
    Ok((p, root))
}

/// Where table `id` stands against scrolling row `top` to its top edge:
/// `Ok(true)` when it is there.
pub(in super::super) fn at_top(
    shared: &Win32Content,
    id: WidgetId,
    top: u32,
) -> Result<bool, String> {
    read(shared, id, |t| {
        let offset = t.state.offset();
        let target = t.state.top_of(top).min(t.state.max_offset());
        t.state.rows_in_view().first() == Some(&top) || (offset - target).abs() < 0.01
    })
    .ok_or_else(|| missing(id))
}

/// Post the wheel messages that move table `id` toward row `top` at its
/// top edge, as a wheel or touchpad does: as many as the distance needs
/// (a message carries at most `i16::MAX` units; at most [`MAX_POSTED`] at
/// a time), their deltas the share of a notch the distance needs (the
/// table keeps what does not make a whole pixel). `Ok(false)` when the
/// table cannot move closer.
pub(in super::super) fn wheel_toward(
    shared: &Rc<Win32Content>,
    id: WidgetId,
    top: u32,
) -> Result<bool, String> {
    let dpi = table_dpi(shared, id);
    let scale = f64::from(dpi) / 96.0;
    let lines = super::super::widget_procs::wheel_scroll_lines();
    if lines == 0 {
        return Err("the system scrolls no lines a wheel notch".into());
    }
    let (body, remaining, per_notch) = read(shared, id, |t| {
        let target = t.state.top_of(top).min(t.state.max_offset());
        // Whole pixels, rounded up: the row's top at or above the edge.
        let target_px = (target * scale - 1e-6).ceil();
        let now_px = t.state.offset() * scale;
        let line = f64::from(t.state.estimate()) * scale;
        let (_, vh) = t.state.viewport();
        let per_notch = if lines == crate::scroll_indicator::WHEEL_PAGE {
            vh * scale
        } else {
            f64::from(lines) * line
        };
        (t.body, target_px - now_px, per_notch)
    })
    .ok_or_else(|| missing(id))?;
    // Wheel messages still queued from the last call: the distance is not
    // settled yet, and more now would overshoot.
    let mut queued = MSG::default();
    // SAFETY: msg is valid for writes; a filtered peek that removes nothing.
    if unsafe {
        PeekMessageW(
            &mut queued,
            Some(body),
            WM_MOUSEWHEEL,
            WM_MOUSEWHEEL,
            PM_NOREMOVE,
        )
    }
    .as_bool()
    {
        return Ok(true);
    }
    if remaining.abs() < 0.01 || per_notch <= 0.0 {
        return Ok(false);
    }
    let units = remaining * f64::from(crate::scroll_indicator::WHEEL_DELTA) / per_notch;
    let mut delta = -(units.round() as i64);
    if delta == 0 {
        delta = if remaining > 0.0 { -1 } else { 1 };
    }
    let mut messages = Vec::new();
    while delta != 0 && messages.len() < MAX_POSTED {
        let one = delta.clamp(i64::from(i16::MIN), i64::from(i16::MAX));
        messages.push(one as i16);
        delta -= one;
    }
    let mut r = RECT::default();
    // SAFETY: plain queries and a post to a live window of this thread.
    unsafe {
        let _ = GetClientRect(body, &mut r);
        let mut p = POINT {
            x: r.right / 2,
            y: r.bottom / 2,
        };
        let _ = ClientToScreen(body, &mut p);
        let _ = SetCursorPos(p.x, p.y);
        let lparam = (p.x as i16 as u16 as isize) | ((p.y as i16 as u16 as isize) << 16);
        for delta in messages {
            PostMessageW(
                Some(body),
                WM_MOUSEWHEEL,
                WPARAM((delta as u16 as usize) << 16),
                LPARAM(lparam),
            )
            .map_err(|e| e.to_string())?;
        }
    }
    Ok(true)
}

/// The most wheel messages [`wheel_toward`] posts at a time: a fling
/// across a million rows, well inside the message queue's limit.
const MAX_POSTED: usize = 1024;
