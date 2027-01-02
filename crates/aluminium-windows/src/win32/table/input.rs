//! A table's input on Win32: the pointer over its rows and header, the
//! wheel and touchpad, the scroll indicators, keys and the context menu.
//!
//! Clicks follow the headless reference (`headless/table.rs`): a press on
//! a row focuses the table; its release over the same row (by id, or by
//! place at the same revision for a placeholder) is a click, which selects
//! by the shared rules and then activates the row if the model activates
//! on that click and the row is still there. A disabled row is clicked as
//! any other: the core answers with the selection it keeps (the W6-C
//! ruling).

use std::rc::Rc;

use aluminium_core::protocol::{ActivationTargets, Event, Key, Modifiers, RowRef, WidgetId};
use aluminium_core::rows::KeyOutcome;
use aluminium_core::theme::ControlState;

use super::super::fingers::Kept;
use super::super::modals::Began;
use super::super::pan::Ways;
use super::super::util::{signed_x, signed_y, wheel_delta};
use super::super::window::focus_cues_shown;
use super::{
    invalidate, invalidate_header, layout, place_hosts, read, step_now, table_of, with, Table,
};
use crate::logic::{to_pt, to_px};
use crate::scroll_indicator::Press;
use crate::table_rules::{header_at, Resize};
use crate::win32::Win32Content;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, EndPaint, ScreenToClient, HDC, PAINTSTRUCT,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetDoubleClickTime, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent,
    TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetMessageTime, GetSystemMetrics, GetWindowRect, LoadCursorW, SetCursor,
    WindowFromPoint, DLGC_WANTARROWS, DLGC_WANTCHARS, HTCLIENT, IDC_ARROW, IDC_SIZEWE,
    SM_CXDOUBLECLK, SM_CYDOUBLECLK, WM_CAPTURECHANGED, WM_CONTEXTMENU, WM_ERASEBKGND,
    WM_GETDLGCODE, WM_GETOBJECT, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_PAINT, WM_PRINTCLIENT, WM_RBUTTONDOWN, WM_SETCURSOR, WM_SETFOCUS, WM_SIZE,
    WM_UPDATEUISTATE,
};

/// `MK_SHIFT` and `MK_CONTROL` in a mouse message's `wParam`.
const MK_SHIFT: usize = 0x4;
const MK_CONTROL: usize = 0x8;

/// A primary press on a row, until its release.
pub(in super::super) struct RowPress {
    pub(super) index: u32,
    modifiers: Modifiers,
    /// Which click of a series on this row it is; 0 for none.
    count: u32,
}

/// A column being resized from the header.
struct Resizing {
    of: Resize,
    start_x: i32,
}

/// The header's pointer state.
#[derive(Default)]
pub(in super::super) struct HeaderState {
    hovered: Option<usize>,
    pressed: Option<usize>,
    resizing: Option<Resizing>,
}

impl HeaderState {
    /// The state column `index`'s header is drawn in.
    pub(super) fn state_of(&self, index: usize) -> ControlState {
        if self.pressed == Some(index) {
            ControlState::Pressed
        } else if self.hovered == Some(index) && self.resizing.is_none() {
            ControlState::Hover
        } else {
            ControlState::Rest
        }
    }
}

fn modifiers_of(wparam: WPARAM) -> Modifiers {
    let mut m = Modifiers::NONE;
    if wparam.0 & MK_SHIFT != 0 {
        m |= Modifiers::SHIFT;
    }
    if wparam.0 & MK_CONTROL != 0 {
        m |= Modifiers::CONTROL;
    }
    m
}

fn client_size(hwnd: HWND) -> (i32, i32) {
    let mut r = RECT::default();
    // SAFETY: plain query.
    unsafe {
        let _ = GetClientRect(hwnd, &mut r);
    }
    (r.right, r.bottom)
}

