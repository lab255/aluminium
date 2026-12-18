//! `WidgetKind::Switch` drawn as a Fluent toggle switch (D2: Aluminium
//! draws the Windows 11 look itself, over Win32).
//!
//! Win32 has no switch control, so a switch is a text-less
//! `BS_AUTOCHECKBOX`: the button keeps its behaviour (click and Space
//! toggle it, `BN_CLICKED` reports it, the dialog manager tabs to it, and
//! its accessible object is a check box that `a11y.rs` names a toggle
//! switch). This subclass only replaces how it looks: `WM_PAINT` (and
//! `WM_PRINTCLIENT`) draws the track and thumb with Direct2D
//! (`draw::paint_toggle`) from the button's state (`BM_GETSTATE`: checked,
//! hot, pushed, focused), and the messages after which the button would
//! draw its check box itself (it does so directly, not through
//! `WM_PAINT`) repaint it at once. The focus visual follows the window's
//! keyboard-cue state (`WM_QUERYUISTATE`), as Fluent shows it for
//! keyboard focus only.

use std::rc::Rc;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, RedrawWindow, HDC, PAINTSTRUCT, RDW_INVALIDATE, RDW_UPDATENOW,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, SendMessageW, BM_CLICK, BM_GETSTATE, BM_SETCHECK, BM_SETSTATE,
    WM_CAPTURECHANGED, WM_ENABLE, WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_PAINT,
    WM_PRINTCLIENT, WM_QUERYUISTATE, WM_SETFOCUS, WM_SETTEXT, WM_THEMECHANGED, WM_UPDATEUISTATE,
};

use super::comctl::comctl32;
use super::draw::{paint_toggle, ToggleLook};
use super::procs::{color_behind, guarded, palette_at};
use super::state::Shared;

const BST_CHECKED: usize = 0x1;
const BST_PUSHED: usize = 0x4;
const BST_FOCUS: usize = 0x8;
const BST_HOT: usize = 0x200;
const UISF_HIDEFOCUS: usize = 0x1;

/// What the switch `hwnd` shows now.
fn look(shared: &Shared, hwnd: HWND) -> ToggleLook {
    // SAFETY: plain queries on a live button of this thread.
    let (state, ui, enabled) = unsafe {
        (
            SendMessageW(hwnd, BM_GETSTATE, None, None).0 as usize,
            SendMessageW(hwnd, WM_QUERYUISTATE, None, None).0 as usize,
            IsWindowEnabled(hwnd).as_bool(),
        )
    };
    let st = shared.state.borrow();
    let palette = palette_at(&st, hwnd);
    let dpi = st
        .widget_ids
        .get(&super::util::key(hwnd))
        .and_then(|id| st.widgets.get(&id.0))
        .and_then(|w| st.windows.get(&w.window.0))
        .map_or(96, |w| w.dpi);
    ToggleLook {
        behind: color_behind(&st, hwnd),
        on: state & BST_CHECKED != 0,
        enabled,
        hot: state & BST_HOT != 0,
        pressed: state & BST_PUSHED != 0,
        focused: state & BST_FOCUS != 0 && ui & UISF_HIDEFOCUS == 0,
        palette,
        accent: super::field_frame::accent(palette),
        dpi,
    }
}

/// Paint the switch into `hdc` (its client area).
fn paint(shared: &Shared, hwnd: HWND, hdc: HDC) -> bool {
    let look = look(shared, hwnd);
    let mut rect = RECT::default();
    // SAFETY: plain query on a live window.
    let _ = unsafe { GetClientRect(hwnd, &mut rect) };
    paint_toggle(shared, hdc, &rect, &look)
}

/// After these the button may have drawn its check box itself.
fn redraws_after(msg: u32) -> bool {
    matches!(
        msg,
        BM_SETSTATE
            | BM_SETCHECK
            | BM_CLICK
            | WM_LBUTTONDOWN
            | WM_LBUTTONDBLCLK
            | WM_LBUTTONUP
            | WM_MOUSEMOVE
            | WM_MOUSELEAVE
            | WM_CAPTURECHANGED
            | WM_SETFOCUS
            | WM_KILLFOCUS
            | WM_ENABLE
            | WM_KEYDOWN
            | WM_KEYUP
            | WM_UPDATEUISTATE
            | WM_SETTEXT
            | WM_THEMECHANGED
    )
}

/// The subclass procedure (`dwrefdata`: a raw `Rc<Shared>`, released on
/// `WM_NCDESTROY`).
pub(super) unsafe extern "system" fn switch_proc(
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
                comctl.remove_window_subclass(hwnd, Some(switch_proc), uidsubclass);
                if dwrefdata != 0 {
                    drop(Rc::from_raw(dwrefdata as *const Shared));
                }
                comctl.def_subclass_proc(hwnd, msg, wparam, lparam)
            }
        });
    }
    if dwrefdata == 0 {
        // SAFETY: standard forwarding along the subclass chain.
        return unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
    }
    let ptr = dwrefdata as *const Shared;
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
            // SAFETY: this is the button's WM_PAINT.
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let painted = paint(&shared, hwnd, hdc);
            // SAFETY: pairs the BeginPaint above.
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            if !painted {
                // Direct2D failed: the button draws itself next time.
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
            if super::behind::buffered(hdc, &rect, |hdc| paint(&shared, hwnd, hdc)) {
                LRESULT(0)
            } else {
                // SAFETY: standard forwarding along the subclass chain.
                unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) }
            }
        }
        _ => {
            // SAFETY: standard forwarding along the subclass chain.
            let result = unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
            if redraws_after(msg) {
                // SAFETY: a live window of this thread.
                unsafe {
                    let _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_UPDATENOW);
                }
            }
            result
        }
    })
}
