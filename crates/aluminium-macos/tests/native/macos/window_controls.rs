//! `Window::resizable`, `minimizable`, `zoomable` and `closable`: what is
//! off is off by every path the user has, shown against a window where the
//! same path works; and `Window::placement`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{WindowId, WindowPlacement};
use aluminium_core::runtime::{on_close_requested, CloseDecision, WindowHandle};
use aluminium_core::{Key, MenuRole, Modifiers};
use aluminium_macos::MacosTestDriver;

use objc2::rc::Retained;
use objc2::{msg_send, sel, MainThreadMarker};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSMenuItem,
    NSWindow, NSWindowButton,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString, NSValue};

use super::common::{driver, make_key, wait_for, QUIET, SETTLE};
use super::window::SavedFrames;

pub const TESTS: &[(&str, fn())] = &[
    (
        "window_controls::a_window_the_user_may_not_close_refuses_every_path",
        a_window_the_user_may_not_close_refuses_every_path,
    ),
    (
        "window_controls::a_window_the_user_may_not_minimise_refuses_every_path",
        a_window_the_user_may_not_minimise_refuses_every_path,
    ),
    (
        "window_controls::a_window_the_user_may_not_zoom_refuses_every_path_and_still_resizes",
        a_window_the_user_may_not_zoom_refuses_every_path_and_still_resizes,
    ),
    (
        "window_controls::the_apps_own_zoom_and_minimise_items_and_their_shortcuts_refuse_too",
        the_apps_own_zoom_and_minimise_items_and_their_shortcuts_refuse_too,
    ),
    (
        "window_controls::a_window_of_fixed_size_refuses_every_path",
        a_window_of_fixed_size_refuses_every_path,
    ),
    (
        "window_controls::a_window_of_fixed_size_restores_only_its_place",
        a_window_of_fixed_size_restores_only_its_place,
    ),
    (
        "window_controls::a_window_opens_where_the_app_placed_it",
        a_window_opens_where_the_app_placed_it,
    ),
    (
        "window_controls::a_saved_frame_comes_before_the_placement",
        a_saved_frame_comes_before_the_placement,
    ),
];

const W: WindowId = WindowId(1);

fn mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("main thread")
}

thread_local! {
    /// The window `app` built last.
    static OPENED: RefCell<Option<WindowHandle>> = const { RefCell::new(None) };
}

/// A window with a counter of how often its `on_close_requested` was asked
/// (it always refuses, so the window is there for the next path).
fn app(asked: &Rc<Cell<usize>>, shape: impl Fn(Window) -> Window) -> App {
    let asked = asked.clone();
    App::new().window(shape(
        Window::new("Controls", move || {
            let asked = asked.clone();
            OPENED.set(WindowHandle::current());
            on_close_requested(move || {
                asked.set(asked.get() + 1);
                CloseDecision::Cancel
            });
            Text::new("content").into()
        })
        .size(400.0, 300.0)
        .placement(WindowPlacement::At { x: 200.0, y: 120.0 }),
    ))
}

fn mouse(window: &NSWindow, kind: NSEventType, at: NSPoint, clicks: isize) -> Retained<NSEvent> {
    NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind,
        at,
        NSEventModifierFlags::empty(),
        objc2_foundation::NSProcessInfo::processInfo().systemUptime(),
        window.windowNumber(),
        None,
        0,
        clicks,
        1.0,
    )
    .expect("a mouse event")
}

/// A press and release at `at` (window coordinates, y up), through the
/// event queue, as the window server delivers them. A title-bar button
/// tracks the press in a loop of its own, so the release waits in the queue.
fn click(driver: &mut MacosTestDriver, window: &NSWindow, at: NSPoint, clicks: isize) {
    let app = NSApplication::sharedApplication(mtm());
    for kind in [NSEventType::LeftMouseDown, NSEventType::LeftMouseUp] {
        app.postEvent_atStart(&mouse(window, kind, at, clicks), false);
    }
    driver.run_for(QUIET);
}

