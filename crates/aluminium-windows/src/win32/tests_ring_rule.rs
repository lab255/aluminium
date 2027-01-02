//! Native tests for when the focus ring shows (`cues.rs`): the cases every
//! backend has (`aluminium-core/tests/common/ring_rule.rs`), and those of a
//! drawn alert, a window of its own, and of a table, which keeps its own
//! state.

use aluminium_core::components::content::{Cell, Table, TableColumn};
use aluminium_core::components::shell::{AlertAction, Dialog};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    AccessibilityRole, Appearance, FocusRingVisibility, Rect, WidgetId, WidgetKind,
    WindowAppearance,
};
use std::cell::Cell as Count;
use std::rc::Rc;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, VK_ESCAPE, VK_F15, VK_RETURN, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP,
};

use super::drawn_alert::parts_of;
use super::driver::Win32TestDriver;
use super::ring_pages::{self, Part};
use super::ring_rule::{app, check, check_arrows, check_said, find, saying_app, Over, Rings, MAIN};
use super::tests::{nth, screen_rect, serial, start, SETTLE};
use super::tests_buttons::click_on;
use super::tests_drawn_alerts::{ask, drawn, key, launch, save, wait, NEXT};
use super::tests_drawn_menus::{key_event, shown, to_front};
use super::window::focus_cues_shown;

impl Rings for Win32TestDriver {
    fn ids(&self) -> Vec<WidgetId> {
        self.widgets()
    }
    fn focus(&self) -> Option<WidgetId> {
        self.focused()
    }
    fn ring(&self) -> Option<WidgetId> {
        let id = self.focused()?;
        if !focus_cues_shown(self.hwnd(id)?) {
            return None;
        }
        let shared = &self.session().shared;
        let (role, ring) = {
            let st = shared.state.borrow();
            let w = &st.widgets[&id.0];
            (w.a11y.role, w.focus_ring)
        };
        if ring == FocusRingVisibility::Hidden {
            return None;
        }
        if role != Some(AccessibilityRole::List) {
            return Some(id);
        }
        shared.list_focus.get()?;
        Some(super::list_focus::row(shared).map_or(id, |(_, row, _)| row))
    }
    fn in_window(&self, id: WidgetId) -> Rect {
        let r = screen_rect(self.hwnd(id).expect("a widget"));
        let mut origin = POINT::default();
        // SAFETY: a plain query on a live window.
        let _ = unsafe { ClientToScreen(self.window_hwnd(MAIN).unwrap(), &mut origin) };
        let at = |v: i32| v as f32 / self.window_scale(MAIN);
        Rect::new(
            at(r.left - origin.x),
            at(r.top - origin.y),
            at(r.right - r.left),
            at(r.bottom - r.top),
        )
    }
    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.key_press(MAIN, key, modifiers).expect("the key");
    }
    fn menu_is_open(&self) -> bool {
        !shown(self).is_empty()
    }
}

/// A key pressed on the keyboard, not by the driver, that means nothing here.
/// Windows then has a key as the session's last input, as after another
/// program's use, and its dialog code would show the ring for a press of the
/// pointer. The driver's own input never counts for that.
fn a_real_key(driver: &mut Win32TestDriver) {
    for up in [false, true] {
        key_event(VK_F15, up);
    }
    driver.pump(SETTLE);
}

fn rows(app: App) -> Option<Win32TestDriver> {
    if super::palette::high_contrast() {
        return None;
    }
    let mut driver = start(app);
    driver.set_system_appearance(Some(Appearance::Light));
    driver.pump(SETTLE);
    to_front(&mut driver);
    a_real_key(&mut driver);
    Some(driver)
}

