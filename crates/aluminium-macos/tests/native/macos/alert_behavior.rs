//! What each `AlertBehavior` blocks, and what each `WindowActivation` does
//! when a window opens.

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::time::Duration;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{
    choose_files, show_alert, ActivationPolicy, AlertBehavior, AlertButton, AlertOptions,
    ButtonRole, DialogPresentation, FileDialogOptions, Key, WidgetKind, WindowActivation, WindowId,
};
use aluminium_macos::MacosTestDriver;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSApplicationActivationOptions, NSApplicationActivationPolicy,
    NSButton, NSControlStateValueOff, NSControlTextDidChangeNotification, NSEvent,
    NSEventModifierFlags, NSEventType, NSFloatingWindowLevel, NSNormalWindowLevel,
    NSRunningApplication, NSSearchToolbarItem, NSSlider, NSTextField, NSWindow,
};
use objc2_foundation::{
    NSNotificationCenter, NSPoint, NSRunLoop, NSRunLoopCommonModes, NSString, NSTimer,
};

use super::common::{driver, find_text, make_key, wait_for, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "alert_behavior::block_blocks_the_alerts_window_and_no_other",
        block_blocks_the_alerts_window_and_no_other,
    ),
    (
        "alert_behavior::block_refuses_assistive_input_in_its_window",
        block_refuses_assistive_input_in_its_window,
    ),
    (
        "alert_behavior::a_window_opened_under_an_app_alert_leaves_it_the_keyboard",
        a_window_opened_under_an_app_alert_leaves_it_the_keyboard,
    ),
    (
        "alert_behavior::app_wide_alerts_take_turns",
        app_wide_alerts_take_turns,
    ),
    (
        "alert_behavior::block_app_blocks_an_unrelated_window",
        block_app_blocks_an_unrelated_window,
    ),
    (
        "alert_behavior::non_blocking_leaves_every_window_usable",
        non_blocking_leaves_every_window_usable,
    ),
    (
        "alert_behavior::non_blocking_with_no_window_leaves_every_window_usable",
        non_blocking_with_no_window_leaves_every_window_usable,
    ),
    (
        "alert_behavior::a_non_blocking_alert_floats_while_the_app_is_active",
        a_non_blocking_alert_floats_while_the_app_is_active,
    ),
    (
        "alert_behavior::block_app_with_no_window_blocks_every_window",
        block_app_with_no_window_blocks_every_window,
    ),
    (
        "alert_behavior::an_app_wide_alert_blocks_a_non_blocking_one",
        an_app_wide_alert_blocks_a_non_blocking_one,
    ),
    (
        "alert_behavior::a_modal_file_panel_blocks_a_non_blocking_alert",
        a_modal_file_panel_blocks_a_non_blocking_alert,
    ),
    (
        "alert_behavior::a_blocking_alert_shows_over_a_non_blocking_one",
        a_blocking_alert_shows_over_a_non_blocking_one,
    ),
    (
        "alert_behavior::a_non_blocking_alert_goes_with_its_window",
        a_non_blocking_alert_goes_with_its_window,
    ),
    (
        "alert_behavior::escape_closes_a_non_blocking_alert_without_a_cancel_button",
        escape_closes_a_non_blocking_alert_without_a_cancel_button,
    ),
    (
        "alert_behavior::window_activation_auto_is_the_policys_rule",
        window_activation_auto_is_the_policys_rule,
    ),
    (
        "alert_behavior::window_activation_always_activates_for_a_later_window",
        window_activation_always_activates_for_a_later_window,
    ),
    (
        "alert_behavior::window_activation_never_leaves_the_app_as_it_is",
        window_activation_never_leaves_the_app_as_it_is,
    ),
    (
        "alert_behavior::window_activation_never_wakes_a_prohibited_app",
        window_activation_never_wakes_a_prohibited_app,
    ),
];

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The alert the next "Ask" shows.
    static NEXT: RefCell<Option<AlertOptions>> = const { RefCell::new(None) };
    static LATER: Cell<u32> = const { Cell::new(0) };
    /// Set to have the window that polls show the next alert.
    static ASK: Cell<bool> = const { Cell::new(false) };
}

fn log(entry: impl Into<String>) {
    LOG.with(|l| l.borrow_mut().push(entry.into()));
}

