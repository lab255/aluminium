//! Native tests for what an alert blocks (`AlertBehavior`) and whether a
//! new window activates the app (`WindowActivation`).
//!
//! An alert that blocks runs its loop inside the driver's `pump`, so a
//! helper thread looks on and answers; a `NonBlocking` one does not.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::{AlertResponse, BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    AlertBehavior, AlertButton, AlertOptions, ButtonRole, DialogPresentation, FileDialogOptions,
    Key, WidgetId, WidgetKind, WindowActivation, WindowId,
};
use aluminium_core::{choose_files, show_alert};

use super::driver::Win32TestDriver;
use super::state::Shared;
use super::tests::{nth, pump_until_joined, serial, start, UiProbe, SETTLE};
use super::tests_tray::{foreground, Holder};

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::Controls::TDM_CLICK_BUTTON;
use windows::Win32::UI::Input::KeyboardAndMouse::{IsWindowEnabled, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindow, GetWindowLongPtrW, GetWindowRect, IsWindow, IsWindowVisible, PostMessageW,
    SetForegroundWindow, SetWindowPos, GWL_EXSTYLE, GW_OWNER, IDCANCEL, SWP_NOSIZE, SWP_NOZORDER,
    WM_CLOSE, WM_COMMAND, WM_KEYDOWN, WM_KEYUP, WS_EX_TOPMOST,
};

const ONE: WindowId = WindowId(1);
const TWO: WindowId = WindowId(2);

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The alert the next "Ask" shows.
    static NEXT: RefCell<Option<AlertOptions>> = const { RefCell::new(None) };
}

fn log(entry: impl Into<String>) {
    LOG.with(|l| l.borrow_mut().push(entry.into()));
}

/// What was logged since the last call.
fn logged() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

fn show_next() {
    let options = NEXT.with(|n| n.borrow_mut().take()).expect("an alert");
    let title = options.title.clone();
    show_alert(options, move |choice| log(format!("{title}: {choice:?}")));
}

/// Windows "One" and "Two", each with its default button, which logs the
/// window's name, one that asks and one that opens an app-modal file dialog.
/// Alerts nobody armed an answer for stay up.
fn two_windows() -> Win32TestDriver {
    logged();
    let window = |name: &'static str| {
        Window::new(name, move || {
            Column::new()
                .child(
                    Button::new(format!("Press {name}"))
                        .role(ButtonRole::Default)
                        .on_click(move || log(name)),
                )
                .child(Button::new("Ask").on_click(show_next))
                .child(Button::new("Open").on_click(|| {
                    choose_files(
                        FileDialogOptions::new("Aluminium test: under")
                            .presentation(DialogPresentation::Modal),
                        |_| log("files"),
                    )
                }))
                .into()
        })
        .size(320.0, 220.0)
    };
    let mut driver = start(App::new().window(window("One")).window(window("Two")));
    driver.leave_unarmed_dialogs_open();
    driver
}

/// Button `n` of the window: 0 presses, 1 asks, 2 opens a file dialog.
fn button(driver: &Win32TestDriver, window: WindowId, n: usize) -> WidgetId {
    nth(driver, WidgetKind::Button, (window.0 as usize - 1) * 3 + n)
}

fn ask(driver: &mut Win32TestDriver, from: WindowId, title: &str, behavior: AlertBehavior) {
    NEXT.with(|n| *n.borrow_mut() = Some(AlertOptions::new(title).behavior(behavior)));
    driver.perform(button(driver, from, 1), NativeAction::Click);
}

fn until(driver: &mut Win32TestDriver, what: &str, done: impl Fn(&Win32TestDriver) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(driver) {
        assert!(Instant::now() < deadline, "never came: {what}");
        driver.pump(Duration::from_millis(20));
    }
}

fn expect_log(driver: &mut Win32TestDriver, expected: &[&str]) {
    let count = || LOG.with(|l| l.borrow().len());
    let deadline = Instant::now() + Duration::from_secs(10);
    while count() < expected.len() && Instant::now() < deadline {
        driver.pump(Duration::from_millis(20));
    }
    assert_eq!(logged(), expected);
}

