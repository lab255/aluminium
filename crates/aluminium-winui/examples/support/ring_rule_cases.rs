//! For `content_probe`: when the focus ring shows. `ring-sidebar` and
//! `ring-list` are the cases every backend has
//! (`aluminium-core/tests/common/ring_rule.rs`), `ring-said` is
//! `Prop::FocusRing`, `ring-page` a key that brings the next page,
//! `ring-close` one that closes a dialog whose app moves the focus then.

use aluminium_core::protocol::{Appearance, FocusRingVisibility, Rect, WidgetId};
use aluminium_winui::WinUiTestDriver;
use windows::core::w;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_F10, VK_SHIFT};

use super::driver_cases::settle;
use super::menu_cases::shown;
use super::ring_pages;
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
            return desk::key_with(VK_F10, Some(VK_SHIFT));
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

pub fn said() {
    let mut d = start(saying_app());
    check_said(&mut d);
    check("the app says it", true, ());
}
