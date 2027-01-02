//! Native tests for the menus the backend draws (`drawn_menu.rs`), driven
//! with real input: keys and buttons go in through `SendInput` and the
//! pointer is the real cursor, so what a test sees is what a user gets.
//!
//! The rules a drawn and a native menu share (choices, dismissal, the
//! snapshot, held menus) are in `tests_menus.rs`, `tests_tray.rs` and
//! `tests_command_bar.rs`, which run with both.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    Event, Key, MenuPresentation, Modifiers, Shortcut, WidgetId, WidgetKind, WindowId,
};

use super::drawn_menu::{self, Shown};
use super::driver::Win32TestDriver;
use super::tests::{nth, serial, start, UiProbe, SETTLE};
use super::tests_tray::{foreground, Holder};
use crate::alert_layout::Area;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetActiveWindow, GetFocus, MapVirtualKeyW, SendInput, INPUT, INPUT_0,
    INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_WHEEL, MOUSEINPUT, MOUSE_EVENT_FLAGS, VIRTUAL_KEY, VK_APPS, VK_DELETE, VK_DOWN,
    VK_END, VK_ESCAPE, VK_F10, VK_HOME, VK_LEFT, VK_MENU, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE,
    VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindow, PostMessageW, SetCursorPos, SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, WM_SYSCOMMAND,
};

type Log = Rc<RefCell<Vec<String>>>;

const W: WindowId = WindowId(1);

// ---------------------------------------------------------------------------
// Real input
// ---------------------------------------------------------------------------

fn send(input: INPUT) {
    // SAFETY: a fully initialized input.
    let sent = unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
    assert_eq!(sent, 1, "{}", windows::core::Error::from_thread());
}

pub(super) fn key_event(vk: VIRTUAL_KEY, up: bool) {
    // SAFETY: a plain query.
    let scan = unsafe { MapVirtualKeyW(vk.0.into(), MAPVK_VK_TO_VSC) } as u16;
    send(INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    });
}

pub(super) fn mouse_event(flags: MOUSE_EVENT_FLAGS, data: i32) {
    send(INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    });
}

/// Pump until `done`, which must be within ten seconds.
#[track_caller]
pub(super) fn until(
    driver: &mut Win32TestDriver,
    what: &str,
    done: impl Fn(&Win32TestDriver) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(driver) {
        assert!(
            Instant::now() < deadline,
            "never: {what}; open: {:?}",
            shown(driver)
        );
        driver.run_for(Duration::from_millis(5));
    }
}

/// Long enough for input sent before to have arrived.
fn arrive(driver: &mut Win32TestDriver) {
    driver.run_for(Duration::from_millis(80));
}

pub(super) fn tap(driver: &mut Win32TestDriver, vk: VIRTUAL_KEY) {
    key_event(vk, false);
    key_event(vk, true);
    arrive(driver);
}

pub(super) fn letter(driver: &mut Win32TestDriver, c: char) {
    tap(driver, VIRTUAL_KEY(c.to_ascii_uppercase() as u16));
}

pub(super) fn move_to(driver: &mut Win32TestDriver, (x, y): (i32, i32)) {
    // SAFETY: a plain cursor call.
    unsafe { SetCursorPos(x, y) }.unwrap();
    arrive(driver);
}

pub(super) fn left(driver: &mut Win32TestDriver, down: bool) {
    let flags = if down {
        MOUSEEVENTF_LEFTDOWN
    } else {
        MOUSEEVENTF_LEFTUP
    };
    mouse_event(flags, 0);
    arrive(driver);
}

fn right_click_at(driver: &mut Win32TestDriver, at: (i32, i32)) {
    move_to(driver, at);
    mouse_event(MOUSEEVENTF_RIGHTDOWN, 0);
    mouse_event(MOUSEEVENTF_RIGHTUP, 0);
    arrive(driver);
}

pub(super) fn centre(a: Area) -> (i32, i32) {
    (a.x + a.w / 2, a.y + a.h / 2)
}

// ---------------------------------------------------------------------------
// The app
// ---------------------------------------------------------------------------

thread_local! {
    /// How many times the row's menu was built: the app's code, run for
    /// each request.
    static BUILT: Cell<usize> = const { Cell::new(0) };
}

fn built() -> usize {
    BUILT.with(Cell::get)
}

/// A row with a context menu, a button, a text field and a check box. The
/// menu's rows: Open, Rename, [separator], More ▸ (Delete, Deep ▸ (Bottom)),
/// Pinned (checked), Locked (disabled).
fn app(log: Log) -> App {
    asking_app(log, signal(false))
}

/// [`app`], whose button shows an alert once `ask` is set.
fn asking_app(log: Log, ask: Signal<bool>) -> App {
    let menu = move |log: &Log| {
        let say = |what: &'static str| {
            let log = log.clone();
            move || log.borrow_mut().push(what.into())
        };
        Menu::new("")
            .item(MenuItem::new("Open", say("open")))
            .item(MenuItem::new("Rename", say("rename")))
            .separator()
            .submenu(
                Menu::new("More")
                    .item(MenuItem::new("Delete", say("delete")))
                    .submenu(Menu::new("Deep").item(MenuItem::new("Bottom", say("bottom")))),
            )
            .item(MenuItem::new("Pinned", say("pinned")).checked(signal(true)))
            .item(MenuItem::new("Locked", say("locked")).enabled(false))
    };
    App::new().window(
        Window::new("Drawn menus", move || {
            let (l, clicked) = (log.clone(), log.clone());
            Column::new()
                .padding(12.0)
                .gap(8.0)
                .child(
                    Surface::new()
                        .padding(8.0)
                        .background(Rgba::rgb(230, 230, 240))
                        .child(Text::new("row"))
                        .context_menu(move || {
                            BUILT.with(|b| b.set(b.get() + 1));
                            menu(&l)
                        }),
                )
                .child(Button::new("Press").on_click(move || {
                    if ask.get() {
                        let stop = AlertOptions::new("Stop").button(AlertButton::new("OK"));
                        show_alert(stop, |_| {});
                    } else {
                        clicked.borrow_mut().push("press".into());
                    }
                }))
                .child(TextInput::new().a11y_label("Name"))
                .into()
        })
        .size(320.0, 240.0),
    )
}

fn launch() -> (Win32TestDriver, Log) {
    let log = Log::default();
    let mut driver = start(app(log.clone()));
    to_front(&mut driver);
    (driver, log)
}

/// [`raise`] window 1, and leave its menus to the user, as in an app: a
/// test driver's session dismisses each menu it has no armed answer for.
pub(super) fn to_front(driver: &mut Win32TestDriver) {
    let shared = driver.session().shared.clone();
    *shared.context_responses.borrow_mut() = None;
    *shared.bar_menu_responses.borrow_mut() = None;
    shared.appliance.tray.borrow_mut().responses = None;
    raise(driver);
}

/// Window 1 in the foreground, where the keyboard's input goes, and over
/// every other window, where the pointer's does.
fn raise(driver: &mut Win32TestDriver) {
    let hwnd = driver.window_hwnd(W).unwrap();
    super::driver_front::bring_to_front(hwnd);
    until(driver, "the window is in front", |_| foreground() == hwnd);
}

fn row(driver: &Win32TestDriver) -> HWND {
    driver.hwnd(nth(driver, WidgetKind::Surface, 0)).unwrap()
}

pub(super) fn area_of(hwnd: HWND) -> Area {
    let r = super::tests::screen_rect(hwnd);
    Area {
        x: r.left,
        y: r.top,
        w: r.right - r.left,
        h: r.bottom - r.top,
    }
}

/// A point in the row, as `WM_CONTEXTMENU` has it for the pointer.
fn in_row(driver: &Win32TestDriver) -> LPARAM {
    let at = area_of(row(driver));
    LPARAM(((at.y as isize + 6) << 16) | (at.x as isize + 6))
}

pub(super) fn shown(driver: &Win32TestDriver) -> Vec<Shown> {
    drawn_menu::shown(&driver.session().shared)
}

/// What is highlighted on each level.
fn highlights(driver: &Win32TestDriver) -> Vec<Option<String>> {
    shown(driver).into_iter().map(|l| l.highlighted).collect()
}

fn lit(titles: &[&str]) -> Vec<Option<String>> {
    let title = |t: &&str| (!t.is_empty()).then(|| t.to_string());
    titles.iter().map(title).collect()
}

/// The middle of row `title` of level `level`, on the screen.
#[track_caller]
pub(super) fn spot(driver: &Win32TestDriver, level: usize, title: &str) -> (i32, i32) {
    let levels = shown(driver);
    let rows = &levels.get(level).expect("a level").rows;
    let (_, area) = rows.iter().find(|(t, _)| t == title).expect("a row");
    centre(*area)
}

/// Open the row's menu with a click of the right button.
fn open_menu(driver: &mut Win32TestDriver) {
    let at = area_of(row(driver));
    right_click_at(driver, (at.x + 6, at.y + 6));
    until(driver, "the menu opens", |d| shown(d).len() == 1);
}

fn closed_events(driver: &mut Win32TestDriver) -> usize {
    let events = driver.take_events().into_iter();
    events
        .filter(|e| matches!(e, Event::ContextMenuClosed { .. }))
        .count()
}

pub(super) fn focus(driver: &mut Win32TestDriver, kind: WidgetKind) -> WidgetId {
    let id = nth(driver, kind, 0);
    driver.perform(id, NativeAction::Focus);
    driver.pump(SETTLE);
    id
}

// ---------------------------------------------------------------------------
// The pointer
// ---------------------------------------------------------------------------

/// One stroke: the button goes down on a submenu's row, which opens it, and
/// comes up on an item of it, which is chosen. The keyboard's next key is
/// the app's again.
#[test]
fn a_press_dragged_into_a_submenu_chooses_where_it_is_released() {
    let _serial = serial();
    let (mut driver, log) = launch();
    let field = focus(&mut driver, WidgetKind::TextInput);
    open_menu(&mut driver);
    let at = spot(&driver, 0, "More");
    move_to(&mut driver, at);
    left(&mut driver, true);
    assert_eq!(shown(&driver).len(), 2, "the press opened the submenu");
    let at = spot(&driver, 1, "Delete");
    move_to(&mut driver, at);
    assert_eq!(highlights(&driver), lit(&["More", "Delete"]));
    left(&mut driver, false);
    assert!(shown(&driver).is_empty());
    assert_eq!(*log.borrow(), ["delete"]);
    assert_eq!(driver.focused(), Some(field));
    letter(&mut driver, 'o');
    let text = driver.snapshot(field).unwrap().text;
    assert_eq!(text.as_deref(), Some("o"), "the key went to the field");
}

/// The item under the release counts, not the one pressed; over none,
/// nothing is chosen and the menu stays, as over a disabled item and a
/// separator.
#[test]
fn a_release_chooses_what_it_is_on_and_nothing_elsewhere() {
    let _serial = serial();
    let (mut driver, log) = launch();
    open_menu(&mut driver);
    let menu = shown(&driver)[0].area;
    let from = spot(&driver, 0, "Open");
    let nowhere = [
        spot(&driver, 0, "Locked"),
        spot(&driver, 0, ""),
        (menu.right() + 60, menu.y + 10),
    ];
    for to in nowhere {
        move_to(&mut driver, from);
        left(&mut driver, true);
        move_to(&mut driver, to);
        left(&mut driver, false);
        assert_eq!(shown(&driver).len(), 1, "released at {to:?}");
        assert!(log.borrow().is_empty());
    }
    move_to(&mut driver, from);
    left(&mut driver, true);
    let to = spot(&driver, 0, "Rename");
    move_to(&mut driver, to);
    left(&mut driver, false);
    assert_eq!(*log.borrow(), ["rename"]);
    assert!(shown(&driver).is_empty());
}

/// A button that was down when the menu opened chooses nothing by coming
/// up.
#[test]
fn the_release_of_an_earlier_press_chooses_nothing() {
    let _serial = serial();
    let (mut driver, log) = launch();
    focus(&mut driver, WidgetKind::Button);
    let at = centre(area_of(row(&driver)));
    move_to(&mut driver, at);
    left(&mut driver, true);
    let by_message = super::tests::screen_rect(row(&driver));
    // SAFETY: a post to a live window of this thread: what the right button
    // sends.
    unsafe {
        let hwnd = row(&driver);
        let at = LPARAM(((by_message.top as isize + 6) << 16) | (by_message.left as isize + 6));
        PostMessageW(
            Some(hwnd),
            windows::Win32::UI::WindowsAndMessaging::WM_CONTEXTMENU,
            WPARAM(hwnd.0 as usize),
            at,
        )
        .unwrap();
    }
    until(&mut driver, "the menu opens", |d| shown(d).len() == 1);
    let at = spot(&driver, 0, "Open");
    move_to(&mut driver, at);
    left(&mut driver, false);
    assert!(log.borrow().is_empty(), "{log:?}");
    assert_eq!(shown(&driver).len(), 1);
}

/// A submenu opens once the pointer has rested on its row for the system's
/// menu delay, not before, and closes the same way.
#[test]
fn a_submenu_opens_and_closes_after_the_menu_delay() {
    let _serial = serial();
    let (mut driver, _log) = launch();
    open_menu(&mut driver);
    let at = spot(&driver, 0, "More");
    let since = Instant::now();
    move_to(&mut driver, at);
    if since.elapsed() < Duration::from_millis(250) {
        assert_eq!(shown(&driver).len(), 1, "at once: {:?}", since.elapsed());
    }
    until(&mut driver, "the submenu opens", |d| shown(d).len() == 2);
    assert!(since.elapsed() >= Duration::from_millis(300), "too soon");
    assert_eq!(highlights(&driver), lit(&["More", ""]));
    // Straight up, away from it.
    let at = spot(&driver, 0, "Rename");
    move_to(&mut driver, at);
    until(&mut driver, "the submenu closes", |d| shown(d).len() == 1);
    assert_eq!(highlights(&driver), lit(&["Rename"]));
}