fn all(side: bool) {
    let _serial = serial();
    let Some(mut driver) = rows(app(FocusRingVisibility::Platform)) else {
        return;
    };
    check_arrows(&mut driver, side);
    let wrong: Vec<String> = [Over::Dialog, Over::Popover, Over::Menu]
        .into_iter()
        .flat_map(|over| check(&mut driver, side, over))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn the_ring_of_a_sidebars_row_follows_what_was_used_last() {
    all(true);
}

#[test]
fn the_ring_of_a_lists_row_follows_what_was_used_last() {
    all(false);
}

/// A key that brings the next page, in place of what had the focus.
#[test]
fn the_ring_is_on_the_next_page_that_a_key_brings() {
    let _serial = serial();
    for name in ["Button", "Surface"] {
        for key in [Key::Enter, Key::Space] {
            if let Some(mut driver) = rows(ring_pages::app(FocusRingVisibility::Platform)) {
                ring_pages::check_next_page(&mut driver, name, key);
            }
        }
    }
}

/// A key that closes a dialog, whose app moves the focus then.
#[test]
fn a_key_that_closes_a_dialog_brings_no_ring_to_where_the_app_goes() {
    let _serial = serial();
    for key in [Key::Escape, Key::Enter, Key::Space] {
        if let Some(mut driver) = rows(ring_pages::closing_app(FocusRingVisibility::Platform)) {
            ring_pages::check_close(&mut driver, key);
        }
    }
}

/// Posted to what has the focus, as Windows does while a key is down.
fn part_of_a_key(driver: &mut Win32TestDriver, key: Key, part: Part) {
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
    unsafe {
        let to = GetFocus();
        PostMessageW(Some(to), message, WPARAM(key.0.into()), LPARAM(bits)).unwrap();
    }
    driver.pump(SETTLE);
}

/// The same, with the key held on: the repeats go to where the app went.
#[test]
fn a_key_held_on_after_it_closed_a_dialog_brings_no_ring() {
    let _serial = serial();
    for key in [Key::Escape, Key::Enter] {
        if let Some(mut driver) = rows(ring_pages::closing_app(FocusRingVisibility::Platform)) {
            ring_pages::check_held(&mut driver, key, part_of_a_key);
        }
    }
}

/// `Prop::FocusRing`, of a surface and of a list, whose row has the ring.
#[test]
fn a_surface_has_the_ring_that_the_app_says() {
    let _serial = serial();
    if let Some(mut driver) = rows(saying_app()) {
        check_said(&mut driver);
    }
}

/// Press and release the primary button over an alert's title.
fn press_in(driver: &mut Win32TestDriver, popup: HWND) {
    let (layout, _) = parts_of(&driver.session().shared, popup).unwrap();
    let at = LPARAM(((layout.title.y as isize) << 16) | layout.title.x as isize);
    for (message, held) in [(WM_LBUTTONDOWN, 1), (WM_LBUTTONUP, 0)] {
        // SAFETY: a post to a live window of this thread.
        unsafe { PostMessageW(Some(popup), message, WPARAM(held), at) }.unwrap();
    }
    driver.pump(SETTLE);
}

/// An alert opens with the ring as its window had it, and gives it back as it
/// is when it closes, by the same rule.
#[test]
fn a_drawn_alert_hands_the_ring_on_as_it_was_used_last() {
    let _serial = serial();
    let (mut driver, answers, _) = launch(WindowAppearance::Light);
    let button = nth(&driver, WidgetKind::Button, 0);
    let field = nth(&driver, WidgetKind::TextInput, 0);
    let window = driver.window_hwnd(MAIN).unwrap();
    a_real_key(&mut driver);
    // With the pointer or Space, Tab or a press or nothing inside, Escape or
    // Space on its button.
    for (n, (by_key, inside, close, in_it, after)) in [
        (false, None, VK_ESCAPE, false, false),
        (false, None, VK_SPACE, false, false),
        (false, Some(true), VK_ESCAPE, true, true),
        (true, None, VK_ESCAPE, true, true),
        (true, None, VK_SPACE, true, true),
        (true, Some(false), VK_ESCAPE, false, false),
    ]
    .into_iter()
    .enumerate()
    {
        click_on(&mut driver, field);
        NEXT.with(|n| *n.borrow_mut() = Some(save()));
        driver.hold_next_alert();
        if by_key {
            driver.press_key(field, VK_TAB.0);
            // Back to the button, round the window.
            driver.perform(button, NativeAction::Focus);
            driver.pump(SETTLE);
            driver.press_key(button, VK_SPACE.0);
        } else {
            click_on(&mut driver, button);
        }
        driver.pump(SETTLE * 2);
        let popup = drawn(&driver).expect("drawn");
        match inside {
            Some(true) => key(&mut driver, VK_TAB.0),
            Some(false) => press_in(&mut driver, popup),
            None => {}
        }
        driver.pump(SETTLE);
        assert_eq!(focus_cues_shown(popup), in_it, "case {n}, in the alert");
        key(&mut driver, close.0);
        wait(&mut driver, &answers, n + 1);
        driver.pump(SETTLE);
        assert_eq!(focus_cues_shown(window), after, "case {n}, after it");
    }
    // One that the app opens by itself leaves it as it was.
    let _ = ask(&mut driver, save());
    assert!(!focus_cues_shown(window));
}

/// A table has the ring when the window does: not for the focus that Escape
/// gives back to a clicked row.
#[test]
fn a_tables_ring_follows_what_was_used_last() {
    let _serial = serial();
    let view = || {
        let menu = || Menu::new("").item(MenuItem::new("One", || ()));
        let open = || {
            Popover::new(|| Button::new("In it").into()).show();
        };
        Column::new()
            .child(Button::new("Open").on_click(open))
            .child(
                Table::new(|| (0..3).collect(), |i: &u32| *i)
                    .label("Rows")
                    .column(TableColumn::new("name", "Name", |i: &u32| {
                        Cell::text(format!("Row {i}"))
                    }))
                    .selection(signal(Some(0u32)))
                    .context_menu(move |_| menu()),
            )
            .into()
    };
    let window = Window::new("Table", view).size(320.0, 240.0);
    let mut driver = start(App::new().window(window));
    to_front(&mut driver);
    a_real_key(&mut driver);
    let table = nth(&driver, WidgetKind::Table, 0);
    let ringed = |driver: &Win32TestDriver| super::table::tests::shows_ring(driver, table);
    let click = |driver: &mut Win32TestDriver, button| {
        let r = driver.in_window(table);
        let at = (r.x + 40.0, r.y + 50.0);
        let none = Modifiers::NONE;
        driver.pointer_down(MAIN, at, button, none).unwrap();
        driver.pointer_up(MAIN, at, button, none).unwrap();
        driver.pump(SETTLE);
        assert_eq!(driver.focused(), Some(table));
    };
    click(&mut driver, PointerButton::Primary);
    assert!(!ringed(&driver), "clicked");
    for (inside, want) in [(false, false), (true, true)] {
        click(&mut driver, PointerButton::Secondary);
        assert!(driver.menu_is_open());
        if inside {
            driver.key(Key::ArrowDown, Modifiers::NONE);
        }
        driver.key(Key::Escape, Modifiers::NONE);
        driver.pump(SETTLE);
        assert!(!driver.menu_is_open());
        assert_eq!(ringed(&driver), want, "a menu, arrows inside: {inside}");
    }
    click(&mut driver, PointerButton::Primary);
    assert!(!ringed(&driver), "clicked again");
    driver.key(Key::ArrowDown, Modifiers::NONE);
    driver.pump(SETTLE);
    assert!(ringed(&driver), "an arrow");
}

/// Return, held on after it closed a dialog, goes to the table that has the
/// focus again, which activates a row with it.
#[test]
fn a_key_held_on_after_a_dialog_brings_no_ring_to_a_table() {
    let _serial = serial();
    let activated = Rc::new(Count::new(0u32));
    let count = activated.clone();
    let view = move || {
        let ask = || {
            let dialog = Dialog::new("Sure?", || Text::new("Really?"));
            dialog.action(AlertAction::cancel()).show();
        };
        let open = Surface::new().padding(6.0).child(Text::new("Open"));
        let count = count.clone();
        Column::new()
            .child(open.focusable(false).on_click(ask))
            .child(
                Table::new(|| (0..3).collect(), |i: &u32| *i)
                    .label("Rows")
                    .column(TableColumn::new("name", "Name", |i: &u32| {
                        Cell::text(format!("Row {i}"))
                    }))
                    .selection(signal(Some(0u32)))
                    .on_activate(move |_| count.set(count.get() + 1)),
            )
            .into()
    };
    let window = Window::new("Table", view).size(320.0, 240.0);
    let mut driver = start(App::new().window(window));
    to_front(&mut driver);
    a_real_key(&mut driver);
    let table = nth(&driver, WidgetKind::Table, 0);
    let ringed = |driver: &Win32TestDriver| super::table::tests::shows_ring(driver, table);
    let press = |driver: &mut Win32TestDriver, id, dy| {
        let r = driver.in_window(id);
        Rings::click(driver, (r.x + 10.0, r.y + dy));
        driver.pump(SETTLE);
    };
    press(&mut driver, table, 50.0);
    assert_eq!(driver.focused(), Some(table));
    let open = find(&driver, "Open").expect("it");
    press(&mut driver, open, 10.0);
    let button = find(&driver, "Cancel").expect("the dialog");
    driver.perform(button, NativeAction::Focus);
    driver.pump(SETTLE);
    part_of_a_key(&mut driver, Key::Enter, Part::Down);
    assert_eq!(driver.focused(), Some(table), "closed");
    for part in [Part::Repeat, Part::Repeat, Part::Up] {
        part_of_a_key(&mut driver, Key::Enter, part);
        assert!(!ringed(&driver), "{part:?}");
    }
    assert!(activated.get() > 0, "the table had the repeats");
    driver.key(Key::Enter, Modifiers::NONE);
    driver.pump(SETTLE);
    assert!(ringed(&driver), "pressed again");
}

/// The ring of a window goes by what it saw itself: not by what Windows
/// remembers of the session, and not by what its controls ask for.
#[test]
fn nothing_but_the_windows_own_input_brings_the_ring() {
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_CHANGEUISTATE};
    let _serial = serial();
    let Some(mut driver) = rows(app(FocusRingVisibility::Platform)) else {
        return;
    };
    let window = driver.window_hwnd(MAIN).unwrap();
    assert!(!focus_cues_shown(window), "a new window");
    // Initialize, which goes by the last input; clear the hidden focus, and
    // with it the hidden underlines.
    for what in [3, 2 | (1 << 16), 2 | (3 << 16)] {
        // SAFETY: a plain message to a live window of this thread.
        unsafe { SendMessageW(window, WM_CHANGEUISTATE, Some(WPARAM(what)), None) };
        assert!(!focus_cues_shown(window), "{what:#x}");
    }
    driver.key(Key::Tab, Modifiers::NONE);
    assert!(focus_cues_shown(window), "Tab");
}