fn track_leave(hwnd: HWND) {
    let mut track = TRACKMOUSEEVENT {
        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    // SAFETY: a valid, sized TRACKMOUSEEVENT.
    unsafe {
        let _ = TrackMouseEvent(&mut track);
    }
}

fn paint_with(hwnd: HWND, msg: u32, wparam: WPARAM, paint: impl FnOnce(HDC)) -> LRESULT {
    if msg == WM_PRINTCLIENT {
        paint(HDC(wparam.0 as *mut std::ffi::c_void));
        return LRESULT(0);
    }
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: this window's WM_PAINT; the DC is released by EndPaint.
    unsafe {
        let hdc = BeginPaint(hwnd, &mut ps);
        paint(hdc);
        let _ = EndPaint(hwnd, &ps);
    }
    LRESULT(0)
}

/// Whether the user may change the table now.
fn enabled(shared: &Win32Content, id: WidgetId) -> bool {
    let hwnd = read(shared, id, |t| t.hwnd);
    hwnd.is_some_and(|hwnd| super::super::set_aside::may_change(shared, hwnd))
}

/// Focus the table for a pointer press, and report it before the press's
/// own events, as the headless reference orders them.
fn focus_for_press(shared: &Rc<Win32Content>, id: WidgetId) {
    let Some(hwnd) = read(shared, id, |t| t.hwnd) else {
        return;
    };
    let _ = with(shared, id, |t| {
        t.cues = false;
        t.on_title = None;
    });
    // SAFETY: a live window of this thread.
    unsafe {
        let _ = SetFocus(Some(hwnd));
    }
    step_now(shared);
}

// ---------------------------------------------------------------------------
// The table window: header, focus, keys' dialog code
// ---------------------------------------------------------------------------

pub(super) fn table_message(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    // First: it may come while the state is borrowed.
    if msg == super::super::window::asked_message() {
        super::super::asked::arrived(shared, hwnd, wparam.0);
        return Some(LRESULT(0));
    }
    let id = table_of(shared, hwnd)?;
    match msg {
        WM_ERASEBKGND => Some(LRESULT(1)),
        WM_PAINT | WM_PRINTCLIENT => Some(paint_with(hwnd, msg, wparam, |hdc| {
            super::paint::paint_table(shared, hwnd, hdc)
        })),
        WM_SIZE => {
            layout(shared, id);
            Some(LRESULT(0))
        }
        // The arrows and characters are the table's (`keyboard.rs` routes
        // them); Tab and Return go on.
        WM_GETDLGCODE => Some(LRESULT((DLGC_WANTARROWS | DLGC_WANTCHARS) as isize)),
        WM_SETFOCUS | WM_KILLFOCUS => {
            let focused = msg == WM_SETFOCUS;
            // By what was used last, as everywhere (`cues.rs`).
            let cues = !shared.shell.is_by_pointer() && focus_cues_shown(hwnd);
            let _ = with(shared, id, |t| {
                t.focused = focused;
                // Only the user's Tab brings it to the header, also when it comes back.
                if !focused {
                    t.on_title = None;
                }
                if focused {
                    t.cues = cues;
                }
                t.state.dirty = true;
            });
            invalidate_header(shared, id);
            Some(LRESULT(0))
        }
        // The window shows or hides its focus visuals, and the focus stays
        // here (Tab, on the only stop; a menu, opened from here).
        WM_UPDATEUISTATE => {
            const UIS_SET: usize = 1;
            const UIS_CLEAR: usize = 2;
            const UISF_HIDEFOCUS: usize = 0x1;
            let (action, what) = (wparam.0 & 0xFFFF, wparam.0 >> 16);
            if matches!(action, UIS_SET | UIS_CLEAR) && what & UISF_HIDEFOCUS != 0 {
                let shown = action == UIS_CLEAR;
                let _ = with(shared, id, |t| {
                    if t.focused && t.cues != shown {
                        t.cues = shown;
                        t.state.dirty = true;
                    }
                });
                invalidate(shared, id);
            }
            None // the default procedure records it
        }
        WM_GETOBJECT => super::uia::get_object(shared, hwnd, wparam, lparam),
        WM_MOUSEMOVE => {
            header_move(shared, id, hwnd, lparam);
            Some(LRESULT(0))
        }
        WM_MOUSELEAVE => {
            let _ = with(shared, id, |t| {
                t.header.hovered = None;
                t.state.dirty = true;
            });
            invalidate_header(shared, id);
            Some(LRESULT(0))
        }
        WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT => {
            let edge = read(shared, id, |t| t.header.resizing.is_some()).unwrap_or(false)
                || cursor_edge(shared, id, hwnd).is_some();
            // SAFETY: stock cursors.
            unsafe {
                let cursor = LoadCursorW(None, if edge { IDC_SIZEWE } else { IDC_ARROW });
                if let Ok(cursor) = cursor {
                    SetCursor(Some(cursor));
                }
            }
            Some(LRESULT(1))
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            header_press(shared, id, hwnd, lparam);
            Some(LRESULT(0))
        }
        WM_LBUTTONUP => {
            header_release(shared, id, hwnd, lparam);
            Some(LRESULT(0))
        }
        WM_CAPTURECHANGED => {
            let _ = with(shared, id, |t| {
                t.header.pressed = None;
                t.header.resizing = None;
                t.state.dirty = true;
            });
            invalidate_header(shared, id);
            Some(LRESULT(0))
        }
        WM_RBUTTONDOWN => {
            focus_for_press(shared, id);
            Some(LRESULT(0))
        }
        WM_CONTEXTMENU => Some(context_menu(shared, id, lparam)),
        _ => None,
    }
}

/// The header column at `x` (table client pixels) and whether `x` is on
/// its trailing edge (a resizable column's).
fn header_hit(t: &Table, x: i32, dpi: u32) -> Option<(usize, bool)> {
    header_at(&t.state, to_pt(x, dpi) as f64)
}

fn in_header(t: &Table, y: i32, dpi: u32) -> bool {
    y >= 0 && y < super::paint::header_height_px(t, dpi)
}

fn cursor_edge(shared: &Win32Content, id: WidgetId, hwnd: HWND) -> Option<usize> {
    let mut p = POINT::default();
    // SAFETY: plain queries.
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p).ok()?;
        let _ = ScreenToClient(hwnd, &mut p);
    }
    let dpi = super::dpi_of(shared, hwnd);
    read(shared, id, |t| {
        if !in_header(t, p.y, dpi) {
            return None;
        }
        header_hit(t, p.x, dpi).filter(|h| h.1).map(|h| h.0)
    })
    .flatten()
}

