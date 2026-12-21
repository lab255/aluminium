//! An open menu is a snapshot (`appkit/menu_tracking.rs`): the app goes on
//! changing its menus, and the choice runs the item the user saw.
//!
//! AppKit sends the action about half a second after the choice, so these
//! tests choose as the user does, with events in the open menu's own
//! tracking loop or an accessibility press, and change the app's state on
//! both sides of it.

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Duration;

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Mutation, StatusItemId, WidgetKind};
use aluminium_core::WindowId;
use aluminium_macos::MacosTestDriver;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, Message};
use objc2_app_kit::{NSAccessibility, NSApplication, NSEvent, NSEventModifierFlags, NSEventType};
use objc2_app_kit::{
    NSEventTrackingRunLoopMode, NSMenu, NSMenuDidBeginTrackingNotification, NSMenuItem, NSScreen,
    NSStatusItem,
};
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSPoint, NSProcessInfo, NSRunLoop, NSString, NSTimer,
};

use super::common::{driver, make_key, only, wait_for, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "menu_choice::a_removed_status_item_closes_its_menu_and_runs_nothing",
        a_removed_status_item_closes_its_menu_and_runs_nothing,
    ),
    (
        "menu_choice::a_status_item_removed_after_the_choice_runs_nothing",
        a_status_item_removed_after_the_choice_runs_nothing,
    ),
    (
        "menu_choice::a_context_menus_choice_is_delivered_before_its_items_change",
        a_context_menus_choice_is_delivered_before_its_items_change,
    ),
    (
        "menu_choice::a_click_runs_the_item_the_menu_opened_with",
        a_click_runs_the_item_the_menu_opened_with,
    ),
    (
        "menu_choice::return_runs_the_item_the_menu_opened_with",
        return_runs_the_item_the_menu_opened_with,
    ),
    (
        "menu_choice::an_accessibility_press_runs_the_item_the_menu_opened_with",
        an_accessibility_press_runs_the_item_the_menu_opened_with,
    ),
    (
        "menu_choice::the_release_that_opened_the_menu_is_no_choice",
        the_release_that_opened_the_menu_is_no_choice,
    ),
    (
        "menu_choice::a_choice_long_after_a_key_that_chose_nothing_still_runs",
        a_choice_long_after_a_key_that_chose_nothing_still_runs,
    ),
    (
        "menu_choice::a_submenu_item_runs_as_the_menu_opened_with_it",
        a_submenu_item_runs_as_the_menu_opened_with_it,
    ),
    (
        "menu_choice::an_item_disabled_after_the_choice_still_runs",
        an_item_disabled_after_the_choice_still_runs,
    ),
    (
        "menu_choice::a_context_menu_item_disabled_after_the_choice_still_runs",
        a_context_menu_item_disabled_after_the_choice_still_runs,
    ),
    (
        "menu_choice::a_key_equivalent_moved_to_another_row_runs_the_one_on_screen",
        a_key_equivalent_moved_to_another_row_runs_the_one_on_screen,
    ),
    (
        "menu_choice::an_accessibility_press_in_a_context_menu_still_runs",
        an_accessibility_press_in_a_context_menu_still_runs,
    ),
    (
        "menu_choice::the_bar_shows_its_changes_once_a_context_menu_has_closed",
        the_bar_shows_its_changes_once_a_context_menu_has_closed,
    ),
    (
        "menu_choice::an_open_bar_menu_is_a_snapshot",
        an_open_bar_menu_is_a_snapshot,
    ),
    (
        "menu_choice::a_click_queued_behind_the_choice_opens_the_updated_menu",
        a_click_queued_behind_the_choice_opens_the_updated_menu,
    ),
    (
        "menu_choice::an_accessibility_press_after_a_key_that_chose_nothing_runs_its_item",
        an_accessibility_press_after_a_key_that_chose_nothing_runs_its_item,
    ),
];

fn mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("main thread")
}

/// An event's time: now.
fn now() -> f64 {
    NSProcessInfo::processInfo().systemUptime()
}

