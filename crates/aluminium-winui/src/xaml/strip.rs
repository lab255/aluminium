//! Controls of the shell above the content, in the window but not in XAML: a
//! button and a text field, to show the focus crossing from one to the other.
//! For the proof only (`ALUMINIUM_WINUI_STRIP`).

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{GetStockObject, DEFAULT_GUI_FONT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus, VK_SHIFT, VK_TAB};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Its height, in pixels at 100 %.
pub(crate) const HEIGHT: f32 = 32.0;

pub(crate) struct Strip {
    controls: [HWND; 2],
}

/// Where a Tab in the strip goes.
pub(crate) enum Next {
    Control(HWND),
    /// Into the content, at its first or its last control.
    Content {
        last: bool,
    },
}

impl Strip {
    pub(crate) fn wanted() -> bool {
        std::env::var_os("ALUMINIUM_WINUI_STRIP").is_some()
    }

    pub(crate) fn new(parent: HWND, scale: f32) -> windows::core::Result<Self> {
        let px = |v: f32| (v * scale).round() as i32;
        let make = |class: PCWSTR, text: PCWSTR, x: f32, width: f32, style: WINDOW_STYLE| {
            // SAFETY: plain window creation, with static strings.
            unsafe {
                let hwnd = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    class,
                    text,
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_CLIPSIBLINGS | style,
                    px(x),
                    px(4.0),
                    px(width),
                    px(24.0),
                    Some(parent),
                    None,
                    Some(GetModuleHandleW(None)?.into()),
                    None,
                )?;
                let font = GetStockObject(DEFAULT_GUI_FONT).0 as usize;
                SendMessageW(hwnd, WM_SETFONT, Some(WPARAM(font)), Some(LPARAM(1)));
                Ok::<_, windows::core::Error>(hwnd)
            }
        };
        let button = make(w!("BUTTON"), w!("Strip"), 8.0, 80.0, WINDOW_STYLE(0))?;
        let field = make(w!("EDIT"), w!(""), 96.0, 160.0, WS_BORDER)?;
        Ok(Self {
            controls: [button, field],
        })
    }

    /// The focus comes from the content: from its start (`backwards`) or
    /// its end.
    pub(crate) fn enter(&self, backwards: bool) {
        // SAFETY: our control, on its thread.
        unsafe {
            let _ = SetFocus(Some(self.controls[usize::from(backwards)]));
        }
    }

    /// Where `message` moves the focus, if it is a Tab in the strip.
    pub(crate) fn tab(&self, message: &MSG) -> Option<Next> {
        let back = tab(message)?;
        let at = self.controls.iter().position(|c| *c == message.hwnd)?;
        Some(match (at, back) {
            (0, false) => Next::Control(self.controls[1]),
            (1, true) => Next::Control(self.controls[0]),
            (_, last) => Next::Content { last },
        })
    }
}

/// Whether `message` is a Tab, and backwards.
pub(crate) fn tab(message: &MSG) -> Option<bool> {
    let tab = message.message == WM_KEYDOWN && message.wParam.0 == usize::from(VK_TAB.0);
    // SAFETY: plain query.
    tab.then(|| unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0)
}