fn header_move(shared: &Rc<Win32Content>, id: WidgetId, hwnd: HWND, lparam: LPARAM) {
    let (x, y) = (signed_x(lparam), signed_y(lparam));
    let dpi = super::dpi_of(shared, hwnd);
    let resized = with(shared, id, |t| {
        if let Some(r) = &t.header.resizing {
            let width = r.of.by(to_pt(x - r.start_x, dpi));
            return Some((r.of.column, width));
        }
        let hit = in_header(t, y, dpi)
            .then(|| header_hit(t, x, dpi))
            .flatten()
            .map(|h| h.0);
        if hit != t.header.hovered {
            t.header.hovered = hit;
            t.state.dirty = true;
        }
        None
    })
    .flatten();
    if !read(shared, id, |t| t.tracking).unwrap_or(true) {
        track_leave(hwnd);
    }
    if let Some((column, width)) = resized {
        // Live: the core lays the columns out again and sends the model.
        shared
            .shell
            .deliver_now(Event::ColumnResized { id, column, width });
    }
    invalidate_header(shared, id);
}

fn header_press(shared: &Rc<Win32Content>, id: WidgetId, hwnd: HWND, lparam: LPARAM) {
    let (x, y) = (signed_x(lparam), signed_y(lparam));
    let dpi = super::dpi_of(shared, hwnd);
    let began = Began::now(shared);
    focus_for_press(shared, id);
    // The app may have opened a dialog at the focus.
    if !began.goes_on(shared, hwnd) {
        return;
    }
    let pressed = with(shared, id, |t| {
        if !in_header(t, y, dpi) {
            return false;
        }
        let Some((index, edge)) = header_hit(t, x, dpi) else {
            return false;
        };
        if edge {
            let of = Resize::of(&t.state, index);
            t.header.resizing = of.map(|of| Resizing { of, start_x: x });
        } else {
            t.header.pressed = Some(index);
        }
        t.state.dirty = true;
        true
    })
    .unwrap_or(false);
    if pressed {
        // SAFETY: a live window of this thread.
        unsafe {
            SetCapture(hwnd);
        }
    }
    invalidate_header(shared, id);
}