const DOWN: (&str, u16) = ("\u{f701}", 125);
const RIGHT: (&str, u16) = ("\u{f703}", 124);
const RETURN: (&str, u16) = ("\r", 36);

/// A key pressed and released, as the menu's tracking loop gets it.
fn press((characters, code): (&str, u16)) {
    let characters = NSString::from_str(characters);
    for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
        let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            kind,
            NSPoint::new(0.0, 0.0),
            NSEventModifierFlags::empty(),
            now(),
            0,
            None,
            &characters,
            &characters,
            false,
            code,
        );
        let app = NSApplication::sharedApplication(mtm());
        app.postEvent_atStart(&event.expect("a key event"), false);
    }
}

/// Command-K as the system delivers it, to this process only: AppKit does
/// not match an event it did not get from there against key equivalents.
fn press_command_k() {
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventCreateKeyboardEvent(source: *mut u8, key: u16, down: bool) -> *mut u8;
        fn CGEventSetFlags(event: *mut u8, flags: u64);
        fn CGEventPostToPid(pid: i32, event: *mut u8);
        fn CFRelease(event: *mut u8);
    }
    const COMMAND: u64 = 0x10_0000;
    for down in [true, false] {
        // SAFETY: `down` is C's `bool`; the created event is checked,
        // passed on while alive and released once.
        unsafe {
            let event = CGEventCreateKeyboardEvent(std::ptr::null_mut(), 40, down);
            assert!(!event.is_null(), "no key event");
            CGEventSetFlags(event, COMMAND);
            CGEventPostToPid(std::process::id() as i32, event);
            CFRelease(event);
        }
    }
}

fn macos_major() -> isize {
    let version = NSProcessInfo::processInfo().operatingSystemVersion();
    version.majorVersion
}

/// Where the pointer was, and is again once dropped. Before macOS 27 an
/// open menu asks where the pointer is rather than where the event says it
/// was, so there the tests move it.
struct Pointer(Option<NSPoint>);

impl Pointer {
    fn keep() -> Self {
        Pointer((macos_major() < 27).then(NSEvent::mouseLocation))
    }

    /// Move the pointer to `point` of the screen, its origin at the bottom.
    fn warp(point: NSPoint) {
        #[link(name = "CoreGraphics", kind = "framework")]
        extern "C" {
            fn CGWarpMouseCursorPosition(point: NSPoint) -> i32;
        }
        let main = NSScreen::screens(mtm()).objectAtIndex(0);
        let top = main.frame().size.height;
        // SAFETY: the function takes a `CGPoint` by value and returns a
        // `CGError`.
        unsafe { CGWarpMouseCursorPosition(NSPoint::new(point.x, top - point.y)) };
    }
}

impl Drop for Pointer {
    fn drop(&mut self) {
        if let Some(point) = self.0 {
            Self::warp(point);
        }
    }
}

/// Mouse events on `item` of the menu on screen.
fn mouse(pointer: &Pointer, item: &NSMenuItem, kinds: &[NSEventType]) {
    let app = NSApplication::sharedApplication(mtm());
    let frame = item.accessibilityFrame();
    let (x, y) = (
        frame.origin.x + frame.size.width / 2.0,
        frame.origin.y + frame.size.height / 2.0,
    );
    if pointer.0.is_some() {
        Pointer::warp(NSPoint::new(x, y));
    }
    let windows = app.windows();
    let window = windows
        .iter()
        .find(|w| {
            let class = w.class().name().to_string_lossy().into_owned();
            w.isVisible() && class.contains("PopupMenu")
        })
        .expect("the menu's window");
    let origin = window.frame().origin;
    for &kind in kinds {
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,
            NSPoint::new(x - origin.x, y - origin.y),
            NSEventModifierFlags::empty(),
            now(),
            window.windowNumber(),
            None,
            0,
            1,
            1.0,
        );
        app.postEvent_atStart(&event.expect("a mouse event"), false);
    }
}

fn title(item: &NSMenuItem) -> String {
    item.title().to_string()
}

fn first(menu: &NSMenu) -> Retained<NSMenuItem> {
    menu.itemAtIndex(0).expect("an item")
}