/// Press the left button at `from`, drag to `to` and release.
fn drag(driver: &mut MacosTestDriver, window: &NSWindow, from: NSPoint, to: NSPoint) {
    let app = NSApplication::sharedApplication(mtm());
    let mid = NSPoint::new((from.x + to.x) / 2.0, (from.y + to.y) / 2.0);
    for (kind, at) in [
        (NSEventType::LeftMouseDown, from),
        (NSEventType::LeftMouseDragged, mid),
        (NSEventType::LeftMouseDragged, to),
        (NSEventType::LeftMouseUp, to),
    ] {
        app.postEvent_atStart(&mouse(window, kind, at, 1), false);
    }
    driver.run_for(QUIET);
}

fn button(window: &NSWindow, kind: NSWindowButton) -> Retained<objc2_app_kit::NSButton> {
    window.standardWindowButton(kind).expect("the button")
}

fn click_button(driver: &mut MacosTestDriver, window: &NSWindow, kind: NSWindowButton) {
    let button = button(window, kind);
    let bounds = button.bounds();
    let centre = NSPoint::new(bounds.size.width / 2.0, bounds.size.height / 2.0);
    let at = button.convertPoint_toView(centre, None);
    click(driver, window, at, 1);
}

/// The item of the standard Window menu sending `action`.
fn window_item(action: objc2::runtime::Sel) -> Retained<NSMenuItem> {
    let menu = NSApplication::sharedApplication(mtm())
        .windowsMenu()
        .expect("the Window menu");
    menu.update(); // validates the items, as opening the menu does
    menu.itemArray()
        .iter()
        .find(|item| item.action() == Some(action))
        .expect("the item")
}

/// Command-`key`, a real key-down offered to the key window and then the
/// menu bar, as AppKit does.
fn command(driver: &mut MacosTestDriver, window: &NSWindow, key: &str, code: u16) {
    let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,
        NSPoint::new(0.0, 0.0),
        NSEventModifierFlags::Command,
        0.0,
        window.windowNumber(),
        None,
        &NSString::from_str(key),
        &NSString::from_str(key),
        false,
        code,
    )
    .expect("a key event");
    NSApplication::sharedApplication(mtm()).postEvent_atStart(&event, false);
    driver.run_for(QUIET);
}

/// The middle of the title bar.
fn title_bar(window: &NSWindow) -> NSPoint {
    let frame = window.frame();
    NSPoint::new(frame.size.width / 2.0, frame.size.height - 12.0)
}

/// Ask the window to close by each path there is; returns the paths that
/// reached the app.
fn close_paths(driver: &mut MacosTestDriver, asked: &Rc<Cell<usize>>) -> Vec<&'static str> {
    let window = make_key(driver, W);
    let mut reached = Vec::new();
    let mut note = |path, asked: &Rc<Cell<usize>>| {
        if asked.replace(0) > 0 {
            reached.push(path);
        }
    };
    asked.set(0);
    click_button(driver, &window, NSWindowButton::CloseButton);
    note("click", asked);
    button(&window, NSWindowButton::CloseButton).accessibilityPerformPress();
    driver.run_for(QUIET);
    note("accessibility press", asked);
    command(driver, &window, "w", 13);
    note("Command-W", asked);
    if window_item(sel!(performClose:)).isEnabled() {
        asked.set(1);
    }
    note("menu item enabled", asked);
    window.performClose(None);
    driver.run_for(QUIET);
    note("performClose:", asked);
    reached
}

fn a_window_the_user_may_not_close_refuses_every_path() {
    let asked = Rc::new(Cell::new(0));
    let mut open = driver(app(&asked, |w| w));
    assert_eq!(
        close_paths(&mut open, &asked),
        [
            "click",
            "accessibility press",
            "Command-W",
            "menu item enabled",
            "performClose:"
        ],
        "each path works by default"
    );
    drop(open);

    let mut kept = driver(app(&asked, |w| w.closable(false)));
    assert_eq!(close_paths(&mut kept, &asked), Vec::<&str>::new());
    let window = kept.window(W).expect("still open");
    assert!(window.isVisible());
    let others = [
        NSWindowButton::MiniaturizeButton,
        NSWindowButton::ZoomButton,
    ];
    assert!(others.iter().all(|k| button(&window, *k).isEnabled()));
    // The app closes it as any other.
    kept.core()
        .handle()
        .run_on_ui(|| OPENED.with_borrow(|w| w.as_ref().expect("the window").close()))
        .expect("the UI accepts work");
    wait_for(&mut kept, "the app closing its window", |d| {
        d.window(W).is_none()
    });
}

