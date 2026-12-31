//! The window procedures of the widgets' windows, and what the controls send
//! their parents: containers, surfaces, notifications, the colours behind a
//! control, the wheel. The windows' own procedure, and what every procedure
//! runs in, are in `procs.rs`.

use std::ffi::c_void;
use std::rc::Rc;

use aluminium_core::protocol::{
    CornerRadii, Event, Rgba, TextEdit, WidgetId, WidgetKind, WindowId,
};

use super::frames::{apply_frame, flush_frames, scroll_to, snapshot_scroll};
use super::kit::Kit;
use super::palette::{dark_control_colorref, default_text, Palette, DARK_TEXT};
use super::procs::class_proc;
use super::set_aside::may_change;
use super::state::State;
use super::text::get_window_text;
use super::util::{
    colorref, hiword_l, hiword_w, key, loword_l, loword_w, signed_x, signed_y, wheel_delta,
};
use super::widgets::{
    apply_font, check_radio_rows, commit_number_edit, note_selection, spin_number,
    update_trackbar_pos,
};
use super::window::{flip_back, focus_cues_shown, put_back_message};
use super::{pointer, surface_acc, Win32Content, DEFAULT_WHEEL_LINES, SLIDER_TICKS, TBM_GETPOS};
use crate::logic::to_px;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, FrameRect, GetSysColorBrush,
    InvalidateRect, SetBkColor, SetBkMode, SetTextColor, COLOR_BTNFACE, HBRUSH, HDC, PAINTSTRUCT,
    TRANSPARENT,
};
use windows::Win32::UI::Controls::{BST_CHECKED, NMHDR, NMUPDOWN, UDN_DELTAPOS};
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetAncestor, GetClientRect, GetPropW, GetScrollInfo, GetWindowRect,
    SendMessageW, SetPropW, SystemParametersInfoW, WindowFromPoint, BM_GETCHECK, BN_CLICKED,
    CBN_SELCHANGE, CB_GETCURSEL, EN_CHANGE, EN_KILLFOCUS, GA_ROOT, SB_BOTTOM, SB_LINEDOWN,
    SB_LINEUP, SB_PAGEDOWN, SB_PAGEUP, SB_THUMBPOSITION, SB_THUMBTRACK, SB_TOP, SB_VERT,
    SCROLLBAR_COMMAND, SCROLLINFO, SIF_TRACKPOS, SPI_GETWHEELSCROLLLINES,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WM_COMMAND, WM_CONTEXTMENU, WM_CTLCOLORBTN,
    WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_ERASEBKGND, WM_GETOBJECT,
    WM_HSCROLL, WM_KILLFOCUS, WM_NOTIFY, WM_NULL, WM_PAINT, WM_PRINTCLIENT, WM_SETFOCUS, WM_SIZE,
    WM_UPDATEUISTATE, WM_VSCROLL,
};

/// Whether `hwnd` is the window of a widget with the `Heading` role.
pub(super) fn is_heading(shared: &Win32Content, hwnd: HWND) -> bool {
    let st = shared.state.borrow();
    st.content
        .widget_ids
        .get(&key(hwnd))
        .and_then(|id| st.content.widgets.get(&id.0))
        .is_some_and(|w| w.a11y.role == Some(aluminium_core::protocol::AccessibilityRole::Heading))
}

/// Window procedure for `Scroll` container windows.
pub(super) unsafe extern "system" fn scroll_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: this proc is only registered for the scroll class.
    unsafe { class_proc(hwnd, msg, wparam, lparam, handle_scroll_message) }
}

/// Window procedure for `RadioGroup` container windows.
pub(super) unsafe extern "system" fn group_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: this proc is only registered for the group class.
    unsafe { class_proc(hwnd, msg, wparam, lparam, handle_group_message) }
}

/// Window procedure for `Surface` containers.
pub(super) unsafe extern "system" fn surface_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: this proc is only registered for the surface class.
    unsafe { class_proc(hwnd, msg, wparam, lparam, handle_surface_message) }
}

/// The brush behind child `control`: of the colour under it
/// (`behind.rs`), or its window's.
fn brush_behind(kit: &Kit, st: &State, control: HWND) -> HBRUSH {
    let id = st.content.widget_ids.get(&key(control)).copied();
    if let Some(brush) = id.and_then(|id| super::behind::brush_behind(st, id)) {
        return brush;
    }
    match palette_at(st, control) {
        Palette::Dark => kit.dark_face_brush,
        Palette::Light => kit.light_face_brush,
        // SAFETY: system brushes are owned by the OS and never deleted.
        Palette::HighContrast => unsafe { GetSysColorBrush(COLOR_BTNFACE) },
    }
}

/// The colour behind child window `hwnd`.
pub(super) fn color_behind(st: &State, hwnd: HWND) -> Rgba {
    match st.content.widget_ids.get(&key(hwnd)) {
        Some(id) => super::behind::color_behind(st, *id),
        None => palette_at(st, hwnd).face(),
    }
}

/// The palette of the top-level window holding `hwnd` (or being it).
pub(super) fn palette_at(st: &State, hwnd: HWND) -> Palette {
    // SAFETY: plain window-manager query.
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    st.shell
        .window_ids
        .get(&key(root))
        .map_or(Palette::Light, |w| Palette::of(st, *w))
}