fn only_item(driver: &MacosTestDriver) -> StatusItemId {
    let ids = driver.status_item_ids();
    assert_eq!(ids.len(), 1, "expected one status item, got {ids:?}");
    ids[0]
}

/// An app with a status item whose menu `menu` builds.
fn app_with(menu: impl Fn() -> Menu + 'static) -> App {
    App::new()
        .status_item(move || StatusItem::new("Appliance").menu(menu()))
        .window(Window::new("Host", || Text::new("host").into()).size(240.0, 80.0))
}

/// Open the menu of `driver`'s status item and run `step` in its tracking
/// loop every 50 ms with the number of the step, from 1, until the menu
/// closes; it gives up on one that stays open. Then let the action through.
fn while_open(driver: &mut MacosTestDriver, mut step: impl FnMut(&NSMenu, usize) + 'static) {
    const STEPS: usize = 80;
    let id = only_item(driver);
    let menu = driver.status_item_menu(id).expect("menu");
    // Out of the way of the menu: an item opened under it is highlighted.
    let pointer = Pointer::keep();
    if pointer.0.is_some() {
        let screen = NSScreen::screens(mtm()).objectAtIndex(0).frame().size;
        Pointer::warp(NSPoint::new(screen.width / 2.0, 1.0));
    }
    let mut n = 0;
    let stayed = Rc::new(Cell::new(false));
    let gave_up = stayed.clone();
    driver.act_on_next_status_menu(move || {
        n += 1;
        if n == STEPS {
            gave_up.set(true);
            menu.cancelTracking();
            return true;
        }
        step(&menu, n);
        false
    });
    driver
        .click_status_item(id, PointerButton::Primary)
        .expect("the menu opens");
    driver.pump(SETTLE);
    assert!(!stayed.get(), "the choice did not close the menu");
}

/// Run `step` every 50 ms that a menu is being tracked, with the number of
/// the step, from 1, until it returns `true`.
fn while_tracking(mut step: impl FnMut(usize) -> bool + 'static) {
    let mut n = 0;
    let step = RefCell::new(move || {
        n += 1;
        step(n)
    });
    let block = block2::RcBlock::new(move |timer: NonNull<NSTimer>| {
        if step.borrow_mut()() {
            // SAFETY: the timer is alive while its block runs.
            unsafe { timer.as_ref() }.invalidate();
        }
    });
    // SAFETY: the block takes the timer, as the API requires, and the mode
    // is AppKit's immutable constant.
    unsafe {
        let timer = NSTimer::timerWithTimeInterval_repeats_block(0.05, true, &block);
        NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSEventTrackingRunLoopMode);
    }
}

/// The step the menu is chosen from at.
const CHOICE: usize = 8;

/// A status menu whose only item is renamed every 50 ms, "Item 1", "Item
/// 2", before the choice and after it. `choose` runs at every step, and
/// makes the choice at step [`CHOICE`]; what ran must be what the menu
/// opened with, which it showed all along.
fn choose_while_it_changes(in_submenu: bool, mut choose: impl FnMut(&NSMenuItem, usize) + 'static) {
    let count = signal(0usize);
    let ran: Rc<RefCell<Vec<String>>> = Rc::default();
    let log = ran.clone();
    let mut driver = driver(app_with(move || {
        let (title, log) = (format!("Item {}", count.get()), log.clone());
        let name = title.clone();
        let item = MenuItem::new(title, move || log.borrow_mut().push(name.clone()));
        if in_submenu {
            Menu::new("").submenu(Menu::new("More").item(item))
        } else {
            Menu::new("").item(item)
        }
    }));
    let the_item = move |menu: &NSMenu| {
        let item = first(menu);
        if in_submenu {
            first(&item.submenu().expect("the submenu"))
        } else {
            item
        }
    };
    let set = driver.core().handle().setter(&count);
    let seen: Rc<RefCell<String>> = Rc::default();
    let read = seen.clone();
    while_open(&mut driver, move |menu, n| {
        let item = the_item(menu);
        if n == CHOICE {
            *read.borrow_mut() = title(&item);
        }
        choose(&item, n);
        // Posted after the event, and run before AppKit takes it.
        set.set(n);
    });
    assert_eq!(*seen.borrow(), "Item 0", "the open menu changed");
    assert_eq!(*ran.borrow(), ["Item 0"]);
    // What came after it shows the next time.
    let menu = driver.status_item_menu(only_item(&driver)).expect("menu");
    let after = title(&the_item(&menu));
    let last: usize = after["Item ".len()..].parse().expect("a number");
    // At least what came with the choice: AppKit may close the menu before
    // the next step.
    assert!(last >= CHOICE, "the updates were lost: {after:?}");
}