/// What was logged since the last call.
fn logged() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

/// Wait for as many entries as `expected` has: they are what was logged.
fn expect_log(driver: &mut MacosTestDriver, expected: &[&str]) {
    let count = || LOG.with(|l| l.borrow().len());
    driver.pump_until(Duration::from_secs(10), |_| count() >= expected.len());
    assert_eq!(logged(), expected);
}

fn show_next() {
    let options = NEXT.with(|n| n.borrow_mut().take()).expect("an alert");
    let title = options.title.clone();
    show_alert(options, move |choice| log(format!("{title}: {choice:?}")));
}

/// An app-modal open panel.
fn show_panel() {
    choose_files(
        FileDialogOptions::new("Open").presentation(DialogPresentation::Modal),
        |_| log("panel done"),
    );
}

/// Windows "One" and "Two", each with a button that logs its press, one
/// that asks and one that opens a file panel, and a status item that logs and asks with no window.
fn two_windows() -> MacosTestDriver {
    logged();
    let window = |name: &'static str| {
        Window::new(name, move || {
            VStack::new()
                .child(Button::new(format!("Press {name}")).on_click(move || log(name)))
                .child(Button::new(format!("Ask {name}")).on_click(show_next))
                .child(Button::new(format!("Open {name}")).on_click(show_panel))
                .child(Button::new(format!("Poll {name}")).on_click(poll))
                .into()
        })
        .size(360.0, 240.0)
    };
    let mut driver = driver(
        App::new()
            .quit_on_last_window_closed(false)
            .window(window("One"))
            .window(window("Two"))
            .status_item(|| {
                StatusItem::new("App").menu(
                    Menu::new("")
                        .item(MenuItem::new("Log", || log("status")))
                        .item(MenuItem::new("Ask", show_next)),
                )
            }),
    );
    make_key(&mut driver, WindowId(1));
    driver
}

/// Have window "One" show the next alert from its timer, as an app's
/// background work does: no user can press a button in it while it is
/// blocked. "Poll One" was pressed before.
fn ask_from_inside(driver: &mut MacosTestDriver) {
    ASK.with(|a| a.set(true));
    driver.pump_until(Duration::from_secs(10), |_| !ASK.with(|a| a.get()));
    assert!(!ASK.with(|a| a.get()), "the timer asked");
    driver.run_for(SETTLE);
}

/// Start the timer [`ask_from_inside`] needs.
fn poll() {
    let timer = interval(20, || {
        if ASK.with(|a| a.replace(false)) {
            show_next();
        }
    });
    std::mem::forget(timer); // it stops when the window closes
}

/// Choose `title` from the status item's menu.
fn choose(driver: &mut MacosTestDriver, title: &str) {
    let id = driver.status_item_ids()[0];
    driver.respond_to_next_status_menu(Some(vec![title.into()]));
    driver
        .click_status_item(id, PointerButton::Primary)
        .expect("the menu opens");
    driver.run_for(SETTLE);
}

/// Show `title` as `behavior` from window `from` (`None`: from the status
/// menu, with no window) and leave it up.
fn hold(driver: &mut MacosTestDriver, from: Option<&str>, title: &str, behavior: AlertBehavior) {
    NEXT.with(|n| *n.borrow_mut() = Some(AlertOptions::new(title).behavior(behavior)));
    driver.hold_next_alert();
    match from {
        Some(name) => {
            let ask = find_text(driver, format!("Ask {name}").trim_end());
            driver.perform(ask, NativeAction::Click);
        }
        None => choose(driver, "Ask"),
    }
    wait_for(driver, title, |driver| {
        driver.last_alert().is_some_and(|alert| {
            alert.messageText().to_string() == title && alert.window().isVisible()
        })
    });
    driver.run_for(SETTLE);
}

/// Click "Press `name`" with the pointer, through the event queue.
fn click(driver: &mut MacosTestDriver, name: &str) {
    let id = WindowId(if name == "One" { 1 } else { 2 });
    let button = find_text(driver, &format!("Press {name}"));
    let frame = driver.snapshot(button).expect("snapshot").frame;
    let (x, y) = (frame.x + frame.width / 2.0, frame.y + frame.height / 2.0);
    // Refused under a block; what the app saw is the log's to say.
    let _ = driver.pointer_down(id, x, y, PointerButton::Primary);
    let _ = driver.pointer_up(id, x, y, PointerButton::Primary);
    driver.run_for(SETTLE);
}