/// Fill a container that has no look of its own (a window, a scroll view, a
/// radio group) with what is behind it and the shadows of what is on it, on
/// `WM_ERASEBKGND` (the class brush would always be the window face).
pub(super) fn erase_with_background(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    wparam: WPARAM,
) -> Option<LRESULT> {
    use aluminium_core::protocol::NativeParent;
    let hdc = HDC(wparam.0 as *mut c_void);
    let mut rect = RECT::default();
    // SAFETY: hwnd is live.
    let _ = unsafe { GetClientRect(hwnd, &mut rect) };
    let (job, brush) = {
        let st = shared.state.borrow();
        let id = st.content.widget_ids.get(&key(hwnd)).copied();
        let window = st.shell.window_ids.get(&key(hwnd)).copied();
        let shadows = match (id, window) {
            (Some(id), _) => super::behind::shadows_in(&st, NativeParent::ScrollContent(id), None),
            (_, Some(window)) => super::behind::shadows_in(&st, NativeParent::Window(window), None),
            _ => Vec::new(),
        };
        let behind = match id {
            Some(id) => super::behind::behind(&st, id),
            None => super::behind::Behind::face(palette_at(&st, hwnd).face()),
        };
        let plain = shadows.is_empty() && behind.flat().is_some();
        let job = (!plain).then_some(super::draw::SurfacePaint {
            behind,
            fill: None,
            border: None,
            radii: CornerRadii::default(),
            shadows,
            underline: None,
        });
        (job, brush_behind(&shared.kit, &st, hwnd))
    };
    let paint = |hdc| match &job {
        Some(job) => super::draw::paint_surface(shared, hdc, &rect, job),
        None => false,
    };
    // SAFETY: hdc is the DC this WM_ERASEBKGND hands over.
    unsafe {
        if !with_print_buffer(shared, hdc, &rect, paint) {
            FillRect(hdc, &rect, brush);
        }
    }
    Some(LRESULT(1))
}

/// Paint into `hdc`, through a bitmap while windows are being printed for a
/// snapshot (`behind.rs`): Direct2D ignores such a DC's origin.
fn with_print_buffer(
    shared: &Win32Content,
    hdc: HDC,
    rect: &RECT,
    paint: impl FnOnce(HDC) -> bool,
) -> bool {
    if shared.printing.get() {
        super::buffer::buffered(hdc, rect, paint)
    } else {
        paint(hdc)
    }
}

/// Surface messages: painting, plus the notifications of the controls
/// inside it. Controls notify their *immediate* parent, so without the
/// `control_message` fallthrough a button, checkbox, select, slider or text
/// input inside a Surface would never report anything.
pub(super) fn handle_surface_message(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    if let Some(result) = pointer::surface_message(shared, hwnd, msg, wparam, lparam) {
        return Some(result);
    }
    let clickable = || {
        let st = shared.state.borrow();
        st.content
            .widget_ids
            .get(&key(hwnd))
            .and_then(|id| st.content.widgets.get(&id.0))
            .is_some_and(|w| w.clickable)
    };
    if msg == WM_GETOBJECT {
        if let Some(result) = super::uia_choice::get_object(shared, hwnd, wparam, lparam) {
            return Some(result);
        }
    }
    if msg == WM_GETOBJECT
        && (is_heading(shared, hwnd) || super::uia_provider::is_range(shared, hwnd))
    {
        if let Some(result) = super::uia_provider::get_object(shared, hwnd, wparam, lparam) {
            return Some(result);
        }
    }
    if msg == WM_GETOBJECT {
        if let Some(result) = super::uia_actions::get_object(shared, hwnd, wparam, lparam) {
            return Some(result);
        }
    }
    if msg == WM_GETOBJECT && surface_acc::serves(shared, hwnd) {
        return surface_acc::get_object(shared, hwnd, wparam, lparam);
    }
    if msg == super::window::set_value_message() {
        // A range surface's UIA SetValue (`uia_provider.rs`).
        if may_change(shared, hwnd) {
            super::uia_provider::set_value(shared, hwnd, f64::from_bits(wparam.0 as u64));
        }
        return Some(LRESULT(0));
    }
    if msg == super::window::action_message() {
        super::uia_actions::act(shared, hwnd, Some(wparam.0));
        return Some(LRESULT(0));
    }
    // A press it offers is that action, and no click.
    if msg == super::window::invoke_message() && super::uia_actions::act(shared, hwnd, None) {
        return Some(LRESULT(0));
    }
    if msg == super::window::invoke_message() {
        // The default action of a clickable surface's accessible object
        // (UIA Invoke): one Clicked, if it can still be pressed.
        let id = shared
            .state
            .borrow()
            .content
            .widget_ids
            .get(&key(hwnd))
            .copied();
        if let (Some(id), true, true) = (id, clickable(), may_change(shared, hwnd)) {
            shared.shell.deliver_now(Event::Clicked { id });
        }
        return Some(LRESULT(0));
    }
    match msg {
        // The focus visual of a focusable surface (keyboard cues shown or
        // hidden repaint it too; the default procedure records the state).
        WM_SETFOCUS | WM_KILLFOCUS | WM_UPDATEUISTATE => {
            // SAFETY: hwnd is live.
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            // A list's goes where it can be seen. The default procedure
            // first: it records whether the focus shows.
            // SAFETY: standard forwarding.
            let result = unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            match msg {
                // Unless told late, when a list may have it already.
                WM_KILLFOCUS => {
                    // SAFETY: a plain query.
                    let focus = unsafe { GetFocus() };
                    let focus = if focus == hwnd {
                        HWND::default()
                    } else {
                        focus
                    };
                    super::list_focus::set(shared, focus);
                }
                WM_SETFOCUS => super::list_focus::set(shared, hwnd),
                // SAFETY: a plain query.
                _ if unsafe { GetFocus() } == hwnd => super::list_focus::set(shared, hwnd),
                _ => {}
            }
            Some(result)
        }
        // WM_PAINT fills the whole client area, so erasing first would only
        // paint it twice (flicker).
        WM_ERASEBKGND => Some(LRESULT(1)),
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let mut rect = RECT::default();
            // SAFETY: hwnd is live and this is its WM_PAINT.
            unsafe {
                let hdc = BeginPaint(hwnd, &mut paint);
                let _ = GetClientRect(hwnd, &mut rect);
                paint_surface(shared, hwnd, hdc, &rect);
                let _ = EndPaint(hwnd, &paint);
            }
            Some(LRESULT(0))
        }
        WM_PRINTCLIENT => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let mut rect = RECT::default();
            // SAFETY: plain query on a live window.
            let _ = unsafe { GetClientRect(hwnd, &mut rect) };
            super::buffer::buffered(hdc, &rect, |hdc| {
                paint_surface(shared, hwnd, hdc, &rect);
                true
            });
            Some(LRESULT(0))
        }
        WM_SIZE => {
            invalidate_border_strips(shared, hwnd, loword_l(lparam), hiword_l(lparam));
            let scaled = {
                let st = shared.state.borrow();
                st.content
                    .widget_ids
                    .get(&key(hwnd))
                    .and_then(|id| st.content.widgets.get(&id.0))
                    .is_some_and(super::draw::paints_with_d2d)
            };
            if scaled {
                // Rounded corners and shapes scale with the size.
                // SAFETY: hwnd is live.
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            None
        }
        _ => control_message(shared, hwnd, msg, wparam, lparam),
    }
}

