//! What a widget paints stays inside the curves it lies in.
//!
//! A child window paints its whole rectangle, and only a window region would
//! stop it at a rounded card's corner, without smoothing. So one rule holds
//! for every painter, ours or Windows', background, text and focus ring
//! alike: where an ancestor's outline cuts a widget ([`super::behind::clips`]),
//! its whole paint goes to a bitmap, and what is behind the card goes over the
//! part of that beyond the outline ([`super::draw::paint_clipped`]). The
//! subclass here does it, outside all the others of a widget; nothing inside
//! it knows of a clip, and nothing keeps a picture that was cut.
//!
//! Windows moves the pixels of a window that scrolls or moves, the cut ones
//! too: [`scrolled`] and [`moved`] have those painted again that a curve cut
//! or cuts now.
//!
//! A table and a cell grid paint through `paint_clipped` themselves. The
//! editors (text fields, a log, a web page) draw outside `WM_PAINT` too, so
//! [`cut_editors`] takes the pixels that a curve cuts out of their windows
//! instead: the card shows there, its smoothed edge too.

use std::rc::Rc;

use aluminium_core::protocol::{NativeParent, WidgetId, WidgetKind};

use super::comctl::comctl32;
use super::procs::{guarded, panicked};
use super::state::State;
use super::util::key;
use super::Win32Content;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, EndPaint, ExcludeClipRect, GetWindowDC, InvalidateRect, OffsetRect,
    RedrawWindow, ReleaseDC, HDC, PAINTSTRUCT, RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME,
    RDW_INVALIDATE, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindowLongW, GetWindowRect, CB_ERR, CB_SELECTSTRING, CB_SETCURSEL,
    CB_SHOWDROPDOWN, GWL_STYLE, PRF_CLIENT, PRF_ERASEBKGND, WM_ERASEBKGND, WM_NCDESTROY,
    WM_NCPAINT, WM_PAINT, WM_PRINTCLIENT, WM_SETREDRAW, WM_TIMER, WS_VISIBLE,
};

/// Whether widgets of this kind draw when they like, not only when asked to.
fn is_editor(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::TextInput
            | WidgetKind::SecureInput
            | WidgetKind::TextArea
            | WidgetKind::NumberInput
            | WidgetKind::LogView
            | WidgetKind::WebView
    )
}

/// Whether widgets of this kind are cut by the subclass.
fn applies(kind: WidgetKind) -> bool {
    !is_editor(kind) && !matches!(kind, WidgetKind::Table | WidgetKind::CellGrid)
}

/// Things may have moved, or outlines changed: give the windows of the
/// editors the regions that the curves they lie in leave them.
pub(super) fn cut_editors(shared: &Win32Content) {
    let changed: Vec<(WidgetId, HWND)> = {
        let st = shared.state.borrow();
        let mut curves = shared.curves.borrow_mut();
        let editors = st.content.widgets.iter().filter(|(_, w)| is_editor(w.kind));
        let windows = editors.flat_map(|(id, w)| {
            let arrows = w.number.as_ref().map(|n| n.updown);
            let all = [Some(w.hwnd), arrows].into_iter().flatten();
            all.map(|hwnd| (WidgetId(*id), hwnd))
        });
        let changed = windows.filter(|(id, hwnd)| {
            let cut = super::behind::behind_cut(&st, *id, *hwnd);
            let holes = cut.map_or(Vec::new(), |behind| {
                let (frame, _) = frame(*hwnd);
                behind.holes((frame.right, frame.bottom))
            });
            let at = (id.0, key(*hwnd));
            let was = if holes.is_empty() {
                curves.remove(&at)
            } else {
                curves.insert(at, holes.clone())
            };
            was.unwrap_or_default() != holes
        });
        changed.collect()
    };
    for (id, hwnd) in changed {
        super::order::apply_region(shared, id, hwnd);
    }
}

/// Install the subclass on a window of widget `id`'s, after every other that
/// paints. `dwrefdata` holds a raw `Rc<Win32Content>`, released on `WM_NCDESTROY`.
pub(super) fn install(shared: &Rc<Win32Content>, hwnd: HWND, id: WidgetId, kind: WidgetKind) {
    if !applies(kind) {
        return;
    }
    let raw = Rc::into_raw(shared.clone());
    // SAFETY: the procedure is 'static; `raw` stays valid until the subclass
    // releases it in WM_NCDESTROY.
    let installed = unsafe {
        comctl32().set_window_subclass(hwnd, Some(clip_proc), id.0 as usize, raw as usize)
    };
    if !installed {
        // It paints uncut.
        // SAFETY: `raw` came from Rc::into_raw above and was not handed to
        // the subclass.
        unsafe { drop(Rc::from_raw(raw)) };
    }
}