/// Press it as an assistive app does.
fn accessibility_press(driver: &mut MacosTestDriver, name: &str) {
    let button = find_text(driver, &format!("Press {name}"));
    let view = driver.view(button).expect("its view");
    view.accessibilityPerformPress();
    driver.run_for(SETTLE);
}

/// Both windows take a click and an accessibility press.
fn assert_usable(driver: &mut MacosTestDriver, name: &str) {
    logged();
    click(driver, name);
    accessibility_press(driver, name);
    assert_eq!(logged(), [name, name], "{name} is usable");
}

fn assert_blocked(driver: &mut MacosTestDriver, name: &str) {
    logged();
    click(driver, name);
    accessibility_press(driver, name);
    assert_eq!(logged(), [""; 0], "{name} is blocked");
}

fn native(driver: &MacosTestDriver, id: u32) -> Retained<NSWindow> {
    driver.window(WindowId(id)).expect("the window")
}

/// The alert in `panel` is in front of `window` on screen: it is what the
/// window server finds at its middle, which is over the window.
fn is_above(panel: &NSWindow, window: &NSWindow) -> bool {
    let (over, under) = (panel.frame(), window.frame());
    let middle = NSPoint::new(
        over.origin.x + over.size.width / 2.0,
        over.origin.y + over.size.height / 2.0,
    );
    let within = |at: f64, from: f64, size: f64| at > from && at < from + size;
    assert!(
        within(middle.x, under.origin.x, under.size.width)
            && within(middle.y, under.origin.y, under.size.height),
        "the alert is not over the window, so this would prove nothing"
    );
    // Another app's windows may cover the spot: take the first of this app's.
    // macOS 27 draws the alert of an inactive app in a glass window of its
    // own, around the panel.
    let app = NSApplication::sharedApplication(mtm());
    let is_glass = |shown: &NSWindow| {
        let (outer, class) = (shown.frame(), shown.class().to_string());
        class.contains("GlassEffectWindow")
            && outer.origin.x <= over.origin.x
            && outer.origin.y <= over.origin.y
            && outer.origin.x + outer.size.width >= over.origin.x + over.size.width
            && outer.origin.y + outer.size.height >= over.origin.y + over.size.height
    };
    let mut at = 0;
    loop {
        at = NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(middle, at, mtm());
        assert_ne!(at, 0, "none of the app's windows is on screen there");
        if let Some(shown) = app.windowWithWindowNumber(at) {
            return *shown == *panel || is_glass(&shown);
        }
    }
}

fn mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("main thread")
}

/// The default, for a window's alert: a sheet, which blocks that window.
fn block_blocks_the_alerts_window_and_no_other() {
    assert_eq!(AlertOptions::new("").behavior, AlertBehavior::Block);
    let mut driver = two_windows();
    hold(&mut driver, Some("One"), "Alert", AlertBehavior::Block);
    let sheet = native(&driver, 1).attachedSheet().expect("a sheet");
    assert_blocked(&mut driver, "One");
    assert_usable(&mut driver, "Two");
    choose(&mut driver, "Log");
    expect_log(&mut driver, &["status"]);
    driver.press_panel_button(&sheet, "OK").expect("the button");
    expect_log(&mut driver, &["Alert: Some(0)"]);
    assert_usable(&mut driver, "One");
}