/// A Surface was resized to `width` × `height` pixels. Without
/// `CS_HREDRAW`/`CS_VREDRAW` Windows keeps the old client pixels and only
/// asks for the newly exposed area, so a bordered surface would keep its
/// old right and bottom border lines inside the grown area (and lose them
/// at the new edges when shrinking). Invalidate the border strips at both
/// the old and the new size.
fn invalidate_border_strips(shared: &Rc<Win32Content>, hwnd: HWND, width: i32, height: i32) {
    let (old, border_px) = {
        let mut st = shared.state.borrow_mut();
        let Some(id) = st.content.widget_ids.get(&key(hwnd)).copied() else {
            return;
        };
        let dpi = st
            .content
            .widgets
            .get(&id.0)
            .and_then(|w| st.shell.windows.get(&w.window.0))
            .map_or(96, |d| d.dpi);
        let Some(w) = st.content.widgets.get_mut(&id.0) else {
            return;
        };
        let old = std::mem::replace(&mut w.surface_px, (width, height));
        let border_px = if w.border_width > 0.0 {
            to_px(w.border_width, dpi).max(1)
        } else {
            0
        };
        (old, border_px)
    };
    if border_px == 0 || old == (width, height) {
        return;
    }
    let tall = old.1.max(height);
    let wide = old.0.max(width);
    let strips = [
        // Right edges, old and new.
        RECT {
            left: old.0 - border_px,
            top: 0,
            right: old.0,
            bottom: tall,
        },
        RECT {
            left: width - border_px,
            top: 0,
            right: width,
            bottom: tall,
        },
        // Bottom edges, old and new.
        RECT {
            left: 0,
            top: old.1 - border_px,
            right: wide,
            bottom: old.1,
        },
        RECT {
            left: 0,
            top: height - border_px,
            right: wide,
            bottom: height,
        },
    ];
    for strip in strips {
        // SAFETY: hwnd is live; the rectangle is clipped to the client area.
        unsafe {
            let _ = InvalidateRect(Some(hwnd), Some(&strip), false);
        }
    }
}

