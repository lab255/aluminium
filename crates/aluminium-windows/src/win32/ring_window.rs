//! The focus ring of a checkbox, a switch or a radio button, and of a split view's
//! divider.
//!
//! It goes round what the control paints, with some air, so it lies outside
//! the control's own window (`UiCore::focus_ring`). Its parent cannot paint it
//! there: Windows keeps a window from painting over its children, and the ring
//! goes over the neighbours. So the ring has a window of its own, one at most,
//! as only one control has the focus. It
//!
//! * is a child of the nearest ancestor that clips: that window cuts it as it
//!   cuts the control, and what is scrolled takes the ring along;
//! * lies above its siblings, and leaves out what lies over the control
//!   (a popover, a dialog: `order.rs`) and what a card's curve cuts;
//! * is shaped to the ring's own pixels, takes no input and is no element for
//!   UI Automation;
//! * is there only while the ring shows ([`update`]).
//!
//! The smoothed pixels at the ring's edge are blended with what is behind the
//! control, also where a neighbour is under them.

use std::ffi::c_void;
use std::rc::Rc;

use aluminium_core::protocol::{
    AccessibilityRole, CornerRadii, NativeParent, Rect, Rgba, WidgetId, WidgetKind,
};
use aluminium_core::theme::{rings_its_parts, Band, ThemePlace};

use super::behind::Behind;
use super::draw::{Mark, Ring};
use super::list_focus::Px;
use super::palette::Palette;
use super::state::{ContentState, WidgetData};
use super::util::key;
use super::Win32Content;
use crate::logic::ring_cover;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CombineRgn, CreateRectRgn, DeleteObject, EndPaint, InvalidateRect, MapWindowPoints,
    SetWindowRgn, HDC, HRGN, PAINTSTRUCT, RGN_AND, RGN_DIFF, RGN_OR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetAncestor, IsWindowVisible, SetWindowPos, GA_PARENT,
    HTTRANSPARENT, HWND_TOP, SWP_NOACTIVATE, SWP_SHOWWINDOW, WINDOW_EX_STYLE, WM_DESTROY,
    WM_ERASEBKGND, WM_NCHITTEST, WM_PAINT, WM_PRINTCLIENT, WS_CHILD, WS_CLIPSIBLINGS, WS_DISABLED,
};

/// The ring's window class.
pub(super) const RING_CLASS: PCWSTR = w!("AluminiumFocusRing");

/// The ring as it is shown.
pub(super) struct Shown {
    hwnd: HWND,
    look: Look,
}

/// Where the ring goes and how it looks.
#[derive(Clone, PartialEq)]
struct Look {
    of: WidgetId,
    /// The window it is in, and its box in that.
    host: HWND,
    at: Px,
    radii: CornerRadii,
    ring: Ring,
    /// What of the box may show (`RingPlace::room`), and what of that lies
    /// under something else or beyond a curve.
    room: Px,
    cut: Vec<Px>,
    behind: Behind,
}

/// Whether `w` has its ring in this window: it goes round what these show,
/// which is in windows of its own (a tab's label), or lies outside it, or over
/// the next pane (a divider's). That of any other control is on its own frame.
pub(super) fn has(w: &WidgetData) -> bool {
    w.kind == WidgetKind::Surface && (rings_its_parts(w.a11y.role) || divides(w))
}

/// Whether `w` is the divider of a split view.
fn divides(w: &WidgetData) -> bool {
    w.a11y.role == Some(AccessibilityRole::Separator)
}

