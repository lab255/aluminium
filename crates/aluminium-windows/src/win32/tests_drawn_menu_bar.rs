//! Native tests for the drawn menu bar (`drawn_menu_bar.rs`, W6-M1 part 2),
//! with real input as in `tests_drawn_menus.rs`, whose helpers they share.
//!
//! Written before the bar, as the coordinator allowed while #127 is in
//! review: the module is registered in `mod.rs` with the implementation.
//! It needs from `drawn_menu_bar.rs`:
//! * `strip(&Shared, WindowId) -> Option<HWND>`: the strip's window;
//! * `titles(&Shared, WindowId) -> Vec<(String, Area)>`: the titles shown,
//!   "…" included, each with its area on the screen;
//! * `highlighted(&Shared, WindowId) -> Option<String>`: the title the
//!   keyboard is on, with or without its menu open;
//!
//! and `tests_drawn_menus.rs`'s helpers below (with `key_event`, `spot` and
//! `post_alt`) made `pub(super)`.

use std::cell::RefCell;
use std::rc::Rc;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{MenuPresentation, WidgetKind, WindowId};

use super::drawn_menu_bar;
use super::driver::Win32TestDriver;
use super::tests::{nth, serial, start, SETTLE};
use super::tests_drawn_menus::{
    area_of, centre, classes, focus, left, letter, move_to, shown, tap, to_front, until, Rescue,
};

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_F10, VK_LBUTTON, VK_LEFT, VK_MENU, VK_RETURN, VK_RIGHT,
    VK_SHIFT, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetMenu, SendMessageW, SetWindowPos, MINMAXINFO, SC_KEYMENU, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOZORDER, WM_GETMINMAXINFO, WM_SYSCOMMAND,
};

type Log = Rc<RefCell<Vec<String>>>;

const W: WindowId = WindowId(1);
const DRAWN: &str = "AluminiumMenu";
const NATIVE: &str = "#32768";

// ---------------------------------------------------------------------------
// The app
// ---------------------------------------------------------------------------