/// Paint a surface or a shape into `hdc`: what is behind it, then itself.
/// A plain rectangle on one colour is filled with GDI; anything else is
/// drawn with Direct2D, and as a rectangle with GDI if that fails.
fn paint_surface(shared: &Rc<Win32Content>, hwnd: HWND, hdc: HDC, rect: &RECT) {
    use super::draw::SurfacePaint;
    use aluminium_core::protocol::{LineCap, LineJoin, LinearGradient, ShapePath};
    struct ShapeJob {
        path: Option<ShapePath>,
        fill: Option<Rgba>,
        gradient: Option<LinearGradient>,
        stroke: Option<(Rgba, f32, LineCap, LineJoin)>,
        opacity: f32,
    }
    let (job, shape, corners, dpi, palette, focus_visual, apart) = {
        let st = shared.state.borrow();
        let Some(id) = st.content.widget_ids.get(&key(hwnd)).copied() else {
            return;
        };
        let Some(w) = st.content.widgets.get(&id.0) else {
            return;
        };
        let palette = Palette::of(&st, w.window);
        let dpi = st.shell.windows.get(&w.window.0).map_or(96, |d| d.dpi);
        let border = super::behind::border(w, dpi);
        // A text field's chrome draws Fluent's bottom stroke over its
        // border (`field_frame.rs`); no border, no stroke.
        let underline = w.field_chrome.then_some(border).flatten().map(|(c, _)| {
            let (c, width) = super::field_frame::bottom_stroke(
                palette,
                c,
                super::field_frame::has_focus_within(hwnd),
            );
            (c, (width * dpi as f32 / 96.0).round().max(1.0))
        });
        let job = SurfacePaint {
            behind: super::behind::behind(&st, id),
            fill: w.background,
            border,
            radii: super::draw::radii_px(w.radii, dpi),
            shadows: super::behind::shadows_on(&st, id, None),
            underline,
        };
        let shape = w.shape.as_deref().map(|shape| ShapeJob {
            path: shape.path.clone(),
            fill: shape.fill.map(|c| super::palette::resolve(c, palette)),
            gradient: shape.gradient.clone(),
            stroke: super::draw::stroke_px(shape.stroke, palette, dpi),
            opacity: w.opacity,
        });
        // Windows gives a container the focus of a focused control removed
        // from it. Only a surface the app made focusable shows it.
        // SAFETY: a plain query.
        let focused = w.focusable && unsafe { GetFocus() } == hwnd;
        // How much of its trailing edge the focus visual keeps clear, if it
        // has one.
        let focus_visual = match super::list_focus::row(shared) {
            Some((list, row, clear)) if row == id => Some((list, clear)),
            Some((list, ..)) if list == id => None,
            _ => focused.then_some((id, 0)),
        };
        // `ring_window.rs` shows that one.
        let apart = super::ring_window::has(w);
        (job, shape, w.radii, dpi, palette, focus_visual, apart)
    };
    let flat = job.behind.flat();
    let plain = shape.is_none()
        && flat.is_some()
        && job.shadows.is_empty()
        && !super::draw::has_radius(corners);
    let painted = !plain
        && match &shape {
            Some(s) => super::draw::paint_shape(
                shared,
                hdc,
                rect,
                Some(&job.behind),
                s.path.as_ref(),
                s.fill,
                s.gradient.as_ref(),
                s.stroke,
                s.opacity,
            ),
            None => super::draw::paint_surface(shared, hdc, rect, &job),
        };
    if !painted {
        // GDI has no alpha: a translucent fill is composited over what is
        // behind, and a translucent border (a kit's hairline separator)
        // over the fill, as Direct2D blends them.
        let behind = flat.unwrap_or_else(|| job.behind.color(palette.face()));
        let fill = job
            .fill
            .map_or(behind, |f| super::palette::composite(f, behind));
        let rect = *rect;
        // SAFETY: every GDI object created here is deleted here.
        unsafe {
            let brush = CreateSolidBrush(colorref(fill));
            FillRect(hdc, &rect, brush);
            let _ = DeleteObject(brush.into());
            if let Some((border, width)) = job.border {
                let brush = CreateSolidBrush(colorref(super::palette::composite(border, fill)));
                let mut rect = rect;
                for _ in 0..width.round() as i32 {
                    FrameRect(hdc, &rect, brush);
                    rect.left += 1;
                    rect.top += 1;
                    rect.right -= 1;
                    rect.bottom -= 1;
                }
                let _ = DeleteObject(brush.into());
            }
        }
    }
    let ringed = focus_visual.filter(|_| shape.is_none() && !apart && focus_cues_shown(hwnd));
    if let Some((of, clear)) = ringed {
        let rect = RECT {
            right: rect.right - clear,
            ..*rect
        };
        let under = job.behind.color(palette.face());
        let on = job
            .fill
            .map_or(under, |fill| super::palette::composite(fill, under));
        let ring = super::draw::Ring::of(shared, of, palette, dpi, on);
        let radii = super::draw::radii_px(corners, dpi);
        super::draw::paint_focus_visual(shared, hdc, &rect, radii, &ring);
    }
}

/// `control` reported a press or a choice that is refused ([`may_change`]): it
/// shows what it showed before.
fn refuse_change(shared: &Rc<Win32Content>, control: HWND, id: WidgetId, kind: WidgetKind) {
    // SAFETY: plain messages to a live control, neither of which raises a
    // notification.
    unsafe {
        match kind {
            WidgetKind::Checkbox | WidgetKind::Switch => flip_back(&shared.kit, control),
            WidgetKind::Slider => update_trackbar_pos(shared, id),
            WidgetKind::Select => {
                let state = shared.state.borrow();
                let shown = state.content.widgets.get(&id.0).map_or(-1, |w| w.selection);
                drop(state);
                super::widgets::choose_item(shared, control, shown as usize);
            }
            _ => {}
        }
    }
}

/// Radio-group container messages: row clicks and row backgrounds. Rows are
/// internal to the group (never in `widget_ids`), so nothing here goes
/// through `control_message`.
pub(super) fn handle_group_message(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        WM_COMMAND => {
            if lparam.0 == 0 || hiword_w(wparam) != BN_CLICKED {
                return Some(LRESULT(0));
            }
            let control = HWND(lparam.0 as *mut c_void);
            if !may_change(shared, control) {
                return Some(LRESULT(0)); // the row does not check itself
            }
            let (id, index, buttons) = {
                let mut st = shared.state.borrow_mut();
                let id = st.content.widget_ids.get(&key(hwnd)).copied()?;
                let r = st.content.widgets.get_mut(&id.0)?.radio.as_mut()?;
                let index = r.buttons.iter().position(|b| *b == control)?;
                r.selected = index;
                (id, index, r.buttons.clone())
            };
            // Owner-managed selection: reflect the pick explicitly, then
            // report it.
            check_radio_rows(shared, &buttons, index);
            shared
                .shell
                .deliver_now(Event::SelectionChanged { id, index });
            Some(LRESULT(0))
        }
        WM_ERASEBKGND => erase_with_background(shared, hwnd, wparam),
        WM_NOTIFY => super::radio_paint::notify(shared, hwnd, lparam),
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            // Radio rows draw their label over the container's background.
            let hdc = HDC(wparam.0 as *mut c_void);
            let (brush, text) = {
                let st = shared.state.borrow();
                (
                    brush_behind(&shared.kit, &st, hwnd),
                    default_text(palette_at(&st, hwnd)),
                )
            };
            // SAFETY: hdc is the row's paint DC for this message.
            unsafe {
                SetBkMode(hdc, TRANSPARENT);
                if let Some(c) = text {
                    SetTextColor(hdc, colorref(c));
                }
            }
            Some(LRESULT(brush.0 as isize))
        }
        _ => None,
    }
}