/// The system's menu delay.
fn menu_delay() -> Duration {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETMENUSHOWDELAY, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    let mut ms = 400u32;
    // SAFETY: ms is valid for writes.
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETMENUSHOWDELAY,
            0,
            Some(&mut ms as *mut u32 as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    Duration::from_millis(ms.into())
}

/// A key pressed while the pointer rests, before the menu delay is over,
/// wins: the delay then neither moves the highlight back to where the
/// pointer is nor opens the submenu there. Only a move starts it again.
#[test]
fn a_key_cancels_where_the_pointer_came_to_rest() {
    let _serial = serial();
    let (mut driver, log) = launch();
    let delay = menu_delay();
    for (on, key, then) in [("Rename", VK_HOME, "Open"), ("More", VK_UP, "Rename")] {
        open_menu(&mut driver);
        let at = spot(&driver, 0, on);
        let since = Instant::now();
        move_to(&mut driver, at);
        tap(&mut driver, key);
        let took = since.elapsed();
        assert!(
            took < delay,
            "the key came {took:?} after the move, not within {delay:?}"
        );
        assert_eq!(highlights(&driver), lit(&[then]), "{on}");
        driver.run_for(delay + Duration::from_millis(300));
        assert_eq!(highlights(&driver), lit(&[then]), "after the delay, {on}");
        tap(&mut driver, VK_ESCAPE);
        until(&mut driver, "the menu closes", |d| shown(d).is_empty());
    }
    // And Return chooses what the keyboard is on.
    open_menu(&mut driver);
    let at = spot(&driver, 0, "Rename");
    move_to(&mut driver, at);
    tap(&mut driver, VK_HOME);
    driver.run_for(delay + Duration::from_millis(300));
    tap(&mut driver, VK_RETURN);
    assert_eq!(*log.borrow(), ["open"]);
    // A move afterwards counts again.
    open_menu(&mut driver);
    let at = spot(&driver, 0, "More");
    move_to(&mut driver, (at.0 + 3, at.1));
    tap(&mut driver, VK_HOME);
    move_to(&mut driver, at);
    until(&mut driver, "the submenu opens", |d| shown(d).len() == 2);
    tap(&mut driver, VK_ESCAPE);
    tap(&mut driver, VK_ESCAPE);
}

/// The way to an open submenu's far end crosses the rows below its own:
/// the submenu stays, and its row stays highlighted.
#[test]
fn a_diagonal_move_towards_a_submenu_does_not_close_it() {
    let _serial = serial();
    let (mut driver, log) = launch();
    open_menu(&mut driver);
    let more = spot(&driver, 0, "More");
    move_to(&mut driver, more);
    until(&mut driver, "the submenu opens", |d| shown(d).len() == 2);
    let to = spot(&driver, 1, "Deep");
    let sub = shown(&driver)[1].area;
    let right = to.0 > more.0;
    let steps = 8;
    let mut crossed = false;
    for i in 1..=steps {
        let at = (
            more.0 + (to.0 - more.0) * i / steps,
            more.1 + (to.1 - more.1) * i / steps,
        );
        move_to(&mut driver, at);
        let inside = if right {
            at.0 >= sub.x
        } else {
            at.0 < sub.right()
        };
        let below = shown(&driver)[0]
            .rows
            .iter()
            .any(|(t, a)| t == "Pinned" && at.1 >= a.y && at.1 < a.bottom());
        crossed |= below && !inside;
        assert!(shown(&driver).len() >= 2, "closed at {at:?}");
        assert_eq!(highlights(&driver)[0].as_deref(), Some("More"), "{at:?}");
    }
    assert!(crossed, "the way crossed the row below");
    left(&mut driver, true);
    left(&mut driver, false);
    let at = spot(&driver, 2, "Bottom");
    move_to(&mut driver, at);
    left(&mut driver, true);
    left(&mut driver, false);
    assert_eq!(*log.borrow(), ["bottom"]);
}

// ---------------------------------------------------------------------------
// The keyboard
// ---------------------------------------------------------------------------

/// Shift+F10 and the Menu key open the focused widget's menu with its first
/// item highlighted; the arrows wrap and pass the separator and the
/// disabled item; Right and Left go into a submenu and out; Escape takes
/// one level at a time.
#[test]
fn the_keyboard_opens_walks_and_leaves_a_menu() {
    let _serial = serial();
    let log = Log::default();
    // The menu on the field itself: it has the keyboard focus.
    let l = log.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Keys", move || {
                let l = l.clone();
                let field = TextInput::new().a11y_label("Name");
                Column::new()
                    .padding(12.0)
                    .child(
                        Surface::new()
                            .padding(8.0)
                            .child(field)
                            .context_menu(move || {
                                let l = l.clone();
                                Menu::new("")
                                    .item(MenuItem::new("Alpha", move || {
                                        l.borrow_mut().push("a".into())
                                    }))
                                    .separator()
                                    .item(MenuItem::new("Beta", || {}).enabled(false))
                                    .submenu(Menu::new("Gamma").item(MenuItem::new("Inner", || {})))
                            }),
                    )
                    .child(Button::new("Focus"))
                    .into()
            })
            .size(320.0, 200.0),
        ),
    );
    to_front(&mut driver);
    // A native control keeps its own menu; the button's parent has none.
    let _ = focus(&mut driver, WidgetKind::TextInput);
    open_menu(&mut driver);
    assert_eq!(highlights(&driver), lit(&[""]), "by the pointer: none");
    tap(&mut driver, VK_DOWN);
    assert_eq!(highlights(&driver), lit(&["Alpha"]));
    tap(&mut driver, VK_DOWN);
    assert_eq!(highlights(&driver), lit(&["Gamma"]));
    tap(&mut driver, VK_DOWN);
    assert_eq!(highlights(&driver), lit(&["Alpha"]), "around the end");
    tap(&mut driver, VK_UP);
    assert_eq!(highlights(&driver), lit(&["Gamma"]), "around the start");
    tap(&mut driver, VK_HOME);
    assert_eq!(highlights(&driver), lit(&["Alpha"]));
    tap(&mut driver, VK_RIGHT);
    assert_eq!(shown(&driver).len(), 1, "no submenu there");
    tap(&mut driver, VK_END);
    tap(&mut driver, VK_RIGHT);
    assert_eq!(highlights(&driver), lit(&["Gamma", "Inner"]));
    tap(&mut driver, VK_LEFT);
    assert_eq!(highlights(&driver), lit(&["Gamma"]));
    tap(&mut driver, VK_RETURN);
    assert_eq!(highlights(&driver), lit(&["Gamma", "Inner"]));
    tap(&mut driver, VK_ESCAPE);
    assert_eq!(highlights(&driver), lit(&["Gamma"]), "one level");
    tap(&mut driver, VK_ESCAPE);
    assert!(shown(&driver).is_empty());
    assert!(log.borrow().is_empty());
    assert_eq!(closed_events(&mut driver), 1);
}

/// Both keys that ask for a context menu, on a focused widget with one. The
/// release of F10 comes with the menu open: it starts no menu mode.
#[test]
fn the_menu_key_and_shift_f10_open_a_menu_on_its_first_item() {
    let _serial = serial();
    let log = Log::default();
    let l = log.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Keys", move || {
                let l = l.clone();
                Column::new()
                    .padding(12.0)
                    .child(Button::new("Item").context_menu(move || {
                        let l = l.clone();
                        Menu::new("")
                            .item(MenuItem::new("First", || {}).enabled(false))
                            .item(MenuItem::new("Second", move || {
                                l.borrow_mut().push("second".into())
                            }))
                    }))
                    .into()
            })
            .size(320.0, 200.0),
        ),
    );
    to_front(&mut driver);
    let _rescue = Rescue::start(&driver);
    focus(&mut driver, WidgetKind::Button);
    tap(&mut driver, VK_APPS);
    until(&mut driver, "the Menu key", |d| shown(d).len() == 1);
    assert_eq!(
        highlights(&driver),
        lit(&["Second"]),
        "past the disabled one"
    );
    tap(&mut driver, VK_ESCAPE);
    assert!(shown(&driver).is_empty());
    key_event(VK_SHIFT, false);
    tap(&mut driver, VK_F10);
    key_event(VK_SHIFT, true);
    until(&mut driver, "Shift+F10", |d| shown(d).len() == 1);
    tap(&mut driver, VK_SPACE);
    assert_eq!(*log.borrow(), ["second"], "Space chooses");
    assert!(shown(&driver).is_empty());
}

/// First letters: the only match is chosen at once, or opened if it is a
/// submenu; of several, each press goes on to the next.
#[test]
fn letters_find_items() {
    let _serial = serial();
    let log = Log::default();
    let l = log.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Letters", move || {
                let l = l.clone();
                Surface::new()
                    .padding(8.0)
                    .child(Text::new("row"))
                    .context_menu(move || {
                        let say = |what: &'static str| {
                            let l = l.clone();
                            MenuItem::new(what, move || l.borrow_mut().push(what.into()))
                        };
                        Menu::new("")
                            .item(say("Copy"))
                            .item(say("Cut"))
                            .item(say("Paste"))
                            .submenu(Menu::new("Share").item(say("Mail")))
                    })
                    .into()
            })
            .size(320.0, 200.0),
        ),
    );
    to_front(&mut driver);
    open_menu(&mut driver);
    letter(&mut driver, 'c');
    assert_eq!(highlights(&driver), lit(&["Copy"]));
    letter(&mut driver, 'c');
    assert_eq!(highlights(&driver), lit(&["Cut"]));
    letter(&mut driver, 'x');
    assert_eq!(highlights(&driver), lit(&["Cut"]), "no such item");
    letter(&mut driver, 's');
    assert_eq!(highlights(&driver), lit(&["Share", "Mail"]));
    // As an input method or a remote desktop types: a packet of text.
    driver.type_text("m").unwrap();
    assert_eq!(*log.borrow(), ["Mail"]);
    open_menu(&mut driver);
    letter(&mut driver, 'p');
    assert_eq!(*log.borrow(), ["Mail", "Paste"]);
    assert!(shown(&driver).is_empty());
}

/// The key that an item carries chooses it in the open menu, in a submenu
/// that is not open too; a disabled item's does nothing, not even go on to
/// one whose title it starts.
#[test]
fn an_items_own_key_chooses_it() {
    let _serial = serial();
    let log = Log::default();
    let l = log.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Keys", move || {
                let l = l.clone();
                Surface::new()
                    .padding(8.0)
                    .child(Text::new("row"))
                    .context_menu(move || {
                        let say = |what: &'static str, key: Key| {
                            let l = l.clone();
                            MenuItem::new(what, move || l.borrow_mut().push(what.into()))
                                .shortcut(Shortcut::new(key, Modifiers::NONE))
                        };
                        Menu::new("")
                            .item(say("Open", Key::Character('k')))
                            .item(say("Locked", Key::Character('o')).enabled(false))
                            .submenu(Menu::new("More").item(say("Remove", Key::Delete)))
                    })
                    .into()
            })
            .size(320.0, 200.0),
        ),
    );
    to_front(&mut driver);
    open_menu(&mut driver);
    letter(&mut driver, 'o');
    assert_eq!(shown(&driver).len(), 1, "a disabled item's key");
    assert!(log.borrow().is_empty());
    letter(&mut driver, 'k');
    assert_eq!(*log.borrow(), ["Open"]);
    assert!(shown(&driver).is_empty(), "the menu closed");
    open_menu(&mut driver);
    tap(&mut driver, VK_DELETE);
    assert_eq!(*log.borrow(), ["Open", "Remove"]);
}

/// The key that chooses is held down: neither its repeats nor its release
/// reach the control that has the focus. Pressed anew, it does.
#[test]
fn a_key_that_ends_a_menu_does_nothing_else() {
    let _serial = serial();
    for vk in [VK_RETURN, VK_SPACE] {
        let (mut driver, log) = launch();
        focus(&mut driver, WidgetKind::Button);
        open_menu(&mut driver);
        tap(&mut driver, VK_DOWN);
        key_event(vk, false);
        arrive(&mut driver);
        assert_eq!(*log.borrow(), ["open"]);
        assert!(shown(&driver).is_empty());
        for _ in 0..3 {
            key_event(vk, false);
        }
        key_event(vk, true);
        driver.run_for(SETTLE);
        assert_eq!(*log.borrow(), ["open"], "{vk:?} went on to the button");
        tap(&mut driver, vk);
        assert_eq!(*log.borrow(), ["open", "press"], "{vk:?} pressed anew");
    }
}

// ---------------------------------------------------------------------------
// Ends
// ---------------------------------------------------------------------------