fn header_release(shared: &Rc<Win32Content>, id: WidgetId, hwnd: HWND, lparam: LPARAM) {
    let (x, y) = (signed_x(lparam), signed_y(lparam));
    let dpi = super::dpi_of(shared, hwnd);
    let sort = with(shared, id, |t| {
        let pressed = t.header.pressed.take();
        t.header.resizing = None;
        t.state.dirty = true;
        let model = t.state.model.as_ref()?;
        let index = pressed?;
        let over = in_header(t, y, dpi)
            .then(|| header_hit(t, x, dpi))
            .flatten()
            .is_some_and(|h| h.0 == index && !h.1);
        let c = &model.columns[index];
        (over && model.header && c.sortable).then_some(c.id)
    })
    .flatten();
    // SAFETY: this thread's capture.
    unsafe {
        if GetCapture() == hwnd {
            let _ = ReleaseCapture();
        }
    }
    if let Some(column) = sort {
        if enabled(shared, id) {
            shared
                .shell
                .deliver_now(Event::SortRequested { id, column });
        }
    }
    invalidate_header(shared, id);
}

// ---------------------------------------------------------------------------
// The body: rows, the wheel, the scroll indicators
// ---------------------------------------------------------------------------

pub(super) fn body_message(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    let id = table_of(shared, hwnd)?;
    match msg {
        WM_ERASEBKGND => Some(LRESULT(1)),
        WM_GETOBJECT => super::uia::get_object(shared, hwnd, wparam, lparam),
        WM_PAINT | WM_PRINTCLIENT => {
            let started = std::time::Instant::now();
            let r = paint_with(hwnd, msg, wparam, |hdc| {
                super::paint::paint_body(shared, hwnd, hdc)
            });
            if msg == WM_PAINT {
                super::painted(shared, id, started);
            }
            Some(r)
        }
        WM_MOUSEMOVE => {
            body_move(shared, id, hwnd, Some((signed_x(lparam), signed_y(lparam))));
            Some(LRESULT(0))
        }
        WM_MOUSELEAVE => {
            let _ = with(shared, id, |t| t.tracking = false);
            body_move(shared, id, hwnd, None);
            Some(LRESULT(0))
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            body_press(shared, id, hwnd, wparam, lparam);
            Some(LRESULT(0))
        }
        WM_LBUTTONUP => {
            body_release(shared, id, hwnd, lparam);
            Some(LRESULT(0))
        }
        WM_CAPTURECHANGED => {
            let changed = with(shared, id, |t| {
                let dragged = t.vbar.release() | t.hbar.release();
                // Capture lost mid-press (an alert, another window): no
                // click.
                let pressed = t.press.take().is_some();
                t.state.dirty |= dragged || pressed;
                dragged || pressed
            });
            if changed == Some(true) {
                invalidate(shared, id);
            }
            Some(LRESULT(0))
        }
        WM_RBUTTONDOWN => {
            focus_for_press(shared, id);
            Some(LRESULT(0))
        }
        WM_CONTEXTMENU => Some(context_menu(shared, id, lparam)),
        // The hosted controls' notifications and colours: the body is
        // their parent, as a scroll view's content is.
        _ => super::super::widget_procs::control_message(shared, hwnd, msg, wparam, lparam),
    }
}

/// The row of table `t` at body pixel `y`; none below the last row or in
/// a gap.
fn row_at_px(t: &Table, y: i32, dpi: u32) -> Option<u32> {
    t.state.row_at(f64::from(to_pt(y, dpi)))
}