/// Scroll-container messages. `None` falls through to `DefWindowProcW`
/// (which also bubbles unhandled WM_MOUSEWHEEL up the parent chain).
pub(super) fn handle_scroll_message(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        // lParam == 0 means "from this window's own scroll bar" (a scroll
        // control would pass its HWND).
        WM_VSCROLL if lparam.0 == 0 && !super::set_aside::in_reach(shared, hwnd) => {
            Some(LRESULT(0))
        }
        WM_VSCROLL if lparam.0 == 0 => {
            let id = shared
                .state
                .borrow()
                .content
                .widget_ids
                .get(&key(hwnd))
                .copied()?;
            let (offset, line, viewport, max_off) = snapshot_scroll(shared, id)?;
            let code = SCROLLBAR_COMMAND(loword_w(wparam) as i32);
            let target = if code == SB_LINEUP {
                offset - line
            } else if code == SB_LINEDOWN {
                offset + line
            } else if code == SB_PAGEUP {
                offset - viewport
            } else if code == SB_PAGEDOWN {
                offset + viewport
            } else if code == SB_TOP {
                0
            } else if code == SB_BOTTOM {
                max_off
            } else if code == SB_THUMBTRACK || code == SB_THUMBPOSITION {
                let mut si = SCROLLINFO {
                    cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
                    fMask: SIF_TRACKPOS,
                    ..Default::default()
                };
                // SAFETY: si is valid; hwnd is live. SIF_TRACKPOS gives the
                // full 32-bit drag position (the wParam word is 16-bit).
                if unsafe { GetScrollInfo(hwnd, SB_VERT, &mut si) }.is_err() {
                    return Some(LRESULT(0));
                }
                si.nTrackPos
            } else {
                return Some(LRESULT(0)); // SB_ENDSCROLL etc.
            };
            scroll_to(shared, id, target);
            Some(LRESULT(0))
        }
        WM_ERASEBKGND => erase_with_background(shared, hwnd, wparam),
        // An overlay scroll view has no WS_VSCROLL for Windows' own Scroll
        // pattern: it serves its own (`uia_scroll.rs`).
        WM_GETOBJECT => super::uia_scroll::get_object(shared, hwnd, wparam, lparam)
            .or_else(|| control_message(shared, hwnd, msg, wparam, lparam)),
        // WM_MOUSEWHEEL deliberately falls through: focus-routed wheel
        // messages must bubble to the top-level window, where
        // `on_top_level_wheel` does the full under-cursor, innermost-first
        // routing. Handling it here would scroll a container the cursor is
        // not over.
        _ => control_message(shared, hwnd, msg, wparam, lparam),
    }
}

