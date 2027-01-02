//! For `content_probe`: when the focus ring shows. `ring-sidebar` and
//! `ring-list` are the cases every backend has
//! (`aluminium-core/tests/common/ring_rule.rs`), `ring-said` is
//! `Prop::FocusRing`, `ring-page` a key that brings the next page,
//! `ring-close` one that closes a dialog whose app moves the focus then, and
//! `ring-held` that one held on. `menu-list`: the menu key and Shift+F10 open
//! the same menu in a sidebar and in a list, which have their keys first.

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::protocol::{Appearance, Event, FocusRingVisibility, Rect, WidgetId};
use aluminium_winui::WinUiTestDriver;
use windows::core::w;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, VK_APPS, VK_ESCAPE, VK_F10, VK_RETURN, VK_SHIFT, VK_TAB,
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
        // A real one, as Windows has F10 as a system key and the driver's is none.
        if (key, modifiers) == (Key::F(10), Modifiers::SHIFT) {
            // SAFETY: plain queries.
            desk::keys_to(unsafe { GetAncestor(GetFocus(), GA_ROOT) });
            desk::key_with(VK_F10, Some(VK_SHIFT));
            return menu_comes(self);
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

/// A real key comes when Windows sends it on, and a driver with nothing to do
/// does not wait for it.
fn menu_comes(d: &mut WinUiTestDriver) {
    let end = Instant::now() + Duration::from_secs(5);
    while !d.menu_is_open() && Instant::now() < end {
        d.pump(Duration::from_millis(50));
        std::thread::sleep(Duration::from_millis(10));
    }
    settle(d);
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

pub fn menu_key() {
    let mut d = start(app(FocusRingVisibility::Platform));
    for row in ["Place 2", "Row 2"] {
        let id = ring_rule::find(&d, row).expect("the row");
        let r = Rings::in_window(&d, id);
        let menus = [
            ("Shift+F10", VK_F10, Some(VK_SHIFT)),
            ("the key", VK_APPS, None),
        ];
        let menus = menus.map(|(name, key, with)| {
            let what = format!("{name} on {row}");
            Rings::click(&mut d, (r.x + r.width / 2.0, r.y + r.height / 2.0));
            d.take_events();
            d.hold_next_context_menu();
            // SAFETY: plain queries.
            desk::keys_to(unsafe { GetAncestor(GetFocus(), GA_ROOT) });
            desk::key_with(key, with);
            menu_comes(&mut d);
            let asked = d.take_events().into_iter();
            let asked: Vec<_> = asked
                .filter(|e| matches!(e, Event::ContextMenuRequested { .. }))
                .collect();
            check(&format!("{what}: asked once"), asked.len() == 1, &asked);
            let items = d.held_context_menu_items(MAIN);
            check(&format!("{what}: a menu"), items.is_some(), &items);
            d.key_press(MAIN, Key::Escape, Modifiers::NONE)
                .expect("the key");
            settle(&mut d);
            let gone = !d.menu_is_open();
            check(&format!("{what}: it goes"), gone, ());
            (asked, items)
        });
        check(&format!("{row}: the same"), menus[0] == menus[1], &menus);
    }
}

pub fn said() {
    let mut d = start(saying_app());
    check_said(&mut d);
    check("the app says it", true, ());
}