fn notices(driver: &Win32TestDriver) -> Vec<HWND> {
    super::notices::dialogs(&driver.session().shared)
}

/// The `n`th notice, once it is on screen.
fn notice(driver: &mut Win32TestDriver, n: usize) -> HWND {
    until(driver, "the alert", |driver| {
        notices(driver)
            .get(n)
            .is_some_and(|dialog| visible(*dialog))
    });
    driver.pump(SETTLE);
    notices(driver)[n]
}

/// Press a notice's only button, as a click does.
fn press(dialog: HWND) {
    // SAFETY: a post, which accepts any handle.
    unsafe {
        let _ = PostMessageW(
            Some(dialog),
            TDM_CLICK_BUTTON.0 as u32,
            WPARAM(100),
            LPARAM(0),
        );
    }
}

fn enabled(window: HWND) -> bool {
    // SAFETY: a plain query.
    unsafe { IsWindowEnabled(window) }.as_bool()
}

fn visible(window: HWND) -> bool {
    // SAFETY: a plain query.
    unsafe { IsWindowVisible(window) }.as_bool()
}

fn hwnd(driver: &Win32TestDriver, window: WindowId) -> HWND {
    driver.window_hwnd(window).expect("the window")
}

fn of(shared: &Shared, window: WindowId) -> Option<HWND> {
    shared.state.borrow().windows.get(&window.0).map(|w| w.hwnd)
}

/// Close the alert or file dialog with its Cancel.
fn cancel(dialog: Option<HWND>) {
    // SAFETY: a post, which accepts any handle.
    unsafe {
        let _ = PostMessageW(dialog, WM_COMMAND, WPARAM(IDCANCEL.0 as usize), LPARAM(0));
    }
}

fn assert_usable(driver: &mut Win32TestDriver, window: WindowId, name: &str) {
    logged();
    assert!(enabled(hwnd(driver, window)), "{name} is enabled");
    driver.perform(button(driver, window, 0), NativeAction::Click);
    expect_log(driver, &[name]);
}

/// The default: the alert blocks its window. The other goes on working, by
/// keyboard too: Return there presses *its* default button, though the
/// alert, which has none, ignores Return.
#[test]
fn block_blocks_its_window_and_leaves_the_other_usable() {
    let _serial = serial();
    assert_eq!(AlertOptions::new("").behavior, AlertBehavior::Block);
    let mut driver = two_windows();
    let probe = UiProbe::new(&driver);
    let helper = std::thread::spawn(move || {
        let up = probe.wait(|s| s.alerts.borrow().dialog.is_some());
        std::thread::sleep(Duration::from_millis(300));
        let windows = probe.ask(|s| [ONE, TWO].map(|w| of(s, w).map(enabled)));
        let _ = probe.ask(|s| {
            let two = of(s, TWO).expect("Two");
            // SAFETY: plain calls on a live window of this thread.
            unsafe {
                let _ = SetForegroundWindow(two);
                for (message, flags) in [(WM_KEYDOWN, 1), (WM_KEYUP, 0xC000_0001u32 as isize)] {
                    let key = WPARAM(VK_RETURN.0.into());
                    let _ = PostMessageW(Some(two), message, key, LPARAM(flags));
                }
            }
        });
        std::thread::sleep(Duration::from_millis(500));
        let log = probe.ask(|_| logged());
        // And the alert itself still ignores it.
        let _ = probe.ask(|s| {
            let dialog = s.alerts.borrow().dialog.expect("still up");
            super::alerts::type_key(dialog, VK_RETURN.0);
        });
        std::thread::sleep(Duration::from_millis(300));
        let still_up = probe.ask(|s| s.alerts.borrow().dialog.is_some());
        let _ = probe.ask(|s| cancel(s.alerts.borrow().dialog));
        (up, windows, log, still_up)
    });
    NEXT.with(|n| {
        *n.borrow_mut() = Some(
            AlertOptions::new("Alert")
                .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
                .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
        )
    });
    driver.perform(button(&driver, ONE, 1), NativeAction::Click);
    let (up, windows, log, still_up) = pump_until_joined(&mut driver, helper);
    assert!(up, "the alert opened");
    assert_eq!(
        windows,
        Some([Some(false), Some(true)]),
        "only One is blocked"
    );
    assert_eq!(log, Some(vec!["Two".to_string()]), "Return worked in Two");
    assert_eq!(still_up, Some(true), "Return did nothing in the alert");
    expect_log(&mut driver, &["Alert: Some(1)"]);
    assert_usable(&mut driver, ONE, "One");
}