/// Notifications from child controls, shared by every container proc
/// (top-level, scroll, surface) since controls notify their *immediate*
/// parent, `parent`.
pub(super) fn control_message(
    shared: &Rc<Win32Content>,
    parent: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        _ if msg == put_back_message() && msg != WM_NULL => {
            let control = HWND(wparam.0 as *mut c_void);
            let known = {
                let st = shared.state.borrow();
                let id = st.content.widget_ids.get(&key(control)).copied();
                id.and_then(|id| Some((id, st.content.widgets.get(&id.0)?.kind)))
            };
            if let Some((id, kind @ (WidgetKind::Select | WidgetKind::Slider))) = known {
                refuse_change(shared, control, id, kind);
            }
            Some(LRESULT(0))
        }
        WM_CONTEXTMENU => super::context_request::on_context_request(shared, wparam, lparam),
        WM_COMMAND => {
            if lparam.0 == 0 {
                return None; // a menu bar item reaches only top-level windows
            }
            let control = HWND(lparam.0 as *mut c_void);
            let (id, kind) = {
                let st = shared.state.borrow();
                let id = st.content.widget_ids.get(&key(control)).copied()?;
                (id, st.content.widgets.get(&id.0)?.kind)
            };
            let code = hiword_w(wparam);
            if [BN_CLICKED, CBN_SELCHANGE].contains(&code) && !may_change(shared, control) {
                refuse_change(shared, control, id, kind);
                return Some(LRESULT(0));
            }
            match kind {
                WidgetKind::Button if code == BN_CLICKED => {
                    shared.shell.deliver_now(Event::Clicked { id });
                }
                WidgetKind::Checkbox | WidgetKind::Switch if code == BN_CLICKED => {
                    // BS_AUTOCHECKBOX already flipped the state; report it.
                    // (A Switch is the same control minus the label.)
                    // SAFETY: control is live.
                    let checked = unsafe { SendMessageW(control, BM_GETCHECK, None, None) }.0
                        == BST_CHECKED.0 as isize;
                    shared
                        .shell
                        .deliver_now(Event::Toggled { id, value: checked });
                }
                WidgetKind::NumberInput if code == EN_KILLFOCUS => {
                    // Focus loss commits the typed value (Enter commits via
                    // the `number_edit_proc` subclass). While the input method
                    // composes, the field does not have the whole number
                    // yet: `subclass.rs` commits when it does.
                    let composing = (shared.state.borrow().content.widgets.get(&id.0))
                        .is_some_and(|w| w.composing);
                    if !composing {
                        commit_number_edit(shared, id);
                    }
                }
                // The suppress guard skips programmatic echoes
                // (SetWindowTextW during batch application fires EN_CHANGE
                // synchronously).
                WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::TextArea
                    if code == EN_CHANGE && shared.kit.suppress.get() == 0 =>
                {
                    let mut text = get_window_text(control);
                    if kind == WidgetKind::TextArea {
                        // Multi-line EDITs store CRLF; the protocol
                        // carries LF.
                        text = text.replace("\r\n", "\n");
                    }
                    // While the input method has marked text, the edit is
                    // provisional (`subclass.rs` reports the end).
                    let (composing, ending) = shared
                        .state
                        .borrow()
                        .content
                        .widgets
                        .get(&id.0)
                        .map_or((false, false), |w| (w.composing, w.ime_ending));
                    if composing && ending {
                        // The final text of an ending composition: the end
                        // reports it (`subclass.rs`), once.
                        return Some(LRESULT(0));
                    }
                    let event = if composing {
                        Event::TextEdited(TextEdit::new(id, text).composing(true))
                    } else {
                        Event::TextChanged { id, text }
                    };
                    shared.shell.deliver_now(event);
                }
                WidgetKind::Select if code == CBN_SELCHANGE => {
                    // Only real user picks land here: CB_SETCURSEL (all
                    // programmatic selection paths) raises no CBN_SELCHANGE.
                    // SAFETY: control is a live combobox.
                    let index = unsafe { SendMessageW(control, CB_GETCURSEL, None, None) }.0;
                    // Told already, when what set it told of it too
                    // (`outside.rs`).
                    let was = {
                        let st = shared.state.borrow();
                        st.content.widgets.get(&id.0).map(|w| w.selection)
                    };
                    if index >= 0 && was != Some(index) {
                        note_selection(shared, id);
                        let index = index as usize;
                        shared
                            .shell
                            .deliver_now(Event::SelectionChanged { id, index });
                    }
                }
                _ => {}
            }
            Some(LRESULT(0))
        }
        WM_NOTIFY => {
            let hdr = lparam.0 as *const NMHDR;
            if hdr.is_null() {
                return None;
            }
            // SAFETY: for WM_NOTIFY, lparam points at a live NMHDR for the
            // duration of the message.
            let (from, code) = unsafe { ((*hdr).hwndFrom, (*hdr).code) };
            if code != UDN_DELTAPOS {
                return None;
            }
            let id = {
                let st = shared.state.borrow();
                let id = st.content.widget_ids.get(&key(from)).copied()?;
                match st.content.widgets.get(&id.0) {
                    Some(w) if w.kind == WidgetKind::NumberInput => id,
                    _ => return None,
                }
            };
            // SAFETY: the code was checked above, so this NMHDR heads an
            // NMUPDOWN.
            let delta = unsafe { (*(lparam.0 as *const NMUPDOWN)).iDelta };
            if may_change(shared, from) {
                spin_number(shared, id, delta);
            }
            // Nonzero vetoes the position change: the control's parked
            // position never moves — the value lives in `WidgetData.value`.
            Some(LRESULT(1))
        }
        WM_HSCROLL => {
            if lparam.0 == 0 {
                return None; // not from a control
            }
            let control = HWND(lparam.0 as *mut c_void);
            let (id, min, max, was, step) = {
                let st = shared.state.borrow();
                let id = st.content.widget_ids.get(&key(control)).copied()?;
                let w = st.content.widgets.get(&id.0)?;
                if w.kind != WidgetKind::Slider {
                    return None;
                }
                (id, w.min, w.max, w.value, w.slider_step)
            };
            // A slider in a table's cell holds its row while dragged: a
            // native interaction the core cannot see (W6-F, `RowHeld`).
            // A drag that a dialog ends lets go of it.
            const TB_ENDTRACK: u16 = 8;
            let code = loword_w(wparam) as u16;
            if code == TB_ENDTRACK || may_change(shared, control) {
                super::table::slider_scrolled(shared, id, code);
            }
            if !may_change(shared, control) {
                update_trackbar_pos(shared, id);
                return Some(LRESULT(0));
            }
            // SAFETY: control is a live trackbar.
            let tick = unsafe { SendMessageW(control, TBM_GETPOS, None, None) }.0 as f64;
            let value = if max > min {
                min + (tick / SLIDER_TICKS) * (max - min)
            } else {
                min
            };
            if step > 0.0 {
                return Some(stepped_slider(
                    shared,
                    id,
                    wparam.0,
                    (min, max),
                    was,
                    value,
                    step,
                ));
            }
            // Where it was: TB_ENDTRACK follows every change, and what sets
            // the position from outside may tell of it itself (`outside.rs`).
            let ticks = |value| super::widgets::slider_tick(value, min, max);
            if ticks(value) == ticks(was) {
                return Some(LRESULT(0));
            }
            // The stored value must track the drag: a later Range re-send
            // recomputes the tick from it, and the SetProp(Value) echo only
            // arrives when the app binds the value signal back.
            if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
                w.value = value;
            }
            shared.shell.deliver_now(Event::ValueChanged { id, value });
            Some(LRESULT(0))
        }
        // Labels, checkboxes, dividers and images ask for their text colour
        // and background with WM_CTLCOLORSTATIC, push buttons with
        // WM_CTLCOLORBTN. The background is the parent's (a Surface's fill
        // inside a Surface); the text colour is the label's `TextColor`.
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let control = HWND(lparam.0 as *mut c_void);
            // A log view is a read-only EDIT: it paints as an edit field.
            if super::log_view::is_log(shared, control) {
                let dark = {
                    let st = shared.state.borrow();
                    palette_at(&st, parent).is_dark().then(|| {
                        (
                            shared.kit.dark_control_brush,
                            colorref(DARK_TEXT).0,
                            dark_control_colorref().0,
                        )
                    })
                };
                return Some(super::log_view::ctl_color(hdc, dark));
            }
            let (color, brush) = {
                let st = shared.state.borrow();
                let id = st.content.widget_ids.get(&key(control)).copied()?;
                let w = st.content.widgets.get(&id.0)?;
                let color = w.color.or_else(|| default_text(Palette::of(&st, w.window)));
                (color, brush_behind(&shared.kit, &st, control))
            };
            // SAFETY: hdc is the control's paint DC for this message; the
            // returned brush stays alive while the control paints (system
            // brush, or the parent surface's, deleted only after its
            // children are gone).
            unsafe {
                SetBkMode(hdc, TRANSPARENT);
                if let Some(c) = color {
                    SetTextColor(hdc, colorref(c));
                }
            }
            Some(LRESULT(brush.0 as isize))
        }
        // Edits (and a combo box's list) in a dark window: light text on the
        // dark control colour. Otherwise the system's.
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let control = HWND(lparam.0 as *mut c_void);
            if msg == WM_CTLCOLOREDIT && frameless(control) {
                // An editor without a frame lies on its field's chrome and
                // takes its colour, not a patch of its own.
                let st = shared.state.borrow();
                let palette = palette_at(&st, parent);
                let brush = brush_behind(&shared.kit, &st, control);
                // SAFETY: hdc is the control's paint DC for this message.
                unsafe {
                    if let Some(text) = default_text(palette) {
                        SetTextColor(hdc, colorref(text));
                    }
                    SetBkColor(hdc, colorref(color_behind(&st, control)));
                }
                return Some(LRESULT(brush.0 as isize));
            }
            let brush = {
                let st = shared.state.borrow();
                if !palette_at(&st, parent).is_dark() {
                    return None;
                }
                shared.kit.dark_control_brush
            };
            // SAFETY: hdc is the control's paint DC for this message; the
            // brush lives as long as the session's state.
            unsafe {
                SetTextColor(hdc, colorref(DARK_TEXT));
                SetBkColor(hdc, dark_control_colorref());
            }
            Some(LRESULT(brush.0 as isize))
        }
        _ => None,
    }
}