fn say(log: &Log, what: &'static str) -> impl Fn() + 'static {
    let log = log.clone();
    move || log.borrow_mut().push(what.into())
}

/// A bar of four menus (File, Edit, View, Help), the last of which may be
/// asked for `Native`; under it the command bar, and a text field.
fn bar(log: &Log, of_bar: MenuPresentation, of_help: MenuPresentation) -> MenuBar {
    MenuBar::new()
        .presentation(of_bar)
        .menu(
            Menu::new("File")
                .item(MenuItem::new("New", say(log, "new")))
                .item(MenuItem::new("Open", say(log, "open"))),
        )
        .menu(Menu::new("Edit").item(MenuItem::new("Undo", say(log, "undo"))))
        .menu(Menu::new("View").item(MenuItem::new("Zoom", say(log, "zoom"))))
        .menu(
            Menu::new("Help")
                .item(MenuItem::new("About", say(log, "about")))
                .presentation(of_help),
        )
}

fn app(log: &Log, of_bar: MenuPresentation, of_help: MenuPresentation) -> App {
    let l = log.clone();
    App::new()
        .menu_bar(move || bar(&l, of_bar, of_help))
        .window(window(true))
}

/// The window, with or without a toolbar.
fn window(toolbar: bool) -> Window {
    let window = Window::new("Bar", || {
        Column::new()
            .padding(12.0)
            .child(Text::new("content"))
            .child(TextInput::new().a11y_label("Name"))
            .into()
    })
    .size(480.0, 260.0);
    if toolbar {
        window.toolbar(|| Toolbar::new().item(ToolbarItem::button("Add").icon(Icon::Add)))
    } else {
        window
    }
}

pub(super) fn launch(
    of_bar: MenuPresentation,
    of_help: MenuPresentation,
) -> (Win32TestDriver, Log) {
    let log = Log::default();
    let mut driver = start(app(&log, of_bar, of_help));
    to_front(&mut driver);
    (driver, log)
}

fn titles(driver: &Win32TestDriver) -> Vec<String> {
    let shared = &driver.session().shared;
    drawn_menu_bar::titles(shared, W)
        .into_iter()
        .map(|(t, _)| t)
        .collect()
}

#[track_caller]
fn title_at(driver: &Win32TestDriver, title: &str) -> (i32, i32) {
    let shared = &driver.session().shared;
    let all = drawn_menu_bar::titles(shared, W);
    let (_, area) = all.iter().find(|(t, _)| t == title).expect("a title");
    centre(*area)
}

fn highlighted(driver: &Win32TestDriver) -> Option<String> {
    drawn_menu_bar::highlighted(&driver.session().shared, W)
}

pub(super) fn strip(driver: &Win32TestDriver) -> Option<HWND> {
    drawn_menu_bar::strip(&driver.session().shared, W)
}

fn click(driver: &mut Win32TestDriver, at: (i32, i32)) {
    move_to(driver, at);
    left(driver, true);
    left(driver, false);
}

/// The client area below the bars, in pixels.
fn content_size(driver: &Win32TestDriver) -> (i32, i32) {
    let hwnd = driver.window_hwnd(W).unwrap();
    let mut r = RECT::default();
    // SAFETY: a live window, a valid out pointer.
    unsafe { GetClientRect(hwnd, &mut r) }.unwrap();
    let shell = driver.session().shared.shell_state();
    let top = super::command_bar::content_top_px(&shell, W);
    (r.right - r.left, r.bottom - r.top - top)
}

/// The window's minimum tracking width.
fn min_width(driver: &Win32TestDriver) -> i32 {
    let hwnd = driver.window_hwnd(W).unwrap();
    let mut info = MINMAXINFO::default();
    // SAFETY: a sent message to a window of this thread, with a valid struct.
    unsafe {
        SendMessageW(
            hwnd,
            WM_GETMINMAXINFO,
            Some(WPARAM(0)),
            Some(LPARAM(&mut info as *mut _ as isize)),
        );
    }
    info.ptMinTrackSize.x
}

fn set_width(driver: &mut Win32TestDriver, width: i32) {
    let hwnd = driver.window_hwnd(W).unwrap();
    let r = super::tests::screen_rect(hwnd);
    // SAFETY: a plain call on a live window of this thread.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            width,
            r.bottom - r.top,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    driver.run_for(SETTLE);
}

// ---------------------------------------------------------------------------
// Drawn or native
// ---------------------------------------------------------------------------

/// `Auto` draws the strip: the window has no `HMENU`, and a press on a
/// title opens a drawn menu under it.
#[test]
fn auto_draws_the_bar_and_its_menus() {
    let _serial = serial();
    let (mut driver, log) = launch(MenuPresentation::Auto, MenuPresentation::Auto);
    let hwnd = driver.window_hwnd(W).unwrap();
    // SAFETY: a plain query.
    assert!(unsafe { GetMenu(hwnd) }.is_invalid(), "no native bar");
    assert!(strip(&driver).is_some());
    assert_eq!(titles(&driver), ["File", "Edit", "View", "Help"]);
    let file = title_at(&driver, "File");
    click(&mut driver, file);
    until(&mut driver, "File opens", |d| shown(d).len() == 1);
    assert_eq!(classes(), [DRAWN]);
    assert!(shown(&driver)[0].area.y >= file.1, "under its title");
    tap(&mut driver, VK_DOWN);
    tap(&mut driver, VK_RETURN);
    assert_eq!(*log.borrow(), ["new"]);
    assert!(driver.take_error().is_none());
}

/// Decision 2: a native bar keeps every one of its menus native, also one
/// that asks for `Drawn`.
#[test]
fn a_native_bar_keeps_all_its_menus_native() {
    let _serial = serial();
    let (mut driver, log) = launch(MenuPresentation::Native, MenuPresentation::Drawn);
    let _rescue = Rescue::start(&driver);
    let hwnd = driver.window_hwnd(W).unwrap();
    // SAFETY: a plain query.
    assert!(!unsafe { GetMenu(hwnd) }.is_invalid(), "a native bar");
    assert!(strip(&driver).is_none());
    for (key, chosen) in [('f', "new"), ('h', "about")] {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let s = seen.clone();
        super::driver_menus::before_next_menu_answer(move || *s.lock().unwrap() = classes());
        super::driver_menus::answer_context_menu(Some(vec![match key {
            'f' => "New".into(),
            _ => "About".into(),
        }]));
        super::tests_drawn_menus::post_alt(&driver, key);
        driver.pump(SETTLE * 2);
        assert_eq!(*seen.lock().unwrap(), [NATIVE], "{key}");
        assert_eq!(log.borrow().last().map(String::as_str), Some(chosen));
    }
    assert!(driver.take_error().is_none());
}

/// Decision 2, the other way: a drawn bar opens a menu that asks for
/// `Native` as a native popup under its drawn title, and Left or the
/// pointer moves from it to a drawn neighbour.
#[test]
fn a_drawn_bar_opens_a_native_menu_under_its_title() {
    let _serial = serial();
    let (mut driver, _log) = launch(MenuPresentation::Drawn, MenuPresentation::Native);
    let _rescue = Rescue::start(&driver);
    let help = title_at(&driver, "Help");
    let view = title_at(&driver, "View");
    click(&mut driver, help);
    until(&mut driver, "Help opens natively", |_| {
        classes() == [NATIVE]
    });
    let popup = area_of(super::driver_menus::popup_menus()[0]);
    assert!(popup.y >= help.1, "under its title: {popup:?}");
    // The release of the press that opened it, on its title, leaves it up.
    driver.run_for(SETTLE);
    assert_eq!(classes(), [NATIVE], "still up after the release");
    tap(&mut driver, VK_LEFT);
    until(&mut driver, "View opens drawn", |d| {
        classes() == [DRAWN] && shown(d).len() == 1
    });
    assert_eq!(highlighted(&driver).as_deref(), Some("View"));
    // And back with the pointer (which is on Help still, from the click:
    // it moves within it).
    move_to(&mut driver, (help.0 + 3, help.1));
    until(&mut driver, "Help again", |_| classes() == [NATIVE]);
    move_to(&mut driver, view);
    until(&mut driver, "View again", |_| classes() == [DRAWN]);
    tap(&mut driver, VK_ESCAPE);
    tap(&mut driver, VK_ESCAPE);
    assert!(classes().is_empty());
    assert!(
        !super::drawn_menu_bar::native_hook_installed(),
        "the native popup's hook went with it"
    );
    assert!(driver.take_error().is_none());
}

/// Review round 1, major 3: a menu that asks for `Native` in a drawn bar
/// is native at every width. On the strip, and in "…" once the window is
/// too narrow for it, Alt+H opens Help as an `HMENU`, as does opening its
/// row in "…" with the pointer.
#[test]
fn a_native_menu_stays_native_in_more() {
    let _serial = serial();
    let log = Log::default();
    let l = log.clone();
    let mut driver = start(
        App::new()
            .menu_bar(move || {
                ["Arrangements and Layout", "Configuration", "Development"]
                    .iter()
                    .fold(
                        MenuBar::new().presentation(MenuPresentation::Drawn),
                        |bar, t| bar.menu(Menu::new(*t).item(MenuItem::new("Item", say(&l, t)))),
                    )
                    .menu(
                        Menu::new("Help")
                            .item(MenuItem::new("About", say(&l, "about")))
                            .presentation(MenuPresentation::Native),
                    )
            })
            .window(
                Window::new("Bar", || {
                    Column::new()
                        .child(TextInput::new().a11y_label("Name"))
                        .into()
                })
                .size(720.0, 260.0),
            ),
    );
    to_front(&mut driver);
    let _rescue = Rescue::start(&driver);
    focus(&mut driver, WidgetKind::TextInput);
    // Escape closes the popup, its title still highlighted; a second
    // leaves bar mode.
    let close_all = |driver: &mut Win32TestDriver, after: &str| {
        tap(driver, VK_ESCAPE);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !(classes().is_empty() && highlighted(driver).is_some()) {
            assert!(
                std::time::Instant::now() < deadline,
                "never: Escape closes {after}; popups {:?}, highlighted {:?}, keys down {:?}, \
                 {}",
                classes(),
                highlighted(driver),
                keys_down(),
                foreground()
            );
            driver.run_for(std::time::Duration::from_millis(5));
        }
        tap(driver, VK_ESCAPE);
        until(driver, &format!("out of bar mode after {after}"), |d| {
            classes().is_empty() && highlighted(d).is_none()
        });
    };
    assert!(
        titles(&driver).contains(&"Help".to_string()),
        "on the strip"
    );
    key_alt(&mut driver, 'h');
    until(&mut driver, "Help natively on the strip", |_| {
        classes() == [NATIVE]
    });
    close_all(&mut driver, "Help on the strip");

    set_width(&mut driver, 40);
    assert_eq!(titles(&driver), ["…"], "every title in \"…\"");
    key_alt(&mut driver, 'h');
    until(&mut driver, "Help natively from \"…\"", |_| {
        classes() == [NATIVE]
    });
    let popup = area_of(super::driver_menus::popup_menus()[0]);
    let more = area_of(strip(&driver).unwrap());
    assert!(popup.y >= more.y + more.h, "under the strip: {popup:?}");
    close_all(&mut driver, "Help from Alt+H in \"…\"");

    // "…" itself is drawn; Help's row in it opens Help natively, on the
    // release: a native menu loop started under the held button would
    // wait for its release as a drag, and ignore the keyboard.
    let more = title_at(&driver, "…");
    click(&mut driver, more);
    until(&mut driver, "\"…\" opens drawn", |_| classes() == [DRAWN]);
    let help = super::tests_drawn_menus::spot(&driver, 0, "Help");
    move_to(&mut driver, help);
    left(&mut driver, true);
    driver.run_for(SETTLE);
    assert_eq!(classes(), [DRAWN], "not under the held button");
    left(&mut driver, false);
    until(&mut driver, "Help natively from its row", |_| {
        classes() == [NATIVE]
    });
    close_all(&mut driver, "Help from its row");
    assert!(log.borrow().is_empty());
    assert!(driver.take_error().is_none());
}

/// Which window has the keyboard, for a test whose keys went nowhere: its
/// class, whether this thread's, and whether the native popup's loop waits
/// to be woken.
fn foreground() -> String {
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId,
    };
    // SAFETY: plain queries.
    unsafe {
        let fg = GetForegroundWindow();
        let mut name = [0u16; 64];
        let n = GetClassNameW(fg, &mut name);
        let ours = GetWindowThreadProcessId(fg, None) == GetCurrentThreadId();
        // The thread's own view of the left button, as a menu loop sees it.
        let left = windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(VK_LBUTTON.0 as i32);
        format!(
            "foreground {:?} (ours: {ours}), native idle {:?}, left button for this thread {left:#x}",
            String::from_utf16_lossy(&name[..n.max(0) as usize]),
            super::drawn_menu_bar::native_idle_popup()
        )
    }
}

/// The keys and buttons a failing test may have left down.
fn keys_down() -> Vec<&'static str> {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    [
        (VK_MENU, "Alt"),
        (VK_SHIFT, "Shift"),
        (VK_CONTROL, "Ctrl"),
        (VK_ESCAPE, "Escape"),
        (VK_F10, "F10"),
        (VK_LBUTTON, "left button"),
    ]
    .into_iter()
    // SAFETY: a plain query.
    .filter(|(k, _)| unsafe { GetAsyncKeyState(k.0 as i32) } as u16 & 0x8000 != 0)
    .map(|(_, name)| name)
    .collect()
}