/// The focus is on `focus`, or something about the control that has it
/// changed: show the ring where it goes now, or not at all. Nothing of the
/// state may be borrowed.
pub(super) fn update(shared: &Rc<Win32Content>, focus: HWND) {
    let now = match control(shared, focus) {
        None => None,
        Some(of) => match look(shared, &of) {
            Ok(look) => look,
            // As it is, until the next batch.
            Err(Busy) => {
                let shown = shared.ring_window.borrow();
                if shown.as_ref().is_some_and(|s| s.look.of == of.id) {
                    return;
                }
                None
            }
        },
    };
    let was = shared.ring_window.take();
    let hwnd = match (was, &now) {
        (Some(was), Some(now)) if was.look == *now => {
            shared.ring_window.replace(Some(was));
            return;
        }
        (Some(was), Some(now)) if was.look.host == now.host => Some(was.hwnd),
        (Some(was), _) => {
            // SAFETY: a window this module made, on its thread; one that went
            // with its parent has been taken out ([`message`]).
            let _ = unsafe { DestroyWindow(was.hwnd) };
            None
        }
        (None, _) => None,
    };
    let Some(look) = now else {
        return;
    };
    let Some(hwnd) = hwnd.or_else(|| create(shared, look.host)) else {
        return;
    };
    let (x, y, w, h) = look.at;
    let region = region(&look);
    shared.ring_window.replace(Some(Shown { hwnd, look }));
    // SAFETY: a live window of this thread; it owns the region once it has
    // taken it.
    unsafe {
        if SetWindowRgn(hwnd, Some(region), true) == 0 {
            let _ = DeleteObject(region.into());
        }
        let flags = SWP_SHOWWINDOW | SWP_NOACTIVATE;
        let _ = SetWindowPos(hwnd, Some(HWND_TOP), x, y, w, h, flags);
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

/// The control that shows a ring here.
struct Control {
    id: WidgetId,
    hwnd: HWND,
    dpi: u32,
    palette: Palette,
    /// What is behind it.
    on: Rgba,
}

/// The core is in the middle of something and says nothing.
struct Busy;

/// The control in `focus`, if its ring shows in this window.
fn control(shared: &Win32Content, focus: HWND) -> Option<Control> {
    let st = shared.try_state().ok()?;
    let id = *st.widget_ids.get(&key(focus))?;
    let shown = |w: &&WidgetData| has(w) && w.focus_ring.or_platform(true);
    let w = st.widgets.get(&id.0).filter(shown)?;
    // SAFETY: plain queries on a live window.
    let there = unsafe { IsWindowVisible(focus).as_bool() && IsWindowEnabled(focus).as_bool() };
    let shows = there && w.a11y.themed.enabled && super::window::focus_cues_shown(focus);
    shows.then(|| Control {
        id,
        hwnd: focus,
        dpi: st.shell.dpi(w.window),
        palette: st.shell.palette(w.window),
        on: super::behind::color_behind(&st, id),
    })
}

/// The ring of `of`. `None`: nothing of it is in view.
fn look(shared: &Win32Content, of: &Control) -> Result<Option<Look>, Busy> {
    let id = of.id;
    // The core answers with nothing borrowed.
    let theme = shared.core.theme_at(ThemePlace::Widget(id)).ok_or(Busy)?;
    let metrics = theme.theme().metrics;
    let place = shared.core.focus_ring(id, &metrics).ok_or(Busy)?;
    let ring = Ring::of(shared, id, of.palette, of.dpi, of.on);
    let s = of.dpi as f32 / 96.0;
    let px = |r: Rect| {
        let at = |v: f32| (v * s).round() as i32;
        (at(r.x), at(r.y), at(r.x + r.width), at(r.y + r.height))
    };
    let (left, top, right, bottom) = px(place.frame);
    let size = (right - left, bottom - top);
    let st = shared.try_state().map_err(|_| Busy)?;
    let Some(host) = host(&st, id, place.clip) else {
        return Ok(None);
    };
    if size.0 <= 0 || size.1 <= 0 {
        return Ok(None);
    }
    // The control's corner in the host.
    let mut corner = [POINT::default()];
    // SAFETY: live windows of this thread.
    unsafe { MapWindowPoints(Some(of.hwnd), Some(host), &mut corner) };
    let at = (corner[0].x + left, corner[0].y + top);
    let mut behind = super::behind::behind_whole(&st, id);
    behind.shift(-left as f32, -top as f32);
    // What begins inside a divider's frame is the next pane, which the ring lies
    // over. A dialog's scrim or a toast begins before it.
    let divides = st.widgets.get(&id.0).is_some_and(divides);
    let over = super::order::over(&st, id, place.clip).into_iter();
    let over = over.filter(|(x, ..)| !divides || *x <= 0);
    let mut cut: Vec<Px> = over.map(|(x, y, w, h)| (x - left, y - top, w, h)).collect();
    cut.extend(super::behind::cut_in(&st, place.clip, host, at, size));
    let room = px(place.room);
    Ok(Some(Look {
        of: id,
        host,
        at: (at.0, at.1, size.0, size.1),
        radii: crate::logic::radii_px(place.radii, s),
        ring,
        room: (
            room.0 - left,
            room.1 - top,
            (room.2 - room.0).max(0),
            (room.3 - room.1).max(0),
        ),
        cut,
        behind,
    }))
}

/// The window that holds what is in `clip`, which widget `id` is somewhere in.
fn host(st: &ContentState, id: WidgetId, clip: NativeParent) -> Option<HWND> {
    let mut at = st.widgets.get(&id.0)?;
    while at.parent != clip {
        let (NativeParent::SurfaceContent(p) | NativeParent::ScrollContent(p)) = at.parent else {
            return None;
        };
        at = st.widgets.get(&p.0)?;
    }
    // SAFETY: a plain query on a live window.
    Some(unsafe { GetAncestor(at.hwnd, GA_PARENT) }).filter(|h| !h.0.is_null())
}

/// The ring's window in `host`.
fn create(shared: &Rc<Win32Content>, host: HWND) -> Option<HWND> {
    let raw = Rc::into_raw(shared.clone());
    // SAFETY: a child of a live window; `raw` is released by the window's
    // WM_NCDESTROY (`procs::handle_lifecycle`), or below if creation fails.
    let created = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            RING_CLASS,
            PCWSTR::null(),
            WS_CHILD | WS_CLIPSIBLINGS | WS_DISABLED,
            0,
            0,
            0,
            0,
            Some(host),
            None,
            Some(shared.kit.hinstance),
            Some(raw as *const c_void),
        )
    };
    match created {
        Ok(hwnd) => {
            super::a11y::hide(shared, hwnd);
            Some(hwnd)
        }
        Err(_) => {
            // SAFETY: the window that would own it was never created.
            unsafe { drop(Rc::from_raw(raw)) };
            None
        }
    }
}