/// What reaches the controls of a sheet's window without an event is
/// refused, each control keeping its value: presses and steps from an
/// assistive app, and text it sets.
fn block_refuses_assistive_input_in_its_window() {
    logged();
    let mut driver = driver(
        App::new().window(
            Window::new("Form", || {
                VStack::new()
                    .child(Button::new("Ask").on_click(show_next))
                    .child(Checkbox::new("Check").on_toggle(|on| log(format!("check {on}"))))
                    .child(
                        Slider::new(0.0, 10.0)
                            .value(|| 5.0)
                            .on_change(|v| log(format!("slider {v}"))),
                    )
                    .child(
                        TextInput::new()
                            .text(|| "field".into())
                            .on_input(|t| log(format!("text {t}"))),
                    )
                    .child(
                        SecureInput::new()
                            .text(|| "secret".into())
                            .on_input(|t| log(format!("secure {t}"))),
                    )
                    .child(
                        Surface::new()
                            .on_click(|| log("surface"))
                            .child(Text::new("surface")),
                    )
                    .into()
            })
            .size(400.0, 360.0)
            .toolbar(|| {
                Toolbar::new()
                    .item(ToolbarItem::search("Find").on_change(|t| log(format!("find {t}"))))
            }),
        ),
    );
    let window = make_key(&mut driver, WindowId(1));
    let of = |driver: &MacosTestDriver, kind| {
        let mut ids = driver.widget_ids().into_iter();
        let id = ids.find(|id| driver.snapshot(*id).is_some_and(|s| s.kind == kind));
        driver.view(id.expect("the widget")).expect("a view")
    };
    let check = of(&driver, WidgetKind::Checkbox)
        .downcast::<NSButton>()
        .unwrap();
    let slider = of(&driver, WidgetKind::Slider)
        .downcast::<NSSlider>()
        .unwrap();
    let field = of(&driver, WidgetKind::TextInput)
        .downcast::<NSTextField>()
        .unwrap();
    let secret = of(&driver, WidgetKind::SecureInput)
        .downcast::<NSTextField>()
        .unwrap();
    let surface = of(&driver, WidgetKind::Surface);
    let find = {
        let items = window.toolbar().expect("a toolbar").items().to_vec();
        let mut items = items.into_iter();
        let item = items.find_map(|item| item.downcast::<NSSearchToolbarItem>().ok());
        Retained::into_super(item.expect("the search item").searchField())
    };
    let set = |field: &NSTextField| {
        field.setStringValue(&NSString::from_str("set"));
        // SAFETY: the notification AppKit posts for an edit of the field.
        unsafe {
            NSNotificationCenter::defaultCenter()
                .postNotificationName_object(NSControlTextDidChangeNotification, Some(field))
        };
    };
    let act = |driver: &mut MacosTestDriver| {
        logged();
        check.accessibilityPerformPress();
        slider.accessibilityPerformIncrement();
        set(&field);
        set(&secret);
        surface.accessibilityPerformPress();
        set(&find);
        driver.run_for(SETTLE);
        logged()
    };
    hold(&mut driver, Some(""), "Alert", AlertBehavior::Block);
    assert_eq!(act(&mut driver), [""; 0], "refused");
    assert_eq!(check.state(), NSControlStateValueOff);
    assert_eq!(slider.doubleValue(), 5.0);
    assert_eq!(field.stringValue().to_string(), "field");
    assert_eq!(secret.stringValue().to_string(), "secret");
    assert_eq!(find.stringValue().to_string(), "");
    let sheet = window.attachedSheet().expect("the sheet");
    driver.press_panel_button(&sheet, "OK").expect("the button");
    expect_log(&mut driver, &["Alert: Some(0)"]);
    let through = act(&mut driver);
    assert_eq!(through.len(), 6, "usable again: {through:?}");
}

/// A window opened while an alert blocks the app does not take the key
/// from it: the first Return is the alert's answer.
fn a_window_opened_under_an_app_alert_leaves_it_the_keyboard() {
    for (from, behavior) in [
        (Some("One"), AlertBehavior::BlockApp),
        (None, AlertBehavior::Block),
    ] {
        let mut driver = two_windows();
        hold(&mut driver, from, "Alert", behavior);
        let (panel, _) = driver.app_alert().expect("the alert is up");
        let open = || {
            let window = Window::new("Later", || Text::new("hi").into()).size(300.0, 200.0);
            aluminium_core::runtime::open_window(window);
        };
        driver.core().handle().run_on_ui(open).expect("it opens");
        wait_for(&mut driver, "the window", |driver| {
            driver.window(WindowId(3)).is_some_and(|w| w.isVisible())
        });
        driver.run_for(SETTLE);
        assert!(panel.isKeyWindow(), "{from:?}: the alert keeps the key");
        logged();
        let app = NSApplication::sharedApplication(mtm());
        let key = app.keyWindow().expect("a key window");
        let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown, NSPoint::ZERO, NSEventModifierFlags::empty(), 0.0, key.windowNumber(), None,
            &NSString::from_str("\r"), &NSString::from_str("\r"), false, 36,
        );
        app.postEvent_atStart(&event.expect("an event"), false);
        expect_log(&mut driver, &["Alert: Some(0)"]);
    }
}