/// Minimise the window by each path; returns those that worked.
fn minimise_paths(driver: &mut MacosTestDriver) -> Vec<&'static str> {
    let window = make_key(driver, W);
    let mut worked = Vec::new();
    let mut check = |driver: &mut MacosTestDriver, path| {
        let minimised = driver.pump_until(SETTLE * 3, |_| window.isMiniaturized());
        if minimised {
            worked.push(path);
            window.deminiaturize(None);
            wait_for(driver, "the window coming back", |_| {
                !window.isMiniaturized() && window.isVisible()
            });
            make_key(driver, W);
        }
    };
    click_button(driver, &window, NSWindowButton::MiniaturizeButton);
    check(driver, "click");
    button(&window, NSWindowButton::MiniaturizeButton).accessibilityPerformPress();
    check(driver, "accessibility press");
    command(driver, &window, "m", 46);
    check(driver, "Command-M");
    window.setAccessibilityMinimized(true);
    check(driver, "accessibility minimized");
    if window_item(sel!(performMiniaturize:)).isEnabled() {
        worked.push("menu item enabled");
    }
    worked
}

fn a_window_the_user_may_not_minimise_refuses_every_path() {
    let asked = Rc::new(Cell::new(0));
    let mut open = driver(app(&asked, |w| w));
    let by_default = minimise_paths(&mut open);
    drop(open);
    assert_eq!(
        by_default,
        [
            "click",
            "accessibility press",
            "Command-M",
            "accessibility minimized",
            "menu item enabled"
        ],
        "each path works by default"
    );
    let mut kept = driver(app(&asked, |w| w.minimizable(false)));
    assert_eq!(minimise_paths(&mut kept), Vec::<&str>::new());
}

/// Zoom the window by each path (not full screen, which would take the
/// display); returns those that changed its frame.
fn zoom_paths(driver: &mut MacosTestDriver) -> Vec<&'static str> {
    let window = make_key(driver, W);
    let start = window.frame();
    let mut worked = Vec::new();
    let mut check = |driver: &mut MacosTestDriver, path| {
        if driver.pump_until(SETTLE * 3, |_| window.frame() != start) {
            worked.push(path);
            driver.run_for(SETTLE * 2);
            window.setFrame_display(start, true);
            driver.run_for(QUIET);
        }
    };
    click(driver, &window, title_bar(&window), 1);
    click(driver, &window, title_bar(&window), 2);
    check(driver, "title bar double click");
    window.performZoom(None);
    check(driver, "performZoom:");
    window.zoom(None);
    check(driver, "zoom:");
    if window_item(sel!(performZoom:)).isEnabled() {
        worked.push("menu item enabled");
    }
    if button(&window, NSWindowButton::ZoomButton).isEnabled() {
        worked.push("button enabled");
    }
    worked
}

