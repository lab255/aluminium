//! A status item's popover (`WindowPlacement::StatusItem`,
//! `status_item_popover`): a borderless panel under the item, closed when
//! it loses key as its dismissal says, announced as a dialog the item
//! links to. See "Status item popovers" in `docs/BACKEND_CONTRACT.md`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Mutation, StatusItemId};
use aluminium_core::{Dismissal, Key, Modifiers, OverlayHandle, Popover, WindowId};
use aluminium_macos::MacosTestDriver;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAccessibility, NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask};
use objc2_foundation::NSRect;

use super::common::{driver, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "status_popover::a_status_items_popover_is_a_dialog_panel_hanging_from_the_item",
        a_status_items_popover_is_a_dialog_panel_hanging_from_the_item,
    ),
    (
        "status_popover::a_status_items_popover_closes_when_another_window_takes_key",
        a_status_items_popover_closes_when_another_window_takes_key,
    ),
    (
        "status_popover::a_popover_that_escape_only_dismisses_stays_when_it_loses_key",
        a_popover_that_escape_only_dismisses_stays_when_it_loses_key,
    ),
    (
        "status_popover::a_popover_stays_where_it_opened_when_its_item_goes_away",
        a_popover_stays_where_it_opened_when_its_item_goes_away,
    ),
    (
        "status_popover::a_popover_opened_from_another_app_keeps_the_keyboard",
        a_popover_opened_from_another_app_keeps_the_keyboard,
    ),
    (
        "status_popover::a_second_panel_from_the_item_keeps_its_link",
        a_second_panel_from_the_item_keeps_its_link,
    ),
];

fn mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("main thread")
}

/// The popover's window: the first the app opens.
const PANEL: WindowId = WindowId(2);
/// The app's own window, opened at launch.
const HOST: WindowId = WindowId(1);

struct Shown {
    handle: Rc<RefCell<Option<OverlayHandle>>>,
    dismissed: Rc<Cell<u32>>,
    /// Who had the keyboard at each dismissal, for a failure's message.
    dismissals: Rc<RefCell<Vec<String>>>,
}

/// The key window and the frontmost app, as a dismissal saw them.
fn keyboard_now() -> String {
    let app = objc2_app_kit::NSApplication::sharedApplication(mtm());
    let key = app.keyWindow().map(|w| {
        format!(
            "{:?} ({})",
            w.title().to_string(),
            w.class().name().to_string_lossy()
        )
    });
    let front = objc2_app_kit::NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .and_then(|a| a.localizedName())
        .map(|n| n.to_string());
    format!(
        "key window {key:?}, app active {}, frontmost {front:?}",
        app.isActive()
    )
}

/// An accessory app with a small host window and one status item whose
/// click shows a popover with a text field, dismissed as `dismissal` says.
fn popover_app(dismissal: Dismissal) -> (MacosTestDriver, StatusItemId, Shown) {
    let handle: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    let dismissed = Rc::new(Cell::new(0));
    let dismissals: Rc<RefCell<Vec<String>>> = Rc::default();
    let (h, d, notes) = (handle.clone(), dismissed.clone(), dismissals.clone());
    let mut driver = driver(
        App::new()
            .activation_policy(aluminium_core::ActivationPolicy::Accessory)
            .quit_on_last_window_closed(false)
            .window(Window::new("Host", || Text::new("host").into()).size(240.0, 80.0))
            .status_item(move || {
                let (h, d, notes) = (h.clone(), d.clone(), notes.clone());
                StatusItem::new("Panel")
                    .tooltip("Panel status")
                    .on_click(move |_| {
                        let (d, notes) = (d.clone(), notes.clone());
                        let shown = Popover::new(|| {
                            Column::new()
                                .child(Text::new("Details"))
                                .child(TextInput::new().a11y_label("Note"))
                                .into()
                        })
                        .dismissal(dismissal)
                        .size(240.0, 120.0)
                        .on_dismiss(move || {
                            d.set(d.get() + 1);
                            notes.borrow_mut().push(keyboard_now());
                        })
                        .show();
                        *h.borrow_mut() = Some(shown);
                    })
            }),
    );
    settle_activation(&mut driver);
    let ids = driver.status_item_ids();
    assert_eq!(ids.len(), 1, "one status item: {ids:?}");
    (
        driver,
        ids[0],
        Shown {
            handle,
            dismissed,
            dismissals,
        },
    )
}