/// Review round 2, major 1: one stroke from a native menu to a drawn one.
/// The button goes down on Help (native), the pointer drags across to
/// View (drawn), whose menu opens under the held button, and the button
/// comes up on Zoom: it runs, once.
#[test]
fn a_press_dragged_from_a_native_menu_chooses_from_the_drawn_one() {
    let _serial = serial();
    let (mut driver, log) = launch(MenuPresentation::Drawn, MenuPresentation::Native);
    let _rescue = Rescue::start(&driver);
    let (help, view) = (title_at(&driver, "Help"), title_at(&driver, "View"));
    move_to(&mut driver, help);
    left(&mut driver, true);
    until(&mut driver, "Help opens natively on the press", |_| {
        classes() == [NATIVE]
    });
    move_to(&mut driver, view);
    until(&mut driver, "View opens drawn under the held button", |d| {
        classes() == [DRAWN]
            && shown(d)
                .first()
                .is_some_and(|m| m.rows.iter().any(|r| r.0 == "Zoom"))
    });
    let zoom = super::tests_drawn_menus::spot(&driver, 0, "Zoom");
    move_to(&mut driver, zoom);
    left(&mut driver, false);
    driver.run_for(SETTLE);
    assert_eq!(*log.borrow(), ["zoom"], "chosen, once");
    assert!(classes().is_empty());
    assert!(driver.take_error().is_none());
}

/// The title two menus share: longer than the narrowest window, so that
/// neither fits on the strip there.
const TOOLS: &str = "Tools for Arrangements and Layout";

/// A drawn bar whose two menus share the title [`TOOLS`], the first `first`
/// and the second native, in a window too narrow for any title: both are
/// rows of "…".
fn tools_in_more(first: MenuPresentation) -> (Win32TestDriver, Log) {
    let log = Log::default();
    let l = log.clone();
    let mut driver = start(
        App::new()
            .menu_bar(move || {
                MenuBar::new()
                    .presentation(MenuPresentation::Drawn)
                    .menu(
                        Menu::new(TOOLS)
                            .item(MenuItem::new("First tool", say(&l, "first")))
                            .presentation(first),
                    )
                    .menu(
                        Menu::new(TOOLS)
                            .item(MenuItem::new("Second tool", say(&l, "second")))
                            .presentation(MenuPresentation::Native),
                    )
            })
            .window(window(false)),
    );
    to_front(&mut driver);
    set_width(&mut driver, 40);
    assert_eq!(titles(&driver), ["…"], "both in \"…\"");
    (driver, log)
}

/// The centre of the `nth` row titled `title` in level `level`.
fn nth_spot(driver: &Win32TestDriver, level: usize, title: &str, nth: usize) -> (i32, i32) {
    let levels = shown(driver);
    let rows = &levels.get(level).expect("a level").rows;
    let (_, area) = rows
        .iter()
        .filter(|(t, _)| t == title)
        .nth(nth)
        .expect("a row");
    centre(*area)
}

/// Choose the first item of the open native popup by the keyboard.
fn choose_first_natively(driver: &mut Win32TestDriver) {
    tap(driver, VK_DOWN);
    tap(driver, VK_RETURN);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !classes().is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "never: the native popup goes; popups {:?}, keys down {:?}, {}",
            classes(),
            keys_down(),
            foreground()
        );
        driver.run_for(std::time::Duration::from_millis(5));
    }
    driver.run_for(SETTLE);
}

/// Review round 2, major 2: a row of "…" opens its own menu, not the
/// first one with its title. Two native "Tools": the second row's runs
/// the second's command. A drawn "Tools" then a native one: the first row
/// opens drawn, with the drawn one's items, and the second natively.
#[test]
fn a_row_of_more_opens_its_own_menu_whatever_its_title() {
    let _serial = serial();
    {
        let (mut driver, log) = tools_in_more(MenuPresentation::Native);
        let _rescue = Rescue::start(&driver);
        let more = title_at(&driver, "…");
        click(&mut driver, more);
        until(&mut driver, "\"…\" opens", |_| classes() == [DRAWN]);
        let second = nth_spot(&driver, 0, TOOLS, 1);
        click(&mut driver, second);
        until(&mut driver, "the second Tools opens natively", |_| {
            classes() == [NATIVE]
        });
        choose_first_natively(&mut driver);
        assert_eq!(*log.borrow(), ["second"], "the second's command");
        assert!(driver.take_error().is_none());
    }
    {
        let (mut driver, log) = tools_in_more(MenuPresentation::Drawn);
        let _rescue = Rescue::start(&driver);
        let more = title_at(&driver, "…");
        click(&mut driver, more);
        until(&mut driver, "\"…\" opens", |_| classes() == [DRAWN]);
        let first = nth_spot(&driver, 0, TOOLS, 0);
        click(&mut driver, first);
        until(&mut driver, "the first Tools opens drawn", |d| {
            classes() == [DRAWN, DRAWN]
                && shown(d)
                    .get(1)
                    .is_some_and(|m| m.rows.iter().any(|r| r.0 == "First tool"))
        });
        let second = nth_spot(&driver, 0, TOOLS, 1);
        click(&mut driver, second);
        until(&mut driver, "the second Tools opens natively", |_| {
            classes() == [NATIVE]
        });
        choose_first_natively(&mut driver);
        assert_eq!(*log.borrow(), ["second"]);
        assert!(driver.take_error().is_none());
    }
}

// ---------------------------------------------------------------------------
// Size and place
// ---------------------------------------------------------------------------

/// The strip is above the command bar, and both above the content.
#[test]
fn the_command_bar_is_below_the_strip() {
    let _serial = serial();
    let (driver, _log) = launch(MenuPresentation::Auto, MenuPresentation::Auto);
    let strip = area_of(strip(&driver).unwrap());
    let add = super::command_bar::slot_screen_centre(
        &driver.session().shared,
        W,
        crate::command_bar_logic::Slot::Item(0),
    )
    .unwrap();
    assert!(add.y > strip.y + strip.h, "{add:?} under {strip:?}");
    let field = area_of(driver.hwnd(nth(&driver, WidgetKind::TextInput, 0)).unwrap());
    assert!(field.y > add.y);
}

/// Decision 1: one row whatever the width; titles that do not fit go into
/// "…", in order, and Alt and the letter of one of them opens it there.
/// The bar never raises the window's minimum width: at the narrowest the
/// window goes, only "…" is left. (The first title is longer than the
/// narrowest window, so that none fits there.)
#[test]
fn a_narrow_window_keeps_one_row_and_moves_titles_into_more() {
    const TITLES: [&str; 4] = [
        "Arrangements and Layout Options",
        "Configuration",
        "Development",
        "Housekeeping",
    ];
    let narrow = || Window::new("Bar", || Text::new("content").into()).size(640.0, 260.0);
    let _serial = serial();
    let log = Log::default();
    let l = log.clone();
    let mut driver = start(
        App::new()
            .menu_bar(move || {
                TITLES.iter().fold(MenuBar::new(), |bar, title| {
                    let item = MenuItem::new(format!("{title} item"), say(&l, title));
                    bar.menu(Menu::new(*title).item(item))
                })
            })
            .window(narrow()),
    );
    to_front(&mut driver);
    let row = area_of(strip(&driver).unwrap()).h;
    let mut seen = Vec::new();
    for width in [640, 400, 300, 200, 120, 40] {
        set_width(&mut driver, width);
        let shown = area_of(strip(&driver).unwrap());
        assert_eq!(shown.h, row, "one row at {width}");
        let now = titles(&driver);
        eprintln!("{width}: strip {} wide: {now:?}", shown.w);
        if now.last().map(String::as_str) == Some("…") {
            let kept = &now[..now.len() - 1];
            assert_eq!(kept, &TITLES[..kept.len()], "in order at {width}");
        }
        seen.push(now);
    }
    assert_eq!(seen[0], TITLES);
    assert_eq!(seen.last().unwrap(), &["…"], "only \"…\" at the narrowest");

    // Housekeeping is in "…": Alt+H opens it there, as a submenu of "…".
    // Nothing in this window takes the focus, so the window itself has it:
    // its Alt+H is not the dialog manager's to swallow.
    key_alt(&mut driver, 'h');
    until(&mut driver, "Housekeeping opens", |d| shown(d).len() == 2);
    assert_eq!(
        shown(&driver)[0].highlighted.as_deref(),
        Some("Housekeeping")
    );
    tap(&mut driver, VK_RETURN);
    assert_eq!(*log.borrow(), ["Housekeeping"]);
    assert!(
        seen.iter().all(|now| now.len() <= TITLES.len()),
        "never more than one row's worth"
    );

    // The minimum width is the window's without the bar.
    let bare = start(App::new().window(narrow()));
    assert_eq!(min_width(&driver), min_width(&bare));
    assert!(driver.take_error().is_none());
}