/// `NonBlocking`: no window is blocked, the alert's own neither, and the
/// alert is above that window, centred on it.
#[test]
fn non_blocking_leaves_every_window_usable() {
    let _serial = serial();
    let mut driver = two_windows();
    let one = hwnd(&driver, ONE);
    // Away from the edges, which would keep the alert off its centre.
    // SAFETY: a move of a live window of this thread.
    unsafe { SetWindowPos(one, None, 300, 250, 0, 0, SWP_NOSIZE | SWP_NOZORDER) }.unwrap();
    ask(&mut driver, ONE, "Alert", AlertBehavior::NonBlocking);
    let dialog = notice(&mut driver, 0);
    assert!(driver.alert_dialog().is_none(), "no loop on the UI thread");
    // SAFETY: plain queries.
    let (owner, over, under) = unsafe {
        let (mut over, mut under) = (RECT::default(), RECT::default());
        GetWindowRect(dialog, &mut over).unwrap();
        GetWindowRect(one, &mut under).unwrap();
        (GetWindow(dialog, GW_OWNER).ok(), over, under)
    };
    assert_eq!(owner, Some(one), "an owned window stays above its owner");
    let middle = |r: RECT| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let (over, under) = (middle(over), middle(under));
    assert!(
        (over.0 - under.0).abs() <= 2 && (over.1 - under.1).abs() <= 2,
        "centred on its window: {over:?} over {under:?}"
    );
    assert_usable(&mut driver, ONE, "One");
    assert_usable(&mut driver, TWO, "Two");
    assert!(visible(dialog), "still up");
    press(dialog);
    expect_log(&mut driver, &["Alert: Some(0)"]);
    assert!(notices(&driver).is_empty());
    assert!(driver.take_error().is_none());
}

/// The same with no window: topmost, as the app is in the foreground.
#[test]
fn non_blocking_with_no_window_leaves_every_window_usable() {
    let _serial = serial();
    let mut driver = two_windows();
    // SAFETY: a plain call on a live window of this thread.
    unsafe {
        let _ = SetForegroundWindow(hwnd(&driver, ONE));
    }
    let handle = driver.session().shared.core.handle();
    handle
        .run_on_ui(|| {
            let options = AlertOptions::new("Alert").behavior(AlertBehavior::NonBlocking);
            show_alert(options, |choice| log(format!("{choice:?}")));
        })
        .unwrap();
    let dialog = notice(&mut driver, 0);
    // SAFETY: plain queries.
    unsafe {
        assert!(GetWindow(dialog, GW_OWNER).is_err(), "no window's");
        let style = GetWindowLongPtrW(dialog, GWL_EXSTYLE);
        assert_ne!(style & WS_EX_TOPMOST.0 as isize, 0, "above the windows");
    }
    assert_usable(&mut driver, ONE, "One");
    assert_usable(&mut driver, TWO, "Two");
    press(dialog);
    expect_log(&mut driver, &["Some(0)"]);
}

/// A notice takes the keyboard from its own window only.
#[test]
fn non_blocking_takes_the_keyboard_from_its_own_window_only() {
    let _serial = serial();
    let mut driver = two_windows();
    for (front, takes) in [(TWO, false), (ONE, true)] {
        let front = hwnd(&driver, front);
        // SAFETY: a plain call on a live window of this thread.
        unsafe {
            let _ = SetForegroundWindow(front);
        }
        driver.pump(SETTLE);
        assert_eq!(foreground(), front);
        NEXT.with(|n| {
            let options = AlertOptions::new("Alert").behavior(AlertBehavior::NonBlocking);
            *n.borrow_mut() = Some(options);
        });
        // Not a click, which would bring One forward.
        let ask = button(&driver, ONE, 1);
        super::dispatch::dispatch_event(
            &driver.session().shared.clone(),
            aluminium_core::protocol::Event::Clicked { id: ask },
        );
        let dialog = notice(&mut driver, 0);
        assert_eq!(foreground(), if takes { dialog } else { front });
        press(dialog);
        expect_log(&mut driver, &["Alert: Some(0)"]);
    }
}

