//! `Mutation::Announce` and `AccessibilityRole::Status` (W6-AN): what the
//! backend posts to assistive apps.
//!
//! A process cannot observe its own accessibility notifications, so this
//! program defines the two AppKit functions that post one. The linker takes
//! these definitions for the backend's calls (AppKit's own calls do not come
//! here); they record each and pass it on to AppKit.

use std::cell::RefCell;
use std::ffi::CStr;
use std::sync::OnceLock;

use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::Mutation;
use aluminium_core::{WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityAnnouncementKey, NSAccessibilityPriorityKey, NSApplication,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString};

use super::common::{driver, find_text, make_key, only, wait_for, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "announce::a_message_is_posted_for_the_application_with_its_priority",
        a_message_is_posted_for_the_application_with_its_priority,
    ),
    (
        "announce::a_window_that_is_hidden_or_gone_still_announces_and_takes_no_focus",
        a_window_that_is_hidden_or_gone_still_announces_and_takes_no_focus,
    ),
    (
        "announce::a_status_is_webkits_status_and_its_change_posts_nothing",
        a_status_is_webkits_status_and_its_change_posts_nothing,
    ),
];

/// A posted notification: its name, whether it was for the application
/// element, the announcement and the priority.
type Posted = (String, bool, Option<String>, Option<isize>);

thread_local! {
    static POSTED: RefCell<Vec<Posted>> = const { RefCell::new(Vec::new()) };
}

type Post = unsafe extern "C-unwind" fn(&AnyObject, &NSString);
type PostWithUserInfo =
    unsafe extern "C-unwind" fn(&AnyObject, &NSString, Option<&NSDictionary<NSString, AnyObject>>);

/// Stands in for AppKit's own (see the module docs).
#[no_mangle]
unsafe extern "C-unwind" fn NSAccessibilityPostNotificationWithUserInfo(
    element: &AnyObject,
    name: &NSString,
    info: Option<&NSDictionary<NSString, AnyObject>>,
) {
    static NEXT: OnceLock<usize> = OnceLock::new();
    record(element, name, info);
    let next = appkits(&NEXT, c"NSAccessibilityPostNotificationWithUserInfo");
    // SAFETY: AppKit's function, of this very type, with the arguments given.
    unsafe { std::mem::transmute::<usize, PostWithUserInfo>(next)(element, name, info) }
}

/// Stands in for AppKit's own (see the module docs).
#[no_mangle]
unsafe extern "C-unwind" fn NSAccessibilityPostNotification(element: &AnyObject, name: &NSString) {
    static NEXT: OnceLock<usize> = OnceLock::new();
    record(element, name, None);
    let next = appkits(&NEXT, c"NSAccessibilityPostNotification");
    // SAFETY: AppKit's function, of this very type, with the arguments given.
    unsafe { std::mem::transmute::<usize, Post>(next)(element, name) }
}

/// The address of AppKit's own function `name`.
fn appkits(next: &OnceLock<usize>, name: &CStr) -> usize {
    // SAFETY: a C string; the next definition is AppKit's.
    let next =
        *next.get_or_init(|| unsafe { libc::dlsym(libc::RTLD_NEXT, name.as_ptr()) as usize });
    assert_ne!(next, 0, "AppKit has {name:?}");
    next
}

fn record(element: &AnyObject, name: &NSString, info: Option<&NSDictionary<NSString, AnyObject>>) {
    // SAFETY: the constants are immutable NSStrings.
    let (text_key, priority_key) =
        unsafe { (NSAccessibilityAnnouncementKey, NSAccessibilityPriorityKey) };
    let value = |key| info.and_then(|info| info.objectForKey(key));
    let text = value(text_key).and_then(|v| v.downcast::<NSString>().ok());
    let priority = value(priority_key).and_then(|v| v.downcast::<NSNumber>().ok());
    POSTED.with_borrow_mut(|posted| {
        posted.push((
            name.to_string(),
            element.downcast_ref::<NSApplication>().is_some(),
            text.map(|t| t.to_string()),
            priority.map(|p| p.as_isize()),
        ));
    });
}

/// What was posted since the last call.
fn posted() -> Vec<Posted> {
    POSTED.take()
}

fn announcement(text: &str, priority: isize) -> Posted {
    let name = "AXAnnouncementRequested".to_string();
    (name, true, Some(text.to_string()), Some(priority))
}

fn click(driver: &mut MacosTestDriver, label: &str) {
    let button = find_text(driver, label);
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
}