fn a_click_runs_the_item_the_menu_opened_with() {
    let pointer = Pointer::keep();
    choose_while_it_changes(false, move |item, n| match n {
        4 => mouse(&pointer, item, &[NSEventType::MouseMoved]),
        CHOICE => mouse(
            &pointer,
            item,
            &[NSEventType::LeftMouseDown, NSEventType::LeftMouseUp],
        ),
        _ => {}
    });
}

fn return_runs_the_item_the_menu_opened_with() {
    choose_while_it_changes(false, |_, n| match n {
        4 => press(DOWN),
        CHOICE => press(RETURN),
        _ => {}
    });
}

/// AppKit acts on the press in a later turn of its loop, with nothing to
/// say when it was made.
fn an_accessibility_press_runs_the_item_the_menu_opened_with() {
    choose_while_it_changes(false, |item, n| {
        if n == CHOICE {
            item.accessibilityPerformPress();
        }
    });
}

/// The click that opens the menu ends with a release over the status item,
/// the last event AppKit handled if the user then chooses through an
/// accessibility client. The choice is the press, not that release.
fn the_release_that_opened_the_menu_is_no_choice() {
    let ran = Log::default();
    let (log, on) = (ran.clone(), signal(true));
    let mut driver = driver(app_with(move || {
        Menu::new("").item(logs("Stop", &log).enabled(on))
    }));
    let set = driver.core().handle().setter(&on);
    let status = driver.status_item(only_item(&driver)).expect("the item");
    while_open(&mut driver, move |menu, n| match n {
        3 => {
            click_the_status_item(&status, NSEventType::LeftMouseUp);
        }
        CHOICE => {
            first(menu).accessibilityPerformPress();
        }
        n if n > CHOICE => set.set(false),
        _ => {}
    });
    assert_eq!(*ran.borrow(), ["Stop"]);
}

/// A press or release over the status item, queued for AppKit. Returns
/// whether the system has placed the item in the menu bar, where a click
/// can reach it.
fn click_the_status_item(item: &NSStatusItem, kind: NSEventType) -> bool {
    let button = item.button(mtm()).expect("a button");
    let window = button.window().expect("the status item's window");
    let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind,
        NSPoint::new(4.0, 4.0),
        NSEventModifierFlags::empty(),
        now(),
        window.windowNumber(),
        None,
        0,
        1,
        0.0,
    );
    let app = NSApplication::sharedApplication(mtm());
    app.postEvent_atStart(&event.expect("a mouse event"), false);
    window.frame().size.height > 0.0
}

/// A key that chose nothing changes nothing about a choice made later,
/// whose item is disabled before its action.
fn a_choice_long_after_a_key_that_chose_nothing_still_runs() {
    let on = signal(true);
    let ran = Rc::new(Cell::new(0));
    let r = ran.clone();
    let mut driver = driver(app_with(move || {
        let r = r.clone();
        Menu::new("").item(MenuItem::new("Stop", move || r.set(r.get() + 1)).enabled(on))
    }));
    let set = driver.core().handle().setter(&on);
    while_open(&mut driver, move |_, n| match n {
        2 => press(DOWN),
        4 => press(("5", 23)),
        21 => press(RETURN),
        n if n > 21 => set.set(false),
        _ => {}
    });
    assert_eq!(ran.get(), 1);
}

