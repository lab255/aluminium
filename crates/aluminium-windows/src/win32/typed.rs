//! The text that the keyboard layout makes of a key, for a widget that takes what is
//! typed itself: a cell grid.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, GetKeyboardState, ToUnicodeEx, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::MSG;

/// `ToUnicodeEx`'s flag: do not change the keyboard's state (a pending
/// dead key stays pending for `TranslateMessage`).
const NO_STATE_CHANGE: u32 = 0x4;

/// What the keyboard layout makes of a key message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutText {
    None,
    Text(String),
    /// A dead key: the accent, which waits for the next key.
    Dead(String),
    /// One half of a character that comes as two presses, as a program sends it.
    Half(u16),
}

/// What the keyboard layout makes of the key press `msg`, as the keys are held now.
/// The keyboard's state stays, so a dead key waits for `TranslateMessage`.
pub fn layout_text(msg: &MSG) -> LayoutText {
    translate(msg, NO_STATE_CHANGE)
}

/// The same, and the key is done with: nothing else is to translate it. What a dead
/// key left waiting is in the text.
pub fn take_layout_text(msg: &MSG) -> LayoutText {
    translate(msg, 0)
}

fn translate(msg: &MSG, flags: u32) -> LayoutText {
    let vk = msg.wParam.0 as u32;
    let scan = ((msg.lParam.0 >> 16) & 0xFF) as u32;
    let mut state = [0u8; 256];
    let mut buf = [0u16; 8];
    // SAFETY: plain queries with valid buffers.
    let n = unsafe {
        if GetKeyboardState(&mut state).is_err() {
            return LayoutText::None;
        }
        ToUnicodeEx(
            vk,
            scan,
            &state,
            &mut buf,
            flags,
            Some(GetKeyboardLayout(0)),
        )
    };
    let text = |n: usize| String::from_utf16_lossy(&buf[..n.min(buf.len())]);
    match n {
        n if n < 0 => LayoutText::Dead(text(1)),
        0 => LayoutText::None,
        1 if (0xD800..0xE000).contains(&buf[0]) => LayoutText::Half(buf[0]),
        n => LayoutText::Text(text(n as usize)),
    }
}

/// Clear a dead key the layout holds, as a key that is no text does.
pub fn forget_dead_key() {
    let state = [0u8; 256];
    let mut buf = [0u16; 8];
    // SAFETY: a destructive translation of Space with nothing held, which
    // consumes the pending dead key; the output is dropped.
    unsafe {
        // SAFETY: valid buffers; the layout is this thread's.
        let _ = ToUnicodeEx(
            u32::from(VK_SPACE.0),
            0x39,
            &state,
            &mut buf,
            0,
            Some(GetKeyboardLayout(0)),
        );
    }
}
