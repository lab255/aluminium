//! Choosing from a menu that the app goes on changing: the item runs as
//! the user saw it when they chose it (`appkit/menu_choice.rs`).
//!
//! AppKit sends the action about half a second after the choice, so these
//! tests choose as the user does, with events in the open menu's own
//! tracking loop or an accessibility press, and change the app's state on
//! both sides of it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{StatusItemId, WidgetKind};
use aluminium_core::WindowId;
use aluminium_macos::MacosTestDriver;

use objc2::MainThreadMarker;
use objc2_app_kit::{NSAccessibility, NSApplication, NSEvent, NSEventModifierFlags, NSEventType};
use objc2_app_kit::{NSMenu, NSMenuItem, NSScreen};
use objc2_foundation::{NSPoint, NSProcessInfo, NSString};

use super::common::{driver, make_key, only, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "menu_choice::a_click_runs_the_item_as_it_read_when_clicked",
        a_click_runs_the_item_as_it_read_when_clicked,
    ),
    (
        "menu_choice::return_runs_the_item_as_it_read_when_pressed",
        return_runs_the_item_as_it_read_when_pressed,
    ),
    (
        "menu_choice::an_accessibility_press_runs_the_item_as_it_read_when_pressed",
        an_accessibility_press_runs_the_item_as_it_read_when_pressed,
    ),
    (
        "menu_choice::the_release_that_opened_the_menu_is_no_choice",
        the_release_that_opened_the_menu_is_no_choice,
    ),
    (
        "menu_choice::a_choice_made_while_updates_wait_for_another_holds_them_again",
        a_choice_made_while_updates_wait_for_another_holds_them_again,
    ),
    (
        "menu_choice::a_submenu_item_runs_as_it_read_when_chosen",
        a_submenu_item_runs_as_it_read_when_chosen,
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
        "menu_choice::a_key_that_chooses_nothing_only_delays_updates",
        a_key_that_chooses_nothing_only_delays_updates,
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

/// Where the pointer was, and is again once dropped. Before macOS 27 an
/// open menu asks where the pointer is rather than where the event says it
/// was, so there the tests move it.
struct Pointer(Option<NSPoint>);

impl Pointer {
    fn keep() -> Self {
        let version = NSProcessInfo::processInfo().operatingSystemVersion();
        Pointer((version.majorVersion < 27).then(NSEvent::mouseLocation))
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

fn first(menu: &NSMenu) -> objc2::rc::Retained<NSMenuItem> {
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

/// The step the menu is chosen from at.
const CHOICE: usize = 8;

/// A status menu whose only item is renamed every 50 ms, "Item 1", "Item
/// 2", before the choice and after it. `choose` runs at every step, and
/// makes the choice at step [`CHOICE`]; what ran must be what it read then.
fn choose_while_it_changes(
    in_submenu: bool,
    changes_at_choice: bool,
    mut choose: impl FnMut(&NSMenuItem, usize) + 'static,
) {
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
        // After the event was made, so applied before AppKit takes it.
        if n != CHOICE || changes_at_choice {
            set.set(n);
        }
    });
    // Live until the choice.
    assert_eq!(*seen.borrow(), format!("Item {}", CHOICE - 1));
    assert_eq!(*ran.borrow(), [seen.borrow().clone()]);
    // What came after it shows the next time.
    let menu = driver.status_item_menu(only_item(&driver)).expect("menu");
    let after = title(&the_item(&menu));
    let last: usize = after["Item ".len()..].parse().expect("a number");
    assert!(last > CHOICE, "the updates were lost: {after:?}");
}

fn a_click_runs_the_item_as_it_read_when_clicked() {
    let pointer = Pointer::keep();
    choose_while_it_changes(false, true, move |item, n| match n {
        4 => mouse(&pointer, item, &[NSEventType::MouseMoved]),
        CHOICE => mouse(
            &pointer,
            item,
            &[NSEventType::LeftMouseDown, NSEventType::LeftMouseUp],
        ),
        _ => {}
    });
}

fn return_runs_the_item_as_it_read_when_pressed() {
    choose_while_it_changes(false, true, |_, n| match n {
        4 => press(DOWN),
        CHOICE => press(RETURN),
        _ => {}
    });
}

/// AppKit acts on the press in a later turn of its loop, with nothing to
/// say when it was made: an update in that instant counts as before it.
fn an_accessibility_press_runs_the_item_as_it_read_when_pressed() {
    choose_while_it_changes(false, false, |item, n| {
        if n == CHOICE {
            item.accessibilityPerformPress();
        }
    });
}

/// The click that opens the menu ends with a release over the status item,
/// the last event AppKit handled if the user then chooses through an
/// accessibility client. The choice is the press, not that release.
fn the_release_that_opened_the_menu_is_no_choice() {
    choose_while_it_changes(false, false, |item, n| match n {
        3 => release_over_the_status_item(),
        CHOICE => {
            item.accessibilityPerformPress();
        }
        _ => {}
    });
}

/// The release of a click on the status item, as AppKit gets it.
fn release_over_the_status_item() {
    let app = NSApplication::sharedApplication(mtm());
    let windows = app.windows();
    let window = windows
        .iter()
        .find(|w| {
            let class = w.class().name().to_string_lossy().into_owned();
            w.isVisible() && class.contains("StatusBar")
        })
        .expect("the status item's window");
    let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        NSEventType::LeftMouseUp,
        NSPoint::new(4.0, 4.0),
        NSEventModifierFlags::empty(),
        now(),
        window.windowNumber(),
        None,
        0,
        1,
        0.0,
    );
    app.postEvent_atStart(&event.expect("a mouse event"), false);
}

/// A key that chose nothing holds updates for a second. A real choice near
/// the end of it keeps them out until its own action has been sent.
fn a_choice_made_while_updates_wait_for_another_holds_them_again() {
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
        // About 0.85 s later: the action comes after the second is over.
        21 => press(RETURN),
        n if n > 21 => set.set(false),
        _ => {}
    });
    assert_eq!(ran.get(), 1);
}

