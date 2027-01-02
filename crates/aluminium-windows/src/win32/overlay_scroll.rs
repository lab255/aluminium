//! Fluent's overlay scroll bar, drawn (R5-W12).
//!
//! A classic Win32 scroll bar takes a 17-point gutter out of the view and
//! paints it as a band of its own colour beside every scrolling page; a
//! multi-line `EDIT`'s has arrow buttons. WinUI's scroll bar floats over
//! the content instead: a thin rounded indicator that widens under the
//! pointer. Scroll views (`WidgetKind::Scroll`) and text areas are created
//! without `WS_VSCROLL`, the core is told scroll bars take no room
//! (`Win32Measurer::scrollbar_inset` is 0), and this module keeps one
//! indicator per scrolled widget:
//!
//! * a child window of the widget's parent, placed directly above the
//!   widget in z-order and shaped to a pill (`SetWindowRgn`), so nothing
//!   around it is covered and the widget's own drawing (an `EDIT` draws
//!   text outside `WM_PAINT`) never paints over it;
//! * shown only while the content overflows, sized to the visible share,
//!   3 points wide, 6 under the pointer or while dragged;
//! * dragged to scroll: a scroll view through `frames::scroll_to`, a text
//!   area by lines (`EM_LINESCROLL`).
//!
//! The wheel, the keyboard and UI Automation scroll as before; the
//! indicator follows ([`update`]). Overlay, not a themed classic bar: a
//! themed bar still takes the gutter, which is what the review measured.

use std::ffi::c_void;
use std::rc::Rc;

use aluminium_core::protocol::{Rgba, WidgetId, WidgetKind};

use super::palette::{sys_color, Palette};
use super::util::colorref;
use super::Win32Content;
use crate::scroll_indicator;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, EndPaint, FillRect,
    InvalidateRect, MapWindowPoints, SetWindowRgn, PAINTSTRUCT,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetCapture, IsWindowEnabled, ReleaseCapture, SetCapture, TrackMouseEvent,
    TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetClientRect, GetCursorPos, GetParent, GetPropW, GetWindow,
    GetWindowRect, IsWindowVisible, RemovePropW, SendMessageW, SetPropW, SetWindowPos, GW_HWNDPREV,
    HTTRANSPARENT, HWND_TOP, SET_WINDOW_POS_FLAGS, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, WINDOW_EX_STYLE, WM_CAPTURECHANGED, WM_ERASEBKGND,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST, WM_PAINT, WS_CHILD, WS_CLIPSIBLINGS,
};

/// The indicator's window class.
pub(super) const INDICATOR_CLASS: PCWSTR = w!("AluminiumScrollIndicator");

/// Window properties of an indicator: the widget it scrolls, whether the
/// pointer is over it, and a drag's start (screen y, position).
const OF: PCWSTR = w!("AluminiumIndicatorOf");
const HOT: PCWSTR = w!("AluminiumIndicatorHot");
const DRAG_Y: PCWSTR = w!("AluminiumIndicatorDragY");
const DRAG_POS: PCWSTR = w!("AluminiumIndicatorDragPos");

// The sizes are those of the thumb a table draws (`scroll_indicator`).
/// Widths in points: at rest, and under the pointer or dragged.
const THIN: f32 = scroll_indicator::THIN as f32;
const WIDE: f32 = scroll_indicator::WIDE as f32;
/// The gap to the widget's trailing edge and its ends, points.
const INSET: f32 = scroll_indicator::INSET as f32;
/// The shortest indicator, points.
const MIN_LENGTH: f32 = scroll_indicator::MIN_LENGTH as f32;
/// The point left clear beside the thumb at its widest.
const BESIDE: f32 = 1.0;

/// How far in from a scroll view's trailing edge the thumb reaches at its
/// widest, with the point beside it: what `ScrollMetrics::clearance` tells
/// the core, points.
pub(super) const CLEARANCE: f32 = INSET + WIDE + BESIDE;

/// Where a widget is scrolled, in its own units (pixels for a scroll
/// view, lines for a text area): the first visible, how many are visible,
/// how many there are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Extent {
    pub(super) offset: i32,
    pub(super) visible: i32,
    pub(super) total: i32,
}