fn body_move(shared: &Rc<Win32Content>, id: WidgetId, hwnd: HWND, at: Option<(i32, i32)>) {
    let dpi = super::table_dpi(shared, id);
    let size = client_size(hwnd);
    let mut scroll_to = None;
    let changed = with(shared, id, |t| {
        let (ve, he) = super::paint::extents(t);
        let (vt, ht) = super::paint::tracks(t, size, dpi);
        let atf = at.map(|(x, y)| (f64::from(x), f64::from(y)));
        if let Some(p) = atf {
            if let Some(to) = t.vbar.drag(ve, &vt, p) {
                scroll_to = Some((to, false));
            } else if let Some(to) = t.hbar.drag(he, &ht, p) {
                scroll_to = Some((to, true));
            }
        }
        let mut changed = t.vbar.pointer_moved(ve, &vt, atf) | t.hbar.pointer_moved(he, &ht, atf);
        let over_bar = atf.is_some_and(|p| t.vbar.takes(ve, &vt, p) || t.hbar.takes(he, &ht, p));
        let hovered = match at {
            Some((_, y)) if !over_bar => row_at_px(t, y, dpi),
            _ => None,
        };
        if hovered != t.state.hovered {
            t.state.hovered = hovered;
            changed = true;
        }
        let track = at.is_some() && !t.tracking;
        if track {
            t.tracking = true;
        }
        t.state.dirty |= changed;
        (changed, track)
    });
    if let Some((_, true)) = changed {
        track_leave(hwnd);
    }
    if let Some((to, sideways)) = scroll_to {
        scroll(
            shared,
            id,
            if sideways {
                Scroll::Sideways(to)
            } else {
                Scroll::To(to)
            },
        );
    }
    invalidate(shared, id);
}

fn body_press(shared: &Rc<Win32Content>, id: WidgetId, hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
    let (x, y) = (signed_x(lparam), signed_y(lparam));
    let dpi = super::table_dpi(shared, id);
    let size = client_size(hwnd);
    if !in_reach(shared, id) {
        return;
    }
    let began = Began::now(shared);
    // The scroll indicators take a press near their edge first.
    let bar = with(shared, id, |t| {
        let (ve, he) = super::paint::extents(t);
        let (vt, ht) = super::paint::tracks(t, size, dpi);
        let p = (f64::from(x), f64::from(y));
        match t.vbar.press(ve, &vt, p) {
            Press::Missed => match t.hbar.press(he, &ht, p) {
                Press::Missed => None,
                Press::Grabbed => Some(None),
                Press::Paged(to) => Some(Some(Scroll::Sideways(to))),
            },
            Press::Grabbed => Some(None),
            Press::Paged(to) => Some(Some(Scroll::To(to))),
        }
    })
    .flatten();
    if let Some(paged) = bar {
        // SAFETY: a live window of this thread.
        unsafe {
            SetCapture(hwnd);
        }
        if let Some(to) = paged.filter(|_| began.goes_on(shared, hwnd)) {
            scroll(shared, id, to);
        }
        invalidate(shared, id);
        return;
    }
    // SAFETY: plain queries.
    let (time, limits) = unsafe {
        (
            GetMessageTime() as u32,
            (
                GetDoubleClickTime(),
                GetSystemMetrics(SM_CXDOUBLECLK),
                GetSystemMetrics(SM_CYDOUBLECLK),
            ),
        )
    };
    let modifiers = modifiers_of(wparam);
    // The row the user saw: before the focus, whose handler may edit the
    // rows.
    let pressed = with(shared, id, |t| {
        let count = t.clicks.press(time, (x, y), 0, limits);
        let index = row_at_px(t, y, dpi);
        let count = t.state.click_of(index, count);
        t.press = Some(RowPress {
            index: index?,
            modifiers,
            count,
        });
        t.state.dirty = true;
        Some(())
    })
    .flatten();
    focus_for_press(shared, id);
    // The app may have opened a dialog at the focus.
    if !began.goes_on(shared, hwnd) {
        let _ = with(shared, id, |t| t.press = None);
        return;
    }
    if pressed.is_some() {
        // SAFETY: a live window of this thread.
        unsafe {
            SetCapture(hwnd);
        }
    }
    invalidate(shared, id);
}

/// Whether the client point `(x, y)` is on the rows of `hwnd` itself: not on
/// a view hosted in a cell, and not outside, where the capture still brings
/// the pointer.
fn over_rows(hwnd: HWND, (x, y): (i32, i32)) -> bool {
    let mut at = POINT { x, y };
    // SAFETY: plain queries.
    unsafe { ClientToScreen(hwnd, &mut at).as_bool() && WindowFromPoint(at) == hwnd }
}