fn a_submenu_item_runs_as_it_read_when_chosen() {
    choose_while_it_changes(true, true, |_, n| match n {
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

/// The same in a context menu, whose items change only in their state.
/// Before the choice a change shows at once.
fn a_context_menu_item_disabled_after_the_choice_still_runs() {
    let (on, other) = (signal(true), signal(true));
    let ran = Rc::new(Cell::new(0));
    let r = ran.clone();
    let mut driver = driver(
        App::new().window(
            Window::new("Host", move || {
                let r = r.clone();
                Surface::new()
                    .height(60.0)
                    .context_menu(move || {
                        let r = r.clone();
                        Menu::new("")
                            .item(MenuItem::new("Stop", move || r.set(r.get() + 1)).enabled(on))
                            .item(MenuItem::new("Other", || {}).enabled(other))
                    })
                    .into()
            })
            .size(240.0, 80.0),
        ),
    );
    let handle = driver.core().handle();
    let (set, set_other) = (handle.setter(&on), handle.setter(&other));
    make_key(&mut driver, WindowId(1));
    let surface = only(&driver, WidgetKind::Surface);
    let mut n = 0;
    driver.act_on_next_context_menu(move || {
        n += 1;
        match n {
            3 => set_other.set(false),
            4 => press(DOWN),
            CHOICE => press(RETURN),
            n if n > CHOICE => set.set(false),
            _ => {}
        }
        n == 80
    });
    driver
        .context_click(surface, 4.0, 4.0, false)
        .expect("the menu opens");
    driver.pump(SETTLE);
    assert_eq!(ran.get(), 1);
}

/// A key that chooses nothing may look like a choice: the menu is live
/// again a moment later, and the choice that follows runs what it reads.
fn a_key_that_chooses_nothing_only_delays_updates() {
    let count = signal(0usize);
    let ran: Rc<RefCell<Vec<usize>>> = Rc::default();
    let log = ran.clone();
    let mut driver = driver(app_with(move || {
        let (n, log) = (count.get(), log.clone());
        Menu::new("").item(MenuItem::new(format!("Item {n}"), move || {
            log.borrow_mut().push(n)
        }))
    }));
    let set = driver.core().handle().setter(&count);
    let seen: Rc<RefCell<Vec<String>>> = Rc::default();
    let read = seen.clone();
    while_open(&mut driver, move |menu, n| {
        match n {
            4 => press(DOWN),
            6 => press(("5", 23)),
            // More than a second later.
            40 => {
                read.borrow_mut().push(title(&first(menu)));
                press(RETURN);
            }
            _ => {}
        }
        set.set(n);
    });
    assert_eq!(*seen.borrow(), ["Item 39"], "the menu is live again");
    assert_eq!(*ran.borrow(), [39]);
}