/// Whether another program, or assistive technology, chooses something in a
/// combo box by `msg`, or opens its list: not behind a dialog, nor in one
/// that is disabled. It tells
/// nobody, so the notification that is refused (`procs.rs`) is not enough.
fn chooses(msg: u32, wparam: WPARAM) -> bool {
    matches!(msg, CB_SETCURSEL | CB_SELECTSTRING) || (msg == CB_SHOWDROPDOWN && wparam.0 != 0)
}

unsafe extern "system" fn clip_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uidsubclass: usize,
    dwrefdata: usize,
) -> LRESULT {
    let comctl = comctl32();
    // SAFETY: standard forwarding along the subclass chain.
    let forward = || unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
    if !matches!(
        msg,
        WM_PAINT | WM_NCPAINT | WM_PRINTCLIENT | WM_ERASEBKGND | WM_TIMER | WM_NCDESTROY
    ) && !chooses(msg, wparam)
    {
        return forward();
    }
    let ptr = dwrefdata as *const Win32Content;
    if chooses(msg, wparam) {
        // SAFETY: as below.
        let shared = unsafe {
            Rc::increment_strong_count(ptr);
            Rc::from_raw(ptr)
        };
        return guarded(Some(&shared), || {
            let app = shared.kit.suppress.get() > 0;
            match app || super::set_aside::may_change(&shared, hwnd) {
                true => forward(),
                false => LRESULT(CB_ERR as isize),
            }
        });
    }
    if msg == WM_NCDESTROY {
        return guarded(None, || {
            // SAFETY: uninstall ourselves and release the Rc taken at
            // install time, then let the chain see WM_NCDESTROY.
            unsafe {
                comctl.remove_window_subclass(hwnd, Some(clip_proc), uidsubclass);
                let shared = Rc::from_raw(ptr);
                shared
                    .cut
                    .borrow_mut()
                    .remove(&(uidsubclass as u64, key(hwnd)));
                drop(shared);
            }
            forward()
        });
    }
    // SAFETY: dwrefdata came from Rc::into_raw at install time and is
    // released only on WM_NCDESTROY; bump the count so the Rc outlives this
    // message.
    let shared = unsafe {
        Rc::increment_strong_count(ptr);
        Rc::from_raw(ptr)
    };
    guarded(Some(&shared), || {
        let id = WidgetId(uidsubclass as u64);
        if msg == WM_TIMER {
            // A progress bar draws its next step on its own timer, past
            // WM_PAINT: not while it may not redraw.
            if !shared.cut.borrow().contains(&(id.0, key(hwnd))) {
                return forward();
            }
            // SAFETY: plain messages to a live window of this thread.
            return unsafe {
                let shown = GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0;
                let redraw = |on: usize| {
                    if shown {
                        comctl.def_subclass_proc(hwnd, WM_SETREDRAW, WPARAM(on), LPARAM(0));
                    }
                };
                redraw(0);
                let result = forward();
                redraw(1);
                let _ = InvalidateRect(Some(hwnd), None, false);
                result
            };
        }
        let behind = (!panicked(&shared))
            .then(|| shared.state.try_borrow().ok())
            .flatten()
            .and_then(|st| super::behind::behind_cut(&st, id, hwnd));
        if msg == WM_PAINT {
            let mut cut = shared.cut.borrow_mut();
            match behind {
                Some(_) => cut.insert((id.0, key(hwnd))),
                None => cut.remove(&(id.0, key(hwnd))),
            };
        }
        let Some(mut behind) = behind else {
            return forward();
        };
        let (frame, client) = frame(hwnd);
        if msg == WM_NCPAINT {
            return match frame == client {
                true => forward(),
                false => cut_frame(&shared, hwnd, &behind, frame, client),
            };
        }
        // What is behind was found for the whole window, its frame included.
        behind.shift(-client.left as f32, -client.top as f32);
        // All of the widget into `dc`, whose origin is its own.
        let whole = |dc: HDC| {
            let to = WPARAM(dc.0 as usize);
            let what = LPARAM((PRF_CLIENT | PRF_ERASEBKGND) as isize);
            // SAFETY: standard forwarding of paint messages for a live
            // window, into a DC that outlives them.
            unsafe {
                comctl.def_subclass_proc(hwnd, WM_ERASEBKGND, to, LPARAM(0));
                comctl.def_subclass_proc(hwnd, WM_PRINTCLIENT, to, what);
            }
            true
        };
        let mut rect = RECT::default();
        // SAFETY: a plain query on a live window.
        let _ = unsafe { GetClientRect(hwnd, &mut rect) };
        match msg {
            // The paint that follows covers everything.
            WM_ERASEBKGND => return LRESULT(1),
            WM_PRINTCLIENT => {
                let hdc = HDC(wparam.0 as *mut _);
                super::draw::paint_clipped(&shared, hdc, &rect, &behind, whole);
            }
            _ => {
                let mut ps = PAINTSTRUCT::default();
                // SAFETY: this window's WM_PAINT; the DC is released by
                // EndPaint.
                unsafe {
                    let hdc = BeginPaint(hwnd, &mut ps);
                    if !super::draw::paint_clipped(&shared, hdc, &rect, &behind, whole) {
                        // No bitmap: uncut, rather than nothing.
                        whole(hdc);
                    }
                    let _ = EndPaint(hwnd, &ps);
                }
            }
        }
        LRESULT(0)
    })
}

