//! A `NumberInput`'s spin buttons drawn as Fluent's (R5-W11).
//!
//! The control stays comctl32's up-down: it keeps its behaviour (a click
//! or a held press steps, `UDS_ARROWKEYS` gives the arrow keys to it,
//! `UDN_DELTAPOS` reports each step) and its accessible object. This
//! subclass replaces only how it looks, as `switch.rs` does for the switch:
//! WinUI's compact `NumberBox` spin buttons, two flat buttons stacked in
//! the field with a chevron each, a subtle fill under the pointer and a
//! stronger one while pressed, no bevels.

use std::rc::Rc;

use aluminium_core::protocol::{CornerRadii, Rgba};

use super::comctl::comctl32;
use super::draw::{color, point, rounded_path, with_target};
use super::palette::{sys_color, Palette};
use super::procs::guarded;
use super::widget_procs::{color_behind, palette_at};
use super::Win32Content;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID, D2D1_LINE_JOIN_ROUND, D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, ScreenToClient, HDC, PAINTSTRUCT,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, IsWindowEnabled, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetCursorPos, GetPropW, SetPropW, WM_CAPTURECHANGED, WM_ENABLE, WM_ERASEBKGND,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_PAINT,
    WM_PRINTCLIENT, WM_TIMER,
};

/// The window property holding which half the pointer is over (1 up, 2
/// down, absent neither).
const HOT: PCWSTR = w!("AluminiumSpinHot");

/// One of the two buttons.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Part {
    Up,
    Down,
}

/// What the spin buttons show.
#[derive(Clone, Copy, Debug)]
pub(super) struct SpinLook {
    pub(super) behind: Rgba,
    pub(super) palette: Palette,
    pub(super) enabled: bool,
    pub(super) hot: Option<Part>,
    pub(super) pressed: bool,
    pub(super) dpi: u32,
}

/// The colours of a spin button: its fill (`None`: none) and its chevron.
pub(super) fn colors(look: &SpinLook, part: Part) -> (Option<Rgba>, Rgba) {
    use windows::Win32::Graphics::Gdi::{
        COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOWTEXT,
    };
    let hot = look.enabled && look.hot == Some(part);
    let dark = look.palette == Palette::Dark;
    let ink = |a: u8| {
        if dark {
            Rgba::new(255, 255, 255, a)
        } else {
            Rgba::new(0, 0, 0, a)
        }
    };
    match look.palette {
        Palette::HighContrast if !look.enabled => (None, sys_color(COLOR_GRAYTEXT)),
        Palette::HighContrast if hot => (
            Some(sys_color(COLOR_HIGHLIGHT)),
            sys_color(COLOR_HIGHLIGHTTEXT),
        ),
        Palette::HighContrast => (None, sys_color(COLOR_WINDOWTEXT)),
        // TextFillColorDisabled.
        _ if !look.enabled => (None, ink(if dark { 93 } else { 92 })),
        // SubtleFillColorTertiary under TextFillColorTertiary, pressed.
        _ if hot && look.pressed => (
            Some(ink(if dark { 10 } else { 6 })),
            ink(if dark { 139 } else { 114 }),
        ),
        // SubtleFillColorSecondary under TextFillColorSecondary.
        _ if hot => (
            Some(ink(if dark { 15 } else { 9 })),
            ink(if dark { 200 } else { 158 }),
        ),
        _ => (None, ink(if dark { 200 } else { 158 })),
    }
}

fn hot_part(hwnd: HWND) -> Option<Part> {
    // SAFETY: a plain query on a live window.
    match unsafe { GetPropW(hwnd, HOT) }.0 as usize {
        1 => Some(Part::Up),
        2 => Some(Part::Down),
        _ => None,
    }
}