/// Everything that takes the user elsewhere dismisses the menu, once.
#[test]
fn a_menu_is_dismissed_by_whatever_leads_elsewhere() {
    let _serial = serial();
    type Way = (&'static str, fn(&mut Win32TestDriver, HWND));
    fn nudge(hwnd: HWND, flags: windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS) {
        let r = super::tests::screen_rect(hwnd);
        // SAFETY: a plain call on a live window of this thread.
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                r.left + 7,
                r.top + 7,
                r.right - r.left + 9,
                r.bottom - r.top + 9,
                SWP_NOZORDER | SWP_NOACTIVATE | flags,
            );
        }
    }
    let ways: [Way; 7] = [
        ("Escape", |d, _| tap(d, VK_ESCAPE)),
        ("Alt", |d, _| tap(d, VK_MENU)),
        ("F10", |d, _| tap(d, VK_F10)),
        ("a press outside", |d, _| {
            let field = d.hwnd(nth(d, WidgetKind::TextInput, 0)).unwrap();
            let a = area_of(field);
            // Beside the menu, which hangs over the left of the window.
            move_to(d, (a.right() - 4, a.y + a.h / 2));
            left(d, true);
            left(d, false);
        }),
        ("moving the window", |_, w| nudge(w, SWP_NOSIZE)),
        ("resizing the window", |_, w| nudge(w, SWP_NOMOVE)),
        ("disabling the window", |_, w| {
            // SAFETY: plain calls on a live window of this thread.
            unsafe {
                let _ = EnableWindow(w, false);
                let _ = EnableWindow(w, true);
            }
        }),
    ];
    let (mut driver, log) = launch();
    let window = driver.window_hwnd(W).unwrap();
    for (what, way) in ways {
        to_front(&mut driver);
        focus(&mut driver, WidgetKind::Button);
        open_menu(&mut driver);
        driver.take_events();
        way(&mut driver, window);
        arrive(&mut driver);
        assert!(shown(&driver).is_empty(), "{what}");
        assert_eq!(closed_events(&mut driver), 1, "{what}");
        assert!(log.borrow().is_empty(), "{what}");
    }
    // Alt left no menu mode behind: the next key is the button's.
    focus(&mut driver, WidgetKind::Button);
    tap(&mut driver, VK_SPACE);
    assert_eq!(*log.borrow(), ["press"]);
}

/// Alt+Tab, or any other window that comes to the front.
#[test]
fn another_window_in_front_dismisses_a_menu() {
    let _serial = serial();
    let (mut driver, _log) = launch();
    open_menu(&mut driver);
    driver.take_events();
    let other = Holder::start();
    until(&mut driver, "the menu closes", |d| shown(d).is_empty());
    assert_eq!(closed_events(&mut driver), 1);
    assert_eq!(foreground(), other.hwnd, "and stays in the back");
}

/// A menu takes neither the activation nor the focus from its window.
#[test]
fn a_menu_leaves_activation_and_focus_where_they_were() {
    let _serial = serial();
    let (mut driver, _log) = launch();
    let field = focus(&mut driver, WidgetKind::TextInput);
    let (window, field) = (driver.window_hwnd(W).unwrap(), driver.hwnd(field).unwrap());
    let there = || {
        // SAFETY: plain queries.
        unsafe { (foreground(), GetActiveWindow(), GetFocus()) }
    };
    let before = there();
    assert_eq!((before.0, before.1), (window, window));
    // SAFETY: a plain query.
    assert!(
        before.2 == field
            || unsafe { windows::Win32::UI::WindowsAndMessaging::IsChild(field, before.2) }
                .as_bool()
    );
    open_menu(&mut driver);
    let at = spot(&driver, 0, "More");
    move_to(&mut driver, at);
    left(&mut driver, true);
    left(&mut driver, false);
    assert_eq!(shown(&driver).len(), 2);
    assert_eq!(there(), before, "while it is open");
    tap(&mut driver, VK_ESCAPE);
    tap(&mut driver, VK_ESCAPE);
    assert!(shown(&driver).is_empty());
    assert_eq!(there(), before, "once it is closed");
}

/// The app takes away what the open menu belongs to: the widget, hidden or
/// removed, the window, or everything. The popups go too.
#[test]
fn a_menu_goes_with_what_it_belongs_to() {
    let _serial = serial();
    for what in ["hidden", "removed", "window", "quit"] {
        let (gone, hidden) = (signal(""), signal(false));
        let mut driver = start(
            App::new().quit_on_last_window_closed(false).window(
                Window::new("Gone", move || {
                    let menu = || Menu::new("").item(MenuItem::new("Open", || {}));
                    let row = move || {
                        Surface::new()
                            .padding(8.0)
                            .child(Text::new("row"))
                            .hidden(move || hidden.get())
                            .context_menu(menu)
                    };
                    Column::new()
                        .padding(12.0)
                        .child(Dyn::new(move || {
                            if gone.get() == "removed" {
                                Text::new("none").into()
                            } else {
                                row().into()
                            }
                        }))
                        .into()
                })
                .size(200.0, 120.0),
            ),
        );
        to_front(&mut driver);
        open_menu(&mut driver);
        let popup = shown(&driver)[0].popup;
        driver.take_events();
        let handle = driver.core().handle();
        match what {
            "window" => driver.request_window_close(W).unwrap(),
            "quit" => handle.run_on_ui(aluminium_core::runtime::quit).unwrap(),
            "hidden" => handle.setter(&hidden).set(true),
            _ => handle.setter(&gone).set(what),
        }
        driver.run_for(SETTLE);
        let reported = usize::from(what == "hidden");
        assert_eq!(closed_events(&mut driver), reported, "{what}");
        assert!(driver.take_error().is_none());
        if what == "quit" {
            assert!(driver.is_stopped());
            drop(driver); // the session ends, with everything it has
        } else {
            assert!(shown(&driver).is_empty(), "{what}");
        }
        let hwnd = HWND(popup as *mut _);
        // SAFETY: a plain query, which any handle may be given.
        assert!(!unsafe { IsWindow(Some(hwnd)) }.as_bool(), "{what}");
    }
}

/// The handler of the item chosen closes the window, or quits: nothing the
/// menu had is used after.
#[test]
fn a_choice_may_take_the_window_or_the_app_away() {
    let _serial = serial();
    for quits in [false, true] {
        let ran = Rc::new(Cell::new(0));
        let r = ran.clone();
        let mut driver = start(
            App::new()
                .quit_on_last_window_closed(false)
                .on_start(move |_| {
                    let window: Rc<RefCell<Option<aluminium_core::runtime::WindowHandle>>> =
                        Rc::default();
                    let this = window.clone();
                    let view = move || {
                        let (r, this) = (r.clone(), this.clone());
                        Surface::new()
                            .padding(8.0)
                            .child(Text::new("row"))
                            .context_menu(move || {
                                let (r, this) = (r.clone(), this.clone());
                                Menu::new("").item(MenuItem::new("Go", move || {
                                    r.set(r.get() + 1);
                                    if quits {
                                        aluminium_core::runtime::quit();
                                    } else {
                                        this.borrow().as_ref().unwrap().close();
                                    }
                                }))
                            })
                            .into()
                    };
                    let window_of = Window::new("Gone", view).size(200.0, 120.0);
                    *window.borrow_mut() = Some(aluminium_core::runtime::open_window(window_of));
                }),
        );
        to_front(&mut driver);
        open_menu(&mut driver);
        let at = spot(&driver, 0, "Go");
        move_to(&mut driver, at);
        left(&mut driver, true);
        left(&mut driver, false);
        driver.run_for(SETTLE);
        assert_eq!(ran.get(), 1);
        assert!(shown(&driver).is_empty());
        assert_eq!(driver.is_stopped(), quits);
        // One that quit keeps its windows until its session ends.
        assert!(quits || driver.windows().is_empty());
        assert!(driver.take_error().is_none());
    }
}

/// An alert blocks its window's menus on every path, and one that opens
/// closes the menu that is open.
#[test]
fn an_alert_keeps_menus_closed() {
    let _serial = serial();
    let (log, ask) = (Log::default(), signal(false));
    let mut driver = start(asking_app(log.clone(), ask));
    to_front(&mut driver);
    open_menu(&mut driver);
    driver.take_events();
    driver.hold_next_alert();
    ask.set(true);
    let button = nth(&driver, WidgetKind::Button, 0);
    driver.perform(button, NativeAction::Click);
    until(&mut driver, "the alert is up", |d| {
        super::tests_drawn_alerts::drawn(d).is_some()
    });
    assert!(shown(&driver).is_empty(), "the alert closed the menu");
    assert_eq!(closed_events(&mut driver), 1);
    let before = built();
    let at = area_of(row(&driver));
    right_click_at(&mut driver, (at.x + 6, at.y + 6));
    tap(&mut driver, VK_APPS);
    key_event(VK_SHIFT, false);
    tap(&mut driver, VK_F10);
    key_event(VK_SHIFT, true);
    // Straight to the row, as an assistive tool sends it.
    let hwnd = row(&driver);
    // SAFETY: a post to a live window of this thread.
    unsafe {
        PostMessageW(
            Some(hwnd),
            windows::Win32::UI::WindowsAndMessaging::WM_CONTEXTMENU,
            WPARAM(hwnd.0 as usize),
            in_row(&driver),
        )
        .unwrap();
    }
    driver.run_for(SETTLE);
    assert!(shown(&driver).is_empty(), "behind the alert");
    assert!(log.borrow().is_empty());
    assert_eq!(built(), before, "the app's menu was not built");
}

// ---------------------------------------------------------------------------
// Placement
// ---------------------------------------------------------------------------

/// Work area of window 1's monitor.
fn work_area(driver: &Win32TestDriver) -> Area {
    let _ = driver;
    let r = super::tests_window_controls::primary_work_area();
    Area {
        x: r.left,
        y: r.top,
        w: r.right - r.left,
        h: r.bottom - r.top,
    }
}

fn place_window(driver: &mut Win32TestDriver, x: i32, y: i32) {
    let hwnd = driver.window_hwnd(W).unwrap();
    // SAFETY: a plain call on a live window of this thread.
    unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE,
        )
    }
    .unwrap();
    arrive(driver);
}

#[track_caller]
fn assert_inside(inner: Area, outer: Area) {
    assert!(
        inner.x >= outer.x
            && inner.y >= outer.y
            && inner.right() <= outer.right()
            && inner.bottom() <= outer.bottom(),
        "{inner:?} is not inside {outer:?}"
    );
}

/// At the edges of the screen a menu flips and slides to stay on it, its
/// submenus open on the other side, and it may reach out of its window.
#[test]
fn a_menu_stays_on_the_screen_and_may_leave_its_window() {
    let _serial = serial();
    let (mut driver, _log) = launch();
    let work = work_area(&driver);
    let window = driver.window_hwnd(W).unwrap();
    // In the middle: down and to the right from the pointer, out of a small
    // window.
    place_window(&mut driver, work.x + 100, work.y + 100);
    driver.resize_window(W, 160.0, 90.0).unwrap();
    open_menu(&mut driver);
    let (menu, w, at) = (
        shown(&driver)[0].area,
        area_of(window),
        area_of(row(&driver)),
    );
    assert_eq!((menu.x, menu.y), (at.x + 6, at.y + 6), "at the pointer");
    assert!(menu.bottom() > w.bottom(), "{menu:?} within {w:?}");
    tap(&mut driver, VK_ESCAPE);
    // In the bottom right corner.
    let r = area_of(row(&driver));
    let reach = (r.x - w.x + 40, r.y - w.y + 20);
    place_window(&mut driver, work.right() - reach.0, work.bottom() - reach.1);
    open_menu(&mut driver);
    let at = area_of(row(&driver));
    let menu = shown(&driver)[0].area;
    assert_inside(menu, work);
    assert!(menu.bottom() <= at.y + 7, "above the pointer: {menu:?}");
    let more = spot(&driver, 0, "More");
    move_to(&mut driver, more);
    left(&mut driver, true);
    left(&mut driver, false);
    let sub = shown(&driver)[1].area;
    assert_inside(sub, work);
    assert!(
        sub.x < menu.x,
        "the submenu is on the left: {sub:?} of {menu:?}"
    );
}

/// A menu taller than the screen scrolls: with the wheel, the keyboard, and
/// the pointer resting at its end.
#[test]
fn a_menu_taller_than_the_screen_scrolls() {
    let _serial = serial();
    let log = Log::default();
    let l = log.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Tall", move || {
                let l = l.clone();
                Surface::new()
                    .padding(8.0)
                    .child(Text::new("row"))
                    .context_menu(move || {
                        (0..100).fold(Menu::new(""), |menu, i| {
                            let l = l.clone();
                            menu.item(MenuItem::new(format!("Item {i}"), move || {
                                l.borrow_mut().push(i.to_string())
                            }))
                        })
                    })
                    .into()
            })
            .size(320.0, 200.0),
        ),
    );
    to_front(&mut driver);
    let work = work_area(&driver);
    open_menu(&mut driver);
    let menu = shown(&driver)[0].clone();
    assert_inside(menu.area, work);
    assert!(menu.max_scroll > 0 && menu.scroll == 0, "{menu:?}");
    move_to(&mut driver, centre(menu.area));
    mouse_event(MOUSEEVENTF_WHEEL, -120);
    arrive(&mut driver);
    let wheeled = shown(&driver)[0].scroll;
    assert!(wheeled > 0, "the wheel scrolls");
    // The strip at its lower end.
    move_to(&mut driver, (menu.area.x + 20, menu.area.bottom() - 6));
    until(&mut driver, "resting at the end scrolls on", |d| {
        shown(d)[0].scroll > wheeled + 20
    });
    move_to(&mut driver, centre(menu.area));
    tap(&mut driver, VK_END);
    let end = shown(&driver)[0].clone();
    assert_eq!(end.scroll, end.max_scroll);
    assert_eq!(end.highlighted.as_deref(), Some("Item 99"));
    let (_, last) = end.rows.last().unwrap().clone();
    assert_inside(last, end.area);
    tap(&mut driver, VK_RETURN);
    assert_eq!(*log.borrow(), ["99"]);
}