/// Review round 1: Alt and a letter on a window that has the focus itself
/// is the bar's only when the window has a bar. With none it stays the
/// dialog manager's, as before (no `SC_KEYMENU` reaches the window); with
/// a drawn bar it reaches the bar (`a_narrow_window_keeps_one_row_...`).
#[test]
fn alt_and_a_letter_stay_the_dialog_managers_without_a_bar() {
    let _serial = serial();
    let mut driver = start(
        App::new().window(Window::new("Bare", || Text::new("content").into()).size(320.0, 200.0)),
    );
    to_front(&mut driver);
    let root = driver.window_hwnd(W).unwrap();
    // SAFETY: plain query.
    assert_eq!(
        unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() },
        root
    );
    let before = drawn_menu_bar::key_menus_seen();
    key_alt(&mut driver, 'h');
    driver.run_for(SETTLE);
    assert_eq!(
        drawn_menu_bar::key_menus_seen(),
        before,
        "the dialog manager's"
    );
    assert!(driver.take_error().is_none());
}

/// Review round 1: a thousand openings of the bar's menus, ended every way
/// one ends (an item chosen, Escape, a press outside, a press on its own
/// title, Alt, the window deactivated), leave no window, GDI or USER
/// object, hook or timer behind, and the bar out of bar mode each time.
#[test]
fn a_thousand_bar_menus_leave_nothing_behind() {
    use std::time::{Duration, Instant};
    use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
    use windows::Win32::UI::WindowsAndMessaging::{
        PostMessageW, SetCursorPos, WA_INACTIVE, WM_ACTIVATE, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
        WM_LBUTTONUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };
    let _serial = serial();
    let (mut driver, log) = launch(MenuPresentation::Auto, MenuPresentation::Auto);
    let field = focus(&mut driver, WidgetKind::TextInput);
    let field = driver.hwnd(field).unwrap();
    // SAFETY: a plain query.
    assert_eq!(unsafe { GetFocus() }, field);
    let root = driver.window_hwnd(W).unwrap();
    let strip_hwnd = strip(&driver).unwrap();
    let file = title_at(&driver, "File");
    let content = area_of(root);
    let outside = (content.x + content.w - 20, content.y + content.h - 20);
    let post = |hwnd: HWND, msg: u32, w: usize, l: isize| {
        // SAFETY: a post to a live window of this thread.
        unsafe { PostMessageW(Some(hwnd), msg, WPARAM(w), LPARAM(l)) }.unwrap();
    };
    let cursor = |(x, y): (i32, i32)| {
        // SAFETY: a plain cursor call.
        unsafe { SetCursorPos(x, y) }.unwrap();
    };
    // One message at a time: waiting for an idle queue would take minutes.
    let wait =
        |driver: &mut Win32TestDriver, what: &str, done: &dyn Fn(&Win32TestDriver) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !done(driver) {
                assert!(Instant::now() < deadline, "never: {what}");
                driver.pump(Duration::ZERO);
            }
        };
    let alt = 1 << 29;
    let round = |driver: &mut Win32TestDriver, times: usize| {
        for i in 0..times {
            cursor(outside);
            super::tests_drawn_menus::post_alt(driver, 'f');
            wait(driver, "File opens", &|d| shown(d).len() == 1);
            match i % 6 {
                0 => post(field, WM_KEYDOWN, VK_RETURN.0.into(), 1),
                1 => {
                    post(field, WM_KEYDOWN, VK_ESCAPE.0.into(), 1);
                    post(field, WM_KEYUP, VK_ESCAPE.0.into(), 1 | (3 << 30));
                    wait(driver, "back to File", &|d| shown(d).is_empty());
                    post(field, WM_KEYDOWN, VK_ESCAPE.0.into(), 1);
                    post(field, WM_KEYUP, VK_ESCAPE.0.into(), 1 | (3 << 30));
                }
                2 => {
                    post(root, WM_LBUTTONDOWN, 1, 0);
                    post(root, WM_LBUTTONUP, 0, 0);
                }
                3 => {
                    cursor(file);
                    post(strip_hwnd, WM_LBUTTONDOWN, 1, 0);
                    post(strip_hwnd, WM_LBUTTONUP, 0, 0);
                }
                4 => {
                    post(field, WM_SYSKEYDOWN, VK_MENU.0.into(), 1 | alt);
                    post(field, WM_SYSKEYUP, VK_MENU.0.into(), 1 | (3 << 30));
                }
                _ => post(root, WM_ACTIVATE, WA_INACTIVE as usize, 0),
            }
            wait(
                driver,
                &format!("closed and out of bar mode ({})", i % 6),
                &|d| shown(d).is_empty() && highlighted(d).is_none(),
            );
        }
        driver.run_for(Duration::from_millis(50));
        driver.take_events();
    };
    // What the first ones cache (fonts, the UI Automation library) stays.
    round(&mut driver, 12);
    let before = super::tests_drawn_menus::in_use();
    round(&mut driver, 1000);
    let after = super::tests_drawn_menus::in_use();
    assert!(
        after[0] <= before[0]
            && after[1] - before[1] <= 10
            && after[2] - before[2] <= 10
            && after[3] <= before[3]
            && after[4] <= before[4],
        "windows, GDI, USER objects, hooks, timers: {before:?}, then {after:?}"
    );
    assert!(!drawn_menu_bar::native_hook_installed());
    // Every sixth one chose New.
    let chosen = log.borrow().len();
    assert_eq!(
        chosen,
        12_usize.div_ceil(6) + 1000_usize.div_ceil(6),
        "{:?}",
        &log.borrow()[..chosen.min(3)]
    );
    assert!(log.borrow().iter().all(|w| w == "new"));
    assert!(driver.take_error().is_none());
}

/// Alt and a letter, through real input.
fn key_alt(driver: &mut Win32TestDriver, c: char) {
    use super::tests_drawn_menus::key_event;
    key_event(VK_MENU, false);
    letter(driver, c);
    key_event(VK_MENU, true);
    driver.run_for(SETTLE);
}

/// Review round 1, minor 7: a window with room to grow opens with its
/// content the size it asked for: the same with a drawn bar, with a native
/// one and with none.
#[test]
fn a_window_opens_with_its_content_the_size_it_asked_for() {
    let _serial = serial();
    let mut sizes = Vec::new();
    for of_bar in [
        None,
        Some(MenuPresentation::Drawn),
        Some(MenuPresentation::Native),
    ] {
        let log = Log::default();
        let app = match of_bar {
            Some(of_bar) => app(&log, of_bar, MenuPresentation::Auto),
            None => App::new().window(window(true)),
        };
        let driver = start(app);
        assert_eq!(
            strip(&driver).is_some(),
            of_bar == Some(MenuPresentation::Drawn)
        );
        let dpi = driver.session().shared.shell_state().windows[&W.0].dpi;
        sizes.push((of_bar, content_size(&driver), dpi));
        drop(driver);
    }
    let dpi = 96.0 / sizes[0].2 as f32;
    let asked = sizes[0].1;
    for (of_bar, size, _) in &sizes {
        assert_eq!(*size, asked, "{of_bar:?}: {sizes:?}");
    }
    // In DIPs: what the window asked for (480 wide).
    assert_eq!((asked.0 as f32 * dpi).round(), 480.0, "{sizes:?}");
}