/// Start from an app that is active with its host window key, and stays
/// so. Activation is asynchronous: the launch's, and the system's after a
/// previous test's panel closed, can land after the first click (on CI's
/// runner the app was seen to deactivate just as the panel showed, with no
/// other app taking the front), and a panel that loses key closes.
fn settle_activation(driver: &mut MacosTestDriver) {
    let app = objc2_app_kit::NSApplication::sharedApplication(mtm());
    for _ in 0..3 {
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
        driver.pump_until(Duration::from_secs(5), |d| {
            app.isActive() && d.window(HOST).is_some_and(|w| w.isKeyWindow())
        });
        let lost = driver.pump_until(Duration::from_secs(1), |d| {
            !app.isActive() || !d.window(HOST).is_some_and(|w| w.isKeyWindow())
        });
        if !lost {
            return;
        }
    }
}

/// Click the item and wait for its panel to be key.
fn open(driver: &mut MacosTestDriver, item: StatusItemId, shown: &Shown) -> Retained<NSWindow> {
    driver
        .click_status_item(item, PointerButton::Primary)
        .expect("the item takes the click");
    let key = driver.pump_until(Duration::from_secs(5), |d| {
        d.window(PANEL).is_some_and(|w| w.isKeyWindow())
    });
    let panel = driver.window(PANEL).unwrap_or_else(|| {
        // Which step failed: the click, or the panel closed again (it
        // lost key, which closes it).
        let handle = shown.handle.borrow();
        panic!(
            "the popover's window opened: handler ran {}, open {:?}, dismissed {} ({:?}), \
             now {}",
            handle.is_some(),
            handle.as_ref().map(|h| h.is_open()),
            shown.dismissed.get(),
            shown.dismissals.borrow(),
            keyboard_now()
        )
    });
    assert!(key, "the panel is key");
    panel
}

/// After Escape closed a panel that had the keyboard: the app frontmost
/// before is activated again, which the system does a little later. Wait
/// for it, so it does not take the keyboard from the next test's panel.
fn await_previous_app(driver: &mut MacosTestDriver) {
    let app = objc2_app_kit::NSApplication::sharedApplication(mtm());
    driver.pump_until(Duration::from_secs(3), |_| !app.isActive());
}

/// The item's button on screen, while it is shown.
fn button_frame(driver: &MacosTestDriver, item: StatusItemId) -> Option<NSRect> {
    let item = driver.status_item(item)?;
    let button = item.button(mtm())?;
    let window = button.window()?;
    let rect = window.convertRectToScreen(button.convertRect_toView(button.bounds(), None));
    let display = window.screen()?.frame();
    // An item the system never placed (as in a test process) has its
    // button off the display's edge.
    let on = rect.origin.y >= display.origin.y
        && rect.origin.y + rect.size.height <= display.origin.y + display.size.height
        && rect.origin.x >= display.origin.x
        && rect.origin.x + rect.size.width <= display.origin.x + display.size.width;
    (window.isVisible() && on).then_some(rect)
}