impl Extent {
    fn overflows(self) -> bool {
        self.total > self.visible && self.visible > 0
    }

    fn range(self) -> i32 {
        (self.total - self.visible).max(0)
    }
}

/// The indicator's span along a track `track` pixels long: (start, length).
pub(super) fn thumb(extent: Extent, track: i32, min: i32) -> (i32, i32) {
    if !extent.overflows() || track <= 0 {
        return (0, track.max(0));
    }
    let length = ((track as i64 * extent.visible as i64 / extent.total as i64) as i32)
        .max(min)
        .min(track);
    let room = track - length;
    let at = extent.offset.clamp(0, extent.range());
    let start = (room as i64 * at as i64 / extent.range().max(1) as i64) as i32;
    (start, length)
}

/// Pixels kept clear at each end of the track: the inset, and for a text
/// area its frame (`field_frame.rs`), which the indicator stays inside.
/// Painting and dragging both measure the track this way.
pub(super) fn track_ends(kind: WidgetKind, s: f32) -> i32 {
    let px = |pt: f32| (pt * s).round() as i32;
    px(INSET)
        + if kind == WidgetKind::TextArea {
            px(4.0)
        } else {
            0
        }
}

/// [`CLEARANCE`] in pixels, each part rounded as the thumb is: what a focus
/// ring leaves to it, at rest too, so that the thumb never crosses it.
pub(super) fn room(dpi: u32) -> i32 {
    let px = |pt: f32| (pt * dpi as f32 / 96.0).round() as i32;
    px(INSET) + px(WIDE).max(2) + px(BESIDE)
}

/// The gap beside the thumb, pixels, with a ring `ring` pixels deep round what
/// it scrolls: past the ring, as far as the thumb at its widest still stays in
/// [`room`], which the layout keeps clear. A ring thicker than Fluent's runs
/// on under it.
pub(super) fn beside(ring: i32, dpi: u32) -> i32 {
    let px = |pt: f32| (pt * dpi as f32 / 96.0).round() as i32;
    px(INSET).max(ring).min(room(dpi) - px(WIDE).max(2))
}

/// Where the thumb runs in target `id`, `size` pixels large: the track's top
/// and length, and the gap beside the thumb, all inside the focus ring of a
/// list it scrolls while that is round the list.
fn track(shared: &Win32Content, id: WidgetId, kind: WidgetKind, s: f32, size: (i32, i32)) -> Along {
    let inset = (INSET * s).round() as i32;
    let ring = super::list_focus::ring_over(shared, id, size);
    let ends = track_ends(kind, s);
    let past = |edge: i32| (edge - inset).max(0);
    let top = ends + past(ring.top);
    Along {
        top,
        length: (size.1 - top - ends - past(ring.bottom)).max(0),
        beside: beside(ring.right, (s * 96.0).round() as u32),
    }
}

/// See [`track`].
struct Along {
    top: i32,
    length: i32,
    beside: i32,
}

/// The position a drag of `dy` pixels from `from` reaches.
pub(super) fn dragged(extent: Extent, track: i32, min: i32, from: i32, dy: i32) -> i32 {
    let (_, length) = thumb(extent, track, min);
    let room = (track - length).max(1);
    let to = from as i64 + dy as i64 * extent.range() as i64 / room as i64;
    (to as i32).clamp(0, extent.range())
}