fn a_submenu_item_runs_as_the_menu_opened_with_it() {
    choose_while_it_changes(true, |_, n| match n {
        2 => press(DOWN),
        4 => press(RIGHT),
        CHOICE => press(RETURN),
        _ => {}
    });
}

/// The item is disabled in the half second between the choice and its
/// action: it runs, and reads disabled the next time the menu opens.
fn an_item_disabled_after_the_choice_still_runs() {
    let on = signal(true);
    let ran = Rc::new(Cell::new(0));
    let r = ran.clone();
    let mut driver = driver(app_with(move || {
        let r = r.clone();
        Menu::new("").item(MenuItem::new("Stop", move || r.set(r.get() + 1)).enabled(on))
    }));
    let set = driver.core().handle().setter(&on);
    while_open(&mut driver, move |_, n| match n {
        4 => press(DOWN),
        CHOICE => press(RETURN),
        n if n > CHOICE => set.set(false),
        _ => {}
    });
    assert_eq!(ran.get(), 1);
    let menu = driver.status_item_menu(only_item(&driver)).expect("menu");
    assert!(!first(&menu).isEnabled(), "the change was lost");
}

/// The status item is removed at step `remove` of its open menu, whose item
/// is pressed at step `press`. Returns how often that ran, and the last
/// step.
fn remove_while_open(remove: usize, press: usize) -> (u32, usize) {
    let ran = Rc::new(Cell::new(0));
    let r = ran.clone();
    let mut driver = driver(app_with(move || {
        let r = r.clone();
        Menu::new("").item(MenuItem::new("Stop", move || r.set(r.get() + 1)))
    }));
    let (id, apply) = (only_item(&driver), driver.applier());
    let last = Rc::new(Cell::new(0));
    let steps = last.clone();
    while_open(&mut driver, move |menu, n| {
        steps.set(n);
        if n == remove {
            apply(vec![Mutation::SetStatusItem { id, item: None }]);
        }
        if n == press {
            first(menu).accessibilityPerformPress();
        }
    });
    driver.pump(SETTLE);
    let reached = last.get() >= remove;
    assert_eq!(driver.status_item_ids().is_empty(), reached, "{last:?}");
    (ran.get(), last.get())
}

/// Removing a status item is no change of its menu to hold back: the menu
/// closes at once.
fn a_removed_status_item_closes_its_menu_and_runs_nothing() {
    let (ran, last) = remove_while_open(CHOICE, CHOICE);
    assert_eq!(ran, 0, "the item ran, though its menu was gone");
    assert!(last < CHOICE + 20, "the menu stayed open: {last}");
    assert!(remove_while_open(CHOICE, usize::MAX).1 < CHOICE + 20);
}

/// In the half second between the choice and its action.
fn a_status_item_removed_after_the_choice_runs_nothing() {
    let (ran, last) = remove_while_open(CHOICE + 1, CHOICE);
    // AppKit may close the menu with no step after the choice.
    assert_eq!(ran, u32::from(last == CHOICE));
}

/// An app with a context menu, "Stop" and "Other", and a menu bar, whose
/// items log their titles; each is enabled by its signal.
fn context_app(ran: &Log, stop: Signal<bool>, bar: Signal<bool>) -> App {
    let (log, bar_log) = (ran.clone(), ran.clone());
    App::new()
        .window(
            Window::new("Host", move || {
                let log = log.clone();
                Surface::new()
                    .height(60.0)
                    .context_menu(move || {
                        Menu::new("")
                            .item(logs("Stop", &log).enabled(stop))
                            .item(MenuItem::new("Other", || {}))
                    })
                    .into()
            })
            .size(240.0, 80.0),
        )
        .menu_bar(move || {
            MenuBar::new().menu(Menu::new("File").item(logs("Export", &bar_log).enabled(bar)))
        })
}

type Log = Rc<RefCell<Vec<String>>>;

/// An item that logs its title.
fn logs(title: &str, log: &Log) -> MenuItem {
    let (name, log) = (title.to_string(), log.clone());
    MenuItem::new(title, move || log.borrow_mut().push(name.clone()))
}

