//! Keys while a page has the focus (`web_host::key`, `keyboard::page_key`),
//! sent as a keyboard sends them: to the browser's process, which asks.
//!
//! Late, as `tests_web_view_focus.rs`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    Event, Key, MenuPresentation, Modifiers, Shortcut, WidgetId, WidgetKind, WindowId,
};
use aluminium_core::runtime::{on_close_requested, CloseDecision};
use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};

use super::driver::Win32TestDriver;
use super::driver_toolbar::ToolbarFocus;
use super::line::Stroke;
use super::tests::{nth, serial, start, SETTLE};
use super::tests_drawn_menus::{classes, key_event, shown, tap, to_front, until, Rescue};
use super::tests_web_view::{file_url, pages, runtime, Pages, WAIT};

use windows::Win32::UI::Input::KeyboardAndMouse::{
    VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_F10, VK_F4, VK_F6, VK_F8, VK_MENU, VK_RETURN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{MSG, WM_LBUTTONDOWN};

const W: WindowId = WindowId(1);

type Log = Rc<RefCell<Vec<String>>>;

fn say(log: &Log, what: &'static str) -> impl Fn() + 'static {
    let log = log.clone();
    move || log.borrow_mut().push(what.into())
}

fn control(c: char) -> Shortcut {
    Shortcut::new(Key::Character(c), Modifiers::CONTROL)
}

/// A window with a page that writes down each key it gets.
struct Keys {
    driver: Win32TestDriver,
    page: WidgetId,
    log: Log,
    _pages: Pages,
}

impl Keys {
    fn start(log: Log, app: impl FnOnce(String) -> App) -> Option<Keys> {
        if !runtime() {
            return None;
        }
        let pages = pages();
        let mut driver = start(app(file_url(&pages, "a.html")));
        let page = nth(&driver, WidgetKind::WebView, 0);
        driver.wait_for_web_page(page, WAIT).expect("the page");
        to_front(&mut driver);
        // The page uses all but typing, so the browser does nothing by itself.
        let ready = "window.f = document.getElementById('field'); window.keys = [];
            addEventListener('keydown', e => { keys.push(e.code);
              if (e.key.length > 1 || e.altKey || e.ctrlKey && e.code != 'KeyC')
                e.preventDefault(); }, true);
            addEventListener('copy', () => keys.push('copy'), true); 'ok'";
        driver.evaluate_js(page, ready, WAIT).unwrap();
        let mut keys = Keys {
            driver,
            page,
            log,
            _pages: pages,
        };
        keys.enter_page();
        Some(keys)
    }

    fn js(&mut self, script: &str) -> String {
        let value = self.driver.evaluate_js(self.page, script, WAIT).unwrap();
        value.trim_matches('"').to_string()
    }

    fn enter_page(&mut self) {
        self.driver.perform(self.page, NativeAction::Focus);
        self.js("f.focus(), f.value = '', keys.length = 0, 'ok'");
        self.driver.run_for(SETTLE);
        assert_eq!(self.driver.focused(), Some(self.page));
        self.log.borrow_mut().clear();
    }

    /// Press `vk` with `held`: what the page got, and what the app did.
    fn press(&mut self, held: Option<VIRTUAL_KEY>, vk: VIRTUAL_KEY) -> (String, String) {
        self.press_times(held, vk, 1)
    }

    fn press_times(
        &mut self,
        held: Option<VIRTUAL_KEY>,
        vk: VIRTUAL_KEY,
        times: usize,
    ) -> (String, String) {
        self.js("keys.length = 0, 'ok'");
        self.log.borrow_mut().clear();
        if let Some(held) = held {
            key_event(held, false);
        }
        for _ in 0..times {
            key_event(vk, false);
            self.driver.run_for(Duration::from_millis(20));
        }
        key_event(vk, true);
        if let Some(held) = held {
            key_event(held, true);
        }
        // What comes too much comes soon.
        self.driver.run_for(Duration::from_millis(200));
        let mut page = self.js("keys.join(' ')");
        for held in ["ControlLeft", "AltLeft", "ShiftLeft"] {
            page = page.replace(held, "");
        }
        let app = self.log.borrow().join(" ");
        (page.trim().to_string(), app)
    }

    /// The page has the keyboard: what is typed comes to its field.
    #[track_caller]
    fn types(&mut self) {
        self.js("f.value = '', 'ok'");
        tap(&mut self.driver, letter('X'));
        let end = Instant::now() + Duration::from_secs(5);
        while self.js("f.value") != "x" {
            assert!(Instant::now() < end, "typed: {}", self.js("f.value"));
        }
    }
}

fn letter(c: char) -> VIRTUAL_KEY {
    VIRTUAL_KEY(c as u16)
}

/// The first key-down of `c`.
fn stroke(c: char) -> Stroke {
    Stroke {
        key: letter(c),
        repeated: false,
    }
}

fn of(page: &str, app: &str) -> (String, String) {
    (page.into(), app.into())
}

fn bar(log: &Log, presentation: MenuPresentation) -> MenuBar {
    let new = MenuItem::new("New", say(log, "new")).shortcut(control('k'));
    let not_now = MenuItem::new("Not now", say(log, "not now")).shortcut(control('j'));
    let file = Menu::new("File").item(new).item(not_now.enabled(false));
    MenuBar::new()
        .presentation(presentation)
        .menu(file)
        .menu(Menu::standard_edit())
}

/// The app's commands work while a page has the focus; what one types and edits
/// with, and what is nobody's, is the page's.
#[test]
fn the_apps_commands_come_before_the_page() {
    let _serial = serial();
    let log = Log::default();
    let (l, m) = (log.clone(), log.clone());
    let keys = Keys::start(log, move |url| {
        let view = move || {
            let url = url.clone();
            let button = |name, role| Button::new(name).role(role).on_click(say(&l, name));
            let bold = Button::new("bold").shortcut(control('b'));
            Column::new()
                .child(button("cancel", ButtonRole::Cancel))
                .child(button("default", ButtonRole::Default))
                .child(bold.on_click(say(&l, "bold")))
                .child(WebView::new(move || url.clone()))
                .into()
        };
        let tools = || Toolbar::new().item(ToolbarItem::button("Add").icon(Icon::Add));
        let window = Window::new("Keys", view).size(480.0, 480.0).toolbar(tools);
        let menus = move || bar(&m, MenuPresentation::Drawn);
        App::new().menu_bar(menus).window(window)
    });
    let Some(mut k) = keys else {
        return;
    };
    let ctrl = Some(VK_CONTROL);
    let alt = Some(VK_MENU);
    assert_eq!(k.press(ctrl, letter('K')), of("", "new"));
    assert_eq!(k.press(ctrl, letter('B')), of("", "bold"));
    assert_eq!(k.press(None, VK_ESCAPE), of("", "cancel"));
    // Not enabled, and nobody's.
    assert_eq!(k.press(ctrl, letter('J')), of("KeyJ", ""));
    assert_eq!(k.press(ctrl, letter('M')), of("KeyM", ""));
    assert_eq!(k.press(alt, letter('D')), of("KeyD", ""));
    assert_eq!(k.press(None, VK_F8), of("F8", ""));
    // The default button has no Return, and the Edit menu no Ctrl+C.
    assert_eq!(k.press(None, VK_RETURN), of("Enter", ""));
    k.js("f.value = 'text', f.select(), 'ok'");
    assert_eq!(k.press(ctrl, letter('C')), of("KeyC copy", ""));
    k.types();

    // The menu bar.
    let highlighted =
        |d: &Win32TestDriver| super::drawn_menu_bar::highlighted(&d.session().shared, W);
    assert_eq!(k.press(alt, letter('F')), of("", ""));
    until(&mut k.driver, "File opens", |d| shown(d).len() == 1);
    tap(&mut k.driver, VK_RETURN);
    until(&mut k.driver, "File closes", |d| shown(d).is_empty());
    k.driver.run_for(SETTLE);
    assert_eq!(*k.log.borrow(), ["new"]);
    k.types();
    assert_eq!(k.press(None, VK_F10), of("", ""));
    assert_eq!(highlighted(&k.driver).as_deref(), Some("File"));
    tap(&mut k.driver, VK_F10);
    k.driver.run_for(SETTLE);
    assert_eq!(highlighted(&k.driver), None);
    k.types();
    // Alt alone is not the bar's.
    k.press(None, VK_MENU);
    assert_eq!(highlighted(&k.driver), None);
    k.types();

    // The toolbar and back.
    assert_eq!(k.press(None, VK_F6), of("", ""));
    let bar = k.driver.toolbar_focus(W);
    assert!(matches!(bar, Some(ToolbarFocus::Item(_))), "{bar:?}");
    tap(&mut k.driver, VK_F6);
    k.driver.run_for(SETTLE);
    assert_eq!(k.driver.focused(), Some(k.page));
    k.types();
    assert!(k.driver.take_error().is_none());
}

/// A page that has its keys first has the app's too, whether it uses them or not,
/// but for F6. Out of it they are the app's.
#[test]
fn a_page_that_comes_first_has_the_apps_keys() {
    let _serial = serial();
    let log = Log::default();
    let (l, m) = (log.clone(), log.clone());
    let keys = Keys::start(log, move |url| {
        let view = move || {
            let url = url.clone();
            let cancel = Button::new("cancel").role(ButtonRole::Cancel);
            let bold = Button::new("bold").shortcut(control('b'));
            Column::new()
                .child(cancel.on_click(say(&l, "cancel")))
                .child(bold.on_click(say(&l, "bold")))
                .child(WebView::new(move || url.clone()).keys(WebKeys::PageFirst))
                .into()
        };
        let tools = || Toolbar::new().item(ToolbarItem::button("Add").icon(Icon::Add));
        let window = Window::new("Keys", view).size(480.0, 480.0).toolbar(tools);
        let menus = move || bar(&m, MenuPresentation::Drawn);
        App::new().menu_bar(menus).window(window)
    });
    let Some(mut k) = keys else {
        return;
    };
    let (ctrl, alt) = (Some(VK_CONTROL), Some(VK_MENU));
    let apps = [
        (ctrl, letter('K'), "KeyK"),
        (ctrl, letter('B'), "KeyB"),
        (None, VK_ESCAPE, "Escape"),
        (alt, letter('F'), "KeyF"),
        (None, VK_F10, "F10"),
        (ctrl, letter('W'), "KeyW"),
    ];
    for uses in [true, false] {
        if !uses {
            // The page hears of them, and leaves them be.
            k.js("Event.prototype.preventDefault = () => {}, 'ok'");
        }
        for (held, vk, page) in apps {
            assert_eq!(k.press(held, vk), of(page, ""), "the page uses it: {uses}");
            assert!(shown(&k.driver).is_empty(), "{page}");
            // Only F10 comes back from a page that leaves it: the browser's
            // window passes it on as any window of Windows' own does.
            let marked = super::drawn_menu_bar::highlighted(&k.driver.session().shared, W);
            let back = vk == VK_F10 && !uses;
            assert_eq!(marked.is_some(), back, "{page}, which it uses: {uses}");
            if back {
                tap(&mut k.driver, VK_F10);
                k.driver.run_for(SETTLE);
            }
        }
        k.types();
    }
    assert_eq!(k.press(None, VK_F6), of("", ""));
    let tools = k.driver.toolbar_focus(W);
    assert!(matches!(tools, Some(ToolbarFocus::Item(_))), "{tools:?}");
    // The page has no part in this one.
    assert_eq!(k.press(ctrl, letter('K')), of("", "new"));
    tap(&mut k.driver, VK_F6);
    k.driver.run_for(SETTLE);
    assert_eq!(k.driver.focused(), Some(k.page));
    k.types();
    assert!(k.driver.take_error().is_none());
}

/// Alt+F4 asks the window to close, once, whoever has the page's keys first, and
/// whether the page cancels it or leaves it.
#[test]
fn alt_f4_closes_the_window_from_a_page() {
    let _serial = serial();
    for first in [WebKeys::AppFirst, WebKeys::PageFirst] {
        let Some(mut k) = closing(first) else {
            return;
        };
        for cancels in [true, false] {
            if !cancels {
                k.js("Event.prototype.preventDefault = () => {}, 'ok'");
            }
            for press in ["Alt+F4", "Alt+F4 again"] {
                let got = k.press(Some(VK_MENU), VK_F4);
                assert_eq!(got, of("", "asked"), "{first:?}, {cancels}: {press}");
            }
        }
        k.types();
        assert!(k.driver.take_error().is_none());
    }
}

/// A window that says that it is asked to close, and stays.
fn closing(first: WebKeys) -> Option<Keys> {
    let log = Log::default();
    let (l, m) = (log.clone(), log.clone());
    Keys::start(log, move |url| {
        let view = move || {
            let (asked, url) = (say(&l, "asked"), url.clone());
            on_close_requested(move || {
                asked();
                CloseDecision::Cancel
            });
            let page = WebView::new(move || url.clone()).keys(first);
            Column::new().child(page).into()
        };
        let menus = move || bar(&m, MenuPresentation::Drawn);
        let window = Window::new("Keys", view).size(480.0, 360.0);
        App::new().menu_bar(menus).window(window)
    })
}

/// A title of a native bar, which is a loop of Windows' own.
#[test]
fn a_native_menu_bar_opens_from_a_page() {
    let _serial = serial();
    let log = Log::default();
    let m = log.clone();
    let keys = Keys::start(log, move |url| {
        let view = move || {
            let url = url.clone();
            let page = WebView::new(move || url.clone());
            Column::new().child(page).into()
        };
        let menus = move || bar(&m, MenuPresentation::Native);
        let window = Window::new("Keys", view).size(480.0, 360.0);
        App::new().menu_bar(menus).window(window)
    });
    let Some(mut k) = keys else {
        return;
    };
    let _rescue = Rescue::start(&k.driver);
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let s = seen.clone();
    super::driver_menus::before_next_menu_answer(move || *s.lock().unwrap() = classes());
    super::driver_menus::answer_context_menu(Some(vec!["New".into()]));
    key_event(VK_MENU, false);
    key_event(letter('F'), false);
    key_event(letter('F'), true);
    key_event(VK_MENU, true);
    until(&mut k.driver, "New is chosen", |_| {
        !k.log.borrow().is_empty()
    });
    assert_eq!(*seen.lock().unwrap(), ["#32768"]);
    k.driver.run_for(SETTLE);
    assert_eq!(k.js("keys.join(' ')").replace("AltLeft", ""), "");
    k.types();
    assert!(k.driver.take_error().is_none());
}

/// Without a menu bar its keys are the page's, and the standard shortcuts the
/// window's.
#[test]
fn without_a_menu_bar_its_keys_are_the_pages() {
    let _serial = serial();
    let keys = Keys::start(Log::default(), move |url| {
        let view = move || {
            let url = url.clone();
            let page = WebView::new(move || url.clone());
            Column::new().child(page).into()
        };
        App::new().window(Window::new("Keys", view).size(480.0, 360.0))
    });
    let Some(mut k) = keys else {
        return;
    };
    for (held, vk, page) in [
        (None, VK_F10, "F10"),
        (Some(VK_MENU), letter('F'), "KeyF"),
        (None, VK_F6, "F6"),
        (None, VK_ESCAPE, "Escape"),
    ] {
        assert_eq!(k.press(held, vk), of(page, ""));
        k.types();
    }
    key_event(VK_CONTROL, false);
    key_event(letter('W'), false);
    key_event(letter('W'), true);
    key_event(VK_CONTROL, true);
    until(&mut k.driver, "Ctrl+W closes the window", |d| {
        d.windows().is_empty()
    });
}

/// F6 leaves a page for the stop after it, and with Shift for the one before it,
/// where the toolbar has nothing for the keyboard. A command of the app's has it
/// first.
#[test]
fn f6_leaves_the_page_without_a_toolbar() {
    let _serial = serial();
    let log = Log::default();
    let m = log.clone();
    let has_command = signal(false);
    let keys = Keys::start(log, move |url| {
        let view = move || {
            let url = url.clone();
            let after = Button::new("after").on_click(move || has_command.set(true));
            Column::new()
                .child(TextInput::new())
                .child(WebView::new(move || url.clone()))
                .child(after)
                .child(Button::new("last"))
                .into()
        };
        let menus = move || {
            let item = MenuItem::new("Item", say(&m, "item"));
            let item = item.shortcut(Shortcut::new(Key::F(6), Modifiers::NONE));
            MenuBar::new().menu(Menu::new("File").item(item.enabled(has_command.get())))
        };
        let add = || ToolbarItem::button("Add").icon(Icon::Add).enabled(false);
        let window = Window::new("Keys", view).size(480.0, 480.0);
        let window = window.toolbar(move || Toolbar::new().item(add()));
        App::new().menu_bar(menus).window(window)
    });
    let Some(mut k) = keys else {
        return;
    };
    let after = nth(&k.driver, WidgetKind::Button, 0);
    let before = nth(&k.driver, WidgetKind::TextInput, 0);
    for (held, to) in [(None, after), (Some(VK_SHIFT), before)] {
        assert_eq!(k.press(held, VK_F6), of("", ""));
        assert_eq!(k.driver.focused(), Some(to), "{held:?}");
        k.enter_page();
        k.types();
    }
    k.driver.perform(after, NativeAction::Click);
    k.enter_page();
    assert_eq!(k.press(None, VK_F6), of("", "item"));
    assert_eq!(k.driver.focused(), Some(k.page));
    k.types();
    assert!(k.driver.take_error().is_none());
}

/// The ring follows a page's key as any other: it shows after one that opens a
/// dialog or leads out of the page, and not for one that closes a dialog.
#[test]
fn the_ring_follows_the_keys_of_a_page() {
    let _serial = serial();
    let log = Log::default();
    let (bar, url_of) = (signal(true), Rc::new(RefCell::new(String::new())));
    let inside = url_of.clone();
    let open: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    let keys = Keys::start(log, move |url| {
        *url_of.borrow_mut() = url.clone();
        let (inside, open) = (inside.clone(), open.clone());
        let view = move || {
            let (url, inside, open) = (url.clone(), inside.clone(), open.clone());
            let show = move |with_page: bool| {
                let (inside, close) = (inside.borrow().clone(), open.clone());
                let shown = show_modal_overlay(OverlayPlacement::Center, move || {
                    let (inside, close) = (inside.clone(), close.clone());
                    let close = move || close.borrow_mut().take().unwrap().close();
                    let no = Button::new("no").role(ButtonRole::Cancel).on_click(close);
                    let page = WebView::new(move || inside.clone()).width(200.0);
                    let page = page.height(120.0);
                    match with_page {
                        true => Column::new().child(no).child(page).into(),
                        false => no.into(),
                    }
                });
                *open.borrow_mut() = Some(shown);
            };
            let other = show.clone();
            let plain = Button::new("plain").shortcut(control('k'));
            let paged = Button::new("paged").shortcut(control('p'));
            Column::new()
                .child(WebView::new(move || url.clone()).height(200.0))
                .child(plain.on_click(move || show(false)))
                .child(paged.on_click(move || other(true)))
                .child(Button::new("no bar").on_click(move || bar.set(false)))
                .into()
        };
        let add = move || {
            let add = ToolbarItem::button("Add").icon(Icon::Add);
            Toolbar::new().item(add.enabled(bar.get()))
        };
        App::new().window(Window::new("Keys", view).size(480.0, 480.0).toolbar(add))
    });
    let Some(mut k) = keys else {
        return;
    };
    let root = k.driver.window_hwnd(W).unwrap();
    let shows = || super::window::focus_cues_shown(root);
    let buttons: Vec<_> = (0..3)
        .map(|n| nth(&k.driver, WidgetKind::Button, n))
        .collect();

    // A dialog; Escape in it is no page's.
    super::tests_primitives::focus_cues(&mut k.driver, false);
    k.press(Some(VK_CONTROL), letter('K'));
    assert_ne!(k.driver.focused(), Some(k.page), "the dialog has the focus");
    assert!(shows(), "a key opened the dialog");
    tap(&mut k.driver, VK_ESCAPE);
    k.driver.run_for(SETTLE);

    // A press that comes while the key waits is later than all the key does.
    k.enter_page();
    super::tests_primitives::focus_cues(&mut k.driver, true);
    let shell = k.driver.session().shared.shell.clone();
    let key = (Key::Character('k'), Modifiers::CONTROL);
    assert!(shell.page_key(W, k.page, key, stroke('K'), false));
    let press = MSG {
        hwnd: root,
        message: WM_LBUTTONDOWN,
        ..Default::default()
    };
    super::process_message(&shell.shared, &press);
    k.driver.run_for(SETTLE);
    // The button of the dialog that the key opened.
    nth(&k.driver, WidgetKind::Button, 3);
    assert!(!shows(), "the pointer was used last");
    tap(&mut k.driver, VK_ESCAPE);
    k.driver.run_for(SETTLE);

    // To the toolbar, and out of a page without one.
    for to in ["the toolbar", "the next stop"] {
        k.enter_page();
        super::tests_primitives::focus_cues(&mut k.driver, false);
        k.press(None, VK_F6);
        assert_ne!(k.driver.focused(), Some(k.page), "{to}");
        assert!(shows(), "F6 to {to}");
        k.driver.perform(buttons[2], NativeAction::Click);
        k.driver.run_for(SETTLE);
    }

    // Escape from a page in a dialog closes it.
    k.driver.perform(buttons[1], NativeAction::Click);
    k.driver.run_for(SETTLE);
    let page = nth(&k.driver, WidgetKind::WebView, 1);
    k.driver.wait_for_web_page(page, WAIT).expect("the page");
    k.driver.perform(page, NativeAction::Focus);
    k.driver.run_for(SETTLE);
    super::tests_primitives::focus_cues(&mut k.driver, false);
    tap(&mut k.driver, VK_ESCAPE);
    until(&mut k.driver, "the dialog closes", |d| {
        d.widgets()
            .iter()
            .filter(|id| {
                d.snapshot(**id)
                    .is_some_and(|s| s.kind == WidgetKind::WebView)
            })
            .count()
            == 1
    });
    k.driver.run_for(SETTLE);
    assert!(!shows(), "a key closed the dialog");
    assert!(k.driver.take_error().is_none());
}

/// A key that closes a dialog brings no ring, held on too: also where a page has
/// the focus then, and its repeats come from the browser. It went down in a
/// control of the dialog, or in a page there.
#[test]
fn a_key_held_on_into_a_page_after_it_closed_a_dialog() {
    let _serial = serial();
    let log = Log::default();
    let url_of = Rc::new(RefCell::new(String::new()));
    let keys = Keys::start(log, move |url| {
        *url_of.borrow_mut() = url.clone();
        let view = move || {
            let (url, inside) = (url.clone(), url_of.clone());
            let show = move |with_page: bool| {
                let inside = inside.borrow().clone();
                let open: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
                let close = open.clone();
                let shown = show_modal_overlay(OverlayPlacement::Center, move || {
                    let (inside, close) = (inside.clone(), close.clone());
                    let close = move || close.borrow_mut().take().unwrap().close();
                    let done = Button::new("done").shortcut(control('g')).on_click(close);
                    let page = WebView::new(move || inside.clone()).width(200.0);
                    let page = page.height(120.0);
                    match with_page {
                        true => Column::new().child(done).child(page).into(),
                        false => done.into(),
                    }
                });
                *open.borrow_mut() = Some(shown);
            };
            let other = show.clone();
            let field = FocusHandle::new();
            let to = field.clone();
            let plain = Button::new("plain").shortcut(control('k'));
            let paged = Button::new("paged").shortcut(control('p'));
            // The same key, once the dialog is gone.
            let go = Button::new("go").shortcut(control('g'));
            Column::new()
                .child(WebView::new(move || url.clone()).height(200.0))
                .child(plain.on_click(move || show(false)))
                .child(paged.on_click(move || other(true)))
                .child(go.on_click(move || to.focus()))
                .child(TextInput::new().focus_handle(&field))
                .into()
        };
        App::new().window(Window::new("Keys", view).size(480.0, 480.0))
    });
    let Some(mut k) = keys else {
        return;
    };
    let root = k.driver.window_hwnd(W).unwrap();
    let shows = || super::window::focus_cues_shown(root);
    let field = nth(&k.driver, WidgetKind::TextInput, 0);
    for (open, from) in [('K', "a control"), ('P', "a page")] {
        // From the page, which has the focus again after it.
        k.enter_page();
        k.press(Some(VK_CONTROL), letter(open));
        if open == 'P' {
            let inside = nth(&k.driver, WidgetKind::WebView, 1);
            k.driver.wait_for_web_page(inside, WAIT).expect("the page");
            k.driver.perform(inside, NativeAction::Focus);
            k.driver.run_for(SETTLE);
            assert_eq!(k.driver.focused(), Some(inside), "{from}");
        }
        super::tests_primitives::focus_cues(&mut k.driver, false);
        let page = k.page;
        key_event(VK_CONTROL, false);
        key_event(letter('G'), false);
        until(&mut k.driver, "the page has the focus", |d| {
            d.focused() == Some(page)
        });
        k.driver.run_for(SETTLE);
        assert!(!shows(), "{from}: the key closed the dialog");
        // Held on.
        key_event(letter('G'), false);
        until(&mut k.driver, "the field has the focus", |d| {
            d.focused() == Some(field)
        });
        k.driver.run_for(SETTLE);
        assert!(!shows(), "{from}: it is still that key");
        key_event(letter('G'), true);
        // Pressed again, it counts.
        k.enter_page();
        super::tests_primitives::focus_cues(&mut k.driver, false);
        key_event(letter('G'), false);
        key_event(letter('G'), true);
        key_event(VK_CONTROL, true);
        until(&mut k.driver, "the field has the focus again", |d| {
            d.focused() == Some(field)
        });
        k.driver.run_for(SETTLE);
        assert!(shows(), "{from}: a new press");
    }
    assert!(k.driver.take_error().is_none());
}

/// A command runs in its turn. What is gone by then, or can be used no more,
/// does nothing: the window's command, or the page.
#[test]
fn what_went_before_the_keys_turn_does_nothing() {
    let _serial = serial();
    let log = Log::default();
    let (l, m) = (log.clone(), log.clone());
    let (enabled, there, with_page) = (signal(true), signal(true), signal(true));
    let keys = Keys::start(log, move |url| {
        let view = move || {
            let (l, url) = (l.clone(), url.clone());
            let change = |name, of: Signal<bool>| Button::new(name).on_click(move || of.set(false));
            let bold = Button::new("bold").shortcut(control('b'));
            Column::new()
                .child(change("disable", enabled))
                .child(change("remove", there))
                .child(change("no page", with_page))
                .child(
                    bold.on_click(say(&l, "bold"))
                        .enabled(move || enabled.get()),
                )
                .child(Dyn::new(move || {
                    let gone = Button::new("gone").shortcut(control('g'));
                    match there.get() {
                        true => gone.on_click(say(&l, "gone")).into(),
                        false => Text::new("no button").into(),
                    }
                }))
                .child(Dyn::new(move || {
                    let url = url.clone();
                    match with_page.get() {
                        true => WebView::new(move || url.clone()).into(),
                        false => Text::new("no page").into(),
                    }
                }))
                .into()
        };
        let menus = move || {
            let item = |c| MenuItem::new("Item", say(&m, "item")).shortcut(control(c));
            MenuBar::new().menu(Menu::new("File").item(item('k')))
        };
        let window = Window::new("Keys", view).size(480.0, 480.0);
        App::new().menu_bar(menus).window(window)
    });
    let Some(mut k) = keys else {
        return;
    };
    let shell = k.driver.session().shared.shell.clone();
    let buttons: Vec<_> = (0..3)
        .map(|n| nth(&k.driver, WidgetKind::Button, n))
        .collect();
    let mut turn = |before: Option<WidgetId>, c: char| {
        k.log.borrow_mut().clear();
        if let Some(id) = before {
            shell.emit(Event::Clicked { id });
        }
        let key = (Key::Character(c), Modifiers::CONTROL);
        let taken = shell.page_key(W, k.page, key, stroke(c.to_ascii_uppercase()), false);
        assert!(taken, "{c}: it is there as the key comes");
        assert!(k.log.borrow().is_empty(), "{c}: not before its turn");
        k.driver.run_for(SETTLE);
        k.log.borrow().join(" ")
    };
    assert_eq!(turn(None, 'b'), "bold");
    assert_eq!(turn(Some(buttons[0]), 'b'), "", "disabled");
    assert_eq!(turn(None, 'g'), "gone");
    assert_eq!(turn(Some(buttons[1]), 'g'), "", "gone");
    assert_eq!(turn(None, 'k'), "item");
    assert_eq!(turn(Some(buttons[2]), 'k'), "", "no page");
    assert!(k.driver.take_error().is_none());
}

/// A key that is held does in a page what it does in a field.
#[test]
fn a_held_key_repeats_as_in_a_field() {
    let _serial = serial();
    let log = Log::default();
    let m = log.clone();
    let keys = Keys::start(log, move |url| {
        let view = move || {
            let url = url.clone();
            let page = WebView::new(move || url.clone());
            Column::new().child(TextInput::new()).child(page).into()
        };
        let menus = move || bar(&m, MenuPresentation::Drawn);
        let window = Window::new("Keys", view).size(480.0, 360.0);
        App::new().menu_bar(menus).window(window)
    });
    let Some(mut k) = keys else {
        return;
    };
    let (page, in_page) = k.press_times(Some(VK_CONTROL), letter('K'), 4);
    assert_eq!(page, "");
    let field = nth(&k.driver, WidgetKind::TextInput, 0);
    k.driver.perform(field, NativeAction::Focus);
    k.driver.run_for(SETTLE);
    let (_, in_field) = k.press_times(Some(VK_CONTROL), letter('K'), 4);
    assert_eq!(in_page, in_field);
    assert_eq!(in_page, "new new new new");
}

/// A page in a dialog: what is behind the dialog has no key.
#[test]
fn in_a_dialog_only_what_is_in_reach_has_keys() {
    let _serial = serial();
    let log = Log::default();
    let (l, m) = (log.clone(), log.clone());
    let keys = Keys::start(log, move |url| {
        let view = move || {
            let (l, url) = (l.clone(), url.clone());
            let behind = Button::new("behind").shortcut(control('b'));
            let behind = behind.on_click(say(&l, "behind"));
            let cancel = Button::new("cancel").role(ButtonRole::Cancel);
            let cancel = cancel.on_click(say(&l, "behind"));
            let _ = show_modal_overlay(OverlayPlacement::Center, move || {
                let url = url.clone();
                let inside = Button::new("inside").shortcut(control('i'));
                let page = WebView::new(move || url.clone()).width(300.0).height(200.0);
                Column::new()
                    .child(inside.on_click(say(&l, "inside")))
                    .child(page)
                    .into()
            });
            Column::new().child(behind).child(cancel).into()
        };
        let menus = move || bar(&m, MenuPresentation::Drawn);
        let window = Window::new("Keys", view).size(480.0, 480.0);
        App::new().menu_bar(menus).window(window)
    });
    let Some(mut k) = keys else {
        return;
    };
    let (ctrl, alt) = (Some(VK_CONTROL), Some(VK_MENU));
    assert_eq!(k.press(ctrl, letter('I')), of("", "inside"));
    assert_eq!(k.press(ctrl, letter('B')), of("KeyB", ""));
    assert_eq!(k.press(None, VK_ESCAPE), of("Escape", ""));
    assert_eq!(k.press(alt, letter('F')), of("KeyF", ""));
    assert_eq!(k.press(None, VK_F10), of("F10", ""));
    assert!(shown(&k.driver).is_empty());
    k.types();
    // F6 stays in the dialog, both ways.
    for held in [None, Some(VK_SHIFT)] {
        assert_eq!(k.press(held, VK_F6), of("", ""));
        let now = k.driver.focused().and_then(|id| k.driver.snapshot(id));
        let now = now.and_then(|now| now.text);
        assert_eq!(now.as_deref(), Some("inside"), "{held:?}");
        k.enter_page();
    }
    assert!(k.driver.take_error().is_none());
}
