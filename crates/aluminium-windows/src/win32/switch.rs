//! `WidgetKind::Switch` drawn as a Fluent toggle switch (D2: Aluminium
//! draws the Windows 11 look itself, over Win32).
//!
//! Win32 has no switch control, so a switch is a text-less
//! `BS_AUTOCHECKBOX`: the button keeps its behaviour (click and Space
//! toggle it, `BN_CLICKED` reports it, the dialog manager tabs to it, and
//! its accessible object is a check box that `a11y.rs` names a toggle
//! switch). The subclass (`button::drawn_proc`) only replaces how it looks:
//! the track and thumb are drawn with Direct2D (`draw::paint_toggle`) from
//! the button's state (`BM_GETSTATE`: checked, hot, pushed, focused). The focus visual follows the window's
//! keyboard-cue state (`WM_QUERYUISTATE`), as Fluent shows it for
//! keyboard focus only.

use super::button::drawn_proc;
use super::draw::{paint_toggle, ToggleLook};
use super::widget_procs::{color_behind, palette_at};
use super::Win32Content;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, SendMessageW, BM_GETSTATE, WM_QUERYUISTATE,
};

const BST_CHECKED: usize = 0x1;
const BST_PUSHED: usize = 0x4;
const BST_FOCUS: usize = 0x8;
const BST_HOT: usize = 0x200;
const UISF_HIDEFOCUS: usize = 0x1;

/// What the switch `hwnd` shows now.
fn look(shared: &Win32Content, hwnd: HWND) -> ToggleLook {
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
        .content
        .widget_ids
        .get(&super::util::key(hwnd))
        .and_then(|id| st.content.widgets.get(&id.0))
        .and_then(|w| st.shell.windows.get(&w.window.0))
        .map_or(96, |w| w.dpi);
    ToggleLook {
        behind: color_behind(&st, hwnd),
        on: state & BST_CHECKED != 0,
        enabled,
        hot: state & BST_HOT != 0,
        pressed: state & BST_PUSHED != 0,
        focused: state & BST_FOCUS != 0 && ui & UISF_HIDEFOCUS == 0,
        palette,
        accent: palette.accent(),
        dpi,
    }
}

/// Paint the switch into `hdc` (its client area).
fn paint(shared: &Win32Content, hwnd: HWND, hdc: HDC) -> bool {
    let look = look(shared, hwnd);
    let mut rect = RECT::default();
    // SAFETY: plain query on a live window.
    let _ = unsafe { GetClientRect(hwnd, &mut rect) };
    paint_toggle(shared, hdc, &rect, &look)
}

/// The switch's subclass procedure.
pub(super) unsafe extern "system" fn switch_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uidsubclass: usize,
    dwrefdata: usize,
) -> LRESULT {
    let args = (hwnd, msg, wparam, lparam);
    // SAFETY: this procedure's own arguments.
    unsafe { drawn_proc(args, uidsubclass, dwrefdata, Some(switch_proc), paint) }
}