/// Choose "Stop" of [`context_app`]'s context menu with `choose`, and run
/// `after` at every step that follows.
fn choose_from_context_menu(
    driver: &mut MacosTestDriver,
    choose: impl Fn(&NSMenu) + 'static,
    after: impl Fn() + 'static,
) {
    make_key(driver, WindowId(1));
    let surface = only(driver, WidgetKind::Surface);
    let mut n = 0;
    driver.act_on_next_context_menu(move |menu| {
        n += 1;
        match n {
            CHOICE => choose(menu),
            n if n > CHOICE => after(),
            _ => {}
        }
        n == 80
    });
    driver
        .context_click(surface, 4.0, 4.0, false)
        .expect("the menu opens");
}

/// The same in a context menu, whose items change only in their state.
fn a_context_menu_item_disabled_after_the_choice_still_runs() {
    let (ran, on) = (Log::default(), signal(true));
    let mut driver = driver(context_app(&ran, on, signal(true)));
    let set = driver.core().handle().setter(&on);
    let choose = |_: &NSMenu| {
        press(DOWN);
        press(RETURN);
    };
    choose_from_context_menu(&mut driver, choose, move || set.set(false));
    driver.pump(SETTLE);
    assert_eq!(*ran.borrow(), ["Stop"]);
}

/// An accessibility press comes with no event.
fn an_accessibility_press_in_a_context_menu_still_runs() {
    let (ran, on) = (Log::default(), signal(true));
    let mut driver = driver(context_app(&ran, on, signal(true)));
    let set = driver.core().handle().setter(&on);
    let choose = |menu: &NSMenu| {
        first(menu).accessibilityPerformPress();
    };
    choose_from_context_menu(&mut driver, choose, move || set.set(false));
    driver.pump(SETTLE);
    assert_eq!(*ran.borrow(), ["Stop"]);
}

/// The item is checked in the half second between the choice and its
/// action, whose handler still sees the menu as it was.
fn a_context_menus_choice_is_delivered_before_its_items_change() {
    let on = signal(false);
    let shown: Rc<RefCell<Option<Retained<NSMenuItem>>>> = Rc::default();
    let seen = Rc::new(Cell::new(None));
    let (item, log) = (shown.clone(), seen.clone());
    let mut driver = driver(
        App::new().window(
            Window::new("Host", move || {
                let (item, log) = (item.clone(), log.clone());
                Surface::new()
                    .height(60.0)
                    .context_menu(move || {
                        let (item, log) = (item.clone(), log.clone());
                        let read = move || log.set(item.borrow().as_ref().map(|i| i.state()));
                        Menu::new("").item(MenuItem::new("Pin", read).checked(on))
                    })
                    .into()
            })
            .size(240.0, 80.0),
        ),
    );
    let set = driver.core().handle().setter(&on);
    let choose = move |menu: &NSMenu| {
        *shown.borrow_mut() = Some(first(menu));
        press(DOWN);
        press(RETURN);
    };
    choose_from_context_menu(&mut driver, choose, move || set.set(true));
    driver.pump(SETTLE);
    assert_eq!(seen.get(), Some(0), "Some(1) is checked");
}

/// What the app changes in the menu bar while a context menu is open is
/// there as soon as that has closed.
fn the_bar_shows_its_changes_once_a_context_menu_has_closed() {
    let (ran, stop, bar) = (Log::default(), signal(true), signal(true));
    let mut driver = driver(context_app(&ran, stop, bar));
    let handle = driver.core().handle();
    let (set_stop, set_bar) = (handle.setter(&stop), handle.setter(&bar));
    let choose = |_: &NSMenu| {
        press(DOWN);
        press(RETURN);
    };
    choose_from_context_menu(&mut driver, choose, move || {
        set_stop.set(false);
        set_bar.set(false);
    });
    assert_eq!(*ran.borrow(), ["Stop"]);
    let export = driver.choose_menu_item(&["File", "Export"]);
    assert!(export.is_err(), "still enabled");
    driver.pump(SETTLE);
    assert_eq!(*ran.borrow(), ["Stop"]);
}