/// A finger scrolls it, and a pull chooses nothing and leaves it open. A tap chooses.
#[test]
fn a_finger_scrolls_a_menu_taller_than_the_screen() {
    let _serial = serial();
    let log = Log::default();
    let l = log.clone();
    let mut driver = start(super::tests::window(move || {
        let l = l.clone();
        Surface::new()
            .padding(8.0)
            .child(Text::new("row"))
            .context_menu(move || {
                (0..100).fold(Menu::new(""), |menu, i| {
                    let l = l.clone();
                    menu.item(MenuItem::new(format!("Item {i}"), move || {
                        l.borrow_mut().push(i.to_string())
                    }))
                })
            })
            .into()
    }));
    to_front(&mut driver);
    open_menu(&mut driver);
    let (x, y) = centre(shown(&driver)[0].area);
    let at = windows::Win32::Foundation::POINT { x, y };
    driver.run_for(super::tests_touch::OPEN);
    super::tests_touch::pull(&mut driver, at, (0, -120));
    let menu = shown(&driver).first().cloned().expect("it is still open");
    assert!(menu.scroll >= 60, "{menu:?}");
    assert!(log.borrow().is_empty());
    let under = |(_, r): &&(String, Area)| y >= r.y && y < r.bottom();
    let (item, _) = menu.rows.iter().find(under).expect("an item").clone();
    super::tests_touch::tap(&mut driver, at);
    assert!(shown(&driver).is_empty());
    assert_eq!(*log.borrow(), [item.trim_start_matches("Item ")]);
}

/// The menu is drawn at its window's scale.
#[test]
fn a_menu_follows_the_scale_of_its_window() {
    let _serial = serial();
    let (mut driver, _log) = launch();
    let row_height = |d: &Win32TestDriver| shown(d)[0].rows[0].1.h;
    driver.simulate_scale(W, 1.0).unwrap();
    open_menu(&mut driver);
    let (one, dpi) = (row_height(&driver), shown(&driver)[0].dpi);
    assert_eq!(dpi, 96);
    // It does not outlive the change.
    driver.simulate_scale(W, 1.5).unwrap();
    assert!(shown(&driver).is_empty());
    to_front(&mut driver);
    open_menu(&mut driver);
    assert_eq!(shown(&driver)[0].dpi, 144);
    let half_as_much_again = (one as f32 * 1.5).round() as i32;
    assert!((row_height(&driver) - half_as_much_again).abs() <= 1);
}

// ---------------------------------------------------------------------------
// Looks
// ---------------------------------------------------------------------------

/// An open menu's items are a snapshot; its colours follow the theme and
/// the system's contrast.
#[test]
fn an_open_menu_follows_the_theme() {
    let _serial = serial();
    let other = signal(false);
    // Not the app's theme, which the tests' `start` sets: the row's own.
    let theme = move || {
        ThemeSource::computed(move || {
            if other.get() {
                Theme::adwaita()
            } else {
                Theme::fluent()
            }
        })
    };
    let app = App::new().window(
        Window::new("Looks", move || {
            ThemeScope::new(
                theme(),
                Surface::new()
                    .padding(8.0)
                    .child(Text::new("row"))
                    .context_menu(|| Menu::new("").item(MenuItem::new("Open", || {}))),
            )
            .into()
        })
        .size(200.0, 120.0),
    );
    let mut driver = start(app);
    to_front(&mut driver);
    let level = |d: &Win32TestDriver| {
        let c = shown(d)[0].background;
        (u32::from(c.r) + u32::from(c.g) + u32::from(c.b)) / 3
    };
    open_menu(&mut driver);
    let popup = shown(&driver)[0].popup;
    assert!(level(&driver) > 200, "{:?}", shown(&driver));
    let light = driver.drawn_menu_images().remove(0).0;
    driver.core().handle().setter(&other).set(true);
    driver.run_for(SETTLE);
    assert_eq!(shown(&driver)[0].popup, popup, "the same menu");
    assert_ne!(driver.drawn_menu_images()[0].0, light, "another theme");
    driver.core().handle().setter(&other).set(false);
    driver
        .simulate_system_appearance(Some(aluminium_core::Appearance::Dark))
        .unwrap();
    driver.run_for(SETTLE);
    assert_eq!(shown(&driver)[0].popup, popup, "the same menu");
    assert!(level(&driver) < 80, "{:?}", shown(&driver));
    // What is on the screen, not only what is remembered.
    let picture = &driver.drawn_menu_images()[0].0;
    let middle = (picture.height / 2 * picture.width + picture.width - 30) as usize * 4;
    assert!(
        picture.rgba[middle] < 80,
        "{:?}",
        &picture.rgba[middle..][..4]
    );
    let before = shown(&driver)[0].background;
    let mut environment = aluminium_core::protocol::Environment::default();
    environment.increase_contrast = true;
    driver.simulate_environment(Some(environment));
    driver.run_for(SETTLE);
    assert_eq!(shown(&driver)[0].popup, popup, "the same menu");
    assert_ne!(shown(&driver)[0].background, before, "in high contrast");
    driver.simulate_environment(None);
}

// ---------------------------------------------------------------------------
// Drawn or native
// ---------------------------------------------------------------------------

/// Review round 1: in a Windows contrast theme a menu is painted in the
/// theme's own colours: its text in WindowText, a disabled item's in
/// GrayText, the highlight in Highlight with HighlightText on it. The theme
/// is Windows 11's "Night sky", whose colours are none of Fluent's, standing
/// in for the system's (`palette::CONTRAST_THEME`); the app learns of it
/// as of a real one, by `WM_SETTINGCHANGE` with `SPI_SETHIGHCONTRAST`. What
/// is checked is the picture the popup was given.
#[test]
fn a_contrast_theme_paints_a_menu_in_its_own_colours() {
    use super::palette::{Palette, CONTRAST_THEME};
    use aluminium_core::protocol::Rgba;
    use windows::Win32::Graphics::Gdi::{
        COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT,
        COLOR_HOTLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, SPI_SETHIGHCONTRAST, WM_SETTINGCHANGE,
    };
    const WINDOW: Rgba = Rgba::rgb(0x00, 0x00, 0x00);
    const TEXT: Rgba = Rgba::rgb(0xFF, 0xFF, 0xFF);
    const HIGHLIGHT: Rgba = Rgba::rgb(0xD6, 0xB4, 0xFD);
    const ON_HIGHLIGHT: Rgba = Rgba::rgb(0x2B, 0x2B, 0x2B);
    const GRAY: Rgba = Rgba::rgb(0xA6, 0xA6, 0xA6);
    static NIGHT_SKY: [(windows::Win32::Graphics::Gdi::SYS_COLOR_INDEX, Rgba); 8] = [
        (COLOR_WINDOW, WINDOW),
        (COLOR_WINDOWTEXT, TEXT),
        (COLOR_HIGHLIGHT, HIGHLIGHT),
        (COLOR_HIGHLIGHTTEXT, ON_HIGHLIGHT),
        (COLOR_BTNFACE, WINDOW),
        (COLOR_BTNTEXT, Rgba::rgb(0xFF, 0xEE, 0x32)),
        (COLOR_GRAYTEXT, GRAY),
        (COLOR_HOTLIGHT, Rgba::rgb(0x80, 0x80, 0xFF)),
    ];
    let _serial = serial();
    let (mut driver, _log) = launch();
    // Windows tells every top-level window: the app's, and the session's
    // hidden one, which tells the core.
    let tops = [
        driver.window_hwnd(W).expect("the window"),
        driver.session().shared.shell_state().broadcast_hwnd,
    ];
    let announce = || {
        for top in tops {
            // SAFETY: a plain message to a live window of this thread.
            unsafe {
                SendMessageW(
                    top,
                    WM_SETTINGCHANGE,
                    Some(WPARAM(SPI_SETHIGHCONTRAST.0 as usize)),
                    Some(LPARAM(0)),
                );
            }
        }
    };
    /// Turns the theme off again, however the test ends.
    struct Off;
    impl Drop for Off {
        fn drop(&mut self) {
            CONTRAST_THEME.with(|t| t.set(None));
        }
    }
    let _off = Off;
    CONTRAST_THEME.with(|t| t.set(Some(&NIGHT_SKY)));
    announce();
    let palette = |driver: &Win32TestDriver| {
        let shared = driver.session().shared.clone();
        let st = shared.shell_state();
        st.windows[&W.0].palette
    };
    until(&mut driver, "the window is in the contrast theme", |d| {
        palette(d) == Palette::HighContrast
    });
    until(&mut driver, "the core hears of it", |d| {
        let shared = d.session().shared.clone();
        let theme = shared
            .core
            .theme_at(aluminium_core::theme::ThemePlace::Window(W));
        theme.is_some_and(|t| t.high_contrast())
    });
    open_menu(&mut driver);
    tap(&mut driver, VK_DOWN); // Open, highlighted
    assert_eq!(highlights(&driver), lit(&["Open"]));
    let (picture, (px, py)) = driver.drawn_menu_images().remove(0);
    let at = |x: i32, y: i32| {
        let i = ((y - py) as usize * picture.width as usize + (x - px) as usize) * 4;
        let p = &picture.rgba[i..i + 4];
        aluminium_core::protocol::Rgba::rgb(p[0], p[1], p[2])
    };
    let distance = |a: aluminium_core::protocol::Rgba, b: aluminium_core::protocol::Rgba| {
        a.r.abs_diff(b.r) as u32 + a.g.abs_diff(b.g) as u32 + a.b.abs_diff(b.b) as u32
    };
    let near = |a, b| distance(a, b) <= 3 * 32;
    // A row's ground (at its right end, where nothing is written) and its
    // ink (the pixel farthest from the ground).
    let row = |title: &str| {
        let (_, area) = shown(&driver)[0]
            .rows
            .iter()
            .find(|(t, _)| t == title)
            .cloned()
            .expect("a row");
        let ground = at(area.right() - 4, area.y + area.h / 2);
        let mut ink = ground;
        for y in area.y + 2..area.bottom() - 2 {
            for x in area.x + 2..area.right() - 2 {
                let c = at(x, y);
                if distance(c, ground) > distance(ink, ground) {
                    ink = c;
                }
            }
        }
        (ground, ink)
    };
    let (fill, ink) = row("Open");
    assert!(near(fill, HIGHLIGHT), "highlight {fill:?}");
    assert!(near(ink, ON_HIGHLIGHT), "on it {ink:?}");
    let (ground, ink) = row("Rename");
    assert!(near(ground, WINDOW), "ground {ground:?}");
    assert!(near(ink, TEXT), "text {ink:?}");
    let (_, ink) = row("Locked");
    assert!(near(ink, GRAY), "disabled {ink:?}");
    tap(&mut driver, VK_ESCAPE);
    assert!(driver.take_error().is_none());
}

/// The class names of the popup menus on screen.
pub(super) fn classes() -> Vec<String> {
    super::driver_menus::popup_menus()
        .into_iter()
        .map(|hwnd| {
            let mut buf = [0u16; 32];
            // SAFETY: a valid buffer.
            let len =
                unsafe { windows::Win32::UI::WindowsAndMessaging::GetClassNameW(hwnd, &mut buf) };
            String::from_utf16_lossy(&buf[..len.max(0) as usize])
        })
        .collect()
}

/// Every surface with a menu, in one app: each menu's presentation is what
/// the innermost of the four overrides says. The bar's menu is the bar's
/// (it has none of its own): a drawn bar's is drawn, a native one's native.
#[test]
fn each_menu_is_drawn_or_native_as_the_overrides_say() {
    use std::sync::{Arc, Mutex};
    use MenuPresentation::{Auto, Drawn, Native};
    let _serial = serial();
    const DRAWN: &str = "AluminiumMenu";
    const NATIVE: &str = "#32768";
    // The app's, the bar's, one menu's, the overflow's; what opens for the
    // context and status menus, for the overflow, and for the bar.
    let cases = [
        (Auto, Auto, Auto, Auto, DRAWN, DRAWN, DRAWN),
        (Native, Auto, Auto, Auto, NATIVE, NATIVE, NATIVE),
        (Native, Drawn, Drawn, Drawn, DRAWN, DRAWN, DRAWN),
        (Auto, Native, Native, Native, NATIVE, NATIVE, NATIVE),
        (Auto, Auto, Native, Auto, NATIVE, DRAWN, DRAWN),
    ];
    for (of_app, of_bar, of_menu, of_overflow, menus, overflow, bar) in cases {
        let menu = move || {
            Menu::new("Menu")
                .item(MenuItem::new("Open", || {}))
                .presentation(of_menu)
        };
        let mut driver = start(
            App::new()
                .menu_presentation(of_app)
                .menu_bar(move || {
                    let file = Menu::new("File").item(MenuItem::new("New", || {}));
                    MenuBar::new().presentation(of_bar).menu(file)
                })
                .status_item(move || StatusItem::new("Tray").menu(menu()))
                .window(
                    Window::new("All", move || {
                        Surface::new()
                            .padding(8.0)
                            .child(Text::new("row"))
                            .context_menu(menu)
                            .into()
                    })
                    .size(400.0, 200.0)
                    .toolbar(move || {
                        Toolbar::new().overflow_presentation(of_overflow).item(
                            ToolbarItem::button("More").placement(ToolbarPlacement::Secondary),
                        )
                    }),
                ),
        );
        raise(&mut driver);
        let _rescue = Rescue::start(&driver);
        let case = (of_app, of_bar, of_menu, of_overflow);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let watch = || {
            let seen = seen.clone();
            super::driver_menus::before_next_menu_answer(move || *seen.lock().unwrap() = classes());
        };
        let take = || std::mem::take(&mut *seen.lock().unwrap());

        watch();
        driver.respond_to_next_context_menu(None);
        let at = area_of(row(&driver));
        right_click_at(&mut driver, (at.x + 6, at.y + 6));
        driver.pump(SETTLE);
        assert_eq!(take(), [menus], "context menu, {case:?}");

        watch();
        driver.respond_to_next_status_menu(None);
        let id = super::tray::ids(&driver.session().shared)[0];
        driver
            .click_status_item_with(id, PointerButton::Primary)
            .unwrap();
        driver.pump(SETTLE);
        assert_eq!(take(), [menus], "status menu, {case:?}");

        raise(&mut driver);
        watch();
        driver.respond_to_next_toolbar_overflow(None);
        driver
            .click_slot(W, crate::command_bar_logic::Slot::Overflow)
            .unwrap();
        driver.pump(SETTLE);
        assert_eq!(take(), [overflow], "overflow, {case:?}");

        if bar == NATIVE {
            watch();
            // Chosen from: one Escape would leave the bar itself waiting
            // for a key, with the menu gone.
            super::driver_menus::answer_context_menu(Some(vec!["New".into()]));
            post_alt(&driver, 'f');
            driver.pump(SETTLE * 2);
            assert_eq!(take(), [NATIVE], "menu bar, {case:?}");
        } else {
            // A drawn menu needs no answer: it stays up, and goes with
            // Escape (back to its title) and Escape (out of the bar).
            post_alt(&driver, 'f');
            driver.pump(SETTLE * 2);
            assert_eq!(classes(), [DRAWN], "menu bar, {case:?}");
            tap(&mut driver, VK_ESCAPE);
            tap(&mut driver, VK_ESCAPE);
            assert!(classes().is_empty(), "closed, {case:?}");
        }
        assert!(driver.take_error().is_none());
    }
}