fn a_status_items_popover_is_a_dialog_panel_hanging_from_the_item() {
    let (mut driver, item, shown) = popover_app(Dismissal::OutsideOrEscape);
    // Where the item is as the panel opens: the system may place a test
    // process's item only later, and the panel is placed once.
    let before = button_frame(&driver, item);
    let panel = open(&mut driver, item, &shown);
    assert!(
        !panel.styleMask().contains(NSWindowStyleMask::Titled),
        "no title bar"
    );
    assert!(!panel.isOpaque(), "the popover surface paints the panel");
    assert!(panel.hasShadow());
    assert!(panel.isExcludedFromWindowsMenu());
    assert_eq!(panel.level(), 101, "the pop-up menu level");
    // Full-screen spaces: auxiliary, and only that (NSWindow.h allows one
    // of the full-screen behaviours).
    let behavior = panel.collectionBehavior();
    assert!(behavior.contains(NSWindowCollectionBehavior::FullScreenAuxiliary));
    assert!(!behavior.contains(NSWindowCollectionBehavior::FullScreenNone));
    assert!(!behavior.contains(NSWindowCollectionBehavior::FullScreenPrimary));
    // Assistive apps: a dialog of the app, named, reached from the item.
    assert_eq!(
        panel
            .accessibilitySubrole()
            .map(|s| s.to_string())
            .as_deref(),
        Some("AXDialog")
    );
    assert_eq!(
        panel.accessibilityTitle().map(|s| s.to_string()).as_deref(),
        Some("Panel status"),
        "named by the item's tooltip"
    );
    let button = driver
        .status_item(item)
        .and_then(|i| i.button(mtm()))
        .expect("the item's button");
    let linked = button
        .accessibilityLinkedUIElements()
        .expect("linked elements");
    let panel_ptr = Retained::as_ptr(&panel).cast::<AnyObject>();
    assert!(
        linked
            .iter()
            .any(|e| std::ptr::eq(Retained::as_ptr(&e), panel_ptr)),
        "the item's button links to the panel"
    );
    // Where: under the item, its leading edge at the button's (inside the
    // work area); centred when the button was not on screen as it opened.
    let frame = panel.frame();
    let area = panel.screen().expect("on a display").visibleFrame();
    // 4 pt below the button, but no higher than the work area's top (a
    // menu bar taller than the button's place in it, as on CI's runner).
    let hangs = |button: NSRect| {
        let top = (button.origin.y - 4.0).min(area.origin.y + area.size.height);
        let lead = button
            .origin
            .x
            .min(area.origin.x + area.size.width - frame.size.width);
        ((frame.origin.y + frame.size.height) - top).abs() < 1.0
            && (frame.origin.x - lead).abs() < 1.0
    };
    // Centred as AppKit centres: a little above the middle of the work
    // area.
    let middle = area.origin.x + (area.size.width - frame.size.width) / 2.0;
    let centred = (frame.origin.x - middle).abs() < 1.0;
    let after = button_frame(&driver, item);
    // The system may move the item (others come and go) after the panel
    // was placed: it hangs from where the button was on one side of it.
    match (before, after) {
        (Some(was), Some(button)) => assert!(
            hangs(was) || hangs(button),
            "4 pt below {was:?} (as it opened) or {button:?}: {frame:?}"
        ),
        (None, Some(button)) => assert!(
            centred || hangs(button),
            "placed while opening: under {button:?} or centred: {frame:?}"
        ),
        (_, None) => assert!(centred, "centred: {frame:?} vs x {middle}"),
    }
    assert!(shown.handle.borrow().as_ref().unwrap().is_open());
    // Escape closes it, once.
    driver
        .key_press(PANEL, Key::Escape, Modifiers::NONE)
        .expect("Escape");
    driver.pump(SETTLE);
    assert!(driver.window(PANEL).is_none(), "Escape closed it");
    await_previous_app(&mut driver);
    assert_eq!(shown.dismissed.get(), 1);
    assert!(
        button
            .accessibilityLinkedUIElements()
            .is_none_or(|l| l.is_empty()),
        "the link goes with the panel"
    );
}

fn a_status_items_popover_closes_when_another_window_takes_key() {
    let (mut driver, item, shown) = popover_app(Dismissal::OutsideOrEscape);
    let _panel = open(&mut driver, item, &shown);
    let host = driver.window(HOST).expect("the host window");
    host.makeKeyAndOrderFront(None);
    let closed = driver.pump_until(Duration::from_secs(5), |d| d.window(PANEL).is_none());
    assert!(closed, "losing key closed it");
    assert_eq!(shown.dismissed.get(), 1, "on_dismiss ran once");
    assert!(!shown.handle.borrow().as_ref().unwrap().is_open());
    assert!(host.isKeyWindow(), "the window the user went to keeps key");
}

fn a_popover_that_escape_only_dismisses_stays_when_it_loses_key() {
    let (mut driver, item, shown) = popover_app(Dismissal::EscapeOnly);
    let panel = open(&mut driver, item, &shown);
    let host = driver.window(HOST).expect("the host window");
    host.makeKeyAndOrderFront(None);
    driver.run_for(Duration::from_millis(300));
    assert!(driver.window(PANEL).is_some(), "still open");
    assert!(panel.isVisible());
    assert_eq!(shown.dismissed.get(), 0);
    panel.makeKeyAndOrderFront(None);
    driver.pump(SETTLE);
    driver
        .key_press(PANEL, Key::Escape, Modifiers::NONE)
        .expect("Escape");
    driver.pump(SETTLE);
    assert!(driver.window(PANEL).is_none(), "Escape closes it");
    await_previous_app(&mut driver);
    assert_eq!(shown.dismissed.get(), 1);
}