fn set_hot(hwnd: HWND, part: Option<Part>) {
    if hot_part(hwnd) == part {
        return;
    }
    let value = match part {
        Some(Part::Up) => 1usize,
        Some(Part::Down) => 2,
        None => 0,
    };
    // SAFETY: a live window of this thread; the value is a plain integer,
    // dropped with the window.
    unsafe {
        let _ = SetPropW(hwnd, HOT, Some(HANDLE(value as *mut _)));
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

/// The half of `hwnd` the pointer is over.
fn part_under_pointer(hwnd: HWND) -> Option<Part> {
    // SAFETY: plain queries; the point is valid for writes.
    unsafe {
        let mut p = POINT::default();
        GetCursorPos(&mut p).ok()?;
        let _ = ScreenToClient(hwnd, &mut p);
        let mut r = RECT::default();
        GetClientRect(hwnd, &mut r).ok()?;
        if p.x < r.left || p.x >= r.right || p.y < r.top || p.y >= r.bottom {
            return None;
        }
        Some(if p.y < (r.top + r.bottom) / 2 {
            Part::Up
        } else {
            Part::Down
        })
    }
}

fn look(shared: &Win32Content, hwnd: HWND) -> SpinLook {
    let st = shared.state.borrow();
    let dpi = st
        .content
        .widget_ids
        .get(&super::util::key(hwnd))
        .and_then(|id| st.content.widgets.get(&id.0))
        .and_then(|w| st.shell.windows.get(&w.window.0))
        .map_or(96, |w| w.dpi);
    SpinLook {
        behind: color_behind(&st, hwnd),
        palette: palette_at(&st, hwnd),
        // SAFETY: plain queries.
        enabled: unsafe { IsWindowEnabled(hwnd) }.as_bool(),
        hot: hot_part(hwnd),
        pressed: unsafe { GetCapture() } == hwnd,
        dpi,
    }
}

/// Paint the two buttons into `hdc`, whose client area is `rect`.
pub(super) fn paint_spin(shared: &Win32Content, hdc: HDC, rect: &RECT, look: &SpinLook) -> bool {
    with_target(shared, hdc, rect, |factory, target| {
        let s = look.dpi as f32 / 96.0;
        let (w, h) = (
            (rect.right - rect.left) as f32,
            (rect.bottom - rect.top) as f32,
        );
        let half = (h / 2.0).floor();
        // SAFETY: drawing between BeginDraw and EndDraw on this thread.
        unsafe {
            target.Clear(Some(&color(look.behind, 1.0)));
            let style = factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 1.0,
                    dashStyle: D2D1_DASH_STYLE_SOLID,
                    dashOffset: 0.0,
                },
                None,
            )?;
            for (part, top, bottom) in [(Part::Up, 0.0, half), (Part::Down, half, h)] {
                let (fill, glyph) = colors(look, part);
                let inset = s.round().max(1.0);
                let cell = D2D_RECT_F {
                    left: inset,
                    top: top + inset / 2.0,
                    right: w - inset,
                    bottom: bottom - inset / 2.0,
                };
                if let Some(fill) = fill {
                    let brush = target.CreateSolidColorBrush(&color(fill, 1.0), None)?;
                    let r = 2.0 * s;
                    target.FillGeometry(
                        &rounded_path(factory, cell, CornerRadii::all(r))?,
                        &brush,
                        None,
                    );
                }
                // A chevron 8 points wide and 4 high, centred in its half.
                let (cx, cy) = (w / 2.0, (top + bottom) / 2.0);
                let (dx, dy) = (4.0 * s, 2.0 * s);
                let dy = if part == Part::Up { -dy } else { dy };
                let brush = target.CreateSolidColorBrush(&color(glyph, 1.0), None)?;
                let width = s.max(1.0);
                target.DrawLine(
                    point(cx - dx, cy - dy),
                    point(cx, cy + dy),
                    &brush,
                    width,
                    &style,
                );
                target.DrawLine(
                    point(cx, cy + dy),
                    point(cx + dx, cy - dy),
                    &brush,
                    width,
                    &style,
                );
            }
        }
        Ok(())
    })
}

fn paint(shared: &Win32Content, hwnd: HWND, hdc: HDC) -> bool {
    let look = look(shared, hwnd);
    let mut rect = RECT::default();
    // SAFETY: plain query on a live window.
    let _ = unsafe { GetClientRect(hwnd, &mut rect) };
    paint_spin(shared, hdc, &rect, &look)
}