/// Alerts that block the whole app show one at a time, from a window or
/// from none, and the one up takes its answer, whatever opens meanwhile.
fn app_wide_alerts_take_turns() {
    for (first, second) in [
        ((Some("One"), AlertBehavior::BlockApp), None),
        ((None, AlertBehavior::Block), Some("One")),
    ] {
        let mut driver = two_windows();
        let poll = find_text(&driver, "Poll One");
        driver.perform(poll, NativeAction::Click);
        hold(&mut driver, first.0, "First", first.1);
        // The second, from inside the app: every window is blocked.
        let options = AlertOptions::new("Second").behavior(AlertBehavior::BlockApp);
        NEXT.with(|n| *n.borrow_mut() = Some(options));
        driver.hold_next_alert();
        match second {
            None => choose(&mut driver, "Ask"),
            Some(_) => ask_from_inside(&mut driver),
        }
        let up = |driver: &MacosTestDriver| driver.app_alert().map(|(_, title)| title);
        let owner = |driver: &MacosTestDriver| driver.alert_titles(WindowId(1));
        assert_eq!(up(&driver).as_deref(), Some("First"));
        logged();
        driver.press_app_alert_button("OK").expect("it answers");
        expect_log(&mut driver, &["First: Some(0)"]);
        wait_for(&mut driver, "the second", |driver| {
            up(driver).as_deref() == Some("Second")
        });
        let of_one = if second.is_some() {
            vec!["Second"]
        } else {
            vec![]
        };
        assert_eq!(owner(&driver), of_one);
        driver.press_app_alert_button("OK").expect("it answers");
        expect_log(&mut driver, &["Second: Some(0)"]);
    }
}

/// `BlockApp` from one window blocks the other too; the status menus, which
/// are the system's, go on working.
fn block_app_blocks_an_unrelated_window() {
    let mut driver = two_windows();
    hold(&mut driver, Some("One"), "Alert", AlertBehavior::BlockApp);
    let (panel, title) = driver.app_alert().expect("the alert is up");
    assert_eq!(title, "Alert");
    assert!(panel.isKeyWindow());
    let (host, over) = (native(&driver, 1).frame(), panel.frame());
    let middle = |f: objc2_foundation::NSRect| f.origin.x + f.size.width / 2.0;
    assert!(
        (middle(host) - middle(over)).abs() <= 1.0,
        "over its window"
    );
    assert_blocked(&mut driver, "Two");
    assert_blocked(&mut driver, "One");
    choose(&mut driver, "Log");
    expect_log(&mut driver, &["status"]);
    driver.press_app_alert_button("OK").expect("the button");
    expect_log(&mut driver, &["Alert: Some(0)"]);
    assert!(native(&driver, 1).isKeyWindow(), "its window is key again");
    assert_usable(&mut driver, "Two");
    assert_usable(&mut driver, "One");
}

/// `NonBlocking`: both windows work under it, its own included, and it
/// stays above that window and goes where it goes.
fn non_blocking_leaves_every_window_usable() {
    let mut driver = two_windows();
    hold(
        &mut driver,
        Some("One"),
        "Alert",
        AlertBehavior::NonBlocking,
    );
    let notices = driver.notices();
    let [(Some(WindowId(1)), panel, title)] = &notices[..] else {
        panic!("one notice, window 1's: {notices:?}");
    };
    assert_eq!(title, "Alert");
    assert!(driver.app_alert().is_none());
    let one = native(&driver, 1);
    assert!(one.attachedSheet().is_none(), "no sheet");
    assert_usable(&mut driver, "One");
    assert_usable(&mut driver, "Two");
    choose(&mut driver, "Log");
    expect_log(&mut driver, &["status"]);
    // Used or not, its window stays under it.
    one.makeKeyAndOrderFront(None);
    driver.run_for(SETTLE);
    assert!(
        panel.isVisible() && is_above(panel, &one),
        "above its window"
    );
    let before = panel.frame().origin;
    let mut to = one.frame().origin;
    to.x += 30.0;
    one.setFrameOrigin(to);
    driver.run_for(SETTLE);
    assert_eq!(panel.frame().origin.x, before.x + 30.0, "moves along");

    driver.press_panel_button(panel, "OK").expect("the button");
    expect_log(&mut driver, &["Alert: Some(0)"]);
    assert!(!panel.isVisible() && driver.notices().is_empty());
}