/// The primary button was let go. On the row that was pressed it is a
/// click; a drag to anywhere else is none.
fn body_release(shared: &Rc<Win32Content>, id: WidgetId, hwnd: HWND, lparam: LPARAM) {
    let (x, y) = (signed_x(lparam), signed_y(lparam));
    let dpi = super::table_dpi(shared, id);
    let over = over_rows(hwnd, (x, y));
    let click = with(shared, id, |t| {
        let dragged = t.vbar.release() | t.hbar.release();
        let press = t.press.take()?;
        t.state.dirty = true;
        if dragged {
            return None;
        }
        let row = row_at_px(t, y, dpi).filter(|_| over);
        t.state
            .released_on(row)
            .then_some((press.modifiers, press.count))
    })
    .flatten();
    // SAFETY: this thread's capture.
    unsafe {
        if GetCapture() == hwnd {
            let _ = ReleaseCapture();
        }
    }
    if let Some((modifiers, count)) = click {
        click_row(shared, id, modifiers, count);
    }
    invalidate(shared, id);
}

/// The `count`th click (0: of no series) with `modifiers` on the table's
/// clicked row: it selects, then activates that row if the model activates
/// on this click and the row is still there after the selection's reply.
pub(super) fn click_row(shared: &Rc<Win32Content>, id: WidgetId, modifiers: Modifiers, count: u32) {
    if !enabled(shared, id) {
        return;
    }
    let began = Began::now(shared);
    let Some((selection, activation)) = with(shared, id, |t| {
        let index = t.state.clicked_now()?;
        let activates = t.state.click_activates(modifiers, count);
        let revision = t.state.revision;
        let row = RowRef::new(index, t.state.row(index).map(|r| r.id));
        let selection = t.state.click_selection(id, index, modifiers);
        Some((selection, activates.then_some((revision, row))))
    })
    .flatten() else {
        return;
    };
    uia_selection(shared, id);
    shared.shell.deliver_now(selection);
    if let Some((revision, row)) = activation {
        // Nor has a dialog come at the selection.
        let stays = read(shared, id, |t| t.state.clicked_now().map(|_| t.hwnd)).flatten();
        if stays.is_some_and(|hwnd| began.goes_on(shared, hwnd)) {
            shared.shell.deliver_now(Event::RowsActivated {
                id,
                revision,
                targets: ActivationTargets::Row(row),
            });
        }
    }
}

/// Whether nothing modal is over table `id` (`set_aside.rs`).
pub(in super::super) fn in_reach(shared: &Win32Content, id: WidgetId) -> bool {
    let hwnd = read(shared, id, |t| t.hwnd);
    hwnd.is_some_and(|hwnd| super::super::set_aside::in_reach(shared, hwnd))
}

fn uia_selection(shared: &Rc<Win32Content>, id: WidgetId) {
    super::uia::selection_changed(shared, id);
}

/// How a scroll moves.
pub(in super::super) enum Scroll {
    /// To this offset, points.
    To(f64),
    /// By this many points.
    By(f64),
    /// Sideways, to this offset, points.
    Sideways(f64),
    /// Sideways, by this many points.
    SidewaysBy(f64),
}

/// The table whose rows are in window `body`, if it is one, and how a finger at
/// screen point `(x, y)` scrolls it. A scroll indicator keeps the finger.
pub(in super::super) fn pulls(
    shared: &Win32Content,
    body: HWND,
    (x, y): (i32, i32),
) -> Result<Option<(WidgetId, Ways)>, Kept> {
    let Some(id) = table_of(shared, body) else {
        return Ok(None);
    };
    let dpi = super::table_dpi(shared, id);
    let mut at = POINT { x, y };
    // SAFETY: plain coordinate conversion on a live window.
    let _ = unsafe { ScreenToClient(body, &mut at) };
    let at = (f64::from(at.x), f64::from(at.y));
    let found = read(shared, id, |t| {
        if t.body != body {
            return Ok(None);
        }
        let (down, along) = super::paint::extents(t);
        let (vt, ht) = super::paint::tracks(t, client_size(body), dpi);
        let (mut vbar, mut hbar) = (t.vbar, t.hbar);
        if vbar.press(down, &vt, at) != Press::Missed || hbar.press(along, &ht, at) != Press::Missed
        {
            return Err(Kept);
        }
        let ways = Ways {
            down: down.overflows(),
            along: along.overflows(),
        };
        Ok(Some((id, ways)))
    });
    found.unwrap_or(Ok(None))
}