/// Review round 1, minor 8: the titles are in the window theme's menu text,
/// as the strip's menus are, and follow a change of it live: wider titles
/// at twice the size, and those that no longer fit go into "…"; back again
/// when it changes back.
#[test]
fn the_titles_follow_the_themes_text_size() {
    const TITLES: [&str; 6] = ["File", "Edit", "View", "Insert", "Format", "Help"];
    let _serial = serial();
    let big = signal(false);
    // Not `start`, which sets the app's theme: this test's is its own.
    let mut driver = Win32TestDriver::new(
        App::new()
            .theme(ThemeSource::computed(move || {
                let mut theme = Theme::fluent();
                if big.get() {
                    // Not scaled back to the platform's body size.
                    theme.type_scale.relative_to_platform_body = false;
                    theme.type_scale.body.size = 28.0;
                }
                theme
            }))
            .menu_bar(|| {
                TITLES.iter().fold(MenuBar::new(), |bar, t| {
                    bar.menu(Menu::new(*t).item(MenuItem::new("Item", || {})))
                })
            })
            .window(window(false)),
    )
    .expect("start the Win32 backend");
    driver.pump(SETTLE);
    to_front(&mut driver);
    let file_width = |d: &Win32TestDriver| {
        drawn_menu_bar::titles(&d.session().shared, W)
            .into_iter()
            .find(|(t, _)| t == "File")
            .map(|(_, a)| a.w)
            .unwrap()
    };
    // Narrow the window until the titles just fit.
    let all = drawn_menu_bar::titles(&driver.session().shared, W);
    let strip_area = area_of(strip(&driver).unwrap());
    let last = all.last().unwrap().1;
    let spare = strip_area.x + strip_area.w - (last.x + last.w) - 8;
    let outer = super::tests::screen_rect(driver.window_hwnd(W).unwrap());
    set_width(&mut driver, outer.right - outer.left - spare.max(0));
    assert_eq!(titles(&driver), TITLES, "all fit");
    let small = file_width(&driver);

    driver.core().handle().setter(&big).set(true);
    driver.run_for(SETTLE);
    assert!(
        file_width(&driver) > small * 3 / 2,
        "wider: {}",
        file_width(&driver)
    );
    assert_eq!(
        titles(&driver).last().map(String::as_str),
        Some("…"),
        "some in \"…\""
    );

    driver.core().handle().setter(&big).set(false);
    driver.run_for(SETTLE);
    assert_eq!(file_width(&driver), small);
    assert_eq!(titles(&driver), TITLES, "all fit again");
    assert!(driver.take_error().is_none());
}

/// The content keeps its size when the bar comes, goes, or changes between
/// drawn and native: the window grows or shrinks instead.
#[test]
fn the_content_keeps_its_size_when_the_bar_comes_goes_or_changes() {
    let _serial = serial();
    let log = Log::default();
    let shown_bar = signal(true);
    let presentation = signal(MenuPresentation::Drawn);
    let l = log.clone();
    let mut driver = start(
        App::new()
            .menu_bar(move || {
                if shown_bar.get() {
                    bar(&l, presentation.get(), MenuPresentation::Auto)
                } else {
                    MenuBar::new()
                }
            })
            .window(window(true)),
    );
    to_front(&mut driver);
    let size = content_size(&driver);
    type Step = fn(Signal<bool>, Signal<MenuPresentation>);
    let steps: [(&str, Step); 4] = [
        ("drawn to native", |_, p| p.set(MenuPresentation::Native)),
        ("native to drawn", |_, p| p.set(MenuPresentation::Drawn)),
        ("gone", |s, _| s.set(false)),
        ("back", |s, _| s.set(true)),
    ];
    for (what, step) in steps {
        step(shown_bar, presentation);
        driver.pump(SETTLE);
        assert_eq!(content_size(&driver), size, "{what}");
    }
    assert!(driver.take_error().is_none());
}

// ---------------------------------------------------------------------------
// The keyboard
// ---------------------------------------------------------------------------