/// Install the subclass on the up-down `hwnd`. False if it could not be
/// (the up-down keeps its own look).
pub(super) fn install(shared: &Rc<Win32Content>, hwnd: HWND, id: u64) -> bool {
    let raw = Rc::into_raw(shared.clone());
    // SAFETY: the procedure is 'static; `raw` stays valid until the
    // subclass releases it in WM_NCDESTROY.
    let installed =
        unsafe { comctl32().set_window_subclass(hwnd, Some(spin_proc), id as usize, raw as usize) };
    if !installed {
        // SAFETY: `raw` came from Rc::into_raw above and was not handed to
        // the subclass.
        unsafe { drop(Rc::from_raw(raw)) };
    }
    installed
}

/// The subclass procedure (`dwrefdata`: a raw `Rc<Win32Content>`, released on
/// `WM_NCDESTROY`).
unsafe extern "system" fn spin_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uidsubclass: usize,
    dwrefdata: usize,
) -> LRESULT {
    let comctl = comctl32();
    if msg == WM_NCDESTROY {
        return guarded(None, || {
            // SAFETY: uninstall ourselves and release the Rc taken at
            // install time, then let the chain see WM_NCDESTROY.
            unsafe {
                comctl.remove_window_subclass(hwnd, Some(spin_proc), uidsubclass);
                if dwrefdata != 0 {
                    drop(Rc::from_raw(dwrefdata as *const Win32Content));
                }
                comctl.def_subclass_proc(hwnd, msg, wparam, lparam)
            }
        });
    }
    if dwrefdata == 0 {
        // SAFETY: standard forwarding along the subclass chain.
        return unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
    }
    let ptr = dwrefdata as *const Win32Content;
    // SAFETY: dwrefdata came from Rc::into_raw at install time and is
    // released only on WM_NCDESTROY; the count is bumped so the Rc
    // survives anything this message does.
    let shared = unsafe {
        Rc::increment_strong_count(ptr);
        Rc::from_raw(ptr)
    };
    guarded(Some(&shared), || match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: this is the up-down's WM_PAINT.
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let painted = paint(&shared, hwnd, hdc);
            // SAFETY: pairs the BeginPaint above.
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            if !painted {
                // Direct2D failed: the up-down draws itself next time.
                // SAFETY: standard forwarding along the subclass chain.
                return unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
            }
            LRESULT(0)
        }
        WM_PRINTCLIENT => {
            let mut rect = RECT::default();
            // SAFETY: plain query on a live window.
            let _ = unsafe { GetClientRect(hwnd, &mut rect) };
            let hdc = HDC(wparam.0 as *mut _);
            if super::buffer::buffered(hdc, &rect, |hdc| paint(&shared, hwnd, hdc)) {
                LRESULT(0)
            } else {
                // SAFETY: standard forwarding along the subclass chain.
                unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) }
            }
        }
        _ => {
            // SAFETY: standard forwarding along the subclass chain.
            let result = unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
            match msg {
                WM_MOUSEMOVE => {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: tme is valid; hwnd is live.
                    let _ = unsafe { TrackMouseEvent(&mut tme) };
                    set_hot(hwnd, part_under_pointer(hwnd));
                }
                WM_MOUSELEAVE => set_hot(hwnd, None),
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_CAPTURECHANGED
                | WM_ENABLE | WM_TIMER => {
                    if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
                        set_hot(hwnd, part_under_pointer(hwnd));
                    }
                    // SAFETY: a live window of this thread.
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
                _ => {}
            }
            result
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(palette: Palette, hot: Option<Part>, pressed: bool, enabled: bool) -> SpinLook {
        SpinLook {
            behind: Rgba::rgb(255, 255, 255),
            palette,
            enabled,
            hot,
            pressed,
            dpi: 96,
        }
    }

    #[test]
    fn only_the_hovered_button_is_filled() {
        let l = look(Palette::Light, Some(Part::Up), false, true);
        assert!(colors(&l, Part::Up).0.is_some());
        assert!(colors(&l, Part::Down).0.is_none());
        let rest = look(Palette::Dark, None, false, true);
        assert!(colors(&rest, Part::Up).0.is_none());
    }

    #[test]
    fn a_disabled_spin_button_is_never_filled_and_dimmer() {
        for palette in [Palette::Light, Palette::Dark] {
            let off = look(palette, Some(Part::Down), true, false);
            let on = look(palette, None, false, true);
            assert!(colors(&off, Part::Down).0.is_none());
            assert!(colors(&off, Part::Down).1.a < colors(&on, Part::Down).1.a);
        }
    }
}