/// Ends a native menu that waits for a user for too long, so that the test
/// fails and does not hang: its loop is Windows' own.
pub(super) struct Rescue {
    _done: std::sync::mpsc::Sender<()>,
}

impl Rescue {
    pub(super) fn start(driver: &Win32TestDriver) -> Rescue {
        let hwnd = driver.window_hwnd(W).unwrap().0 as isize;
        let (done, wait) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            use std::sync::mpsc::RecvTimeoutError::Timeout;
            while wait.recv_timeout(Duration::from_secs(30)) == Err(Timeout) {
                eprintln!("a native menu is still up: cancelled");
                // SAFETY: a post; any handle is accepted.
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd as *mut _)),
                        windows::Win32::UI::WindowsAndMessaging::WM_CANCELMODE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        });
        Rescue { _done: done }
    }
}

/// Alt and a letter, as the bar hears it.
pub(super) fn post_alt(driver: &Win32TestDriver, c: char) {
    use windows::Win32::UI::WindowsAndMessaging::SC_KEYMENU;
    let hwnd = driver.window_hwnd(W).unwrap();
    // SAFETY: a post to a live window of this thread.
    unsafe {
        PostMessageW(
            Some(hwnd),
            WM_SYSCOMMAND,
            WPARAM(SC_KEYMENU as usize),
            LPARAM(c as isize),
        )
    }
    .unwrap();
}

/// A window with a native bar and a drawn context menu: whichever opens,
/// the other closes, and the focus is where it was once both are gone.
#[test]
fn a_native_bar_menu_and_a_drawn_menu_give_way_to_each_other() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::sync::Arc;
    let _serial = serial();
    let log = Log::default();
    let l = log.clone();
    let mut driver = start(app(log.clone()).menu_bar(move || {
        let l = l.clone();
        let new = MenuItem::new("New", move || l.borrow_mut().push("new".into()));
        MenuBar::new()
            .presentation(MenuPresentation::Native)
            .menu(Menu::new("File").item(new))
    }));
    to_front(&mut driver);
    let _rescue = Rescue::start(&driver);
    let field = focus(&mut driver, WidgetKind::TextInput);

    // The bar over the drawn menu.
    open_menu(&mut driver);
    driver.take_events();
    // Answered once it is the bar's menu that is up.
    super::driver_menus::before_next_menu_answer(|| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while classes() != ["#32768"] && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    super::driver_menus::answer_context_menu(Some(vec!["New".into()]));
    post_alt(&driver, 'f');
    driver.pump(SETTLE * 2);
    assert!(shown(&driver).is_empty(), "the bar closed it");
    assert_eq!(closed_events(&mut driver), 1);
    assert_eq!(*log.borrow(), ["new"]);
    assert_eq!(driver.focused(), Some(field));

    // The drawn menu over the bar's, whose modal loop delivers the request.
    let (probe, hwnd) = (UiProbe::new(&driver), row(&driver).0 as isize);
    let point = in_row(&driver).0;
    let bar_up = Arc::new(AtomicBool::new(false));
    let up = bar_up.clone();
    let helper = std::thread::spawn(move || {
        up.store(
            probe.wait(|_| classes() == ["#32768"]) && {
                // SAFETY: a post; any handle is accepted.
                unsafe {
                    PostMessageW(
                        Some(HWND(hwnd as *mut _)),
                        windows::Win32::UI::WindowsAndMessaging::WM_CONTEXTMENU,
                        WPARAM(hwnd as usize),
                        LPARAM(point),
                    )
                }
                .is_ok()
            },
            SeqCst,
        );
    });
    post_alt(&driver, 'f');
    super::tests::pump_until_joined(&mut driver, helper);
    assert!(bar_up.load(SeqCst), "the bar's menu opened");
    until(&mut driver, "the drawn menu opens", |d| {
        shown(d).len() == 1 && classes() == ["AluminiumMenu"]
    });
    assert!(!super::menus::bar_is_open(&driver.session().shared));
    tap(&mut driver, VK_DOWN);
    tap(&mut driver, VK_RETURN);
    assert_eq!(log.borrow().last().map(String::as_str), Some("open"));
    assert_eq!(driver.focused(), Some(field));
    assert!(driver.take_error().is_none());
}

/// The overflow menu closes by the button it hangs from, which does not
/// open it again; opened with the keyboard, its first item is highlighted.
#[test]
fn the_overflow_button_closes_its_menu() {
    use crate::command_bar_logic::Slot;
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(super::tests_command_bar::bar_app(
        log.clone(),
        signal(false),
        signal(false),
        640.0,
    ));
    to_front(&mut driver);
    let shared = driver.session().shared.clone();
    let at = super::command_bar::slot_screen_centre(&shared, W, Slot::Overflow).unwrap();
    let click = |driver: &mut Win32TestDriver| {
        move_to(driver, (at.x, at.y));
        left(driver, true);
        left(driver, false);
        driver.run_for(SETTLE);
    };
    click(&mut driver);
    assert_eq!(shown(&driver).len(), 1);
    let menu = shown(&driver)[0].area;
    assert!(menu.y >= at.y, "under the button: {menu:?}");
    click(&mut driver);
    assert!(shown(&driver).is_empty(), "closed, and not opened again");
    click(&mut driver);
    assert_eq!(shown(&driver).len(), 1, "opened anew");
    tap(&mut driver, VK_ESCAPE);
    let opened: Vec<bool> = driver
        .take_events()
        .iter()
        .filter_map(|e| match e {
            Event::ToolbarOverflowShown { open, .. } => Some(*open),
            _ => None,
        })
        .collect();
    assert_eq!(opened, [true, false, true, false]);
    // From the keyboard.
    focus(&mut driver, WidgetKind::TextInput);
    tap(&mut driver, VIRTUAL_KEY(0x75)); // F6
    tap(&mut driver, VK_END);
    tap(&mut driver, VK_RETURN);
    until(&mut driver, "the menu opens", |d| shown(d).len() == 1);
    assert!(highlights(&driver)[0].is_some());
}

/// A content whose controls get the pointer by no message of this thread's
/// tells the shell of a press: it ends a menu as a press beside it does, and
/// the app hears of that after the press.
#[test]
fn a_press_the_content_tells_of_ends_a_menu() {
    let _serial = serial();
    let (mut driver, _log) = launch();
    let shared = driver.session().shared.clone();
    assert!(!shared.shell.has_menu());
    shared.shell.pressed(W);
    open_menu(&mut driver);
    assert!(shared.shell.has_menu());
    driver.take_events();
    shared.shell.pressed(W);
    assert_eq!(closed_events(&mut driver), 0, "told in the press");
    until(&mut driver, "the menu closes", |d| shown(d).is_empty());
    driver.run_for(SETTLE);
    assert_eq!(closed_events(&mut driver), 1);
    assert!(!shared.shell.has_menu());
}

// ---------------------------------------------------------------------------
// UI Automation
// ---------------------------------------------------------------------------

/// What a screen reader finds: the menu, its items with their shortcuts and
/// states, and the patterns that act on them; and what it hears.
#[test]
fn ui_automation_reads_and_drives_a_menu() {
    use super::drawn_menu_uia::take_raised;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, ExpandCollapseState_Collapsed, ExpandCollapseState_Expanded, IUIAutomation,
        IUIAutomationElement, IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern,
        IUIAutomationTogglePattern, ToggleState_On, UIA_ExpandCollapsePatternId,
        UIA_InvokePatternId, UIA_MenuControlTypeId, UIA_MenuItemControlTypeId,
        UIA_SeparatorControlTypeId, UIA_TogglePatternId,
    };
    let _serial = serial();
    let log = Log::default();
    let l = log.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Read", move || {
                let l = l.clone();
                Surface::new()
                    .padding(8.0)
                    .child(Text::new("row"))
                    .context_menu(move || {
                        let say = |what: &'static str| {
                            let l = l.clone();
                            MenuItem::new(what, move || l.borrow_mut().push(what.into()))
                        };
                        Menu::new("")
                            .item(say("Copy").shortcut(Shortcut::new(
                                aluminium_core::Key::Character('c'),
                                aluminium_core::Modifiers::CONTROL,
                            )))
                            .item(say("Pinned").checked(signal(true)))
                            .separator()
                            .item(say("Locked").enabled(false))
                            .submenu(Menu::new("Share").item(say("Mail")))
                    })
                    .into()
            })
            .size(320.0, 200.0),
        ),
    );
    to_front(&mut driver);
    take_raised();
    open_menu(&mut driver);
    tap(&mut driver, VK_DOWN);
    // SAFETY: COM on this thread (the driver initialized it); calls on live
    // objects.
    let automation: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.unwrap();
    let children = |driver: &Win32TestDriver, level: usize| -> Vec<IUIAutomationElement> {
        let popup = HWND(shown(driver)[level].popup as *mut _);
        // SAFETY: as above.
        unsafe {
            let root = automation.ElementFromHandle(popup).unwrap();
            assert_eq!(root.CurrentControlType().unwrap(), UIA_MenuControlTypeId);
            let walker = automation.RawViewWalker().unwrap();
            let mut found = Vec::new();
            let mut next = walker.GetFirstChildElement(&root).ok();
            while let Some(e) = next {
                next = walker.GetNextSiblingElement(&e).ok();
                found.push(e);
            }
            found
        }
    };
    let rows = children(&driver, 0);
    // SAFETY: as above.
    unsafe {
        let names: Vec<String> = rows
            .iter()
            .map(|e| e.CurrentName().unwrap().to_string())
            .collect();
        assert_eq!(names, ["Copy", "Pinned", "", "Locked", "Share"]);
        let kinds: Vec<_> = rows
            .iter()
            .map(|e| e.CurrentControlType().unwrap())
            .collect();
        assert_eq!(kinds[0], UIA_MenuItemControlTypeId);
        assert_eq!(kinds[2], UIA_SeparatorControlTypeId);
        let shortcut = rows[0].CurrentAcceleratorKey().unwrap().to_string();
        assert_eq!(shortcut, "Ctrl+C");
        let enabled: Vec<bool> = rows
            .iter()
            .map(|e| e.CurrentIsEnabled().unwrap().as_bool())
            .collect();
        assert_eq!(enabled, [true, true, true, false, true]);
        let focused: Vec<bool> = rows
            .iter()
            .map(|e| e.CurrentHasKeyboardFocus().unwrap().as_bool())
            .collect();
        assert_eq!(focused, [true, false, false, false, false]);
        let area = rows[4].CurrentBoundingRectangle().unwrap();
        let (x, y) = spot(&driver, 0, "Share");
        assert!(area.left < x && x < area.right && area.top < y && y < area.bottom);

        let checked: IUIAutomationTogglePattern =
            rows[1].GetCurrentPatternAs(UIA_TogglePatternId).unwrap();
        assert_eq!(checked.CurrentToggleState().unwrap(), ToggleState_On);
        let locked: IUIAutomationInvokePattern =
            rows[3].GetCurrentPatternAs(UIA_InvokePatternId).unwrap();
        assert!(locked.Invoke().is_err(), "a disabled item refuses");
        let share: IUIAutomationExpandCollapsePattern = rows[4]
            .GetCurrentPatternAs(UIA_ExpandCollapsePatternId)
            .unwrap();
        let state = || share.CurrentExpandCollapseState().unwrap();
        assert_eq!(state(), ExpandCollapseState_Collapsed);
        share.Expand().unwrap();
        until(&mut driver, "it expands", |d| shown(d).len() == 2);
        assert_eq!(state(), ExpandCollapseState_Expanded);
        share.Collapse().unwrap();
        until(&mut driver, "it collapses", |d| shown(d).len() == 1);
        share.Expand().unwrap();
        until(&mut driver, "it expands again", |d| shown(d).len() == 2);
        let mail = children(&driver, 1).remove(0);
        let mail: IUIAutomationInvokePattern =
            mail.GetCurrentPatternAs(UIA_InvokePatternId).unwrap();
        mail.Invoke().unwrap();
        until(&mut driver, "the choice", |_| !log.borrow().is_empty());
        assert_eq!(*log.borrow(), ["Mail"]);
        assert!(share.Expand().is_err(), "the menu is gone");
    }
    let raised = take_raised();
    let count = |what: &str| raised.iter().filter(|r| r.1 == what).count();
    assert_eq!(count("MenuOpened"), 3, "{raised:?}");
    assert_eq!(count("MenuClosed"), 3, "{raised:?}");
    let focus: Vec<&str> = raised
        .iter()
        .filter(|r| r.1 == "Focus")
        .map(|r| r.0.as_str())
        .collect();
    assert_eq!(
        focus,
        ["Copy", "Share", "Mail", "Share", "Mail"],
        "{raised:?}"
    );
}