fn extent(shared: &Rc<Win32Content>, id: WidgetId, kind: WidgetKind, hwnd: HWND) -> Option<Extent> {
    match kind {
        WidgetKind::Scroll => {
            let (offset, _line, viewport, max_off) = super::frames::snapshot_scroll(shared, id)?;
            Some(Extent {
                offset,
                visible: viewport,
                total: viewport + max_off,
            })
        }
        WidgetKind::TextArea => {
            use windows::Win32::UI::Controls::{
                EM_GETFIRSTVISIBLELINE, EM_GETLINECOUNT, EM_GETRECT,
            };
            let line = super::subclass::line_height(hwnd)?.max(1);
            let mut r = RECT::default();
            // SAFETY: plain messages to a live EDIT; r is valid for writes.
            let (first, count) = unsafe {
                SendMessageW(
                    hwnd,
                    EM_GETRECT,
                    None,
                    Some(LPARAM(&mut r as *mut RECT as isize)),
                );
                (
                    SendMessageW(hwnd, EM_GETFIRSTVISIBLELINE, None, None).0 as i32,
                    SendMessageW(hwnd, EM_GETLINECOUNT, None, None).0 as i32,
                )
            };
            Some(Extent {
                offset: first,
                visible: ((r.bottom - r.top) / line).max(1),
                total: count,
            })
        }
        _ => None,
    }
}

/// Whether text area `id` has more lines than it shows.
pub(super) fn has_more_lines(shared: &Rc<Win32Content>, id: WidgetId) -> bool {
    let hwnd = match shared.try_state() {
        Ok(st) => st.widgets.get(&id.0).map(|w| w.hwnd),
        Err(_) => None,
    };
    let of = |hwnd| extent(shared, id, WidgetKind::TextArea, hwnd);
    hwnd.and_then(of).is_some_and(Extent::overflows)
}

/// Scroll text area `id` down by the whole lines in `by` pixels: those that are left, and
/// whether it went, if it was to.
pub(super) fn scroll_lines(
    shared: &Rc<Win32Content>,
    id: WidgetId,
    by: i32,
) -> (i32, Option<bool>) {
    let hwnd = match shared.try_state() {
        Ok(st) => st.widgets.get(&id.0).map(|w| w.hwnd),
        Err(_) => None,
    };
    let Some((hwnd, line)) = hwnd.and_then(|h| Some((h, super::subclass::line_height(h)?.max(1))))
    else {
        return (0, Some(false));
    };
    let offset = || extent(shared, id, WidgetKind::TextArea, hwnd).map(|now| now.offset);
    let went = (by / line != 0).then(|| {
        let was = offset();
        if let Some(was) = was {
            scroll_to(shared, id, WidgetKind::TextArea, hwnd, was + by / line);
        }
        offset() != was
    });
    (by % line, went)
}

fn scroll_to(shared: &Rc<Win32Content>, id: WidgetId, kind: WidgetKind, hwnd: HWND, to: i32) {
    match kind {
        WidgetKind::Scroll => super::frames::scroll_to(shared, id, to),
        WidgetKind::TextArea => {
            use windows::Win32::UI::Controls::{EM_GETFIRSTVISIBLELINE, EM_LINESCROLL};
            // SAFETY: plain messages to a live EDIT.
            unsafe {
                let first = SendMessageW(hwnd, EM_GETFIRSTVISIBLELINE, None, None).0 as i32;
                SendMessageW(
                    hwnd,
                    EM_LINESCROLL,
                    Some(WPARAM(0)),
                    Some(LPARAM((to - first) as isize)),
                );
            }
            update(shared, id);
        }
        _ => {}
    }
}

fn prop(hwnd: HWND, name: PCWSTR) -> isize {
    // SAFETY: a plain query on a live window.
    unsafe { GetPropW(hwnd, name) }.0 as isize
}

fn set_prop(hwnd: HWND, name: PCWSTR, value: isize) {
    // SAFETY: a live window of this thread; plain integers, removed with
    // the window.
    let _ = unsafe { SetPropW(hwnd, name, Some(HANDLE(value as *mut c_void))) };
}

/// The indicator's colour: `ControlStrongFillColorDefault` over the page.
pub(super) fn color(palette: Palette) -> Rgba {
    use windows::Win32::Graphics::Gdi::COLOR_WINDOWTEXT;
    let over = |c: Rgba| super::palette::composite(c, palette.face());
    match palette {
        Palette::Light => over(Rgba::new(0, 0, 0, 114)),
        Palette::Dark => over(Rgba::new(255, 255, 255, 139)),
        Palette::HighContrast => sys_color(COLOR_WINDOWTEXT),
    }
}