/// Alt or F10 alone goes to the bar and again leaves it, as Escape and a
/// click elsewhere do; then the keyboard is the content's again.
#[test]
fn alt_and_f10_go_to_the_bar_and_back_to_the_content() {
    let _serial = serial();
    let (mut driver, _log) = launch(MenuPresentation::Auto, MenuPresentation::Auto);
    let field = focus(&mut driver, WidgetKind::TextInput);
    type Leave = (&'static str, fn(&mut Win32TestDriver));
    let leaves: [Leave; 5] = [
        ("Alt", |d| tap(d, VK_MENU)),
        ("F10", |d| tap(d, VK_F10)),
        ("Escape", |d| tap(d, VK_ESCAPE)),
        ("a click in the content", |d| {
            let at = area_of(d.hwnd(nth(d, WidgetKind::Label, 0)).unwrap());
            click(d, centre(at));
        }),
        ("a press the content tells of", |d| {
            d.session().shared.shell.pressed(W);
        }),
    ];
    for enter in [VK_MENU, VK_F10] {
        for (what, leave) in leaves {
            tap(&mut driver, enter);
            assert_eq!(highlighted(&driver).as_deref(), Some("File"), "{what}");
            assert!(shown(&driver).is_empty(), "no menu yet: {what}");
            leave(&mut driver);
            assert_eq!(highlighted(&driver), None, "{what}");
            assert_eq!(driver.focused(), Some(field), "{what}");
        }
    }
    // The next key is the field's.
    letter(&mut driver, 'x');
    driver.pump(SETTLE);
    assert_eq!(driver.snapshot(field).unwrap().text.as_deref(), Some("x"));
}

/// Alt and a letter opens a menu; Left and Right walk the titles, from an
/// open menu to the neighbour's; Escape goes from the menu to its title and
/// from the title to the content.
#[test]
fn the_keyboard_walks_the_bar() {
    let _serial = serial();
    let (mut driver, log) = launch(MenuPresentation::Auto, MenuPresentation::Auto);
    let field = focus(&mut driver, WidgetKind::TextInput);
    key_alt(&mut driver, 'f');
    until(&mut driver, "File opens", |d| shown(d).len() == 1);
    assert_eq!(highlighted(&driver).as_deref(), Some("File"));
    tap(&mut driver, VK_RIGHT);
    assert_eq!(highlighted(&driver).as_deref(), Some("Edit"));
    assert_eq!(shown(&driver).len(), 1, "Edit's menu, open");
    tap(&mut driver, VK_LEFT);
    tap(&mut driver, VK_LEFT);
    assert_eq!(highlighted(&driver).as_deref(), Some("Help"), "round");
    tap(&mut driver, VK_ESCAPE);
    assert!(shown(&driver).is_empty());
    assert_eq!(highlighted(&driver).as_deref(), Some("Help"));
    tap(&mut driver, VK_DOWN);
    until(&mut driver, "Help opens", |d| shown(d).len() == 1);
    tap(&mut driver, VK_RETURN);
    assert_eq!(*log.borrow(), ["about"]);
    assert_eq!(highlighted(&driver), None);
    assert_eq!(driver.focused(), Some(field));
}

// ---------------------------------------------------------------------------
// The pointer
// ---------------------------------------------------------------------------

/// A press opens, a press on the open title closes, moving over another
/// title with a menu open opens that one; press, drag and release chooses.
#[test]
fn the_pointer_opens_switches_and_chooses() {
    let _serial = serial();
    let (mut driver, log) = launch(MenuPresentation::Auto, MenuPresentation::Auto);
    let (file, edit) = (title_at(&driver, "File"), title_at(&driver, "Edit"));
    click(&mut driver, file);
    until(&mut driver, "File opens", |d| shown(d).len() == 1);
    move_to(&mut driver, edit);
    until(&mut driver, "Edit opens", |d| {
        highlighted(d).as_deref() == Some("Edit") && shown(d).len() == 1
    });
    click(&mut driver, edit);
    assert!(shown(&driver).is_empty(), "closed by its title");
    assert!(log.borrow().is_empty());

    move_to(&mut driver, file);
    left(&mut driver, true);
    until(&mut driver, "File opens on the press", |d| {
        shown(d).len() == 1
    });
    let open = super::tests_drawn_menus::spot(&driver, 0, "Open");
    move_to(&mut driver, open);
    left(&mut driver, false);
    assert_eq!(*log.borrow(), ["open"]);
    assert!(driver.take_error().is_none());
}

/// One stroke across titles: the button goes down on File, the pointer
/// drags across to Edit, whose menu opens, and the button comes up on an
/// item of it, which is chosen.
#[test]
fn a_press_dragged_to_another_title_chooses_from_its_menu() {
    let _serial = serial();
    let (mut driver, log) = launch(MenuPresentation::Auto, MenuPresentation::Auto);
    let (file, edit) = (title_at(&driver, "File"), title_at(&driver, "Edit"));
    move_to(&mut driver, file);
    left(&mut driver, true);
    until(&mut driver, "File opens on the press", |d| {
        shown(d).len() == 1
    });
    move_to(&mut driver, edit);
    until(&mut driver, "Edit opens under the held button", |d| {
        highlighted(d).as_deref() == Some("Edit")
            && shown(d)
                .first()
                .is_some_and(|m| m.rows.iter().any(|r| r.0 == "Undo"))
    });
    let undo = super::tests_drawn_menus::spot(&driver, 0, "Undo");
    move_to(&mut driver, undo);
    left(&mut driver, false);
    driver.run_for(SETTLE);
    assert_eq!(*log.borrow(), ["undo"]);
    assert!(shown(&driver).is_empty());
    assert!(driver.take_error().is_none());
}

// ---------------------------------------------------------------------------
// Rules
// ---------------------------------------------------------------------------

/// A new bar that arrives while one of its menus is open waits until the
/// menu has closed and its choice is reported.
#[test]
fn a_new_bar_waits_for_the_open_menu() {
    let _serial = serial();
    let log = Log::default();
    let renamed = signal(false);
    let l = log.clone();
    let mut driver = start(
        App::new()
            .menu_bar(move || {
                let title = if renamed.get() { "Archive" } else { "File" };
                let item = MenuItem::new("New", say(&l, "new"));
                MenuBar::new().menu(Menu::new(title).item(item))
            })
            .window(window(false)),
    );
    to_front(&mut driver);
    let file = title_at(&driver, "File");
    click(&mut driver, file);
    until(&mut driver, "File opens", |d| shown(d).len() == 1);
    renamed.set(true);
    driver.run_for(SETTLE);
    assert_eq!(titles(&driver), ["File"], "held while open");
    tap(&mut driver, VK_DOWN);
    tap(&mut driver, VK_RETURN);
    assert_eq!(*log.borrow(), ["new"]);
    driver.pump(SETTLE);
    assert_eq!(titles(&driver), ["Archive"]);
    assert!(driver.take_error().is_none());
}

/// While an alert blocks the window, its strip opens nothing by the
/// pointer, the keyboard or UI Automation.
#[test]
fn an_alert_keeps_the_bar_closed() {
    let _serial = serial();
    let log = Log::default();
    let l = log.clone();
    let mut driver = start(
        App::new()
            .menu_bar(move || bar(&l, MenuPresentation::Auto, MenuPresentation::Auto))
            .window(Window::new("Bar", || {
                Button::new("Ask")
                    .on_click(|| {
                        let stop = AlertOptions::new("Stop").button(AlertButton::new("OK"));
                        show_alert(stop, |_| {});
                    })
                    .into()
            })),
    );
    to_front(&mut driver);
    let file = title_at(&driver, "File");
    driver.hold_next_alert();
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    until(&mut driver, "the alert is up", |d| {
        super::tests_drawn_alerts::drawn(d).is_some()
    });
    click(&mut driver, file);
    key_alt(&mut driver, 'f');
    tap(&mut driver, VK_F10);
    let strip = strip(&driver).unwrap();
    assert!(
        !expand_through_uia(strip, "File"),
        "UI Automation is refused"
    );
    driver.run_for(SETTLE);
    assert!(shown(&driver).is_empty());
    assert_eq!(highlighted(&driver), None);
    assert!(log.borrow().is_empty());
}

/// Review round 1, major 2: an app-drawn modal surface (its window stays
/// enabled) that comes over an open bar menu closes it, choosing nothing,
/// and while it is up no key, press or UI Automation action reaches the
/// strip or runs a command of the bar.
#[test]
fn a_modal_surface_closes_the_open_menu_and_keeps_the_strip_from_input() {
    use aluminium_core::view::{show_modal_overlay, OverlayPlacement};
    use std::cell::Cell;
    let _serial = serial();
    let log = Log::default();
    let arm = Rc::new(Cell::new(false));
    let (a, l) = (arm.clone(), log.clone());
    let mut driver = start(
        App::new()
            .menu_bar(move || bar(&l, MenuPresentation::Auto, MenuPresentation::Auto))
            .window(
                Window::new("Bar", move || {
                    let a = a.clone();
                    // As an app's timer would: the modal comes on its own.
                    aluminium_core::interval(20, move || {
                        if a.replace(false) {
                            // Nothing in it takes the focus: the menu ends
                            // because the modal came, not by a focus change.
                            let _ = show_modal_overlay(OverlayPlacement::Center, || {
                                Column::new()
                                    .padding(16.0)
                                    .child(Text::new("Please wait"))
                                    .into()
                            });
                        }
                    })
                    .detach();
                    Column::new()
                        .padding(12.0)
                        .child(TextInput::new().a11y_label("Name"))
                        .into()
                })
                .size(560.0, 320.0),
            ),
    );
    to_front(&mut driver);
    focus(&mut driver, WidgetKind::TextInput);
    let file = title_at(&driver, "File");
    // The pointer is off the window: no move the modal's coming makes
    // (Windows sends one when a window appears under the cursor) ends the
    // menu in its place.
    let outer = super::tests::screen_rect(driver.window_hwnd(W).unwrap());
    move_to(&mut driver, (outer.right + 40, outer.bottom + 40));
    key_alt(&mut driver, 'f');
    until(&mut driver, "File opens", |d| shown(d).len() == 1);
    arm.set(true);
    let shared = driver.session().shared.clone();
    until(&mut driver, "the modal comes and the menu goes", |d| {
        super::command_bar::blocked(&shared, W) && shown(d).is_empty()
    });
    assert_eq!(highlighted(&driver), None, "out of bar mode");
    raised();
    // Return, which the menu would have taken for New, is the modal's.
    tap(&mut driver, VK_RETURN);
    // Alt and a letter, F10, a press on a title, UI Automation.
    key_alt(&mut driver, 'f');
    tap(&mut driver, VK_F10);
    driver.run_for(SETTLE);
    assert!(shown(&driver).is_empty(), "no menu by the keyboard");
    assert_eq!(highlighted(&driver), None, "no bar mode by the keyboard");
    // The system's own menu key (as another program or the system sends
    // it), with a letter and alone.
    let root = driver.window_hwnd(W).unwrap();
    for c in ['f', '\0'] {
        // SAFETY: a message to a live window of this thread.
        unsafe {
            SendMessageW(
                root,
                WM_SYSCOMMAND,
                Some(WPARAM(SC_KEYMENU as usize)),
                Some(LPARAM(c as isize)),
            )
        };
        driver.run_for(SETTLE);
    }
    assert!(shown(&driver).is_empty(), "no menu by the menu key");
    assert_eq!(highlighted(&driver), None, "no bar mode by the menu key");
    click(&mut driver, file);
    driver.run_for(SETTLE);
    assert!(shown(&driver).is_empty(), "no menu by the pointer");
    let strip = strip(&driver).unwrap();
    assert!(
        !expand_through_uia(strip, "File"),
        "UI Automation is refused"
    );
    driver.run_for(SETTLE);
    assert!(shown(&driver).is_empty());
    // Not even for a moment: bar mode never started under the modal.
    assert!(
        raised().iter().all(|(_, what)| *what != "MenuModeStart"),
        "bar mode under the modal"
    );
    assert!(
        log.borrow().is_empty(),
        "nothing chosen: {:?}",
        log.borrow()
    );
    assert!(driver.take_error().is_none());
}

/// ExpandCollapse::Expand on the title `name` of `strip`, as a screen
/// reader calls it: whether it was accepted.
fn expand_through_uia(strip: HWND, name: &str) -> bool {
    on_title(strip, name, |p| unsafe { p.Expand() }.is_ok())
}

/// Collapse on the title `name` of `strip`: whether it was accepted.
fn collapse_through_uia(strip: HWND, name: &str) -> bool {
    on_title(strip, name, |p| unsafe { p.Collapse() }.is_ok())
}

/// Whether the title `name` of `strip` says it is expanded.
fn expanded_for_uia(strip: HWND, name: &str) -> bool {
    use windows::Win32::UI::Accessibility::ExpandCollapseState_Expanded;
    on_title(strip, name, |p| {
        unsafe { p.CurrentExpandCollapseState() }.unwrap() == ExpandCollapseState_Expanded
    })
}

/// `f` on the ExpandCollapse pattern of the title `name` of `strip`, found
/// as a screen reader finds it.
fn on_title<T>(
    strip: HWND,
    name: &str,
    f: impl FnOnce(&windows::Win32::UI::Accessibility::IUIAutomationExpandCollapsePattern) -> T,
) -> T {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationExpandCollapsePattern,
        UIA_ExpandCollapsePatternId,
    };
    // SAFETY: COM on this thread (the driver initialized it); calls on
    // live objects.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        let root = automation.ElementFromHandle(strip).unwrap();
        let walker = automation.RawViewWalker().unwrap();
        let mut next = walker.GetFirstChildElement(&root).ok();
        while let Some(e) = next {
            if e.CurrentName().unwrap() == name {
                let pattern: IUIAutomationExpandCollapsePattern =
                    e.GetCurrentPatternAs(UIA_ExpandCollapsePatternId).unwrap();
                return f(&pattern);
            }
            next = walker.GetNextSiblingElement(&e).ok();
        }
    }
    panic!("no title {name}");
}