/// What a UI Automation client on another thread hears: the name of each
/// menu opened, and of each element focus moves to.
#[windows::core::implement(
    windows::Win32::UI::Accessibility::IUIAutomationEventHandler,
    windows::Win32::UI::Accessibility::IUIAutomationFocusChangedEventHandler
)]
struct Heard(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

impl Heard_Impl {
    fn note(
        &self,
        kind: &str,
        sender: windows::core::Ref<windows::Win32::UI::Accessibility::IUIAutomationElement>,
    ) {
        if let Ok(sender) = sender.ok() {
            // SAFETY: a call on the live element UI Automation passed.
            let name = unsafe { sender.CachedName() }.map(|n| n.to_string());
            self.0
                .lock()
                .unwrap()
                .push(format!("{kind} {}", name.unwrap_or_default()));
        }
    }
}

impl windows::Win32::UI::Accessibility::IUIAutomationEventHandler_Impl for Heard_Impl {
    fn HandleAutomationEvent(
        &self,
        sender: windows::core::Ref<windows::Win32::UI::Accessibility::IUIAutomationElement>,
        _event: windows::Win32::UI::Accessibility::UIA_EVENT_ID,
    ) -> windows::core::Result<()> {
        self.note("opened", sender);
        Ok(())
    }
}

impl windows::Win32::UI::Accessibility::IUIAutomationFocusChangedEventHandler_Impl for Heard_Impl {
    fn HandleFocusChangedEvent(
        &self,
        sender: windows::core::Ref<windows::Win32::UI::Accessibility::IUIAutomationElement>,
    ) -> windows::core::Result<()> {
        self.note("focus", sender);
        Ok(())
    }
}

/// Review round 1, through a real client: in an open submenu only its
/// highlighted row has the keyboard focus, not the row it opened from;
/// the client hears the menus open and the focus move; and collapsing a
/// sibling whose submenu is closed leaves the open one open.
#[test]
fn ui_automation_clients_hear_one_focus() {
    use std::sync::{mpsc, Arc, Mutex};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationEventHandler,
        IUIAutomationExpandCollapsePattern, IUIAutomationFocusChangedEventHandler,
        TreeScope_Subtree, UIA_ExpandCollapsePatternId, UIA_MenuOpenedEventId, UIA_NamePropertyId,
    };
    let _serial = serial();
    let mut driver = start(
        App::new().window(
            Window::new("Hear", || {
                Surface::new()
                    .padding(8.0)
                    .child(Text::new("row"))
                    .context_menu(|| {
                        Menu::new("")
                            .item(MenuItem::new("Copy", || {}))
                            .submenu(
                                Menu::new("Share")
                                    .item(MenuItem::new("Mail", || {}))
                                    .item(MenuItem::new("Link", || {})),
                            )
                            .submenu(Menu::new("Send").item(MenuItem::new("Printer", || {})))
                    })
                    .into()
            })
            .size(320.0, 200.0),
        ),
    );
    to_front(&mut driver);

    // The client, subscribed before anything opens.
    let heard = Arc::new(Mutex::new(Vec::<String>::new()));
    let (ready_tx, ready) = mpsc::channel();
    let (stop, stop_rx) = mpsc::channel::<()>();
    let listener = {
        let heard = heard.clone();
        std::thread::spawn(move || {
            // SAFETY: COM on this thread, which has no windows; in-process
            // activation and calls on live objects, released before the end.
            unsafe {
                CoInitializeEx(None, COINIT_MULTITHREADED).unwrap();
                {
                    let automation: IUIAutomation =
                        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
                    let root = automation.GetRootElement().unwrap();
                    let cache = automation.CreateCacheRequest().unwrap();
                    cache.AddProperty(UIA_NamePropertyId).unwrap();
                    let opened: IUIAutomationEventHandler = Heard(heard.clone()).into();
                    automation
                        .AddAutomationEventHandler(
                            UIA_MenuOpenedEventId,
                            &root,
                            TreeScope_Subtree,
                            &cache,
                            &opened,
                        )
                        .unwrap();
                    let focus: IUIAutomationFocusChangedEventHandler = Heard(heard).into();
                    automation
                        .AddFocusChangedEventHandler(&cache, &focus)
                        .unwrap();
                    ready_tx.send(()).unwrap();
                    let _ = stop_rx.recv();
                    let _ = automation.RemoveAllEventHandlers();
                }
                CoUninitialize();
            }
        })
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while ready.try_recv().is_err() {
        assert!(Instant::now() < deadline, "the client subscribed");
        driver.pump(Duration::from_millis(20));
    }

    open_menu(&mut driver);
    tap(&mut driver, VK_DOWN); // Copy
    tap(&mut driver, VK_DOWN); // Share
    tap(&mut driver, VK_RIGHT); // into it: Mail
    until(&mut driver, "Share opens", |d| shown(d).len() == 2);
    assert_eq!(highlights(&driver), lit(&["Share", "Mail"]));

    // SAFETY: COM on this thread (the driver initialized it); calls on
    // live objects.
    let automation: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.unwrap();
    let row = |driver: &Win32TestDriver, level: usize, name: &str| -> IUIAutomationElement {
        let popup = HWND(shown(driver)[level].popup as *mut _);
        // SAFETY: as above.
        unsafe {
            let root = automation.ElementFromHandle(popup).unwrap();
            let walker = automation.RawViewWalker().unwrap();
            let mut next = walker.GetFirstChildElement(&root).ok();
            while let Some(e) = next {
                if e.CurrentName().unwrap() == name {
                    return e;
                }
                next = walker.GetNextSiblingElement(&e).ok();
            }
        }
        panic!("no row {name}");
    };
    // SAFETY: as above.
    let has_focus =
        |e: &IUIAutomationElement| unsafe { e.CurrentHasKeyboardFocus() }.unwrap().as_bool();
    let share = row(&driver, 0, "Share");
    let mail = row(&driver, 1, "Mail");
    assert!(!has_focus(&share), "the row Share opened from has no focus");
    assert!(has_focus(&mail), "Mail has it");

    // Collapse on Send, whose submenu is closed: Share's stays.
    let send = row(&driver, 0, "Send");
    // SAFETY: as above.
    unsafe {
        let send: IUIAutomationExpandCollapsePattern = send
            .GetCurrentPatternAs(UIA_ExpandCollapsePatternId)
            .unwrap();
        send.Collapse().unwrap();
    }
    driver.run_for(SETTLE);
    assert_eq!(shown(&driver).len(), 2, "Share's submenu stays open");
    assert_eq!(highlights(&driver), lit(&["Share", "Mail"]));

    // Back out with Left: Share has the focus again.
    tap(&mut driver, VK_LEFT);
    assert_eq!(shown(&driver).len(), 1);
    let share = row(&driver, 0, "Share");
    assert!(has_focus(&share));

    let expect = [
        "opened",
        "focus Copy",
        "focus Share",
        "opened",
        "focus Mail",
        "focus Share",
    ];
    let heard_all = |heard: &Mutex<Vec<String>>| {
        let heard = heard.lock().unwrap();
        let mut at = 0;
        for h in heard.iter() {
            if at < expect.len() && h.starts_with(expect[at]) {
                at += 1;
            }
        }
        at == expect.len()
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while !heard_all(&heard) && Instant::now() < deadline {
        driver.pump(Duration::from_millis(20));
    }
    tap(&mut driver, VK_ESCAPE);
    let _ = stop.send(());
    while !listener.is_finished() {
        driver.pump(Duration::from_millis(20));
    }
    listener.join().unwrap();
    let heard = heard.lock().unwrap().clone();
    assert!(
        heard_all(&Mutex::new(heard.clone())),
        "heard {heard:?}, wanted in order {expect:?}"
    );
}

/// Review round 1: the backend's private messages are anybody's to send,
/// so their arguments are never taken for pointers. Sent from another
/// thread, as by another process, with arguments that are no job's or
/// helper's, they change nothing and get 0; posted, the same. Before, the
/// menu's helper query and the UI-thread job message each read their
/// `LPARAM` as a Rust object, and this crashed the process.
#[test]
fn private_messages_from_elsewhere_are_ignored() {
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, SMTO_NORMAL};
    let _serial = serial();
    let (mut driver, log) = launch();
    open_menu(&mut driver);
    let popup = shown(&driver)[0].popup;
    let window = driver.window_hwnd(W).unwrap().0 as isize;
    let messages = [drawn_menu::query_message(), super::ui_thread::run_message()];
    let helper = std::thread::spawn(move || {
        let mut answers = Vec::new();
        for to in [popup, window] {
            for msg in messages {
                for (w, l) in [(0usize, 0x10isize), (1, 0x10), (12345, -1), (usize::MAX, 8)] {
                    let mut answer = 7usize;
                    // SAFETY: plain numbers to a window of another thread.
                    let sent = unsafe {
                        SendMessageTimeoutW(
                            HWND(to as *mut _),
                            msg,
                            WPARAM(w),
                            LPARAM(l),
                            SMTO_NORMAL,
                            5000,
                            Some(&mut answer),
                        )
                    };
                    answers.push((sent.0 != 0, answer));
                    // SAFETY: as above.
                    let _ = unsafe {
                        PostMessageW(Some(HWND(to as *mut _)), msg, WPARAM(w), LPARAM(l))
                    };
                }
            }
        }
        answers
    });
    let answers = super::tests::pump_until_joined(&mut driver, helper);
    driver.run_for(SETTLE);
    assert_eq!(answers.len(), 16);
    assert!(answers.iter().all(|a| *a == (true, 0)), "{answers:?}");
    // Nothing changed: the menu is open, and works.
    assert_eq!(shown(&driver).len(), 1);
    tap(&mut driver, VK_DOWN);
    tap(&mut driver, VK_RETURN);
    assert_eq!(*log.borrow(), ["open"]);
    assert!(driver.take_error().is_none());
}

/// Waits on another thread until `count` private-message deliveries in
/// all were turned away.
fn turned_away_reaches(count: usize) {
    use std::sync::atomic::Ordering;
    let deadline = Instant::now() + Duration::from_secs(5);
    while super::ui_thread::TURNED_AWAY.load(Ordering::SeqCst) < count {
        assert!(Instant::now() < deadline, "never turned away {count}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Sends `msg` with `(w, l)` to `to` from the calling thread: the answer,
/// 0 for one not delivered.
fn send_private(to: isize, msg: u32, w: u64, l: u32) -> usize {
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, SMTO_NORMAL};
    let mut answer = 0usize;
    // SAFETY: plain numbers to a window of another thread.
    let _ = unsafe {
        SendMessageTimeoutW(
            HWND(to as *mut _),
            msg,
            WPARAM(w as usize),
            LPARAM(l as isize),
            SMTO_NORMAL,
            5000,
            Some(&mut answer),
        )
    };
    answer
}

fn this_thread() -> u32 {
    // SAFETY: a plain query.
    unsafe { windows::Win32::System::Threading::GetCurrentThreadId() }
}

/// Review round 2: an accessibility call's job, waiting for its delivery,
/// stays where it is for every delivery of its number that is not the one
/// it waits for: posted, sent to another window of the session, sent from
/// another thread of the process. The real delivery then runs it, once.
/// Before, the first of them took the job away and the call failed
/// ("element no longer available").
#[test]
fn a_job_stays_for_its_own_delivery() {
    use super::ui_thread::{self, Ticket, BEFORE_SEND, TURNED_AWAY};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    let _serial = serial();
    let (mut driver, _log) = launch();
    let shared = driver.session().shared.clone();
    let session = ui_thread::session_ref(&shared);
    let window = driver.window_hwnd(W).unwrap().0 as isize;
    let elsewhere = shared.shell_state().broadcast_hwnd.0 as isize;
    let run = ui_thread::run_message();
    let base = TURNED_AWAY.load(Ordering::SeqCst);
    let (tickets, sent) = (std::sync::mpsc::channel(), Arc::new(Mutex::new(Vec::new())));
    let (number_out, answers) = (tickets.0, sent.clone());
    *BEFORE_SEND.lock().unwrap() = Some(Box::new(move |ticket: Ticket| {
        let (n, me) = (ticket.number, ticket.sender);
        let mut answers = answers.lock().unwrap();
        // Posted, all else as registered.
        // SAFETY: a post of plain numbers.
        unsafe {
            PostMessageW(
                Some(HWND(window as *mut _)),
                run,
                WPARAM(n as usize),
                LPARAM(me as isize),
            )
            .unwrap();
        }
        turned_away_reaches(base + 1);
        // Sent to another window of the session.
        answers.push(send_private(elsewhere, run, n, me));
        // Sent from another thread of the process, naming itself.
        let other = std::thread::spawn(move || send_private(window, run, n, this_thread()));
        answers.push(other.join().unwrap());
        number_out.send(n).unwrap();
    }));
    let runs = Arc::new(AtomicUsize::new(0));
    let counted = runs.clone();
    let call = std::thread::spawn(move || {
        ui_thread::on_ui(session, HWND(window as *mut _), move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            42
        })
    });
    let value = super::tests::pump_until_joined(&mut driver, call);
    assert_eq!(*sent.lock().unwrap(), [0, 0], "turned away");
    assert_eq!(TURNED_AWAY.load(Ordering::SeqCst), base + 3);
    assert_eq!(value, Some(42), "the real delivery ran it");
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    // Delivered again, by the same thread or another, it runs nothing.
    let n = tickets.1.recv().unwrap();
    let again = std::thread::spawn(move || send_private(window, run, n, this_thread()));
    assert_eq!(super::tests::pump_until_joined(&mut driver, again), 0);
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert!(BEFORE_SEND.lock().unwrap().is_none());
}

/// Review round 2: the test driver's helper asks the menu for the next key
/// with its request's number. A delivery of that number that is not the
/// helper's (posted, or sent from another thread of the process) gets 0
/// and changes nothing, and the helper's own then chooses, once.
#[test]
fn a_helpers_question_is_answered_only_to_the_helper() {
    use super::drawn_menu::BEFORE_FIRST_QUERY;
    use super::ui_thread::TURNED_AWAY;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    let _serial = serial();
    let (mut driver, log) = launch();
    let query = drawn_menu::query_message();
    let base = TURNED_AWAY.load(Ordering::SeqCst);
    let sent = Arc::new(Mutex::new(Vec::new()));
    let answers = sent.clone();
    let turned = Arc::new(AtomicUsize::new(0));
    let counted = turned.clone();
    *BEFORE_FIRST_QUERY.lock().unwrap() = Some(Box::new(move |n: u64, popup: HWND| {
        let (popup, me) = (popup.0 as isize, this_thread());
        // SAFETY: a post of plain numbers.
        unsafe {
            PostMessageW(
                Some(HWND(popup as *mut _)),
                query,
                WPARAM(n as usize),
                LPARAM(me as isize),
            )
            .unwrap();
        }
        turned_away_reaches(base + 1);
        let other = std::thread::spawn(move || send_private(popup, query, n, this_thread()));
        answers.lock().unwrap().push(other.join().unwrap());
        counted.store(TURNED_AWAY.load(Ordering::SeqCst), Ordering::SeqCst);
    }));
    driver.respond_to_next_context_menu(Some(&["Open"]));
    let at = area_of(row(&driver));
    right_click_at(&mut driver, (at.x + 6, at.y + 6));
    until(&mut driver, "the helper chooses", |d| {
        !drawn_menu::answering(&d.session().shared) && !log.borrow().is_empty()
    });
    driver.run_for(SETTLE);
    assert_eq!(*sent.lock().unwrap(), [0], "turned away");
    // Counted before the helper asks. It asks up to twice more after its
    // choice, of a popup whose menu has closed: those are turned away too,
    // when the popup is still there to be asked.
    assert_eq!(turned.load(Ordering::SeqCst), base + 2);
    let after = TURNED_AWAY.load(Ordering::SeqCst) - (base + 2);
    assert!(after <= 2, "{after} of the helper's own were turned away");
    assert_eq!(*log.borrow(), ["open"], "chosen once");
    assert!(shown(&driver).is_empty());
    assert!(BEFORE_FIRST_QUERY.lock().unwrap().is_none());
}

/// Ends each menu of Windows' own that opens on this thread, and remembers
/// that one did: such a menu runs its own loop, and a test that is not to
/// see one would wait in it for ever.
struct NoNativeMenu(usize);

thread_local! {
    static NATIVE_MENU_CAME: Cell<bool> = const { Cell::new(false) };
}

impl NoNativeMenu {
    fn watch() -> NoNativeMenu {
        use windows::Win32::System::Threading::GetCurrentThreadId;
        use windows::Win32::UI::WindowsAndMessaging::{
            EndMenu, GetGUIThreadInfo, SetTimer, GUITHREADINFO, GUI_INMENUMODE,
        };
        unsafe extern "system" fn look(_: HWND, _: u32, _: usize, _: u32) {
            let mut info = GUITHREADINFO {
                cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            // SAFETY: a query of this thread with a valid out-pointer, and the
            // end of a menu of its own.
            unsafe {
                let asked = GetGUIThreadInfo(GetCurrentThreadId(), &mut info);
                if asked.is_ok() && info.flags.contains(GUI_INMENUMODE) {
                    NATIVE_MENU_CAME.set(true);
                    let _ = EndMenu();
                }
            }
        }
        NATIVE_MENU_CAME.set(false);
        // SAFETY: a timer of this thread, whose procedure is 'static. The
        // loop of a menu runs it too.
        let timer = unsafe { SetTimer(None, 0, 20, Some(look)) };
        assert_ne!(timer, 0, "a timer");
        NoNativeMenu(timer)
    }

    #[track_caller]
    fn none(&self, what: &str) {
        let came = NATIVE_MENU_CAME.get();
        assert!(!came, "{what}: the control's own menu opened");
    }
}

impl Drop for NoNativeMenu {
    fn drop(&mut self) {
        // SAFETY: the timer of `watch`.
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::KillTimer(None, self.0) };
    }
}

/// A number field with a menu of the app's shows that one for the right
/// button, over its text and over its arrows, and for the keyboard.
#[test]
fn a_number_field_shows_the_apps_menu() {
    let _serial = serial();
    let log = Log::default();
    let said = log.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Number", move || {
                let said = said.clone();
                let field = NumberInput::new(0.0, 10.0).context_menu(move || {
                    let said = said.clone();
                    Menu::new("").item(MenuItem::new("Reset", move || {
                        said.borrow_mut().push("reset".into());
                    }))
                });
                Column::new().padding(12.0).child(field).into()
            })
            .size(320.0, 240.0),
        ),
    );
    to_front(&mut driver);
    let number = nth(&driver, WidgetKind::NumberInput, 0);
    let area = area_of(driver.hwnd(number).unwrap());
    let middle = area.y + area.h / 2;
    let own = NoNativeMenu::watch();
    for (x, on) in [(area.x + 12, "the text"), (area.x + area.w - 8, "an arrow")] {
        right_click_at(&mut driver, (x, middle));
        until(&mut driver, "the app's menu", |d| {
            own.none(on);
            shown(d).len() == 1
        });
        assert!(shown(&driver)[0].rows.iter().any(|(t, _)| t == "Reset"));
        tap(&mut driver, VK_ESCAPE);
        until(&mut driver, "it closes", |d| shown(d).is_empty());
    }
    focus(&mut driver, WidgetKind::NumberInput);
    key_event(VK_SHIFT, false);
    tap(&mut driver, VK_F10);
    key_event(VK_SHIFT, true);
    until(&mut driver, "by the keyboard", |d| {
        own.none("Shift+F10");
        shown(d).len() == 1
    });
    tap(&mut driver, VK_RETURN);
    until(&mut driver, "its item", |_| *log.borrow() == ["reset"]);
}