/// The same with no window: it floats above both.
fn non_blocking_with_no_window_leaves_every_window_usable() {
    let mut driver = two_windows();
    let activations = driver.activations();
    hold(&mut driver, None, "Alert", AlertBehavior::NonBlocking);
    assert_eq!(driver.activations(), activations + 1, "the user sees it");
    let notices = driver.notices();
    let [(None, panel, _)] = &notices[..] else {
        panic!("one notice, no window's: {notices:?}");
    };
    assert!(panel.isKeyWindow());
    assert_eq!(panel.level(), NSFloatingWindowLevel);
    for (id, name) in [(1, "One"), (2, "Two")] {
        assert_usable(&mut driver, name);
        let window = native(&driver, id);
        window.setFrameOrigin(panel.frame().origin);
        // It leaves the keyboard to the windows.
        make_key(&mut driver, WindowId(id));
        assert!(panel.isVisible() && is_above(panel, &window));
    }
    choose(&mut driver, "Log");
    expect_log(&mut driver, &["status"]);
    driver.press_panel_button(panel, "OK").expect("the button");
    expect_log(&mut driver, &["Alert: Some(0)"]);
}

/// It floats above the app's windows, not above other apps': while another
/// app is active it is an ordinary window.
fn a_non_blocking_alert_floats_while_the_app_is_active() {
    let mut driver = two_windows();
    hold(&mut driver, None, "Alert", AlertBehavior::NonBlocking);
    let (_, panel, _) = driver.notices().remove(0);
    let app = NSApplication::sharedApplication(mtm());
    wait_for(&mut driver, "the app is active", |_| app.isActive());
    assert_eq!(panel.level(), NSFloatingWindowLevel);
    let id = NSString::from_str("com.apple.finder");
    let finder = NSRunningApplication::runningApplicationsWithBundleIdentifier(&id);
    let finder = finder.firstObject().expect("the Finder runs");
    app.yieldActivationToApplication(&finder);
    finder.activateWithOptions(NSApplicationActivationOptions::empty());
    wait_for(&mut driver, "another app is active", |_| !app.isActive());
    driver.run_for(SETTLE);
    assert_eq!(panel.level(), NSNormalWindowLevel);
    assert!(panel.isVisible(), "still there to find");
    assert!(is_above(&panel, &native(&driver, 1)) && is_above(&panel, &native(&driver, 2)));
    #[allow(deprecated)] // the cooperative form asks the active app
    app.activateIgnoringOtherApps(true);
    wait_for(&mut driver, "the app is active again", |_| app.isActive());
    driver.run_for(SETTLE);
    assert_eq!(panel.level(), NSFloatingWindowLevel);
}

/// With no window, `BlockApp` is what `Block` is.
fn block_app_with_no_window_blocks_every_window() {
    for behavior in [AlertBehavior::Block, AlertBehavior::BlockApp] {
        let mut driver = two_windows();
        hold(&mut driver, None, "Alert", behavior);
        assert!(driver.app_alert().is_some());
        assert_blocked(&mut driver, "One");
        assert_blocked(&mut driver, "Two");
        choose(&mut driver, "Log");
        expect_log(&mut driver, &["status"]);
        driver.press_app_alert_button("OK").expect("the button");
        driver.run_for(SETTLE);
        assert_usable(&mut driver, "One");
    }
}

/// An alert that blocks the whole app blocks the `NonBlocking` alerts up
/// already; they go on once it is answered.
fn an_app_wide_alert_blocks_a_non_blocking_one() {
    let mut driver = two_windows();
    hold(
        &mut driver,
        Some("One"),
        "Notice",
        AlertBehavior::NonBlocking,
    );
    hold(&mut driver, Some("Two"), "App", AlertBehavior::BlockApp);
    let (_, notice, _) = driver.notices().remove(0);
    logged();
    driver.press_panel_button(&notice, "OK").expect("there");
    driver.run_for(SETTLE);
    assert_eq!(logged(), [""; 0], "the notice is blocked");
    assert!(notice.isVisible());
    driver.press_app_alert_button("OK").expect("the button");
    driver.run_for(SETTLE);
    driver.press_panel_button(&notice, "OK").expect("there");
    expect_log(&mut driver, &["App: Some(0)", "Notice: Some(0)"]);
}