/// The window property of an editor created without a frame.
const FRAMELESS: PCWSTR = w!("AluminiumFrameless");

/// Record that `edit` was created without a frame. Its style does not say:
/// an EDIT takes `WS_BORDER` off itself and draws the border on its own.
pub(super) fn set_frameless(edit: HWND) {
    // SAFETY: a live window of this thread; only whether there is a value counts, and
    // the system drops the entry with the window.
    let _ = unsafe { SetPropW(edit, FRAMELESS, Some(HANDLE(std::ptr::dangling_mut()))) };
}

/// Whether `edit` was created without a frame ([`set_frameless`]).
pub(super) fn frameless(edit: HWND) -> bool {
    // SAFETY: a plain query on a live window.
    !unsafe { GetPropW(edit, FRAMELESS) }.0.is_null()
}

/// Re-apply every widget frame + font of `window` at its current DPI.
pub(super) fn refresh_window_widgets(shared: &Rc<Win32Content>, window: WindowId) {
    let ids: Vec<u64> = {
        let st = shared.state.borrow();
        st.content
            .widgets
            .iter()
            .filter(|(_, w)| w.window == window)
            .map(|(id, _)| *id)
            .collect()
    };
    for raw_id in ids {
        let id = WidgetId(raw_id);
        let frame = {
            let st = shared.state.borrow();
            match st.content.widgets.get(&raw_id) {
                Some(w) => w.frame,
                None => continue,
            }
        };
        apply_frame(shared, id, frame);
        apply_font(shared, id);
    }
    // Move everything in one deferred pass (also refreshes scroll metrics
    // and images).
    flush_frames(shared);
}

/// Whether `hwnd` is in the top-level window that is on top at the screen point
/// `(x, y)`: the wheel scrolls nothing in one behind it.
pub(super) fn is_in_window_at((x, y): (i32, i32), hwnd: HWND) -> bool {
    // SAFETY: plain window-manager queries, no messages sent.
    unsafe {
        let root = GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT);
        GetAncestor(hwnd, GA_ROOT) == root
    }
}