/// The window `hwnd` with its frame, and its client area in that.
fn frame(hwnd: HWND) -> (RECT, RECT) {
    let mut whole = RECT::default();
    // SAFETY: a plain query on a live window.
    let _ = unsafe { GetWindowRect(hwnd, &mut whole) };
    let mut client = super::list_focus::client_in(hwnd, None).unwrap_or(whole);
    let (x, y) = (whole.left, whole.top);
    // SAFETY: rectangles of our own.
    unsafe {
        let _ = OffsetRect(&mut client, -x, -y);
        let _ = OffsetRect(&mut whole, -x, -y);
    }
    (whole, client)
}

/// `WM_NCPAINT` of a window that is cut and has a frame (a progress bar):
/// Windows draws all of it, and what is beyond the outline is covered again.
fn cut_frame(
    shared: &Win32Content,
    hwnd: HWND,
    behind: &super::behind::Behind,
    frame: RECT,
    client: RECT,
) -> LRESULT {
    // SAFETY: standard forwarding, for the whole frame; the window's DC is
    // released below, and the copy out of it stays inside the window.
    unsafe {
        let result = comctl32().def_subclass_proc(hwnd, WM_NCPAINT, WPARAM(1), LPARAM(0));
        let window = GetWindowDC(Some(hwnd));
        ExcludeClipRect(window, client.left, client.top, client.right, client.bottom);
        super::draw::paint_clipped(shared, window, &frame, behind, |dc| {
            BitBlt(
                dc,
                0,
                0,
                frame.right,
                frame.bottom,
                Some(window),
                0,
                0,
                SRCCOPY,
            )
            .is_ok()
        });
        ReleaseDC(Some(hwnd), window);
        result
    }
}

/// Have `hwnd` and everything in it painted again: all of it, or `part`.
fn repaint(hwnd: HWND, part: Option<&RECT>) {
    let how = RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN;
    // SAFETY: a live window of this thread; `part` outlives the call.
    let _ = unsafe { RedrawWindow(Some(hwnd), part.map(|r| r as *const RECT), None, how) };
}

/// Windows moved what is in scroll view `id` by `dy` pixels: paint again what
/// came to a curve that cuts the view, and what left it.
pub(super) fn scrolled(shared: &Win32Content, id: WidgetId, dy: i32) {
    let (hwnd, bands) = {
        let st = shared.state.borrow();
        let Some(w) = st.content.widgets.get(&id.0) else {
            return;
        };
        if !super::behind::is_cut(&st, id) {
            return;
        }
        let (_, _, width, height) = super::behind::rect_px(&st, w);
        let behind = super::behind::behind_whole(&st, id);
        (w.hwnd, behind.bands((width, height)))
    };
    for mut band in bands {
        repaint(hwnd, Some(&band));
        // SAFETY: a rectangle of our own.
        let _ = unsafe { OffsetRect(&mut band, 0, dy) };
        repaint(hwnd, Some(&band));
    }
}

/// Widget `id` moved or changed its size, by `resized` its outline too: paint
/// again what a curve cut before or cuts now, of it and in it.
pub(super) fn moved(shared: &Win32Content, id: WidgetId, resized: bool) {
    let stale: Vec<HWND> = {
        let st = shared.state.borrow();
        let cut = shared.cut.borrow();
        let changed =
            |id: WidgetId| cut.iter().any(|c| c.0 == id.0) || super::behind::is_cut(&st, id);
        match st.content.widgets.get(&id.0) {
            Some(w) if changed(id) => vec![w.hwnd],
            Some(w) if resized && super::behind::has_outline(w) => {
                let mut stale = Vec::new();
                let mut at = vec![id];
                while let Some(inside) = at.pop() {
                    for child in children(&st, inside) {
                        match st.content.widgets.get(&child.0) {
                            Some(w) if changed(child) => stale.push(w.hwnd),
                            Some(_) => at.push(child),
                            None => {}
                        }
                    }
                }
                stale
            }
            _ => Vec::new(),
        }
    };
    for hwnd in stale {
        repaint(hwnd, None);
    }
}

/// The widgets directly in surface or scroll view `id`.
fn children(st: &State, id: WidgetId) -> impl Iterator<Item = WidgetId> + '_ {
    [
        NativeParent::SurfaceContent(id),
        NativeParent::ScrollContent(id),
    ]
    .into_iter()
    .filter_map(|parent| st.content.top_order.get(&parent))
    .flatten()
    .copied()
}