/// Nor does it take a press while an app-modal file panel runs, not even
/// one from an assistive app, which AppKit would let through.
fn a_modal_file_panel_blocks_a_non_blocking_alert() {
    let mut driver = two_windows();
    hold(
        &mut driver,
        Some("One"),
        "Notice",
        AlertBehavior::NonBlocking,
    );
    let (_, notice, _) = driver.notices().remove(0);
    let button = driver.last_alert().expect("the alert").buttons().to_vec();
    let button = button.into_iter().next().expect("its button");
    driver.respond_to_next_file_dialog(None).expect("armed");
    logged();
    // Fires inside `runModal`, before the armed answer ends the panel.
    let press = button.clone();
    let block = RcBlock::new(move |timer: NonNull<NSTimer>| {
        if NSApplication::sharedApplication(mtm())
            .modalWindow()
            .is_some()
        {
            // SAFETY: the timer is alive while its block runs.
            unsafe { timer.as_ref() }.invalidate();
            // AppKit refuses an accessibility press here by itself.
            // SAFETY: a button's own click, on the main thread.
            unsafe { press.performClick(None) };
            log("pressed");
        }
    });
    // SAFETY: the block is called on this thread's run loop only.
    let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(0.005, true, &block) };
    // SAFETY: the run loop mode is a constant AppKit provides.
    unsafe { NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
    let open = find_text(&driver, "Open Two");
    driver.perform(open, NativeAction::Click);
    expect_log(&mut driver, &["pressed", "panel done"]);
    assert!(notice.isVisible(), "still up");
    button.accessibilityPerformPress();
    expect_log(&mut driver, &["Notice: Some(0)"]);
}

/// A window's blocking alert does not wait for its `NonBlocking` one, which
/// can still be answered; a second `NonBlocking` one waits for both.
fn a_blocking_alert_shows_over_a_non_blocking_one() {
    let mut driver = two_windows();
    let poll = find_text(&driver, "Poll One");
    driver.perform(poll, NativeAction::Click);
    hold(
        &mut driver,
        Some("One"),
        "First",
        AlertBehavior::NonBlocking,
    );
    hold(&mut driver, Some("One"), "Sheet", AlertBehavior::Block);
    let one = native(&driver, 1);
    let sheet = one.attachedSheet().expect("the sheet is up");
    NEXT.with(|n| {
        let third = AlertOptions::new("Third").behavior(AlertBehavior::NonBlocking);
        *n.borrow_mut() = Some(third);
    });
    driver.hold_next_alert();
    ask_from_inside(&mut driver);
    let (_, first, _) = driver.notices().remove(0);
    driver.press_panel_button(&first, "OK").expect("there");
    expect_log(&mut driver, &["First: Some(0)"]);
    driver.run_for(SETTLE);
    assert!(driver.notices().is_empty(), "the third waits for the sheet");
    driver.press_panel_button(&sheet, "OK").expect("there");
    expect_log(&mut driver, &["Sheet: Some(0)"]);
    wait_for(&mut driver, "the third", |driver| {
        !driver.notices().is_empty()
    });
    let notices = driver.notices();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].2, "Third");
}

/// Closing its window takes it down, unreported.
fn a_non_blocking_alert_goes_with_its_window() {
    let mut driver = two_windows();
    hold(
        &mut driver,
        Some("One"),
        "Alert",
        AlertBehavior::NonBlocking,
    );
    let (_, panel, _) = driver.notices().remove(0);
    logged();
    native(&driver, 1).performClose(None);
    driver.run_for(SETTLE);
    assert!(driver.window(WindowId(1)).is_none(), "the window closed");
    assert!(!panel.isVisible() && driver.notices().is_empty());
    assert_eq!(logged(), [""; 0]);
    assert_usable(&mut driver, "Two");
}