/// Review round 2: a helper's request belongs to the opening it was made
/// for. A new request in its place ends that opening, and the request
/// with it: nothing keeps it, and its number is nobody's in the new one.
#[test]
fn a_helpers_request_ends_with_its_opening() {
    use super::drawn_menu::{BEFORE_FIRST_QUERY, LIVE_REQUESTS};
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex};
    use windows::Win32::UI::WindowsAndMessaging::{IsWindow, WM_CONTEXTMENU};
    let _serial = serial();
    let (mut driver, log) = launch();
    let query = drawn_menu::query_message();
    let (row_hwnd, point) = (row(&driver).0 as isize, in_row(&driver).0);
    let live = LIVE_REQUESTS.load(Ordering::SeqCst);
    let sent = Arc::new(Mutex::new(Vec::new()));
    let answers = sent.clone();
    *BEFORE_FIRST_QUERY.lock().unwrap() = Some(Box::new(move |n: u64, popup: HWND| {
        let popup = popup.0 as isize;
        // A new request in its place, as Shift+F10 makes one.
        // SAFETY: a post of plain numbers.
        unsafe {
            PostMessageW(
                Some(HWND(row_hwnd as *mut _)),
                WM_CONTEXTMENU,
                WPARAM(row_hwnd as usize),
                LPARAM(point),
            )
            .unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        let replaced = || {
            // SAFETY: a plain query; a stale handle is fine.
            let gone = !unsafe { IsWindow(Some(HWND(popup as *mut _))) }.as_bool();
            let now = super::driver_menus::popup_menus();
            (gone && now.len() == 1).then(|| now[0].0 as isize)
        };
        let new = loop {
            if let Some(new) = replaced() {
                break new;
            }
            assert!(Instant::now() < deadline, "never replaced");
            std::thread::sleep(Duration::from_millis(5));
        };
        // The old number, from the helper's own thread, to the new one.
        answers
            .lock()
            .unwrap()
            .push(send_private(new, query, n, this_thread()));
    }));
    driver.respond_to_next_context_menu(Some(&["Open"]));
    // The new one stays up for the test.
    driver.hold_next_context_menu();
    let at = area_of(row(&driver));
    right_click_at(&mut driver, (at.x + 6, at.y + 6));
    until(&mut driver, "the helper is done", |d| {
        !drawn_menu::answering(&d.session().shared) && !sent.lock().unwrap().is_empty()
    });
    assert_eq!(*sent.lock().unwrap(), [0], "the old number is nobody's");
    assert_eq!(shown(&driver).len(), 1, "the new one is up");
    assert!(!drawn_menu::has_helper_request(&driver.session().shared));
    assert_eq!(
        LIVE_REQUESTS.load(Ordering::SeqCst),
        live,
        "nothing keeps it"
    );
    assert!(log.borrow().is_empty());
    tap(&mut driver, VK_ESCAPE);
    assert!(shown(&driver).is_empty());
    assert!(driver.take_error().is_none());
}

// ---------------------------------------------------------------------------
// Web views
// ---------------------------------------------------------------------------

/// A page has the keyboard focus, which another process holds. The menu
/// gets the keys all the same, and gives the focus back to the page; the
/// view, or its window, may go while the menu is open.
#[test]
fn a_menu_over_a_page_with_the_focus() {
    use super::tests_web_view::{file_url, pages, runtime, WAIT};
    let _serial = serial();
    if !runtime() {
        return;
    }
    let dir = pages();
    let url = file_url(&dir, "a.html");
    let log = Log::default();
    let with_page = signal(true);
    let l = log.clone();
    let mut driver = start(
        App::new().quit_on_last_window_closed(false).window(
            Window::new("Page", move || {
                let (l, url) = (l.clone(), url.clone());
                Column::new()
                    .child(
                        Surface::new()
                            .padding(8.0)
                            .child(Text::new("row"))
                            .context_menu(move || {
                                let l = l.clone();
                                Menu::new("")
                                    .item(MenuItem::new("Open", move || {
                                        l.borrow_mut().push("open".into())
                                    }))
                                    .item(MenuItem::new("Other", || {}))
                            }),
                    )
                    .child(TextInput::new().a11y_label("Name"))
                    .child(Dyn::new(move || {
                        let url = url.clone();
                        if with_page.get() {
                            WebView::new(move || url.clone()).into()
                        } else {
                            Text::new("no page").into()
                        }
                    }))
                    .into()
            })
            .size(480.0, 360.0),
        ),
    );
    let view = nth(&driver, WidgetKind::WebView, 0);
    driver.wait_for_web_page(view, WAIT).unwrap();
    to_front(&mut driver);
    let field = "document.getElementById('field')";
    let borrowed = |d: &Win32TestDriver| drawn_menu::borrows_focus(&d.session().shared);
    let open_over_page = |driver: &mut Win32TestDriver| {
        driver.perform(view, NativeAction::Focus);
        driver.pump(Duration::from_millis(300));
        driver
            .evaluate_js(view, &format!("{field}.focus(), 'ok'"), WAIT)
            .unwrap();
        driver.run_for(Duration::from_millis(300));
        assert_eq!(driver.focused(), Some(view));
        driver.take_events();
        open_menu(driver);
        assert!(borrowed(driver), "the menu has the page's focus");
        let events = driver.take_events();
        let moved = |e: &Event| matches!(e, Event::FocusChanged { .. });
        assert!(!events.iter().any(moved), "the app is not told: {events:?}");
    };

    open_over_page(&mut driver);
    tap(&mut driver, VK_DOWN);
    tap(&mut driver, VK_RETURN);
    assert_eq!(*log.borrow(), ["open"]);
    driver.run_for(Duration::from_millis(300));
    assert_eq!(driver.focused(), Some(view));
    let focus_events = driver
        .take_events()
        .iter()
        .filter(|e| matches!(e, Event::FocusChanged { .. }))
        .count();
    assert_eq!(focus_events, 0, "the app hears of no focus change");
    driver.type_text("hi").unwrap();
    let typed = (0..60).any(|_| {
        driver.run_for(Duration::from_millis(50));
        let value = driver.evaluate_js(view, &format!("{field}.value"), WAIT);
        value.is_ok_and(|v| v == "\"hi\"")
    });
    assert!(typed, "the keys go to the page's field again");

    // A press in the page dismisses the menu, whether the page had the
    // focus or not: only the page's own process sees it.
    for had_focus in [true, false] {
        if had_focus {
            open_over_page(&mut driver);
        } else {
            focus(&mut driver, WidgetKind::TextInput);
            open_menu(&mut driver);
            assert!(!borrowed(&driver));
        }
        driver.take_events();
        let page = area_of(driver.hwnd(view).unwrap());
        move_to(&mut driver, (page.right() - 20, page.bottom() - 20));
        left(&mut driver, true);
        left(&mut driver, false);
        let what = format!("the menu closes (the page had the focus: {had_focus})");
        until(&mut driver, &what, |d| shown(d).is_empty());
        assert_eq!(closed_events(&mut driver), 1, "{had_focus}");
    }

    // The view goes while the menu is open.
    open_over_page(&mut driver);
    driver.core().handle().setter(&with_page).set(false);
    driver.run_for(SETTLE);
    assert_eq!(shown(&driver).len(), 1, "the row is still there");
    tap(&mut driver, VK_DOWN);
    tap(&mut driver, VK_RETURN);
    assert_eq!(*log.borrow(), ["open", "open"]);
    let window = driver.window_hwnd(W).unwrap();
    // SAFETY: a plain query.
    assert_eq!(unsafe { GetActiveWindow() }, window);
    assert!(driver.take_error().is_none());

    // The window goes.
    driver.core().handle().setter(&with_page).set(true);
    driver.run_for(SETTLE);
    let view = nth(&driver, WidgetKind::WebView, 0);
    driver.wait_for_web_page(view, WAIT).unwrap();
    driver.perform(view, NativeAction::Focus);
    driver.pump(Duration::from_millis(300));
    open_menu(&mut driver);
    driver.request_window_close(W).unwrap();
    driver.run_for(SETTLE);
    assert!(shown(&driver).is_empty() && driver.windows().is_empty());
    assert!(driver.take_error().is_none());
}