/// Change the window's size as the user can; returns the paths that did.
fn resize_paths(driver: &mut MacosTestDriver) -> Vec<&'static str> {
    let window = make_key(driver, W);
    let start = window.frame();
    let mut worked = Vec::new();
    let mut check = |driver: &mut MacosTestDriver, path| {
        driver.run_for(QUIET);
        if window.frame().size != start.size {
            worked.push(path);
        }
        window.setFrame_display(start, true);
        driver.run_for(QUIET);
    };
    let edge = NSPoint::new(start.size.width - 1.0, 100.0);
    drag(driver, &window, edge, NSPoint::new(edge.x + 60.0, 100.0));
    check(driver, "edge drag");
    // Where an assistive app (a window manager, Voice Control) that sets
    // the window's size ends up. Not through `setAccessibilityFrame:` or
    // `accessibilitySetValue:forAttribute:`: called from inside the process
    // they do nothing once another window of it has had a sheet.
    let settable: bool = unsafe {
        msg_send![&*window, accessibilityIsAttributeSettable: &*NSString::from_str("AXSize")]
    };
    if settable {
        let bigger = NSValue::new(NSSize::new(500.0, 350.0));
        let () = unsafe { msg_send![&*window, accessibilitySetSizeAttribute: &*bigger] };
    }
    check(driver, "accessibility size");
    if settable {
        worked.push("AXSize settable");
    }
    let full: bool = unsafe {
        msg_send![&*window, accessibilityIsAttributeSettable: &*NSString::from_str("AXFullScreen")]
    };
    if full {
        worked.push("AXFullScreen settable");
    }
    worked
}

fn a_window_the_user_may_not_zoom_refuses_every_path_and_still_resizes() {
    let asked = Rc::new(Cell::new(0));
    let mut open = driver(app(&asked, |w| w));
    let by_default = zoom_paths(&mut open);
    let sizes = resize_paths(&mut open);
    drop(open);
    assert_eq!(
        by_default,
        [
            "title bar double click",
            "performZoom:",
            "zoom:",
            "menu item enabled",
            "button enabled"
        ],
        "each path works by default"
    );
    assert_eq!(
        sizes,
        [
            "edge drag",
            "accessibility size",
            "AXSize settable",
            "AXFullScreen settable"
        ],
        "each path works by default"
    );
    let mut kept = driver(app(&asked, |w| w.zoomable(false)));
    let (zooms, resizes) = (zoom_paths(&mut kept), resize_paths(&mut kept));
    assert_eq!(zooms, Vec::<&str>::new());
    assert_eq!(
        resizes,
        ["edge drag", "accessibility size", "AXSize settable"],
        "it resizes, and has no full screen"
    );
}

/// A Window menu of the app's own, its Zoom and Minimize role items with
/// shortcuts of its choosing: a resizable window that may be neither
/// zoomed nor minimised refuses both by item and by shortcut. The same
/// items and shortcuts work on a window that allows them.
fn the_apps_own_zoom_and_minimise_items_and_their_shortcuts_refuse_too() {
    use aluminium_core::Shortcut;
    let with_menu = |app: App| {
        app.menu_bar(|| {
            MenuBar::new().menu(
                Menu::new("Window")
                    .item(
                        MenuItem::role(MenuRole::Zoom)
                            .shortcut(Shortcut::new(Key::Character('j'), Modifiers::PRIMARY)),
                    )
                    .item(
                        MenuItem::role(MenuRole::Minimize)
                            .shortcut(Shortcut::new(Key::Character('k'), Modifiers::PRIMARY)),
                    ),
            )
        })
    };
    let item = |action| {
        let menu = NSApplication::sharedApplication(mtm())
            .mainMenu()
            .expect("the menu bar");
        menu.update();
        menu.itemArray()
            .iter()
            .filter_map(|top| top.submenu())
            .flat_map(|sub| {
                sub.update();
                sub.itemArray().iter().collect::<Vec<_>>()
            })
            .find(|i| i.action() == Some(action) && !i.keyEquivalent().to_string().is_empty())
            .map(|i| i.isEnabled())
    };
    let paths = |driver: &mut MacosTestDriver| {
        let window = make_key(driver, W);
        let start = window.frame();
        let mut worked = Vec::new();
        if item(sel!(performZoom:)) == Some(true) {
            worked.push("Zoom item enabled");
        }
        if item(sel!(performMiniaturize:)) == Some(true) {
            worked.push("Minimize item enabled");
        }
        command(driver, &window, "j", 38);
        if driver.pump_until(SETTLE * 3, |_| window.frame() != start) {
            worked.push("Zoom shortcut");
            window.setFrame_display(start, true);
            driver.run_for(QUIET);
        }
        command(driver, &window, "k", 40);
        if driver.pump_until(SETTLE * 3, |_| window.isMiniaturized()) {
            worked.push("Minimize shortcut");
            window.deminiaturize(None);
            wait_for(driver, "the window coming back", |_| {
                !window.isMiniaturized() && window.isVisible()
            });
        }
        worked
    };
    let asked = Rc::new(Cell::new(0));
    let mut open = driver(with_menu(app(&asked, |w| w)));
    let by_default = paths(&mut open);
    drop(open);
    assert_eq!(
        by_default,
        [
            "Zoom item enabled",
            "Minimize item enabled",
            "Zoom shortcut",
            "Minimize shortcut"
        ],
        "each path works by default"
    );
    let mut kept = driver(with_menu(app(&asked, |w| {
        w.zoomable(false).minimizable(false)
    })));
    assert_eq!(paths(&mut kept), Vec::<&str>::new());
}

