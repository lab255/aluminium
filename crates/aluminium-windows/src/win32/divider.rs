#![allow(dead_code, unused_imports)]
//! A native `Divider` (wave 5 R5-W18): one stroke of Fluent's
//! `DividerStrokeColorDefault`, the colour the Fluent preset gives its
//! separator token, over what lies behind it.
//!
//! The control is a `STATIC` (an etched line, `widgets.rs`). The system
//! gives an etched line `WS_EX_STATICEDGE`, a one-pixel non-client edge in
//! `COLOR_3DSHADOW` (#A0A0A0) and `COLOR_3DHIGHLIGHT`: on a divider one
//! pixel thick that edge is the whole line (its client area is empty), in
//! every appearance, the loudest line in a dark window and unchanged by a
//! contrast theme. Its subclass takes the non-client area away
//! (`WM_NCCALCSIZE`: the client area is the whole window; `WM_NCPAINT`:
//! nothing to draw) and paints the client area instead:
//!
//! * light: 6% black (#0F000000), about #E5E5E5 on the page;
//! * dark: 8% white (#15FFFFFF), about #323232 on the page;
//! * a contrast theme: its `GrayText`, as the preset's separator token
//!   resolves there (`SystemColor::Separator`).
//!
//! The translucent strokes are composited over the colour behind the
//! divider (the page, or the card it is on); GDI fills are opaque.

use std::rc::Rc;

use aluminium_core::protocol::{Rgba, WidgetId};

use super::appearance::{sys_color, Palette};
use super::comctl::comctl32;
use super::procs::{guarded, panicked};
use super::state::Shared;
use super::util::colorref;
use super::widgets::composite;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, COLOR_GRAYTEXT, HDC, HGDIOBJ,
    PAINTSTRUCT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, SetWindowPos, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, WM_ERASEBKGND, WM_NCCALCSIZE, WM_NCDESTROY, WM_NCPAINT, WM_PAINT, WM_PRINTCLIENT,
};

/// Fluent's `DividerStrokeColorDefault` in `palette`, before compositing.
pub(super) fn stroke(palette: Palette) -> Rgba {
    match palette {
        Palette::Light => Rgba::new(0, 0, 0, 15),
        Palette::Dark => Rgba::new(255, 255, 255, 21),
        Palette::HighContrast => sys_color(COLOR_GRAYTEXT),
    }
}

/// The divider's opaque colour in `palette` over `behind`.
pub(super) fn color(palette: Palette, behind: Rgba) -> Rgba {
    composite(stroke(palette), behind)
}

/// Install the divider subclass on a Divider's `STATIC`. `dwrefdata`
/// holds a raw `Rc<Shared>`, released on `WM_NCDESTROY`.
pub(super) fn install(shared: &Rc<Shared>, hwnd: HWND, id: WidgetId) {
    let raw = Rc::into_raw(shared.clone());
    // SAFETY: the procedure is 'static; `raw` stays valid until the
    // subclass releases it in WM_NCDESTROY.
    let installed = unsafe {
        comctl32().set_window_subclass(hwnd, Some(divider_proc), id.0 as usize, raw as usize)
    };
    if !installed {
        // The STATIC draws its etched line.
        // SAFETY: `raw` came from Rc::into_raw above and was not handed to
        // the subclass.
        unsafe { drop(Rc::from_raw(raw)) };
        return;
    }
    // Recompute the frame through the subclass: no edge.
    // SAFETY: a live window of this thread; only its frame is recomputed.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

unsafe extern "system" fn divider_proc(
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
                comctl.remove_window_subclass(hwnd, Some(divider_proc), uidsubclass);
                drop(Rc::from_raw(dwrefdata as *const Shared));
                comctl.def_subclass_proc(hwnd, msg, wparam, lparam)
            }
        });
    }
    match msg {
        // No non-client area: the client area is the whole window (the
        // proposed rectangle, left as it is), and there is no edge to draw.
        WM_NCCALCSIZE | WM_NCPAINT => return LRESULT(0),
        WM_PAINT | WM_PRINTCLIENT | WM_ERASEBKGND => {}
        // SAFETY: standard forwarding along the subclass chain.
        _ => return unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) },
    }
    let ptr = dwrefdata as *const Shared;
    // SAFETY: dwrefdata came from Rc::into_raw at install time and is
    // released only on WM_NCDESTROY; bump the count so the Rc outlives
    // this message.
    let shared = unsafe {
        Rc::increment_strong_count(ptr);
        Rc::from_raw(ptr)
    };
    guarded(Some(&shared), || {
        let id = WidgetId(uidsubclass as u64);
        // `try_borrow`: a paint sent while the backend holds the state is
        // the stock control's.
        let fill = (!panicked(&shared))
            .then(|| shared.state.try_borrow().ok())
            .flatten()
            .and_then(|st| {
                let w = st.widgets.get(&id.0)?;
                let palette = Palette::of(&st, w.window);
                Some(color(palette, super::behind::color_behind(&st, id)))
            });
        let Some(fill) = fill else {
            // SAFETY: standard forwarding along the subclass chain.
            return unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
        };
        match msg {
            // The paint covers the whole client area.
            WM_ERASEBKGND => LRESULT(1),
            _ => {
                let given = (msg == WM_PRINTCLIENT).then_some(HDC(wparam.0 as *mut _));
                paint(hwnd, given, fill);
                LRESULT(0)
            }
        }
    })
}

/// Fill the divider with `fill`, into `given` (its `WM_PRINTCLIENT`) or as
/// its `WM_PAINT`.
fn paint(hwnd: HWND, given: Option<HDC>, fill: Rgba) {
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: hwnd is live and this is its paint; the DC is released by
    // EndPaint, the brush deleted after use.
    unsafe {
        let hdc = given.unwrap_or_else(|| BeginPaint(hwnd, &mut ps));
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);
        let brush = CreateSolidBrush(colorref(fill));
        FillRect(hdc, &client, brush);
        let _ = DeleteObject(HGDIOBJ(brush.0));
        if given.is_none() {
            let _ = EndPaint(hwnd, &ps);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// R5-W18: the stroke is Fluent's divider colour, quiet on the page in
    /// both appearances, not the etched line's #A0A0A0.
    #[test]
    fn the_divider_is_fluents_divider_stroke_on_the_page() {
        let light = color(Palette::Light, Rgba::rgb(243, 243, 243));
        let dark = color(Palette::Dark, Rgba::rgb(32, 32, 32));
        assert_eq!(light, Rgba::rgb(229, 229, 229));
        assert_eq!(dark, Rgba::rgb(50, 50, 50));
    }
}
