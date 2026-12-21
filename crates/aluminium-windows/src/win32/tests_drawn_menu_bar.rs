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
    VK_DOWN, VK_ESCAPE, VK_F10, VK_LEFT, VK_MENU, VK_RETURN, VK_RIGHT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetMenu, SendMessageW, SetWindowPos, MINMAXINFO, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOZORDER, WM_GETMINMAXINFO,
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

fn launch(of_bar: MenuPresentation, of_help: MenuPresentation) -> (Win32TestDriver, Log) {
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

fn strip(driver: &Win32TestDriver) -> Option<HWND> {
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
    let st = driver.session().shared.state.borrow();
    let top = super::command_bar::content_top_px(&st, W);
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
        super::driver::before_next_menu_answer(move || *s.lock().unwrap() = classes());
        super::driver::answer_context_menu(Some(vec![match key {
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
    let popup = area_of(super::driver::popup_menus()[0]);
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

/// Alt and a letter, through real input.
fn key_alt(driver: &mut Win32TestDriver, c: char) {
    use super::tests_drawn_menus::key_event;
    key_event(VK_MENU, false);
    letter(driver, c);
    key_event(VK_MENU, true);
    driver.run_for(SETTLE);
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
    let leaves: [Leave; 4] = [
        ("Alt", |d| tap(d, VK_MENU)),
        ("F10", |d| tap(d, VK_F10)),
        ("Escape", |d| tap(d, VK_ESCAPE)),
        ("a click in the content", |d| {
            let at = area_of(d.hwnd(nth(d, WidgetKind::Label, 0)).unwrap());
            click(d, centre(at));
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

/// ExpandCollapse::Expand on the title `name` of `strip`, as a screen
/// reader calls it: whether it was accepted.
fn expand_through_uia(strip: HWND, name: &str) -> bool {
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
                return pattern.Expand().is_ok();
            }
            next = walker.GetNextSiblingElement(&e).ok();
        }
    }
    panic!("no title {name}");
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
    let raised = super::drawn_menu_bar_uia::take_raised();
    let raised: Vec<(&str, &str)> = raised.iter().map(|(n, w)| (n.as_str(), *w)).collect();
    assert_eq!(
        raised,
        [
            ("Menu bar", "MenuModeStart"),
            ("File", "Focus"),
            ("Edit", "Focus"),
            ("Menu bar", "MenuModeEnd"),
        ]
    );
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
    let hwnd = driver.window_hwnd(W).unwrap();
    let shared = driver.session().shared.clone();
    assert!(!drawn_menu_bar::key_menu(
        &shared,
        hwnd,
        LPARAM(' ' as isize)
    ));
    assert_eq!(highlighted(&driver), None);

    focus(&mut driver, WidgetKind::TextInput);
    key_alt(&mut driver, 'f');
    assert_eq!(highlighted(&driver).as_deref(), Some("File"));
    assert!(shown(&driver).is_empty(), "two titles have F: none opens");
    letter(&mut driver, 'f');
    driver.run_for(SETTLE);
    assert_eq!(highlighted(&driver).as_deref(), Some("Format"));
    letter(&mut driver, 'h');
    until(&mut driver, "Help opens", |d| shown(d).len() == 1);
    tap(&mut driver, VK_RETURN);
    assert_eq!(*log.borrow(), ["about"]);
    assert!(driver.take_error().is_none());
}