/// Review round 1, major 4: UI Automation's Collapse acts only on the open
/// title, and Expand of another title while one is open is the same switch
/// as the pointer's and the keyboard's. What UI Automation says and what
/// is on the screen agree at each step, and the bar stays held while a
/// menu of it is open.
#[test]
fn ui_automation_expands_and_collapses_only_its_own_title() {
    let _serial = serial();
    let (mut driver, log) = launch(MenuPresentation::Auto, MenuPresentation::Auto);
    let shared = driver.session().shared.clone();
    let strip = strip(&driver).unwrap();
    let open_is = |driver: &mut Win32TestDriver, title: &str, row: &str| {
        let (t, r) = (title.to_string(), row.to_string());
        until(driver, &format!("{title} is open"), move |d| {
            highlighted(d).as_deref() == Some(t.as_str())
                && shown(d).len() == 1
                && shown(d)[0].rows.iter().any(|x| x.0 == r)
        });
    };
    assert!(expand_through_uia(strip, "File"));
    open_is(&mut driver, "File", "New");
    assert!(expanded_for_uia(strip, "File"));

    // Collapse on a title that is not open changes nothing.
    assert!(collapse_through_uia(strip, "Edit"));
    driver.run_for(SETTLE);
    open_is(&mut driver, "File", "New");
    assert!(expanded_for_uia(strip, "File"));
    assert!(!expanded_for_uia(strip, "Edit"));

    // Expand on another title switches to it.
    assert!(expand_through_uia(strip, "Edit"));
    open_is(&mut driver, "Edit", "Undo");
    driver.run_for(SETTLE);
    open_is(&mut driver, "Edit", "Undo");
    assert!(expanded_for_uia(strip, "Edit"));
    assert!(!expanded_for_uia(strip, "File"));
    assert!(super::menus::bar_is_open(&shared), "the bar still held");

    assert!(collapse_through_uia(strip, "Edit"));
    until(&mut driver, "Edit closes", |d| shown(d).is_empty());
    assert!(!expanded_for_uia(strip, "Edit"));
    assert!(!super::menus::bar_is_open(&shared), "the bar released");
    assert!(log.borrow().is_empty());
    assert!(driver.take_error().is_none());
}

/// Assistive technology finds a menu bar of menu items, each with its
/// access key, and hears menu mode start and end, and the keyboard moving
/// along the titles.
#[test]
fn assistive_technology_finds_the_titles_and_hears_menu_mode() {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, UIA_MenuBarControlTypeId, UIA_MenuItemControlTypeId,
    };
    let _serial = serial();
    let (mut driver, _log) = launch(MenuPresentation::Auto, MenuPresentation::Auto);
    let strip = strip(&driver).unwrap();
    // SAFETY: COM on this thread (the driver initialized it); calls on
    // live objects.
    let (bar, items) = unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        let root = automation.ElementFromHandle(strip).unwrap();
        let walker = automation.RawViewWalker().unwrap();
        let mut items = Vec::new();
        let mut next = walker.GetFirstChildElement(&root).ok();
        while let Some(e) = next {
            items.push((
                e.CurrentName().unwrap().to_string(),
                e.CurrentAccessKey().unwrap().to_string(),
                e.CurrentControlType().unwrap(),
            ));
            next = walker.GetNextSiblingElement(&e).ok();
        }
        (root.CurrentControlType().unwrap(), items)
    };
    assert_eq!(bar, UIA_MenuBarControlTypeId);
    let names: Vec<&str> = items.iter().map(|(n, _, _)| n.as_str()).collect();
    assert_eq!(names, ["File", "Edit", "View", "Help"]);
    assert_eq!(items[0].1, "Alt+F");
    assert!(items.iter().all(|i| i.2 == UIA_MenuItemControlTypeId));

    focus(&mut driver, WidgetKind::TextInput);
    super::drawn_menu_bar_uia::take_raised();
    tap(&mut driver, VK_MENU);
    tap(&mut driver, VK_RIGHT);
    tap(&mut driver, VK_MENU);
    let heard = super::drawn_menu_bar_uia::take_raised();
    let heard: Vec<(&str, &str)> = heard.iter().map(|(n, w)| (n.as_str(), *w)).collect();
    assert_eq!(
        heard,
        [
            ("Menu bar", "MenuModeStart"),
            ("File", "Focus"),
            ("Edit", "Focus"),
            ("Menu bar", "MenuModeEnd"),
            ("content", "Focus"),
        ]
    );

    // Review round 1, major 5: Escape from File's menu goes back to its
    // title, and the focus heard is the title's, not the field's.
    key_alt(&mut driver, 'f');
    until(&mut driver, "File opens", |d| shown(d).len() == 1);
    super::drawn_menu_bar_uia::take_raised();
    tap(&mut driver, VK_ESCAPE);
    until(&mut driver, "File closes", |d| shown(d).is_empty());
    assert_eq!(highlighted(&driver).as_deref(), Some("File"));
    assert_eq!(raised(), [("File".to_string(), "Focus")]);
    // The second leaves bar mode, and the field is heard again.
    tap(&mut driver, VK_ESCAPE);
    assert_eq!(
        raised(),
        [
            ("Menu bar".to_string(), "MenuModeEnd"),
            ("content".to_string(), "Focus")
        ]
    );
}