fn a_window_of_fixed_size_refuses_every_path() {
    let asked = Rc::new(Cell::new(0));
    let mut fixed = driver(app(&asked, |w| w.resizable(false)));
    let (zooms, resizes) = (zoom_paths(&mut fixed), resize_paths(&mut fixed));
    assert_eq!(zooms, Vec::<&str>::new());
    assert_eq!(resizes, Vec::<&str>::new());
}

/// Open `window`, move and size its frame as the user would, and close it:
/// its frame is saved. Returns the saved frame.
fn save_a_frame(window: Window) -> NSRect {
    let mut first =
        MacosTestDriver::with_frame_autosave(App::new().window(window)).expect("driver");
    first.pump(SETTLE);
    let native = first.window(W).expect("window 1");
    let area = native.screen().expect("a screen").visibleFrame();
    let frame = NSRect::new(
        NSPoint::new(area.origin.x + 70.0, area.origin.y + 90.0),
        NSSize::new(460.0, 330.0),
    );
    native.setFrame_display(frame, true);
    first.run_for(QUIET);
    native.frame()
}

/// The window's top-left corner from its display's work area's, y down.
fn top_left(driver: &MacosTestDriver) -> (f64, f64) {
    let window = driver.window(W).expect("window 1");
    let (frame, area) = (
        window.frame(),
        window.screen().expect("a screen").visibleFrame(),
    );
    (
        frame.origin.x - area.origin.x,
        area.origin.y + area.size.height - (frame.origin.y + frame.size.height),
    )
}

fn named(name: &str) -> Window {
    Window::new("Placed", || Text::new("placed").into())
        .size(360.0, 240.0)
        .autosave(name)
}

/// A window of fixed size comes back where the user left it, at the app's
/// size, even when the saved frame has another (an earlier version of the
/// app let the user resize it).
fn a_window_of_fixed_size_restores_only_its_place() {
    const NAME: &str = "w5c5-test-fixed";
    let _saved = SavedFrames::cleared(&[NAME]);
    let saved = save_a_frame(named(NAME));
    let mut second =
        MacosTestDriver::with_frame_autosave(App::new().window(named(NAME).resizable(false)))
            .expect("driver");
    second.pump(SETTLE);
    let window = second.window(W).expect("window 1");
    let frame = window.frame();
    let content = window.contentRectForFrameRect(frame).size;
    assert_eq!((content.width, content.height), (360.0, 240.0));
    assert_eq!(frame.origin.x, saved.origin.x);
    assert_eq!(
        frame.origin.y + frame.size.height,
        saved.origin.y + saved.size.height,
        "its top edge is where the user left it"
    );
}