/// Make the indicator for widget `id` (`target` its window).
fn create(shared: &Rc<Win32Content>, id: WidgetId, target: HWND) -> Option<HWND> {
    // SAFETY: a plain query.
    let parent = unsafe { GetParent(target) }.ok()?;
    let raw = Rc::into_raw(shared.clone());
    // SAFETY: a child of a live window; `raw` is released by the window's
    // WM_NCDESTROY (`procs::handle_lifecycle`), or below if creation fails.
    let created = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            INDICATOR_CLASS,
            PCWSTR::null(),
            WS_CHILD | WS_CLIPSIBLINGS,
            0,
            0,
            0,
            0,
            Some(parent),
            None,
            Some(shared.kit.hinstance),
            Some(raw as *const c_void),
        )
    };
    match created {
        Ok(hwnd) => {
            set_prop(hwnd, OF, id.0 as isize);
            Some(hwnd)
        }
        Err(_) => {
            // SAFETY: the window that would own it was never created.
            unsafe { drop(Rc::from_raw(raw)) };
            None
        }
    }
}

/// Place, size and show (or hide) widget `id`'s indicator, making it the
/// first time its content overflows.
pub(super) fn update(shared: &Rc<Win32Content>, id: WidgetId) {
    let Some((target, kind, existing, dpi, classic)) = ({
        let st = shared.state.borrow();
        st.widgets.get(&id.0).map(|w| {
            let dpi = st.shell.dpi(w.window);
            (w.hwnd, w.kind, w.indicator, dpi, w.classic_bars)
        })
    }) else {
        return;
    };
    // `ScrollBars::Classic` keeps the themed WS_VSCROLL bar instead.
    if classic || !matches!(kind, WidgetKind::Scroll | WidgetKind::TextArea) {
        return;
    }
    let extent = extent(shared, id, kind, target);
    // SAFETY: a plain query.
    let shown = unsafe { IsWindowVisible(target) }.as_bool();
    let overflows = shown && extent.is_some_and(|e| e.overflows());
    let indicator = match (existing.is_invalid(), overflows) {
        (true, false) => return,
        (true, true) => {
            let Some(made) = create(shared, id, target) else {
                return;
            };
            if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                w.indicator = made;
            }
            made
        }
        (false, _) => existing,
    };
    if !overflows {
        // SAFETY: a live window of this thread.
        unsafe {
            let _ = SetWindowPos(
                indicator,
                None,
                0,
                0,
                0,
                0,
                SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        return;
    }
    let Some(extent) = extent else {
        return;
    };
    let s = dpi as f32 / 96.0;
    let px = |pt: f32| (pt * s).round() as i32;
    // SAFETY: plain window-manager queries; the rectangle is valid for
    // writes and mapped in place.
    let (rect, after) = unsafe {
        let mut r = RECT::default();
        let _ = GetWindowRect(target, &mut r);
        let parent = GetParent(target).unwrap_or_default();
        let mut pts = [
            POINT {
                x: r.left,
                y: r.top,
            },
            POINT {
                x: r.right,
                y: r.bottom,
            },
        ];
        MapWindowPoints(None, Some(parent), &mut pts);
        // Directly above the target: after the window above it, or first
        // when it is the topmost (never above a scrim or anything else
        // covering the target).
        let prev = GetWindow(target, GW_HWNDPREV).ok();
        (
            RECT {
                left: pts[0].x,
                top: pts[0].y,
                right: pts[1].x,
                bottom: pts[1].y,
            },
            prev,
        )
    };
    let wide = prop(indicator, HOT) != 0 || unsafe { GetCapture() } == indicator;
    let width = px(if wide { WIDE } else { THIN }).max(2);
    let size = (rect.right - rect.left, rect.bottom - rect.top);
    let along = track(shared, id, kind, s, size);
    let (start, length) = thumb(extent, along.length, px(MIN_LENGTH));
    let x = rect.right
        - along.beside
        - width
        - if kind == WidgetKind::TextArea {
            px(2.0)
        } else {
            0
        };
    let y = rect.top + along.top + start;
    // SAFETY: live windows of this thread; the region is handed to the
    // window, which owns and deletes it.
    unsafe {
        let mut was = RECT::default();
        let _ = GetClientRect(indicator, &mut was);
        let resized = was.right != width || was.bottom != length;
        let (after, keep) = match after {
            Some(above) if above == indicator => (None, SWP_NOZORDER),
            Some(above) => (Some(above), SET_WINDOW_POS_FLAGS(0)),
            None => (Some(HWND_TOP), SET_WINDOW_POS_FLAGS(0)),
        };
        let _ = SetWindowPos(
            indicator,
            after,
            x,
            y,
            width,
            length,
            SWP_SHOWWINDOW | SWP_NOACTIVATE | keep,
        );
        // A disabled target (or a window an alert disabled) takes no
        // input through its thumb either: a disabled window is not hit.
        let usable = super::window::usable(target);
        if IsWindowEnabled(indicator).as_bool() != usable {
            let _ = EnableWindow(indicator, usable);
        }
        if resized {
            let region = CreateRoundRectRgn(0, 0, width + 1, length + 1, width, width);
            SetWindowRgn(indicator, Some(region), true);
        }
        let _ = InvalidateRect(Some(indicator), None, false);
    }
}

/// Every indicator placed again: after a batch, siblings and frames may
/// have moved.
pub(super) fn update_all(shared: &Rc<Win32Content>) {
    let ids: Vec<WidgetId> = shared
        .state
        .borrow()
        .widgets
        .iter()
        .filter(|(_, w)| matches!(w.kind, WidgetKind::Scroll | WidgetKind::TextArea))
        .map(|(id, _)| WidgetId(*id))
        .collect();
    for id in ids {
        update(shared, id);
    }
}

/// Destroy widget `id`'s indicator, if it has one (`indicator`).
pub(super) fn destroy(indicator: HWND) {
    if indicator.is_invalid() {
        return;
    }
    // SAFETY: a window this module made.
    unsafe {
        let _ = RemovePropW(indicator, OF);
        let _ = RemovePropW(indicator, HOT);
        let _ = RemovePropW(indicator, DRAG_Y);
        let _ = RemovePropW(indicator, DRAG_POS);
        let _ = DestroyWindow(indicator);
    }
}

/// The widget whose thumb `hwnd` is, if it is one.
pub(super) fn scrolled_by(st: &super::state::ContentState, hwnd: HWND) -> Option<WidgetId> {
    let id = WidgetId(prop(hwnd, OF) as u64);
    let w = st.widgets.get(&id.0)?;
    (w.indicator == hwnd).then_some(id)
}

/// Whether scroll view `id` lies behind a modal surface, so its thumb takes
/// no input. With the state borrowed that cannot be told: it takes none.
pub(super) fn covered(shared: &Win32Content, id: WidgetId) -> bool {
    let state = shared.try_state();
    state.map_or(true, |st| super::widget_keys::behind_modal(&st, id))
}

/// Window procedure for indicators.
pub(super) unsafe extern "system" fn indicator_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: this proc is only registered for the indicator class.
    unsafe { super::procs::class_proc(hwnd, msg, wparam, lparam, indicator_message) }
}