/// The menu of the app's bar stays as it opened, through more rebuilds
/// than one, and the choice runs its handler; then the newest bar is there,
/// and the handlers of the one that was open are gone, with no other menu
/// opened.
fn an_open_bar_menu_is_a_snapshot() {
    let (ran, count) = (Log::default(), signal(0usize));
    let log = ran.clone();
    // One token per bar, which its item's handler holds.
    let bars: Rc<RefCell<Vec<std::rc::Weak<()>>>> = Rc::default();
    let built = bars.clone();
    let host = Window::new("Host", || Text::new("host").into()).size(240.0, 80.0);
    let mut driver = driver(App::new().window(host).menu_bar(move || {
        let title = format!("Item {}", count.get());
        let (log, token) = (log.clone(), Rc::new(()));
        built.borrow_mut().push(Rc::downgrade(&token));
        let run = move || {
            let _held = &token;
            log.borrow_mut().push(title.clone());
        };
        let item = MenuItem::new(format!("Item {}", count.get()), run);
        MenuBar::new().menu(Menu::new("File").item(item))
    }));
    make_key(&mut driver, WindowId(1));
    let set = driver.core().handle().setter(&count);
    let bar = || {
        let bar = NSApplication::sharedApplication(mtm()).mainMenu();
        bar.expect("the menu bar")
    };
    let file = |bar: &NSMenu| {
        bar.itemWithTitle(&NSString::from_str("File"))
            .expect("File")
    };
    let menu = file(&bar()).submenu().expect("its menu");
    let seen = Rc::new(RefCell::new(String::new()));
    let (opened, alive) = (bars.clone(), Rc::new(Cell::new(false)));
    let kept = alive.clone();
    let read = seen.clone();
    while_tracking(move |n| {
        if n == CHOICE {
            *read.borrow_mut() = title(&first(&menu));
            kept.set(opened.borrow()[0].upgrade().is_some());
            first(&menu).accessibilityPerformPress();
        }
        set.set(n);
        if n == 80 {
            menu.cancelTracking();
        }
        n == 80
    });
    file(&bar()).accessibilityPerformPress();
    wait_for(&mut driver, "the choice", |_| !ran.borrow().is_empty());
    assert_eq!(*seen.borrow(), "Item 0", "the open menu changed");
    assert_eq!(*ran.borrow(), ["Item 0"]);
    assert!(alive.get(), "the open bar lost its handlers");
    driver.pump(SETTLE);
    let live = bars
        .borrow()
        .iter()
        .filter(|b| b.upgrade().is_some())
        .count();
    assert_eq!(live, 1, "of {} bars", bars.borrow().len());
    assert!(
        bars.borrow()[0].upgrade().is_none(),
        "the closed bar is kept"
    );
    let after = title(&first(&file(&bar()).submenu().expect("its menu")));
    assert_ne!(after, "Item 0", "the updates were lost");
}

/// The shortcut beside "Stop" moves to "Start" while the key is on its way
/// to AppKit, which looks it up in the menu only then: "Stop" is what the
/// user saw it run.
fn a_key_equivalent_moved_to_another_row_runs_the_one_on_screen() {
    let (ran, moved) = (Log::default(), signal(false));
    let log = ran.clone();
    let mut driver = driver(app_with(move || {
        let (mut stop, mut start) = (logs("Stop", &log), logs("Start", &log));
        let key = Shortcut::primary('k');
        if moved.get() {
            start = start.shortcut(key);
        } else {
            stop = stop.shortcut(key);
        }
        Menu::new("").item(stop).item(start)
    }));
    let set = driver.core().handle().setter(&moved);
    while_open(&mut driver, move |_, n| {
        if n == CHOICE {
            press_command_k();
            set.set(true);
        }
    });
    assert_eq!(*ran.borrow(), ["Stop"]);
}

