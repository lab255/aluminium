//! For `content_probe`: when the focus ring shows. `ring-sidebar` and
//! `ring-list` are the cases every backend has
//! (`aluminium-core/tests/common/ring_rule.rs`), `ring-said` is
//! `Prop::FocusRing`, `ring-page` a key that brings the next page,
//! `ring-close` one that closes a dialog whose app moves the focus then, and
//! `ring-held` that one held on.

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::protocol::{Appearance, FocusRingVisibility, Rect, WidgetId};
use aluminium_winui::WinUiTestDriver;
use windows::core::w;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, VK_ESCAPE, VK_F10, VK_RETURN, VK_SHIFT, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, PostMessageW, GA_ROOT, WM_KEYDOWN, WM_KEYUP,
};

use super::driver_cases::settle;
use super::menu_cases::shown;
use super::ring_pages::{self, Part};
use super::ring_rule::{app, check_arrows, check_said, saying_app, Over, Rings, MAIN};
use super::*;

impl Rings for WinUiTestDriver {
    fn ids(&self) -> Vec<WidgetId> {
        self.widgets()
    }
    fn focus(&self) -> Option<WidgetId> {
        self.focused()
    }
    fn ring(&self) -> Option<WidgetId> {
        self.focus_ring()
    }
    fn in_window(&self, id: WidgetId) -> Rect {
        WinUiTestDriver::in_window(self, id).expect("a widget")
    }
    fn key(&mut self, key: Key, modifiers: Modifiers) {
        // Windows has F10 as a system key, which the driver's is not, and XAML
        // asks for a menu with no other.
        if (key, modifiers) == (Key::F(10), Modifiers::SHIFT) {
            // SAFETY: plain queries.
            desk::keys_to(unsafe { GetAncestor(GetFocus(), GA_ROOT) });
            desk::key_with(VK_F10, Some(VK_SHIFT));
            // It comes when Windows sends it on, and a driver with nothing to
            // do does not wait for it.
            let end = Instant::now() + Duration::from_secs(5);
            while !self.menu_is_open() && Instant::now() < end {
                self.pump(Duration::from_millis(50));
                std::thread::sleep(Duration::from_millis(10));
            }
            return settle(self);
        }
        self.key_press(MAIN, key, modifiers).expect("the key");
    }
    fn menu_is_open(&self) -> bool {
        shown(None, w!("AluminiumMenu")).is_some()
    }
    fn hold_menu(&mut self) {
        self.hold_next_context_menu();
    }
}

fn start(app: App) -> WinUiTestDriver {
    let mut d = WinUiTestDriver::new(app).expect("a driver");
    let light = Some(Appearance::Light);
    d.simulate_system_appearance(light).expect("light");
    settle(&mut d);
    d
}

pub fn rows(side: bool) {
    let mut d = start(app(FocusRingVisibility::Platform));
    check_arrows(&mut d, side);
    for over in [Over::Dialog, Over::Popover, Over::Menu] {
        let wrong = ring_rule::check(&mut d, side, over);
        check(&format!("over a {over:?}"), wrong.is_empty(), wrong);
    }
}

pub fn page() {
    for name in ["Button", "Surface"] {
        for key in [Key::Enter, Key::Space] {
            let mut d = start(ring_pages::app(FocusRingVisibility::Platform));
            ring_pages::check_next_page(&mut d, name, key);
            check(&format!("{name}, {key:?}"), true, ());
        }
    }
}

pub fn close() {
    for key in [Key::Escape, Key::Enter, Key::Space] {
        let mut d = start(ring_pages::closing_app(FocusRingVisibility::Platform));
        ring_pages::check_close(&mut d, key);
        check(&format!("{key:?}"), true, ());
    }
}

/// As the keyboard does it while a key is down.
fn part_of_a_key(d: &mut WinUiTestDriver, key: Key, part: Part) {
    let key = match key {
        Key::Escape => VK_ESCAPE,
        Key::Enter => VK_RETURN,
        _ => VK_TAB,
    };
    let (message, bits) = match part {
        Part::Down => (WM_KEYDOWN, 1),
        Part::Repeat => (WM_KEYDOWN, 1 | (1 << 30)),
        Part::Up => (WM_KEYUP, 1 | (3 << 30)),
    };
    // SAFETY: a post to a live window of this thread.
    let sent = unsafe {
        let to = GetFocus();
        PostMessageW(Some(to), message, WPARAM(key.0.into()), LPARAM(bits))
    };
    sent.expect("a window with the focus");
    settle(d);
}

pub fn held() {
    let start = || start(ring_pages::closing_app(FocusRingVisibility::Platform));
    ring_pages::check_held(&mut start(), Key::Escape, part_of_a_key);
    check("Escape", true, ());
    // XAML's buttons click as the key goes up.
    ring_pages::check_let_go(&mut start(), Key::Enter, part_of_a_key);
    check("Enter", true, ());
}

pub fn said() {
    let mut d = start(saying_app());
    check_said(&mut d);
    check("the app says it", true, ());
}