/// Wheel messages reach the focused window; when the cursor is over a scroll
/// container that doesn't have focus, route the scroll to it by hit-testing.
/// Only scrolls of the top-level window actually under the cursor are
/// candidates (an occluded window must not scroll invisibly), tried
/// innermost-first so a pinned inner scroll defers to its enclosing one.
pub(super) fn on_top_level_wheel(
    shared: &Rc<Win32Content>,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    // Cursor position in screen coordinates.
    let (px, py) = (signed_x(lparam), signed_y(lparam));
    // SAFETY: plain window-manager queries, no messages sent. WindowFromPoint
    // respects z-order (and skips hidden windows), so the resolved root is
    // the visible top-level window at the cursor; a null/foreign result
    // simply fails the id lookup below.
    let root = unsafe { GetAncestor(WindowFromPoint(POINT { x: px, y: py }), GA_ROOT) };
    let window = shared
        .state
        .borrow()
        .shell
        .window_ids
        .get(&key(root))
        .copied()?;
    // A table under the cursor scrolls its own rows (`table/input.rs`): it
    // is inside any scroll view that holds it.
    if let Some(done) = super::table::input::wheel_at(shared, (px, py), wparam, false) {
        return Some(done);
    }
    // So does a cell grid, through its history (`cell_grid/`).
    if let Some(done) = super::cell_grid::wheel_at(shared, (px, py), wparam) {
        return Some(done);
    }
    let scrolls: Vec<(u64, HWND)> = {
        let st = shared.state.borrow();
        st.content
            .widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::Scroll && w.window == window)
            // Behind a dialog nothing scrolls.
            .filter(|(id, _)| !super::widget_keys::behind_modal(&st, WidgetId(**id)))
            .map(|(id, w)| (*id, w.hwnd))
            .collect()
    };
    let mut hits: Vec<(u64, i64)> = Vec::new();
    for (raw_id, hwnd) in scrolls {
        let mut rect = RECT::default();
        // SAFETY: rect is valid; GetWindowRect only reads window-manager
        // state (no messages are sent).
        if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
            continue;
        }
        if px >= rect.left && px < rect.right && py >= rect.top && py < rect.bottom {
            let area = (rect.right - rect.left) as i64 * (rect.bottom - rect.top) as i64;
            hits.push((raw_id, area));
        }
    }
    // Innermost (smallest) first; nested scroll frames strictly contain each
    // other, so area orders them by depth.
    hits.sort_by_key(|&(_, area)| area);
    let delta = wheel_delta(wparam);
    let lines = wheel_scroll_lines();
    for (raw_id, _) in hits {
        let id = WidgetId(raw_id);
        let Some((offset, line, viewport, max_off)) = snapshot_scroll(shared, id) else {
            continue;
        };
        if max_off <= 0 {
            continue; // nothing to scroll here; try the enclosing scroll
        }
        // "One screen at a time" is reported as u32::MAX lines.
        let (lines, line) = match lines {
            u32::MAX => (1, viewport),
            n => (n, line),
        };
        // Small high-resolution deltas accumulate until they add up to a
        // pixel, rather than being dropped by integer division.
        let change = shared
            .state
            .borrow_mut()
            .content
            .widgets
            .get_mut(&raw_id)
            .and_then(|w| w.scroll.as_mut())
            .map_or(0, |sc| sc.wheel.offset_change(delta, lines, line));
        scroll_to(shared, id, offset + change);
        return Some(LRESULT(0));
    }
    None
}

/// Lines to scroll per wheel notch: the user's setting
/// (`SPI_GETWHEELSCROLLLINES`), or `u32::MAX` for a page at a time.
pub(super) fn wheel_scroll_lines() -> u32 {
    let mut lines = DEFAULT_WHEEL_LINES;
    // SAFETY: SPI_GETWHEELSCROLLLINES writes one UINT through the pointer.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWHEELSCROLLLINES,
            0,
            Some(&mut lines as *mut u32 as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    if ok.is_ok() {
        lines
    } else {
        DEFAULT_WHEEL_LINES
    }
}

/// A trackbar's `WM_HSCROLL` for a slider with a `Step` (the contract's
/// slider rules): the thumb dragged (or sent to an end) goes to the nearest
/// step; a key, the wheel or a click in the channel (one line or page from
/// `was`) goes to the next step that way. The thumb is put on the step and
/// `ValueChanged` is reported only when the value changed.
fn stepped_slider(
    shared: &Rc<Win32Content>,
    id: WidgetId,
    wparam: usize,
    (min, max): (f64, f64),
    was: f64,
    now: f64,
    step: f64,
) -> LRESULT {
    use aluminium_core::protocol::{next_step, snap_to_step};
    // TB_LINEUP, TB_LINEDOWN, TB_PAGEUP, TB_PAGEDOWN: the increments.
    const INCREMENTS: [u32; 4] = [0, 1, 2, 3];
    let code = (wparam & 0xFFFF) as u32;
    let value = if INCREMENTS.contains(&code) {
        // The trackbar moved by its own line or page, a share of
        // SLIDER_TICKS: by tick, at most one step from where it was.
        let tick_was = super::widgets::slider_tick(was, min, max);
        let tick_now = super::widgets::slider_tick(now, min, max);
        if tick_now == tick_was {
            was
        } else {
            next_step(was, min, max, step, tick_now > tick_was)
        }
    } else {
        // TB_THUMBTRACK, TB_THUMBPOSITION, TB_TOP, TB_BOTTOM, TB_ENDTRACK.
        snap_to_step(now, min, max, step)
    };
    // TB_ENDTRACK follows every change: the value was decided already.
    const TB_ENDTRACK: u32 = 8;
    let value = if code == TB_ENDTRACK { was } else { value };
    if let Some(w) = shared.state.borrow_mut().content.widgets.get_mut(&id.0) {
        w.value = value;
    }
    // On the step: also while a drag goes on, so the thumb jumps between
    // steps as the pointer moves.
    update_trackbar_pos(shared, id);
    if value != was {
        shared.shell.deliver_now(Event::ValueChanged { id, value });
    }
    LRESULT(0)
}