/// The click that opens the menu again is in the queue behind the choice,
/// so AppKit takes it before its loop turns: the update the first opening
/// held is in the second.
fn a_click_queued_behind_the_choice_opens_the_updated_menu() {
    let (count, again) = (signal(0usize), Rc::new(Cell::new(false)));
    let status: Rc<RefCell<Option<Retained<NSStatusItem>>>> = Rc::default();
    let (item, reopen) = (status.clone(), again.clone());
    let mut driver = driver(app_with(move || {
        let (item, reopen) = (item.clone(), reopen.clone());
        let title = format!("Item {}", count.get());
        Menu::new("").item(MenuItem::new(title, move || {
            let item = item.borrow();
            let item = item.as_ref().expect("the status item");
            // The release of the click that opened the menu, without which
            // AppKit ignores the press, as no user's.
            click_the_status_item(item, NSEventType::LeftMouseUp);
            reopen.set(click_the_status_item(item, NSEventType::LeftMouseDown));
        }))
    }));
    *status.borrow_mut() = driver.status_item(only_item(&driver));
    // The system places the item in its own time, or never.
    driver.pump_until(Duration::from_secs(2), |_| {
        let item = status.borrow();
        let button = item.as_ref().and_then(|item| item.button(mtm()));
        let window = button.and_then(|button| button.window());
        window.is_some_and(|window| window.frame().size.height > 0.0)
    });
    let set = driver.core().handle().setter(&count);
    let seen: Rc<RefCell<Option<String>>> = Rc::default();
    let (titles, opened) = (seen.clone(), again.clone());
    let done = Rc::new(Cell::new(false));
    let finished = done.clone();
    let openings = Rc::new(Cell::new(0));
    let opening = openings.clone();
    let count_it = block2::RcBlock::new(move |_: NonNull<NSNotification>| {
        opening.set(opening.get() + 1);
    });
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: the name is AppKit's immutable constant; the block takes the
    // notification, and runs on this thread, which posts it.
    let observer = unsafe {
        let name = Some(NSMenuDidBeginTrackingNotification);
        center.addObserverForName_object_queue_usingBlock(name, None, None, &count_it)
    };
    while_open(&mut driver, move |menu, n| match n {
        4 => set.set(1),
        CHOICE => {
            first(menu).accessibilityPerformPress();
            let (titles, opened) = (titles.clone(), opened.clone());
            let (old, status) = (menu.retain(), status.clone());
            let finished = finished.clone();
            // Set by the choice: the next menu tracked is the reopened one.
            // Any later one closes too, so that none stays on screen.
            while_tracking(move |_| {
                if opened.get() {
                    let new = status.borrow().as_ref().and_then(|item| item.menu(mtm()));
                    let new = new.expect("the new menu");
                    // What is on screen, of the two: the first to open.
                    let on_screen = if is_open(&old) { &old } else { &new };
                    let title = title(&first(on_screen));
                    titles.borrow_mut().get_or_insert(title);
                    on_screen.cancelTracking();
                }
                finished.get()
            });
        }
        _ => {}
    });
    driver.pump(SETTLE);
    // Before macOS 27 the system passes on clicks in the menu bar itself,
    // and a queued event opens no status menu. Later it does, in its own
    // time: `pump` returns as soon as nothing happens.
    if again.get() && macos_major() >= 27 {
        wait_for(&mut driver, "the second opening", |_| openings.get() >= 2);
        driver.pump(SETTLE);
    }
    done.set(true);
    // SAFETY: the observer the centre returned.
    unsafe { center.removeObserver((*observer).as_ref()) };
    let opened_again = openings.get() >= 2;
    assert!(opened_again || !again.get() || macos_major() < 27);
    if opened_again {
        assert_eq!(seen.borrow().as_deref(), Some("Item 1"));
    }
}

/// Whether `menu` is on screen: AppKit knows where its items are.
fn is_open(menu: &NSMenu) -> bool {
    first(menu).accessibilityFrame().size.height > 0.0
}

/// A key the menu has no use for, and a choice with no event of its own
/// after it: the item is the one on screen.
fn an_accessibility_press_after_a_key_that_chose_nothing_runs_its_item() {
    choose_while_it_changes(false, |item, n| match n {
        2 => press(DOWN),
        4 => press(("5", 23)),
        CHOICE => {
            item.accessibilityPerformPress();
        }
        _ => {}
    });
}