/// Whether `input` opens the window's system menu: a watcher closes it
/// (its loop is Windows' own, and does not go back to the test).
fn system_menu_opens(
    driver: &mut Win32TestDriver,
    input: impl FnOnce(&mut Win32TestDriver),
) -> bool {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::sync::Arc;
    let seen = Arc::new(AtomicBool::new(false));
    let (s, root) = (seen.clone(), driver.window_hwnd(W).unwrap().0 as isize);
    let watcher = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if !super::driver_menus::popup_menus().is_empty() {
                s.store(true, SeqCst);
                // SAFETY: a post; any handle is accepted.
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                        Some(HWND(root as *mut _)),
                        windows::Win32::UI::WindowsAndMessaging::WM_CANCELMODE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    });
    input(driver);
    driver.run_for(SETTLE);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
    while !watcher.is_finished() && std::time::Instant::now() < deadline {
        driver.run_for(std::time::Duration::from_millis(20));
    }
    watcher.join().unwrap();
    seen.load(SeqCst)
}

/// Review round 1, major 6: in bar mode Tab and Shift+Tab leave it, as
/// Escape does, with the focus where it was; and Escape held on to leave
/// it never reaches the window's Cancel button.
#[test]
fn tab_and_a_held_escape_leave_bar_mode_and_nothing_else() {
    let _serial = serial();
    let log = Log::default();
    let (l, c) = (log.clone(), log.clone());
    let mut driver = start(
        App::new()
            .menu_bar(move || bar(&l, MenuPresentation::Auto, MenuPresentation::Auto))
            .window(
                Window::new("Bar", move || {
                    let c = c.clone();
                    Column::new()
                        .padding(12.0)
                        .child(TextInput::new().a11y_label("Name"))
                        .child(TextInput::new().a11y_label("Other"))
                        .child(
                            Button::new("Cancel")
                                .role(ButtonRole::Cancel)
                                .on_click(move || c.borrow_mut().push("cancel".into())),
                        )
                        .into()
                })
                .size(480.0, 260.0),
            ),
    );
    to_front(&mut driver);
    let field = focus(&mut driver, WidgetKind::TextInput);
    for shift in [false, true] {
        tap(&mut driver, VK_F10);
        assert_eq!(highlighted(&driver).as_deref(), Some("File"));
        if shift {
            use super::tests_drawn_menus::key_event;
            key_event(VK_SHIFT, false);
            tap(&mut driver, VK_TAB);
            key_event(VK_SHIFT, true);
        } else {
            tap(&mut driver, VK_TAB);
        }
        driver.run_for(SETTLE);
        assert_eq!(highlighted(&driver), None, "Tab left (shift: {shift})");
        assert_eq!(
            driver.focused(),
            Some(field),
            "the focus stayed (shift: {shift})"
        );
    }

    // Escape, held: the first press leaves bar mode, its repeats go nowhere.
    tap(&mut driver, VK_F10);
    assert_eq!(highlighted(&driver).as_deref(), Some("File"));
    {
        use super::tests_drawn_menus::key_event;
        for _ in 0..5 {
            key_event(VK_ESCAPE, false);
            driver.run_for(std::time::Duration::from_millis(40));
        }
        key_event(VK_ESCAPE, true);
    }
    driver.run_for(SETTLE);
    assert_eq!(highlighted(&driver), None);
    assert!(log.borrow().is_empty(), "nothing ran: {:?}", log.borrow());
    // A plain Escape afterwards is the Cancel button's, as before.
    tap(&mut driver, VK_ESCAPE);
    driver.run_for(SETTLE);
    assert_eq!(*log.borrow(), ["cancel"]);
    assert!(driver.take_error().is_none());
}

/// Review round 2, minor: a held arrow keeps moving across the titles in
/// bar mode; only the repeats of a key whose press ended bar mode are
/// swallowed.
#[test]
fn a_held_arrow_keeps_moving_across_the_titles() {
    use super::tests_drawn_menus::key_event;
    let _serial = serial();
    let (mut driver, log) = launch(MenuPresentation::Auto, MenuPresentation::Auto);
    focus(&mut driver, WidgetKind::TextInput);
    tap(&mut driver, VK_F10);
    assert_eq!(highlighted(&driver).as_deref(), Some("File"));
    // Down, then two repeats, then up: File, Edit, View, Help.
    for _ in 0..3 {
        key_event(VK_RIGHT, false);
        driver.run_for(std::time::Duration::from_millis(40));
    }
    key_event(VK_RIGHT, true);
    driver.run_for(SETTLE);
    assert_eq!(
        highlighted(&driver).as_deref(),
        Some("Help"),
        "moved thrice"
    );
    tap(&mut driver, VK_LEFT);
    assert_eq!(highlighted(&driver).as_deref(), Some("View"));
    tap(&mut driver, VK_ESCAPE);
    driver.run_for(SETTLE);
    assert_eq!(highlighted(&driver), None);
    assert!(log.borrow().is_empty());
    assert!(driver.take_error().is_none());
}

/// The strip's UI Automation events since the last call.
fn raised() -> Vec<(String, &'static str)> {
    super::drawn_menu_bar_uia::take_raised()
}

/// Alt+Space is still the window's system menu, not the bar's; and Alt
/// with a letter that two titles share highlights the first, then the
/// next, opening neither.
#[test]
fn alt_space_is_the_system_menu_and_a_shared_letter_goes_along() {
    let _serial = serial();
    let log = Log::default();
    let l = log.clone();
    let mut driver = start(
        App::new()
            .menu_bar(move || {
                let item = |what| MenuItem::new(what, say(&l, what));
                MenuBar::new()
                    .menu(Menu::new("File").item(item("new")))
                    .menu(Menu::new("Format").item(item("bold")))
                    .menu(Menu::new("Help").item(item("about")))
            })
            .window(window(false)),
    );
    to_front(&mut driver);
    // Review round 1, major 6: through the real message filter, from bar
    // mode as well as from the content.
    for from_bar in [false, true] {
        if from_bar {
            tap(&mut driver, VK_F10);
            assert_eq!(highlighted(&driver).as_deref(), Some("File"));
        }
        let up = system_menu_opens(&mut driver, |driver| {
            use super::tests_drawn_menus::key_event;
            key_event(VK_MENU, false);
            tap(driver, VK_SPACE);
            key_event(VK_MENU, true);
        });
        assert!(
            up,
            "Alt+Space opens the system menu (from the bar: {from_bar})"
        );
        driver.run_for(SETTLE);
        assert_eq!(highlighted(&driver), None, "out of bar mode");
        assert!(shown(&driver).is_empty(), "no menu of the bar");
    }

    focus(&mut driver, WidgetKind::TextInput);
    raised();
    key_alt(&mut driver, 'f');
    assert_eq!(highlighted(&driver).as_deref(), Some("File"));
    assert!(shown(&driver).is_empty(), "two titles have F: none opens");
    let s = |n: &str, w: &'static str| (n.to_string(), w);
    assert_eq!(
        raised(),
        [s("Menu bar", "MenuModeStart"), s("File", "Focus")]
    );
    letter(&mut driver, 'f');
    driver.run_for(SETTLE);
    assert_eq!(highlighted(&driver).as_deref(), Some("Format"));
    // Review round 1, major 5: going along is heard.
    assert_eq!(raised(), [s("Format", "Focus")]);
    letter(&mut driver, 'h');
    until(&mut driver, "Help opens", |d| shown(d).len() == 1);
    tap(&mut driver, VK_RETURN);
    assert_eq!(*log.borrow(), ["about"]);
    assert!(driver.take_error().is_none());
}