/// Scroll table `id`; when it moved, its hosts follow, the rows it now
/// needs are asked for, and it repaints.
pub(in super::super) fn scroll(shared: &Rc<Win32Content>, id: WidgetId, how: Scroll) -> bool {
    let moved = with(shared, id, |t| {
        let moved = match how {
            Scroll::To(to) => t.state.scroll_to_offset(to),
            Scroll::By(by) => {
                let to = t.state.offset() + by;
                t.state.scroll_to_offset(to)
            }
            Scroll::Sideways(to) => t.state.scroll_sideways_to(to),
            Scroll::SidewaysBy(by) => {
                let to = t.state.sideways() + by;
                t.state.scroll_sideways_to(to)
            }
        };
        if moved {
            t.touched();
            t.state.dirty = true;
            // Sideways, the column titles move with the rows.
            t.header_dirty |= matches!(how, Scroll::Sideways(_) | Scroll::SidewaysBy(_));
        }
        moved
    })
    .unwrap_or(false);
    if moved {
        place_hosts(shared, id);
        step_now(shared);
        invalidate(shared, id);
        super::uia::scrolled(shared, id);
    }
    moved
}

/// The wheel over the table at screen point `(x, y)` in window `window`,
/// from the top-level window (`widget_procs::on_top_level_wheel`): `None` when no
/// table is under it.
pub(in super::super) fn wheel_at(
    shared: &Rc<Win32Content>,
    (x, y): (i32, i32),
    wparam: WPARAM,
    horizontal: bool,
) -> Option<LRESULT> {
    let bodies: Vec<(WidgetId, HWND)> = shared
        .tables
        .try_borrow()
        .ok()?
        .tables
        .values()
        .map(|t| (t.id, t.body))
        .collect();
    // The innermost table under the point (a table in a hosted cell of
    // another is smaller).
    let mut hit: Option<(WidgetId, i64)> = None;
    for (id, body) in bodies {
        let mut r = RECT::default();
        // SAFETY: plain query.
        if unsafe { GetWindowRect(body, &mut r) }.is_err() {
            continue;
        }
        // SAFETY: plain query.
        let visible = unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(body) };
        let visible =
            visible.as_bool() && super::super::widget_procs::is_in_window_at((x, y), body);
        let visible = visible && super::super::set_aside::in_reach(shared, body);
        if visible && x >= r.left && x < r.right && y >= r.top && y < r.bottom {
            let area = i64::from(r.right - r.left) * i64::from(r.bottom - r.top);
            if hit.is_none_or(|h| area < h.1) {
                hit = Some((id, area));
            }
        }
    }
    let (id, _) = hit?;
    let delta = wheel_delta(wparam);
    wheel(shared, id, delta, horizontal);
    Some(LRESULT(0))
}

/// A wheel or touchpad `delta` over table `id`: to the pixel, the rest kept
/// for the next one. A notch is the system's lines, each a row's estimate.
pub(super) fn wheel(shared: &Rc<Win32Content>, id: WidgetId, delta: i32, horizontal: bool) {
    let dpi = super::table_dpi(shared, id);
    let scale = f64::from(dpi) / 96.0;
    let lines = super::super::widget_procs::wheel_scroll_lines();
    let by = with(shared, id, |t| {
        let line = f64::from(t.state.estimate()) * scale;
        let (vw, vh) = t.state.viewport();
        if horizontal {
            // WM_MOUSEHWHEEL is positive to the right.
            -t.hwheel.scroll(delta, lines, line, vw * scale)
        } else {
            t.wheel.scroll(delta, lines, line, vh * scale)
        }
    })
    .unwrap_or(0);
    if by == 0 {
        return;
    }
    let by = by as f64 / scale;
    if horizontal {
        let to = read(shared, id, |t| t.state.sideways()).unwrap_or(0.0) + by;
        scroll(shared, id, Scroll::Sideways(to));
    } else {
        scroll(shared, id, Scroll::By(by));
    }
}

