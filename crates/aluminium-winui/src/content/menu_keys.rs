//! What Windows does with Alt, F10, and Alt and another key: the menu bar, and
//! the window's own commands. A window of Windows' own gets them from the
//! control that has no use for them; XAML ends them in the island.

use std::cell::Cell;

use aluminium_core::protocol::{Key, Modifiers};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_MENU, VK_NUMPAD0, VK_NUMPAD9};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, MSG, SC_CLOSE, SC_KEYMENU, WM_KEYDOWN, WM_KEYUP, WM_SYSCOMMAND, WM_SYSKEYDOWN,
    WM_SYSKEYUP,
};

/// Bit 30 of a key's message: it was down before.
const REPEATED: isize = 1 << 30;

#[derive(Default)]
pub(super) struct MenuKeys {
    /// Alt went down, and nothing was pressed since.
    alt: Cell<bool>,
    /// The key that goes to XAML, and its number there.
    passed: Cell<Option<(i32, Key, Modifiers)>>,
}

impl MenuKeys {
    /// `msg` comes, which is `key`. Whether it is Alt that goes up, and was
    /// pressed alone.
    pub(super) fn see(&self, msg: &MSG, key: Option<(Key, Modifiers)>) -> bool {
        let number = msg.wParam.0 as i32;
        let is_alt = number == i32::from(VK_MENU.0);
        match msg.message {
            // With Ctrl, as AltGr is, it is no `WM_SYSKEYDOWN`.
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let again = msg.lParam.0 & REPEATED != 0;
                let alone = is_alt && msg.message == WM_SYSKEYDOWN && (!again || self.alt.get());
                self.alt.set(alone);
                self.passed.set(key.map(|(key, with)| (number, key, with)));
                false
            }
            WM_KEYUP | WM_SYSKEYUP if is_alt => self.alt.take(),
            _ => false,
        }
    }

    /// Something was pressed, or the window is another: Alt is not alone.
    pub(super) fn pressed(&self) {
        self.alt.set(false);
    }

    /// No control of XAML's has used key `number`. `Some`: it is for the menu
    /// bar, if the window has one. Alt+F4 and Alt+Space reach the window from
    /// there without us, and would be done twice.
    pub(super) fn unused(&self, number: i32) -> Option<(Key, Modifiers)> {
        let (passed, key, with) = self.passed.take()?;
        let is_bars = matches!(key, Key::F(10) | Key::Character(_));
        (passed == number && is_bars).then_some((key, with))
    }
}

impl MenuKeys {
    /// The key goes to a page that has the app's keys too. Whether it is one
    /// pressed with Alt that would type its character there: Windows types
    /// nothing with these. Alt and the number pad do.
    pub(super) fn page_first(&self) -> bool {
        let pad = i32::from(VK_NUMPAD0.0)..=i32::from(VK_NUMPAD9.0);
        let types = |with: Modifiers| with | Modifiers::SHIFT == Modifiers::ALT | Modifiers::SHIFT;
        matches!(self.passed.take(), Some((number, Key::Character(_), with))
            if types(with) && !pad.contains(&number))
    }

    /// The key goes to a page, from where none comes back. Whether it is for the
    /// menu bar of `hwnd`, which is told.
    pub(super) fn page_key(&self, hwnd: HWND) -> bool {
        let Some((_, key, with)) = self.passed.get() else {
            return false;
        };
        let is_bars = match key {
            Key::F(10) => with.is_empty(),
            Key::Character(_) => with == Modifiers::ALT,
            _ => false,
        };
        if is_bars {
            self.passed.take();
            command(hwnd, key, with);
        }
        is_bars
    }
}

/// Alt alone.
pub(super) fn menu_bar(hwnd: HWND) {
    post(hwnd, SC_KEYMENU, 0);
}

/// What `hwnd` does with `key` by itself.
pub(super) fn command(hwnd: HWND, key: Key, modifiers: Modifiers) {
    let alt = modifiers == Modifiers::ALT;
    match key {
        Key::F(4) if alt => post(hwnd, SC_CLOSE, 0),
        Key::F(10) if modifiers.is_empty() => post(hwnd, SC_KEYMENU, 0),
        Key::Space if alt => post(hwnd, SC_KEYMENU, 0x20),
        Key::Character(c) if alt => post(hwnd, SC_KEYMENU, c as isize),
        _ => {}
    }
}

fn post(hwnd: HWND, command: u32, of: isize) {
    // SAFETY: a live window of this thread; the command is its own.
    unsafe {
        let (what, of) = (WPARAM(command as usize), LPARAM(of));
        let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, what, of);
    }
}
