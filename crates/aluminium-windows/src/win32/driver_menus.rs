//! How a test driver answers a menu on the screen: from a thread of its own,
//! as the keyboard would.

use std::time::{Duration, Instant};

use super::driver_shell::post_key;

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_RETURN, VK_RIGHT};
use windows::Win32::UI::WindowsAndMessaging::{IsWindowVisible, SendMessageW};

/// `MN_GETHMENU` (WinUser.h): a popup menu window's `HMENU`.
const MN_GETHMENU: u32 = 0x01E1;

/// Answer the context menu about to open, from another thread, as the
/// keyboard would: arrow down to each item of `path` in turn (Right opens
/// a submenu), then Return; `None` presses Escape. For test drivers: the
/// menu runs a modal loop on the UI thread, so only another thread can
/// drive it. An item that cannot be reached (a disabled one, which the
/// keyboard skips) dismisses the menu instead, so the loop always ends.
pub(super) fn answer_context_menu(path: Option<Vec<String>>) {
    answer_popup(path.map(|p| p.into_iter().map(MenuPick::Title).collect()));
}

/// One step of a path through a popup menu: an item by its title, or by
/// its command id (which tells apart items with the same title).
pub(super) enum MenuPick {
    Title(String),
    Command(u32),
}

/// Run `answer`, which chooses from a menu that is on screen, on a thread
/// of its own.
pub(super) fn on_answering_thread(answer: impl FnOnce() + Send + 'static) {
    #[cfg(test)]
    let before = BEFORE_MENU_ANSWER.with(|b| b.borrow_mut().take());
    std::thread::spawn(move || {
        #[cfg(test)]
        if let Some(before) = before {
            before();
        }
        answer();
    });
}

/// As [`answer_context_menu`], each step by title or command id.
pub(super) fn answer_popup(path: Option<Vec<MenuPick>>) {
    #[cfg(test)]
    let before = BEFORE_MENU_ANSWER.with(|b| b.borrow_mut().take());
    std::thread::spawn(move || {
        #[cfg(test)]
        if let Some(before) = before {
            let deadline = Instant::now() + Duration::from_secs(10);
            while popup_menus().is_empty() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(30));
            }
            before();
            if popup_menus().is_empty() {
                return false; // it took the menu down
            }
        }
        answer_menu(path.as_deref(), Duration::from_secs(10))
    });
}

#[cfg(test)]
type BeforeAnswer = Box<dyn FnOnce() + Send>;

#[cfg(test)]
thread_local! {
    static BEFORE_MENU_ANSWER: std::cell::RefCell<Option<BeforeAnswer>> =
        const { std::cell::RefCell::new(None) };
}

/// For this crate's tests: run `f` on the helper thread that answers the
/// next menu, once the menu is on screen and before it is answered.
#[cfg(test)]
pub(super) fn before_next_menu_answer(f: impl FnOnce() + Send + 'static) {
    BEFORE_MENU_ANSWER.with(|b| *b.borrow_mut() = Some(Box::new(f)));
}

/// The items popup menu window `popup` shows: separators left out, a
/// submenu's title followed by ` ▸`.
pub(super) fn popup_menu_items(popup: HWND) -> Vec<String> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetMenuItemCount, GetMenuState, GetMenuStringW, GetSubMenu, HMENU, MF_BYPOSITION,
        MF_SEPARATOR,
    };
    // SAFETY: queries on this thread's live menu; the buffer is valid for
    // writes.
    unsafe {
        let menu = HMENU(SendMessageW(popup, MN_GETHMENU, None, None).0 as *mut _);
        let count = GetMenuItemCount(Some(menu)).max(0);
        let mut items = Vec::new();
        for i in 0..count as u32 {
            let submenu = !GetSubMenu(menu, i as i32).0.is_null();
            // A submenu's state has its item count in the high bytes.
            if !submenu && GetMenuState(menu, i, MF_BYPOSITION) & MF_SEPARATOR.0 != 0 {
                continue;
            }
            let mut buf = [0u16; 256];
            let len = GetMenuStringW(menu, i, Some(&mut buf), MF_BYPOSITION).max(0) as usize;
            let label = String::from_utf16_lossy(&buf[..len]);
            let title = label.split('\t').next().unwrap_or("").replace("&&", "&");
            items.push(format!("{title}{}", if submenu { " ▸" } else { "" }));
        }
        items
    }
}