/// `At` is the window's top-left corner in its display's work area, also
/// with a toolbar that makes its frame taller, and kept on screen;
/// `Centered` is AppKit's own centre, for the second window of an app too.
fn a_window_opens_where_the_app_placed_it() {
    let place = |placement| {
        Window::new("Placed", || Text::new("placed").into())
            .size(360.0, 240.0)
            .placement(placement)
    };
    let at = driver(App::new().window(place(WindowPlacement::At { x: 60.0, y: 40.0 })));
    assert_eq!(top_left(&at), (60.0, 40.0));
    drop(at);
    let with_toolbar = driver(
        App::new().window(
            place(WindowPlacement::At { x: 60.0, y: 40.0 })
                .toolbar(|| Toolbar::new().item(ToolbarItem::button("Go"))),
        ),
    );
    assert_eq!(top_left(&with_toolbar), (60.0, 40.0));
    drop(with_toolbar);
    let far = driver(App::new().window(place(WindowPlacement::At { x: 1.0e6, y: 1.0e6 })));
    let window = far.window(W).expect("window 1");
    let (frame, area) = (
        window.frame(),
        window.screen().expect("a screen").visibleFrame(),
    );
    assert_eq!(
        (frame.origin.x + frame.size.width, frame.origin.y),
        (area.origin.x + area.size.width, area.origin.y),
        "the far corner of the work area"
    );
    drop(far);
    // Partly off the work area, at each edge: moved back just inside.
    for (x, y) in [(-50.0, 20.0), (20.0, -50.0), (1.0e4, 20.0), (20.0, 1.0e4)] {
        let part = driver(App::new().window(place(WindowPlacement::At { x, y })));
        let window = part.window(W).expect("window 1");
        let (frame, area) = (
            window.frame(),
            window.screen().expect("a screen").visibleFrame(),
        );
        let inside = frame.origin.x >= area.origin.x
            && frame.origin.y >= area.origin.y
            && frame.origin.x + frame.size.width <= area.origin.x + area.size.width
            && frame.origin.y + frame.size.height <= area.origin.y + area.size.height;
        assert!(inside, "({x}, {y}): {frame:?} in {area:?}");
        let (left, top) = top_left(&part);
        let room = (
            area.size.width - frame.size.width,
            area.size.height - frame.size.height,
        );
        let want_left = if x < 0.0 {
            0.0
        } else if x > 1.0e3 {
            room.0
        } else {
            20.0
        };
        let want_top = if y < 0.0 {
            0.0
        } else if y > 1.0e3 {
            room.1
        } else {
            20.0
        };
        assert_eq!((left, top), (want_left, want_top), "({x}, {y})");
        drop(part);
    }
    // The primary display, with no key window of the app's.
    let primary = driver(App::new().window(place(WindowPlacement::At { x: 60.0, y: 40.0 })));
    let mtm = objc2::MainThreadMarker::new().expect("main thread");
    let first = objc2_app_kit::NSScreen::screens(mtm)
        .firstObject()
        .expect("a display");
    let on = primary
        .window(W)
        .and_then(|w| w.screen())
        .expect("on a display");
    assert_eq!(on.frame(), first.frame(), "the primary display");
    drop(primary);
    let two = driver(
        App::new()
            .window(place(WindowPlacement::Auto))
            .window(place(WindowPlacement::Centered)),
    );
    let second = two.window(WindowId(2)).expect("window 2");
    let frame = second.frame();
    second.center();
    assert_eq!(second.frame(), frame, "already centred");
    let first = two.window(W).expect("window 1");
    let area = first.screen().expect("a screen").visibleFrame();
    let middle = area.origin.x + area.size.width / 2.0;
    assert!((frame.origin.x + frame.size.width / 2.0 - middle).abs() <= 1.0);
}

/// The user's own place wins over the app's: `placement` is for the first
/// time the window opens.
fn a_saved_frame_comes_before_the_placement() {
    const NAME: &str = "w5c5-test-placed";
    let _saved = SavedFrames::cleared(&[NAME]);
    let window = || named(NAME).placement(WindowPlacement::At { x: 10.0, y: 10.0 });
    {
        let mut first =
            MacosTestDriver::with_frame_autosave(App::new().window(window())).expect("driver");
        first.pump(SETTLE);
        assert_eq!(top_left(&first), (10.0, 10.0), "nothing saved yet");
    }
    let saved = save_a_frame(window());
    let mut second =
        MacosTestDriver::with_frame_autosave(App::new().window(window())).expect("driver");
    second.pump(SETTLE);
    assert_eq!(second.window(W).expect("window 1").frame(), saved);
}