// ---------------------------------------------------------------------------
// Keys and the context menu
// ---------------------------------------------------------------------------

/// A key down while table `id` has the focus (`keyboard.rs`): whether the
/// table took it.
pub(in super::super) fn key(
    shared: &Rc<Win32Content>,
    id: WidgetId,
    key: Key,
    modifiers: Modifiers,
) -> bool {
    if !enabled(shared, id) {
        return false;
    }
    if let Some(used) = super::head::key(shared, id, key, modifiers) {
        return used;
    }
    let now = super::since_start(shared).as_millis() as u64;
    let counts = !super::super::cues::has_closed(shared);
    let outcome = with(shared, id, |t| {
        let line = f64::from(t.state.estimate());
        let outcome = t.state.key(id, key, modifiers, now, line);
        if counts && !matches!(outcome, KeyOutcome::Pass) && !t.cues {
            t.cues = true;
            t.state.dirty = true;
        }
        outcome
    });
    match outcome {
        Some(KeyOutcome::Send(event)) => {
            shared.shell.deliver_now(event);
            invalidate(shared, id);
            true
        }
        Some(KeyOutcome::ScrollSideways(by)) => {
            let to = read(shared, id, |t| t.state.sideways()).unwrap_or(0.0) + by;
            scroll(shared, id, Scroll::Sideways(to));
            true
        }
        _ => false,
    }
}

/// `WM_CONTEXTMENU` on the table or its body: `RowMenuRequested` for the
/// row under the pointer (the lead row by the keyboard), at its point in
/// the table, points. The core picks what the menu acts on and opens it as
/// for any widget.
fn context_menu(shared: &Rc<Win32Content>, id: WidgetId, lparam: LPARAM) -> LRESULT {
    let keyboard = lparam.0 as i32 == -1 || (signed_x(lparam) == -1 && signed_y(lparam) == -1);
    let (menu, window) = {
        let Ok(st) = shared.try_state() else {
            return LRESULT(0);
        };
        match st.widgets.get(&id.0) {
            Some(w) => (w.context_menu, w.window),
            None => return LRESULT(0),
        }
    };
    if !menu || !enabled(shared, id) || shared.shell.blocked(window) {
        return LRESULT(0);
    }
    let Some((hwnd, body)) = read(shared, id, |t| (t.hwnd, t.body)) else {
        return LRESULT(0);
    };
    let dpi = super::table_dpi(shared, id);
    let header = read(shared, id, |t| super::paint::header_height_px(t, dpi)).unwrap_or(0);
    // The point in the table's client pixels.
    let point = if keyboard {
        read(shared, id, |t| {
            let index = t.state.lead.filter(|i| *i < t.state.count)?;
            let y = (t.state.top_of(index) - t.state.offset())
                + f64::from(t.state.height_of(index)) / 2.0;
            Some((to_px(4.0, dpi), to_px(y as f32, dpi) + header))
        })
        .flatten()
        .unwrap_or_else(|| {
            let (w, h) = client_size(hwnd);
            (w / 2, h / 2)
        })
    } else {
        let mut p = POINT {
            x: signed_x(lparam),
            y: signed_y(lparam),
        };
        // SAFETY: plain query.
        unsafe {
            let _ = ScreenToClient(hwnd, &mut p);
        }
        (p.x, p.y)
    };
    let request = read(shared, id, |t| {
        let y_body = point.1 - header;
        let row = if y_body < 0 {
            None
        } else {
            row_at_px(t, y_body, dpi)
        };
        // Over the header: no row; below the rows: none either.
        (
            t.state.revision,
            row.map(|i| RowRef::new(i, t.state.row(i).map(|r| r.id))),
        )
    });
    let _ = body;
    let Some((revision, row)) = request else {
        return LRESULT(0);
    };
    let event = Event::RowMenuRequested {
        id,
        revision,
        row,
        x: to_pt(point.0, dpi),
        y: to_pt(point.1, dpi),
    };
    shared.shell.menu_asked_now(event, keyboard);
    LRESULT(0)
}