fn answer_menu(path: Option<&[MenuPick]>, timeout: Duration) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetMenuItemCount, GetMenuItemID, GetMenuState, GetMenuStringW, GetSubMenu, HMENU,
        MF_BYPOSITION, MF_HILITE,
    };
    let deadline = Instant::now() + timeout;
    let menu_of = |hwnd: HWND| {
        // SAFETY: a cross-thread query the menu loop answers.
        let raw = unsafe { SendMessageW(hwnd, MN_GETHMENU, None, None) }.0;
        HMENU(raw as *mut std::ffi::c_void)
    };
    let wait_for = |want: Option<HMENU>| -> Option<HWND> {
        while Instant::now() < deadline {
            if let Some(hwnd) = popup_menus()
                .into_iter()
                .find(|h| want.is_none_or(|m| menu_of(*h) == m))
            {
                return Some(hwnd);
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        None
    };
    let Some(mut window) = wait_for(None) else {
        return false;
    };
    let escape = |window: HWND| {
        for _ in 0..4 {
            post_key(window, VK_ESCAPE);
            std::thread::sleep(Duration::from_millis(50));
            if popup_menus().is_empty() {
                break;
            }
        }
    };
    let Some(path) = path else {
        escape(window);
        return true;
    };
    let mut hmenu = menu_of(window);
    for (level, pick) in path.iter().enumerate() {
        // SAFETY: menu queries on a live menu of this process.
        let count = unsafe { GetMenuItemCount(Some(hmenu)) }.max(0) as u32;
        let position = (0..count).find(|&i| match pick {
            MenuPick::Title(title) => {
                let mut buf = [0u16; 256];
                let len = unsafe { GetMenuStringW(hmenu, i, Some(&mut buf), MF_BYPOSITION) }.max(0);
                crate::menu_logic::title_of_label(&String::from_utf16_lossy(&buf[..len as usize]))
                    == *title
            }
            MenuPick::Command(command) => (unsafe { GetMenuItemID(hmenu, i as i32) }) == *command,
        });
        let Some(position) = position else {
            escape(window);
            return false;
        };
        let hilited = || unsafe { GetMenuState(hmenu, position, MF_BYPOSITION) } & MF_HILITE.0 != 0;
        let mut reached = hilited();
        for _ in 0..=count {
            if reached {
                break;
            }
            post_key(window, VK_DOWN);
            std::thread::sleep(Duration::from_millis(40));
            reached = hilited();
        }
        if !reached {
            escape(window);
            return false;
        }
        if level + 1 == path.len() {
            post_key(window, VK_RETURN);
            // Return on a disabled item leaves the menu open: dismiss it,
            // so the loop always ends.
            let until = Instant::now() + Duration::from_millis(500);
            while Instant::now() < until && !popup_menus().is_empty() {
                std::thread::sleep(Duration::from_millis(30));
            }
            if let Some(open) = popup_menus().first() {
                escape(*open);
                return false;
            }
            return true;
        }
        // SAFETY: as above.
        let sub = unsafe { GetSubMenu(hmenu, position as i32) };
        if sub.0.is_null() {
            escape(window);
            return false;
        }
        post_key(window, VK_RIGHT);
        match wait_for(Some(sub)) {
            Some(next) => {
                window = next;
                hmenu = sub;
            }
            None => {
                escape(window);
                return false;
            }
        }
    }
    // An empty path names no item: the menu is dismissed, as for `None`,
    // so its loop ends.
    escape(window);
    path.is_empty()
}

/// The visible popup menu windows of this process: native ones (`#32768`)
/// and those the backend draws.
pub(super) fn popup_menus() -> Vec<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindowThreadProcessId,
    };
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
        // SAFETY: data is the Vec passed below, alive for the call; the
        // rest are plain queries with valid buffers.
        unsafe {
            let found = &mut *(data.0 as *mut Vec<HWND>);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == std::process::id() && IsWindowVisible(hwnd).as_bool() {
                let mut buf = [0u16; 16];
                let len = GetClassNameW(hwnd, &mut buf).max(0) as usize;
                let class = String::from_utf16_lossy(&buf[..len]);
                if class == "#32768" || class == "AluminiumMenu" {
                    found.push(hwnd);
                }
            }
        }
        true.into()
    }
    let mut found: Vec<HWND> = Vec::new();
    // SAFETY: the callback only reads window state; `found` outlives it.
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut found as *mut Vec<HWND> as isize));
    }
    found
}