/// The ring's pixels in its window.
fn region(look: &Look) -> HRGN {
    let bands = &look.ring.bands;
    let (_, _, w, h) = look.at;
    let outer = bands
        .keyline
        .map_or(bands.ring.outer, |k| k.outer.min(bands.ring.outer));
    let band = Band::new(outer.max(0.0), bands.depth());
    // SAFETY: regions of our own; the parts are deleted here.
    unsafe {
        let region = CreateRectRgn(0, 0, 0, 0);
        let parts = ring_cover((w, h), look.radii, band).into_iter();
        let parts = parts.map(|part| (part, RGN_OR));
        let holes = look.cut.iter().map(|hole| (*hole, RGN_DIFF));
        for ((x, y, w, h), how) in parts.chain([(look.room, RGN_AND)]).chain(holes) {
            let part = CreateRectRgn(x, y, x + w, y + h);
            CombineRgn(Some(region), Some(region), Some(part), how);
            let _ = DeleteObject(part.into());
        }
        region
    }
}

/// Window procedure for the ring's window.
pub(super) unsafe extern "system" fn ring_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: this proc is only registered for the ring's class.
    unsafe { super::procs::class_proc(hwnd, msg, wparam, lparam, message) }
}

fn message(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    _lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        WM_ERASEBKGND => Some(LRESULT(1)),
        WM_NCHITTEST => Some(LRESULT(HTTRANSPARENT as isize)),
        // With the window it is in.
        WM_DESTROY => {
            let mut shown = shared.ring_window.borrow_mut();
            if shown.as_ref().is_some_and(|s| s.hwnd == hwnd) {
                *shown = None;
            }
            None
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: this window's WM_PAINT.
            unsafe {
                let hdc = BeginPaint(hwnd, &mut ps);
                paint(shared, hdc);
                let _ = EndPaint(hwnd, &ps);
            }
            Some(LRESULT(0))
        }
        WM_PRINTCLIENT => {
            paint(shared, HDC(wparam.0 as *mut c_void));
            Some(LRESULT(0))
        }
        _ => None,
    }
}

fn paint(shared: &Win32Content, hdc: HDC) {
    let shown = shared.ring_window.borrow();
    let Some(Shown { look, .. }) = shown.as_ref() else {
        return;
    };
    let (_, _, right, bottom) = look.at;
    let all = RECT {
        left: 0,
        top: 0,
        right,
        bottom,
    };
    super::buffer::buffered(hdc, &all, |dc| {
        super::draw::paint_layers(shared, dc, &all, &look.behind);
        let mark = Mark::Focus {
            rect: D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: right as f32,
                bottom: bottom as f32,
            },
            radii: look.radii,
            ring: look.ring,
        };
        super::draw::paint_marks(shared, dc, &all, &[mark])
    });
}