// ---------------------------------------------------------------------------
// Leaks
// ---------------------------------------------------------------------------

/// A thousand menus, each with a submenu, leave no window, GDI object or
/// hook behind. (A timer goes with its window, and a hook is a USER
/// object.)
#[test]
fn a_thousand_menus_leave_nothing_behind() {
    use windows::Win32::System::Threading::GetCurrentProcess;
    use windows::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, WM_CONTEXTMENU, WM_KEYDOWN};
    unsafe extern "system" fn count(_: HWND, data: LPARAM) -> windows::core::BOOL {
        // SAFETY: the counter passed below, alive for the call.
        unsafe { *(data.0 as *mut usize) += 1 };
        true.into()
    }
    let _serial = serial();
    let (mut driver, log) = launch();
    let used = || {
        let mut windows = 0usize;
        // SAFETY: plain queries; the counter outlives the call.
        unsafe {
            let process = GetCurrentProcess();
            let _ = EnumThreadWindows(
                windows::Win32::System::Threading::GetCurrentThreadId(),
                Some(count),
                LPARAM(&raw mut windows as isize),
            );
            (
                windows as i64,
                i64::from(GetGuiResources(process, GDI)),
                i64::from(GetGuiResources(process, USER)),
            )
        }
    };
    let hwnd = row(&driver);
    let point = in_row(&driver);
    // Until `n` levels are open, one message at a time: waiting for an idle
    // queue would take minutes for a thousand menus.
    let levels = |driver: &mut Win32TestDriver, n: usize| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while shown(driver).len() != n {
            assert!(Instant::now() < deadline, "never {n} levels");
            driver.pump(Duration::ZERO);
        }
    };
    let mut open_and_close = |times: usize| {
        for _ in 0..times {
            // Queued like the user's own, and taken by the same loop: Down
            // three times is More, Right opens it, Escape twice closes both.
            let post = |msg, w: usize, l| {
                // SAFETY: a post to a live window of this thread.
                unsafe { PostMessageW(Some(hwnd), msg, WPARAM(w), l) }.unwrap();
            };
            post(WM_CONTEXTMENU, hwnd.0 as usize, point);
            levels(&mut driver, 1);
            for vk in [VK_DOWN, VK_DOWN, VK_DOWN, VK_RIGHT] {
                post(WM_KEYDOWN, vk.0.into(), LPARAM(1));
            }
            levels(&mut driver, 2);
            for vk in [VK_ESCAPE, VK_ESCAPE] {
                post(WM_KEYDOWN, vk.0.into(), LPARAM(1));
            }
            levels(&mut driver, 0);
        }
        driver.run_for(Duration::from_millis(50));
        driver.take_events();
    };
    // What the first ones cache (fonts, the UI Automation library) stays.
    open_and_close(20);
    let before = used();
    open_and_close(1000);
    let after = used();
    assert!(
        after.0 <= before.0 && after.1 - before.1 <= 10 && after.2 - before.2 <= 10,
        "windows, GDI and USER objects: {before:?}, then {after:?}"
    );
    assert!(log.borrow().is_empty());
}

/// Windows, GDI and USER objects of this process and thread, and the hooks
/// and timers the menus hold.
pub(super) fn in_use() -> [i64; 5] {
    use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThreadId};
    use windows::Win32::UI::WindowsAndMessaging::EnumThreadWindows;
    unsafe extern "system" fn count(_: HWND, data: LPARAM) -> windows::core::BOOL {
        // SAFETY: the counter passed below, alive for the call.
        unsafe { *(data.0 as *mut usize) += 1 };
        true.into()
    }
    let mut windows = 0usize;
    // SAFETY: plain queries; the counter outlives the call.
    let (gdi, user) = unsafe {
        let _ = EnumThreadWindows(
            GetCurrentThreadId(),
            Some(count),
            LPARAM(&raw mut windows as isize),
        );
        let process = GetCurrentProcess();
        (
            GetGuiResources(process, GDI),
            GetGuiResources(process, USER),
        )
    };
    let (hooks, timers) = drawn_menu::hooks_and_timers();
    [
        windows as i64,
        gdi.into(),
        user.into(),
        hooks as i64,
        timers as i64,
    ]
}

thread_local! {
    static SECOND_ROW: Cell<Option<Signal<bool>>> = const { Cell::new(None) };
}

/// A second window with a row whose menu has one item, while `with_row`.
fn second_window(with_row: Signal<bool>) -> Window {
    Window::new("Second", move || {
        Column::new()
            .padding(12.0)
            .child(Dyn::new(move || {
                if with_row.get() {
                    Surface::new()
                        .padding(8.0)
                        .child(Text::new("second row"))
                        .context_menu(|| Menu::new("").item(MenuItem::new("Open", || {})))
                        .into()
                } else {
                    Text::new("no row").into()
                }
            }))
            .into()
    })
    .size(260.0, 160.0)
}

/// Review round 1: each way a menu ends, many times over, leaves nothing
/// behind: no window, GDI or USER object, hook or timer. Each way is
/// warmed up first (what the first ones cache, fonts and the like,
/// stays), then measured on its own. Nothing may grow: a leak of one
/// object a menu shows in a hundred menus as a hundred.
#[test]
fn every_way_a_menu_ends_leaves_nothing_behind() {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GA_ROOT, WM_CLOSE, WM_CONTEXTMENU, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    };
    let _serial = serial();
    let (log, ask) = (Log::default(), signal(false));
    let with_row = signal(true);
    SECOND_ROW.with(|r| r.set(Some(with_row)));
    let app = asking_app(log.clone(), ask).window(second_window(with_row));
    let mut driver = start(app);
    to_front(&mut driver);
    let main = driver.window_hwnd(W).unwrap();
    let post = |to: HWND, msg: u32, w: usize, l: LPARAM| {
        // SAFETY: a post to a window of this thread; one gone refuses it.
        let _ = unsafe { PostMessageW(Some(to), msg, WPARAM(w), l) };
    };
    let key = |to: HWND, vk: VIRTUAL_KEY| post(to, WM_KEYDOWN, vk.0.into(), LPARAM(1));
    let levels = |driver: &mut Win32TestDriver, n: usize| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while shown(driver).len() != n {
            assert!(Instant::now() < deadline, "never {n} levels");
            driver.pump(Duration::ZERO);
        }
    };
    let open_on = |driver: &mut Win32TestDriver, row: HWND| {
        let at = area_of(row);
        let point = LPARAM(((at.y as isize + 6) << 16) | (at.x as isize + 6));
        post(row, WM_CONTEXTMENU, row.0 as usize, point);
        levels(driver, 1);
    };
    let first_row = row(&driver);
    let popup = |driver: &Win32TestDriver| HWND(shown(driver)[0].popup as *mut _);

    type Way<'a> = (
        &'static str,
        usize,
        Box<dyn FnMut(&mut Win32TestDriver) + 'a>,
    );
    let ways: Vec<Way> = vec![
        (
            "a choice",
            100,
            Box::new(|d| {
                open_on(d, first_row);
                key(main, VK_DOWN);
                key(main, VK_RETURN);
                levels(d, 0);
            }),
        ),
        (
            "Escape, from a submenu",
            100,
            Box::new(|d| {
                open_on(d, first_row);
                for vk in [VK_DOWN, VK_DOWN, VK_DOWN, VK_RIGHT] {
                    key(main, vk);
                }
                levels(d, 2);
                key(main, VK_ESCAPE);
                key(main, VK_ESCAPE);
                levels(d, 0);
            }),
        ),
        (
            "a press outside",
            100,
            Box::new(|d| {
                open_on(d, first_row);
                // At the window's left edge, where the menu is not.
                post(main, WM_LBUTTONDOWN, 1, LPARAM((60 << 16) | 2));
                post(main, WM_LBUTTONUP, 0, LPARAM((60 << 16) | 2));
                levels(d, 0);
            }),
        ),
        (
            "a new request in its place",
            100,
            Box::new(|d| {
                open_on(d, first_row);
                let first = popup(d);
                let at = area_of(first_row);
                let point = LPARAM(((at.y as isize + 8) << 16) | (at.x as isize + 8));
                post(first_row, WM_CONTEXTMENU, first_row.0 as usize, point);
                let deadline = Instant::now() + Duration::from_secs(5);
                while shown(d).first().is_none_or(|l| l.popup == first.0 as isize) {
                    assert!(Instant::now() < deadline, "never replaced");
                    d.pump(Duration::ZERO);
                }
                key(main, VK_ESCAPE);
                levels(d, 0);
            }),
        ),
        (
            "UI Automation's Invoke",
            100,
            Box::new(|d| {
                open_on(d, first_row);
                // What the row element's Invoke posts.
                let press = super::drawn_menu::Act::Press.packed(0);
                post(
                    popup(d),
                    super::drawn_menu_uia::act_message(),
                    press,
                    LPARAM(0),
                );
                levels(d, 0);
            }),
        ),
        (
            "its widget removed",
            100,
            Box::new(|d| {
                d.core().handle().setter(&with_row).set(true);
                d.pump(SETTLE);
                let second = d.hwnd(nth(d, WidgetKind::Surface, 1)).unwrap();
                open_on(d, second);
                d.core().handle().setter(&with_row).set(false);
                levels(d, 0);
            }),
        ),
        (
            "an alert",
            30,
            Box::new(|d| {
                // A setter's value arrives with the next pump: before the
                // menu opens, so the click finds it.
                d.core().handle().setter(&ask).set(true);
                d.pump(SETTLE);
                open_on(d, first_row);
                // Shown, not answered at once: a driver answers an alert
                // nobody holds before it is on the screen.
                d.hold_next_alert();
                d.perform(nth(d, WidgetKind::Button, 0), NativeAction::Click);
                until(d, "the alert closes the menu", |d| shown(d).is_empty());
                until(d, "the alert is up", |d| {
                    super::tests_drawn_alerts::drawn(d).is_some()
                });
                d.respond_to_next_alert(Some(0));
                until(d, "the alert is gone", |d| {
                    super::tests_drawn_alerts::drawn(d).is_none()
                });
                d.core().handle().setter(&ask).set(false);
                d.pump(SETTLE);
            }),
        ),
        (
            "its window closed (opened anew each time)",
            30,
            Box::new(|d| {
                // The way before leaves the row out.
                d.core().handle().setter(&with_row).set(true);
                d.pump(SETTLE);
                let windows = d.windows().len();
                let handle = d.core().handle();
                let opening = std::thread::spawn(move || {
                    // Signals stay on the UI thread: it finds this one there.
                    handle.run_on_ui(|| {
                        let with_row = SECOND_ROW.with(|r| r.get()).expect("set");
                        aluminium_core::runtime::open_window(second_window(with_row));
                    })
                });
                super::tests::pump_until_joined(d, opening).unwrap();
                until(d, "another window", |d| d.windows().len() == windows + 1);
                let second = d.window_hwnd(*d.windows().last().unwrap()).unwrap();
                let rows: Vec<_> = d
                    .widgets()
                    .into_iter()
                    .filter(|id| {
                        d.snapshot(*id)
                            .is_some_and(|s| s.kind == WidgetKind::Surface)
                    })
                    .collect();
                let row = d.hwnd(*rows.last().unwrap()).unwrap();
                // SAFETY: plain query.
                let top = unsafe { GetAncestor(row, GA_ROOT) };
                assert_eq!(top, second, "the new window's row");
                open_on(d, row);
                post(second, WM_CLOSE, 0, LPARAM(0));
                levels(d, 0);
                until(d, "it closed", |d| d.windows().len() == windows);
            }),
        ),
    ];
    let mut report = Vec::new();
    for (what, times, mut way) in ways {
        for _ in 0..10 {
            way(&mut driver);
        }
        driver.run_for(Duration::from_millis(50));
        let before = in_use();
        for _ in 0..times {
            way(&mut driver);
        }
        driver.run_for(Duration::from_millis(50));
        driver.take_events();
        let after = in_use();
        let grew: Vec<i64> = after.iter().zip(before).map(|(a, b)| a - b).collect();
        eprintln!("{what} x{times}: windows, GDI, USER, hooks, timers {before:?} -> {after:?}");
        report.push((what, grew));
    }
    for (what, grew) in &report {
        assert!(
            grew.iter().all(|g| *g <= 0),
            "{what} left {grew:?} (windows, GDI, USER, hooks, timers); all: {report:?}"
        );
    }
    assert_eq!(in_use()[3..], [0, 0], "no hook or timer with no menu open");
    assert!(driver.take_error().is_none());
}

use windows::Win32::System::Threading::GetGuiResources;
const GDI: windows::Win32::System::Threading::GET_GUI_RESOURCES_FLAGS =
    windows::Win32::System::Threading::GR_GDIOBJECTS;
const USER: windows::Win32::System::Threading::GET_GUI_RESOURCES_FLAGS =
    windows::Win32::System::Threading::GR_USEROBJECTS;