/// Two of them are answered in any order.
#[test]
fn non_blocking_alerts_are_answered_in_any_order() {
    let _serial = serial();
    let mut driver = two_windows();
    ask(&mut driver, ONE, "First", AlertBehavior::NonBlocking);
    let first = notice(&mut driver, 0);
    ask(&mut driver, TWO, "Second", AlertBehavior::NonBlocking);
    let second = notice(&mut driver, 1);
    press(second);
    expect_log(&mut driver, &["Second: Some(0)"]);
    press(first);
    expect_log(&mut driver, &["First: Some(0)"]);
}

/// For one window they show one at a time.
#[test]
fn a_second_non_blocking_alert_waits_for_the_first() {
    let _serial = serial();
    let mut driver = two_windows();
    ask(&mut driver, ONE, "First", AlertBehavior::NonBlocking);
    let first = notice(&mut driver, 0);
    ask(&mut driver, ONE, "Second", AlertBehavior::NonBlocking);
    driver.run_for(SETTLE);
    assert_eq!(notices(&driver), [first], "the second waits");
    press(first);
    expect_log(&mut driver, &["First: Some(0)"]);
    let second = notice(&mut driver, 0);
    press(second);
    expect_log(&mut driver, &["Second: Some(0)"]);
}

/// An alert that blocks the app shows without waiting for a notice and
/// blocks it as well, a press that reaches it all the same included. The
/// notice works again afterwards.
#[test]
fn an_app_wide_alert_blocks_a_non_blocking_one() {
    let _serial = serial();
    let mut driver = two_windows();
    ask(&mut driver, ONE, "Notice", AlertBehavior::NonBlocking);
    let dialog = notice(&mut driver, 0);
    assert!(enabled(dialog));
    let raw = dialog.0 as isize;
    let probe = UiProbe::new(&driver);
    let helper = std::thread::spawn(move || {
        let dialog = HWND(raw as *mut _);
        let up = probe.wait(|s| s.alerts.borrow().dialog.is_some());
        std::thread::sleep(Duration::from_millis(300));
        let windows = probe.ask(|s| [ONE, TWO].map(|w| of(s, w).map(enabled)));
        let notice_enabled = enabled(dialog);
        press(dialog);
        std::thread::sleep(Duration::from_millis(500));
        let stays = visible(dialog);
        let _ = probe.ask(|s| cancel(s.alerts.borrow().dialog));
        (up, windows, notice_enabled, stays)
    });
    ask(&mut driver, TWO, "App", AlertBehavior::BlockApp);
    let (up, windows, notice_enabled, stays) = pump_until_joined(&mut driver, helper);
    assert!(up, "it did not wait for the notice");
    assert_eq!(windows, Some([Some(false), Some(false)]), "both blocked");
    assert!(!notice_enabled, "the notice is disabled");
    assert!(stays, "and refused a press");
    expect_log(&mut driver, &["App: None"]);
    assert!(enabled(dialog), "enabled again");
    press(dialog);
    expect_log(&mut driver, &["Notice: Some(0)"]);
    assert_usable(&mut driver, ONE, "One");
}

