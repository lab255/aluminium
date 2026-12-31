//! `Prop::Tooltip`: one comctl32 tooltip control per top-level window,
//! with one tool per widget window.
//!
//! Each tool is registered with `TTF_IDISHWND | TTF_SUBCLASS`, so the
//! tooltip control subclasses the widget's window and sees its mouse
//! messages itself: no relaying from the backend's procedures. Windows does
//! not deliver mouse messages to disabled windows, so a disabled control
//! shows no tooltip (standard Win32 behaviour). A `RadioGroup`'s tool is
//! its container; a `NumberInput`'s is its `EDIT` (the up-down shows
//! none).

use std::rc::Rc;

use aluminium_core::protocol::WidgetId;

use super::state::Shared;
use super::util::wide;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::{
    TOOLTIPS_CLASSW, TTF_IDISHWND, TTF_SUBCLASS, TTM_ADDTOOLW, TTM_DELTOOLW, TTM_GETTEXTW,
    TTM_SETMAXTIPWIDTH, TTM_UPDATETIPTEXTW, TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, GetParent, SendMessageW, CW_USEDEFAULT, WINDOW_STYLE, WS_EX_TOPMOST, WS_POPUP,
};

/// Widest a tooltip grows before it wraps, in logical points.
const MAX_TIP_WIDTH_PT: f32 = 400.0;

fn tool_info(owner: HWND, tool: HWND, text: &mut [u16]) -> TTTOOLINFOW {
    TTTOOLINFOW {
        cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_IDISHWND | TTF_SUBCLASS,
        hwnd: owner,
        uId: tool.0 as usize,
        lpszText: PWSTR(text.as_mut_ptr()),
        ..Default::default()
    }
}

/// The window's tooltip control, created on first use.
fn tooltip_window(shared: &Rc<Shared>, id: WidgetId) -> Option<HWND> {
    let (window, top) = {
        let st = shared.state.borrow();
        let w = st.content.widgets.get(&id.0)?;
        let data = st.shell.windows.get(&w.window.0)?;
        if !data.tooltip.0.is_null() {
            return Some(data.tooltip);
        }
        (w.window, data.hwnd)
    };
    // SAFETY: stock comctl32 class (registered by InitCommonControlsEx);
    // owned by the top-level window, so it is destroyed with it.
    let created = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST,
            TOOLTIPS_CLASSW,
            PCWSTR::null(),
            WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            Some(top),
            None,
            Some(shared.kit.hinstance),
            None,
        )
    }
    .ok()?;
    let dpi = shared
        .state
        .borrow()
        .shell
        .windows
        .get(&window.0)
        .map_or(96, |d| d.dpi);
    // SAFETY: created is a live tooltip control.
    unsafe {
        SendMessageW(
            created,
            TTM_SETMAXTIPWIDTH,
            None,
            Some(LPARAM(crate::logic::to_px(MAX_TIP_WIDTH_PT, dpi) as isize)),
        );
    }
    if let Some(data) = shared.state.borrow_mut().shell.windows.get_mut(&window.0) {
        data.tooltip = created;
    }
    Some(created)
}

/// Apply `Tooltip(text)` to widget `id`: add, update or (for an empty
/// string) remove its tool.
pub(super) fn set_tooltip(shared: &Rc<Shared>, id: WidgetId, text: String) {
    let (tool, had) = {
        let mut st = shared.state.borrow_mut();
        let Some(w) = st.content.widgets.get_mut(&id.0) else {
            return;
        };
        let had = !w.tooltip.is_empty();
        w.tooltip = text.clone();
        (w.hwnd, had)
    };
    if text.is_empty() && !had {
        return;
    }
    let Some(tip) = tooltip_window(shared, id) else {
        return;
    };
    // SAFETY: plain window-manager query.
    let owner = unsafe { GetParent(tool) }.unwrap_or_default();
    let mut buf = wide(&text);
    let mut info = tool_info(owner, tool, &mut buf);
    // SAFETY: tip is a live tooltip control; `info` and its text buffer
    // outlive each call (the control copies the text).
    unsafe {
        if text.is_empty() {
            SendMessageW(
                tip,
                TTM_DELTOOLW,
                None,
                Some(LPARAM(&mut info as *mut _ as isize)),
            );
        } else if had {
            SendMessageW(
                tip,
                TTM_UPDATETIPTEXTW,
                None,
                Some(LPARAM(&mut info as *mut _ as isize)),
            );
        } else {
            SendMessageW(
                tip,
                TTM_ADDTOOLW,
                None,
                Some(LPARAM(&mut info as *mut _ as isize)),
            );
        }
    }
}

/// Remove widget `id`'s tool before its window is destroyed, so the
/// tooltip control keeps no tool for a dead window.
pub(super) fn remove_tooltip(shared: &Rc<Shared>, id: WidgetId) {
    if shared
        .state
        .borrow()
        .content
        .widgets
        .get(&id.0)
        .is_some_and(|w| !w.tooltip.is_empty())
    {
        set_tooltip(shared, id, String::new());
    }
}

/// The text the window's tooltip control holds for widget `id`'s tool,
/// read back from the control (`TTM_GETTEXTW`); `None` without a tool.
pub(super) fn tooltip_text(shared: &Rc<Shared>, id: WidgetId) -> Option<String> {
    let (tip, tool) = {
        let st = shared.state.borrow();
        let w = st.content.widgets.get(&id.0)?;
        let tip = st.shell.windows.get(&w.window.0)?.tooltip;
        (tip, w.hwnd)
    };
    if tip.0.is_null() {
        return None;
    }
    // SAFETY: plain window-manager query.
    let owner = unsafe { GetParent(tool) }.unwrap_or_default();
    let mut buf = vec![0u16; 1024];
    let mut info = tool_info(owner, tool, &mut buf);
    // SAFETY: tip is a live tooltip control; `info` points at a buffer of
    // the size passed in wParam, which outlives the call.
    unsafe {
        SendMessageW(
            tip,
            TTM_GETTEXTW,
            Some(WPARAM(1024)),
            Some(LPARAM(&mut info as *mut _ as isize)),
        );
    }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    (len > 0).then(|| String::from_utf16_lossy(&buf[..len]))
}