/// Escape ends it with no button, when the alert is key only.
fn escape_closes_a_non_blocking_alert_without_a_cancel_button() {
    let mut driver = two_windows();
    let options = AlertOptions::new("Alert")
        .behavior(AlertBehavior::NonBlocking)
        .button(AlertButton::new("Open").role(ButtonRole::Default));
    NEXT.with(|n| *n.borrow_mut() = Some(options));
    driver.respond_to_next_alert_with_key(Key::Escape);
    let ask = find_text(&driver, "Ask One");
    driver.perform(ask, NativeAction::Click);
    expect_log(&mut driver, &["Alert: None"]);
    assert!(driver.notices().is_empty());
}

/// An app of `policy` whose launch window, if any, and the window opened
/// later by background work ask for `activation`.
fn opening(
    policy: ActivationPolicy,
    launch: bool,
    activation: WindowActivation,
) -> (MacosTestDriver, impl Fn(&mut MacosTestDriver)) {
    let window = move |name: &str| {
        Window::new(name, || Text::new("hi").into())
            .size(300.0, 200.0)
            .activation(activation)
    };
    let app = App::new()
        .activation_policy(policy)
        .quit_on_last_window_closed(false);
    let app = if launch {
        app.window(window("Launch"))
    } else {
        app
    };
    let mut driver = driver(app);
    driver.run_for(SETTLE);
    let open = move |driver: &mut MacosTestDriver| {
        let before = LATER.with(|n| n.replace(n.get() + 1));
        driver
            .core()
            .handle()
            .run_on_ui(move || {
                aluminium_core::runtime::open_window(window(&format!("Later {before}")));
            })
            .expect("the UI accepts work");
        driver.run_for(SETTLE);
    };
    (driver, open)
}

/// The default: a regular app's launch windows and every window of an
/// accessory app activate it; a regular app's later ones do not.
fn window_activation_auto_is_the_policys_rule() {
    let (mut driver, open) = opening(ActivationPolicy::Regular, true, WindowActivation::Auto);
    assert_eq!(driver.activations(), 1, "for its launch");
    open(&mut driver);
    assert!(native(&driver, 2).isVisible());
    assert_eq!(driver.activations(), 1, "not for a later window");
    drop(driver);
    let (mut driver, open) = opening(ActivationPolicy::Accessory, false, WindowActivation::Auto);
    open(&mut driver);
    assert_eq!(driver.activations(), 1, "an accessory app's windows");
    drop(driver);
    regular();
}

/// `Always` activates a regular app for a window opened in the background.
fn window_activation_always_activates_for_a_later_window() {
    let (mut driver, open) = opening(ActivationPolicy::Regular, true, WindowActivation::Always);
    assert_eq!(driver.activations(), 1);
    open(&mut driver);
    assert_eq!(driver.activations(), 2, "for the later window");
    let window = native(&driver, 2);
    assert!(NSApplication::sharedApplication(mtm()).isActive());
    assert!(window.isKeyWindow());
}

/// `Never` shows the windows and activates neither for a launch nor for an
/// accessory app. A window opened while the app is active is key.
fn window_activation_never_leaves_the_app_as_it_is() {
    let (mut driver, open) = opening(ActivationPolicy::Regular, true, WindowActivation::Never);
    assert!(native(&driver, 1).isVisible(), "shown all the same");
    assert_eq!(driver.activations(), 0, "not for its launch");
    open(&mut driver);
    assert!(native(&driver, 2).isVisible());
    assert_eq!(driver.activations(), 0);
    make_key(&mut driver, WindowId(1));
    open(&mut driver);
    assert!(native(&driver, 3).isKeyWindow(), "the app was active");
    drop(driver);
    let (mut driver, open) = opening(ActivationPolicy::Accessory, false, WindowActivation::Never);
    open(&mut driver);
    assert!(native(&driver, 1).isVisible());
    assert_eq!(driver.activations(), 0, "nor an accessory app's windows");
    drop(driver);
    regular();
}

/// `Always` does not make a background app one that activates.
fn window_activation_never_wakes_a_prohibited_app() {
    let (mut driver, open) = opening(
        ActivationPolicy::Prohibited,
        false,
        WindowActivation::Always,
    );
    open(&mut driver);
    assert!(driver.window(WindowId(1)).is_some());
    assert_eq!(driver.activations(), 0);
    drop(driver);
    regular();
}

/// The process is shared: the next tests' apps are regular ones.
fn regular() {
    NSApplication::sharedApplication(mtm())
        .setActivationPolicy(NSApplicationActivationPolicy::Regular);
}