fn a_message_is_posted_for_the_application_with_its_priority() {
    let mut driver = driver(App::new().window(Window::new("Announce", || {
        Column::new()
            .child(Button::new("Save").on_click(|| {
                assert!(announce("Saved 3 files"), "the capability is there");
                assert!(!announce(""), "nothing to read");
            }))
            .child(Button::new("Drop").on_click(|| {
                assert!(announce_with(
                    "Connection lost",
                    AnnouncementPriority::Assertive
                ));
            }))
            .into()
    })));
    posted();
    click(&mut driver, "Save");
    // `NSAccessibilityPriorityMedium`, then `High`.
    assert_eq!(posted(), [announcement("Saved 3 files", 50)]);
    click(&mut driver, "Drop");
    assert_eq!(posted(), [announcement("Connection lost", 90)]);
}

fn a_window_that_is_hidden_or_gone_still_announces_and_takes_no_focus() {
    let app = App::new()
        .window(Window::new("Main", || TextInput::new().into()))
        .window(Window::new("Export", || {
            let window = WindowHandle::current().expect("building it");
            Button::new("Finish")
                .on_click(move || {
                    announce("Export finished");
                    window.close();
                })
                .into()
        }));
    let mut driver = driver(app);
    let (main, export) = (WindowId(1), WindowId(2));
    let main_window = make_key(&mut driver, main);
    let input = only(&driver, WidgetKind::TextInput);
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    let responder = main_window.firstResponder();
    let export_window = driver.window(export).expect("open");
    export_window.orderOut(None);
    posted();

    let say = |message: &str| Mutation::Announce {
        window: Some(export),
        message: message.to_string(),
        priority: AnnouncementPriority::Polite,
    };
    driver.apply(vec![say("while hidden")]);
    driver.pump(SETTLE);
    assert_eq!(posted(), [announcement("while hidden", 50)]);
    assert!(!export_window.isVisible(), "it stays hidden");

    // The message and the window's end are one batch.
    click(&mut driver, "Finish");
    wait_for(&mut driver, "the window's end", |d| {
        d.window(export).is_none()
    });
    assert_eq!(posted(), [announcement("Export finished", 50)]);

    driver.apply(vec![say("once gone")]);
    driver.pump(SETTLE);
    assert_eq!(posted(), [announcement("once gone", 50)]);
    assert!(main_window.isKeyWindow(), "the main window kept the focus");
    assert_eq!(main_window.firstResponder(), responder);
}

/// A status is a group with the subrole WebKit gives ARIA's `status`. When
/// its text changes the backend posts nothing itself, in either way there is
/// to post: only the app's `announce`, once.
fn a_status_is_webkits_status_and_its_change_posts_nothing() {
    let app = || {
        App::new().window(Window::new("Status", || {
            let text = signal("Ready".to_string());
            Column::new()
                .child(Button::new("Save").on_click(move || {
                    text.set("Saved".to_string());
                    announce("Saved");
                }))
                .child(
                    Surface::new()
                        .a11y_role(AccessibilityRole::Status)
                        .a11y_label(move || text.get())
                        .child(Text::dynamic(move || text.get())),
                )
                .into()
        }))
    };
    let mut driver = driver(app());
    let mut headless = HeadlessUi::new(app());
    assert!(driver.a11y_tree().contains("status \"Ready\""));
    assert_eq!(driver.a11y_tree(), headless.a11y_tree());
    let status = driver
        .view(only(&driver, WidgetKind::Surface))
        .expect("its view");
    let string = |s: Option<objc2::rc::Retained<NSString>>| s.map(|s| s.to_string());
    assert_eq!(string(status.accessibilityRole()).unwrap(), "AXGroup");
    assert_eq!(
        string(status.accessibilitySubrole()).unwrap(),
        "AXApplicationStatus"
    );
    posted();
    click(&mut driver, "Save");
    headless.click("Save");
    assert_eq!(driver.a11y_tree(), headless.a11y_tree());
    assert_eq!(posted(), [announcement("Saved", 50)], "announced once");

    // A live region event would have been seen, however it is posted.
    let live = NSString::from_str("AXLiveRegionChanged");
    // SAFETY: a live view of ours and a notification name, on the main
    // thread.
    unsafe {
        objc2_app_kit::NSAccessibilityPostNotification(&status, &live);
        objc2_app_kit::NSAccessibilityPostNotificationWithUserInfo(&status, &live, None);
    }
    let seen = (live.to_string(), false, None, None);
    assert_eq!(posted(), [seen.clone(), seen]);
}