fn indicator_message(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    msg: u32,
    _wparam: WPARAM,
    _lparam: LPARAM,
) -> Option<LRESULT> {
    let id = WidgetId(prop(hwnd, OF) as u64);
    let target = {
        let st = shared.state.borrow();
        st.widgets.get(&id.0).map(|w| (w.hwnd, w.kind))
    };
    match msg {
        WM_ERASEBKGND => Some(LRESULT(1)),
        // Behind a modal surface (a dialog's scrim) the thumb is covered:
        // the pointer passes through it to what the scrim does with it.
        WM_NCHITTEST if covered(shared, id) => Some(LRESULT(HTTRANSPARENT as isize)),
        WM_PAINT => {
            // The curves that cut what it scrolls cut it too.
            let (palette, behind) = {
                let st = shared.state.borrow();
                let palette = super::widget_procs::palette_at(&st, hwnd);
                let behind = super::behind::behind_cut(&st, id, hwnd);
                (
                    palette,
                    behind.unwrap_or_else(|| super::behind::Behind::face(palette.face())),
                )
            };
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: this window's WM_PAINT; the brush is deleted here.
            unsafe {
                let hdc = BeginPaint(hwnd, &mut ps);
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                super::draw::paint_clipped(shared, hdc, &r, &behind, |dc| {
                    let brush = CreateSolidBrush(colorref(color(palette)));
                    FillRect(dc, &r, brush);
                    let _ = DeleteObject(brush.into());
                    true
                });
                let _ = EndPaint(hwnd, &ps);
            }
            Some(LRESULT(0))
        }
        WM_LBUTTONDOWN => {
            let (target, kind) = target?;
            if !super::window::usable(target) || covered(shared, id) {
                return Some(LRESULT(0));
            }
            let mut p = POINT::default();
            // SAFETY: plain queries; p is valid for writes.
            unsafe {
                let _ = GetCursorPos(&mut p);
                SetCapture(hwnd);
            }
            let from = extent(shared, id, kind, target).map_or(0, |e| e.offset);
            set_prop(hwnd, DRAG_Y, p.y as isize);
            set_prop(hwnd, DRAG_POS, from as isize);
            update(shared, id);
            Some(LRESULT(0))
        }
        WM_MOUSEMOVE => {
            // SAFETY: a plain query.
            if unsafe { GetCapture() } == hwnd {
                let (target, kind) = target?;
                let extent = extent(shared, id, kind, target)?;
                let mut p = POINT::default();
                // SAFETY: p is valid for writes.
                let _ = unsafe { GetCursorPos(&mut p) };
                let dy = p.y - prop(hwnd, DRAG_Y) as i32;
                let (dpi, track) = {
                    let st = shared.state.borrow();
                    let dpi = st.widgets.get(&id.0).map_or(96, |w| st.shell.dpi(w.window));
                    let mut r = RECT::default();
                    // SAFETY: a plain query.
                    let _ = unsafe { GetWindowRect(target, &mut r) };
                    let s = dpi as f32 / 96.0;
                    (
                        dpi,
                        track(shared, id, kind, s, (r.right - r.left, r.bottom - r.top)).length,
                    )
                };
                let s = dpi as f32 / 96.0;
                let min = (MIN_LENGTH * s).round() as i32;
                let to = dragged(extent, track, min, prop(hwnd, DRAG_POS) as i32, dy);
                scroll_to(shared, id, kind, target, to);
            } else if prop(hwnd, HOT) == 0 {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                // SAFETY: tme is valid; hwnd is live.
                let _ = unsafe { TrackMouseEvent(&mut tme) };
                set_prop(hwnd, HOT, 1);
                update(shared, id);
            }
            Some(LRESULT(0))
        }
        WM_MOUSELEAVE => {
            set_prop(hwnd, HOT, 0);
            update(shared, id);
            Some(LRESULT(0))
        }
        WM_LBUTTONUP => {
            // SAFETY: releases this thread's capture.
            let _ = unsafe { ReleaseCapture() };
            Some(LRESULT(0))
        }
        WM_CAPTURECHANGED => {
            update(shared, id);
            Some(LRESULT(0))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_indicator_is_the_visible_share_of_the_track() {
        let e = Extent {
            offset: 0,
            visible: 100,
            total: 400,
        };
        assert_eq!(thumb(e, 200, 24), (0, 50));
        let end = Extent { offset: 300, ..e };
        assert_eq!(thumb(end, 200, 24), (150, 50));
        // Never shorter than the minimum.
        let long = Extent { total: 40_000, ..e };
        assert_eq!(thumb(long, 200, 24).1, 24);
    }

    #[test]
    fn dragging_the_indicator_moves_the_content_in_proportion() {
        let e = Extent {
            offset: 0,
            visible: 100,
            total: 400,
        };
        // The thumb's 150 pixels of room cover the 300 of range.
        assert_eq!(dragged(e, 200, 24, 0, 75), 150);
        assert_eq!(dragged(e, 200, 24, 0, 1_000), 300);
        assert_eq!(dragged(e, 200, 24, 100, -1_000), 0);
    }
}