fn a_popover_stays_where_it_opened_when_its_item_goes_away() {
    let (mut driver, item, shown) = popover_app(Dismissal::OutsideOrEscape);
    let panel = open(&mut driver, item, &shown);
    let before = panel.frame();
    driver.apply(vec![Mutation::SetStatusItem {
        id: item,
        item: None,
    }]);
    driver.run_for(Duration::from_millis(300));
    assert!(driver.status_item(item).is_none(), "the item is gone");
    assert!(driver.window(PANEL).is_some(), "the panel stays open");
    assert!(panel.isKeyWindow(), "and keeps the keyboard");
    let after = panel.frame();
    assert_eq!(
        (
            after.origin.x,
            after.origin.y,
            after.size.width,
            after.size.height
        ),
        (
            before.origin.x,
            before.origin.y,
            before.size.width,
            before.size.height
        ),
        "where it opened"
    );
    assert_eq!(shown.dismissed.get(), 0);
    // It is still dismissed as before.
    driver
        .key_press(PANEL, Key::Escape, Modifiers::NONE)
        .expect("Escape");
    driver.pump(SETTLE);
    assert!(driver.window(PANEL).is_none());
    assert_eq!(shown.dismissed.get(), 1);
}

/// The usual way in: the user is in another app and clicks the item. The
/// app activates as the panel shows, and the panel keeps the keyboard
/// (activating does not hand it to the app's other window).
fn a_popover_opened_from_another_app_keeps_the_keyboard() {
    let (mut driver, item, shown) = popover_app(Dismissal::OutsideOrEscape);
    let app = objc2_app_kit::NSApplication::sharedApplication(mtm());
    let finder = objc2_app_kit::NSRunningApplication::runningApplicationsWithBundleIdentifier(
        &objc2_foundation::NSString::from_str("com.apple.finder"),
    );
    let Some(finder) = finder.firstObject() else {
        eprintln!("no Finder running: skipped");
        return;
    };
    #[allow(deprecated)]
    finder.activateWithOptions(objc2_app_kit::NSApplicationActivationOptions::empty());
    let left = driver.pump_until(Duration::from_secs(5), |_| !app.isActive());
    assert!(left, "Finder took the keyboard");
    let panel = open(&mut driver, item, &shown);
    // Activation finishes after the panel shows; give it time to.
    driver.run_for(Duration::from_millis(500));
    assert!(app.isActive(), "the app activated");
    assert!(driver.window(PANEL).is_some(), "the panel stays open");
    assert!(panel.isKeyWindow(), "with the keyboard");
    assert_eq!(shown.dismissed.get(), 0);
    driver
        .key_press(PANEL, Key::Escape, Modifiers::NONE)
        .expect("Escape");
    driver.pump(SETTLE);
    assert!(driver.window(PANEL).is_none());
    await_previous_app(&mut driver);
    assert!(!app.isActive(), "Finder has the keyboard back");
}

/// #96's review: clicking the item again while its panel is open opens a
/// new panel, and the first closes as it loses key. The item's button
/// links to the new panel: closing the first does not clear its link.
fn a_second_panel_from_the_item_keeps_its_link() {
    let (mut driver, item, shown) = popover_app(Dismissal::OutsideOrEscape);
    let first = open(&mut driver, item, &shown);
    driver
        .click_status_item(item, PointerButton::Primary)
        .expect("the item takes the click");
    const SECOND: WindowId = WindowId(3);
    let key = driver.pump_until(Duration::from_secs(5), |d| {
        d.window(SECOND).is_some_and(|w| w.isKeyWindow()) && d.window(PANEL).is_none()
    });
    assert!(key, "the second panel is key and the first closed");
    assert!(!first.isVisible());
    let second = driver.window(SECOND).expect("the second panel");
    let button = driver
        .status_item(item)
        .and_then(|i| i.button(mtm()))
        .expect("the item's button");
    let linked = button
        .accessibilityLinkedUIElements()
        .expect("the button links to the open panel");
    let second_ptr = Retained::as_ptr(&second).cast::<AnyObject>();
    assert!(
        linked
            .iter()
            .any(|e| std::ptr::eq(Retained::as_ptr(&e), second_ptr)),
        "to the second panel"
    );
    driver
        .key_press(SECOND, Key::Escape, Modifiers::NONE)
        .expect("Escape");
    driver.pump(SETTLE);
    assert!(driver.window(SECOND).is_none());
    await_previous_app(&mut driver);
    assert!(
        button
            .accessibilityLinkedUIElements()
            .is_none_or(|l| l.is_empty()),
        "the link goes with the panel"
    );
}