/// Closing its window takes it down, unreported; so does the session's end.
#[test]
fn a_non_blocking_alert_goes_with_its_window_and_the_session() {
    let _serial = serial();
    // SAFETY: a plain query; any handle is accepted.
    let exists = |window: HWND| unsafe { IsWindow(Some(window)) }.as_bool();
    let mut driver = two_windows();
    ask(&mut driver, ONE, "Alert", AlertBehavior::NonBlocking);
    let dialog = notice(&mut driver, 0);
    // SAFETY: a post to a live window of this thread.
    unsafe { PostMessageW(Some(hwnd(&driver, ONE)), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
    until(&mut driver, "the dialog's end", |_| !exists(dialog));
    driver.run_for(SETTLE);
    assert_eq!(driver.windows(), [TWO]);
    assert_eq!(logged(), [""; 0]);
    assert!(driver.take_error().is_none());

    // Only Two's buttons are left: its "Ask" is the second.
    NEXT.with(|n| {
        let options = AlertOptions::new("Other").behavior(AlertBehavior::NonBlocking);
        *n.borrow_mut() = Some(options);
    });
    driver.perform(nth(&driver, WidgetKind::Button, 1), NativeAction::Click);
    let dialog = notice(&mut driver, 0);
    drop(driver);
    assert!(!exists(dialog), "the alert outlived the session");
}

/// The driver answers one like any alert, through its own buttons and keys.
#[test]
fn a_non_blocking_alert_takes_armed_answers() {
    let _serial = serial();
    let mut driver = two_windows();
    for (response, expected) in [
        (AlertResponse::Button(0), "Alert: Some(0)"),
        (AlertResponse::Key(Key::Enter), "Alert: Some(0)"),
        (AlertResponse::Key(Key::Escape), "Alert: None"),
    ] {
        BackendTestDriver::respond_to_next_alert(&mut driver, response).unwrap();
        ask(&mut driver, ONE, "Alert", AlertBehavior::NonBlocking);
        expect_log(&mut driver, &[expected]);
    }
}

/// A window opened while an app-modal file dialog is up is blocked like
/// those that were there first, and works once the dialog closes.
#[test]
fn a_window_opened_under_a_modal_file_dialog_is_disabled_until_it_closes() {
    let _serial = serial();
    let mut driver = two_windows();
    let one = hwnd(&driver, ONE).0 as isize;
    let probe = UiProbe::new(&driver);
    let helper = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut dialog = None;
        while dialog.is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            dialog = super::dialogs::find_dialog(one, "").map(|h| h.0 as isize);
        }
        std::thread::sleep(Duration::from_millis(300));
        let _ = probe.ask(|_| {
            aluminium_core::runtime::open_window(Window::new("Later", || Text::new("hi").into()));
        });
        let later = |s: &Rc<Shared>| of(s, WindowId(3)).filter(|h| visible(*h)).map(enabled);
        let shown = probe.wait(move |s| later(s).is_some());
        let later = probe.ask(later).flatten();
        cancel(dialog.map(|h| HWND(h as *mut _)));
        (shown, later)
    });
    driver.perform(button(&driver, ONE, 2), NativeAction::Click);
    let (shown, later) = pump_until_joined(&mut driver, helper);
    assert!(shown, "the window opened under the dialog");
    assert_eq!(later, Some(false), "and is blocked");
    expect_log(&mut driver, &["files"]);
    for window in [ONE, TWO, WindowId(3)] {
        assert!(enabled(hwnd(&driver, window)), "{window:?} works again");
    }
}

/// Open a window from posted work, with another thread's window in front.
fn open_behind(policy: ActivationPolicy, activation: WindowActivation) -> bool {
    let mut driver = start(
        App::new()
            .activation_policy(policy)
            .quit_on_last_window_closed(false)
            .status_item(|| StatusItem::new("App")),
    );
    let holder = Holder::start();
    driver.pump(SETTLE);
    assert_eq!(foreground(), holder.hwnd, "the other thread is in front");
    let handle = driver.session().shared.core.handle();
    handle
        .run_on_ui(move || {
            let window = Window::new("Later", || Text::new("hi").into()).activation(activation);
            aluminium_core::runtime::open_window(window);
        })
        .unwrap();
    driver.pump(SETTLE);
    let opened = hwnd(&driver, ONE);
    assert!(visible(opened), "{policy:?} {activation:?}");
    assert!(
        [opened, holder.hwnd].contains(&foreground()),
        "{policy:?} {activation:?}"
    );
    foreground() == opened
}

#[test]
fn window_activation_overrides_the_policys_rule() {
    let _serial = serial();
    use ActivationPolicy::{Accessory, Prohibited, Regular};
    use WindowActivation::{Always, Never};
    for (policy, activation, takes) in [
        (Regular, Always, true),
        (Regular, Never, false),
        (Accessory, Never, false),
        (Prohibited, Always, false),
    ] {
        assert_eq!(
            open_behind(policy, activation),
            takes,
            "{policy:?} {activation:?}"
        );
    }
}
