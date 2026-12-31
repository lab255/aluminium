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

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::UI::Controls::TDM_CLICK_BUTTON;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled, VK_RETURN};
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
    /// The window that asked last.
    static ASKED: RefCell<Option<WindowHandle>> = const { RefCell::new(None) };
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
    ASKED.with(|a| *a.borrow_mut() = WindowHandle::current());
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
    shared
        .state
        .borrow()
        .shell
        .windows
        .get(&window.0)
        .map(|w| w.hwnd)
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
    // A drawn alert is centred in the window's client area, as WinUI's
    // ContentDialog is in its content; the task dialog on the whole window.
    let drawn = !driver.session().shared.alerts.borrow().drawn.is_empty();
    let under = if drawn {
        use windows::Win32::Graphics::Gdi::ClientToScreen;
        use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
        let (mut client, mut origin) = (RECT::default(), POINT::default());
        // SAFETY: plain queries on a live window.
        unsafe {
            GetClientRect(one, &mut client).unwrap();
            let _ = ClientToScreen(one, &mut origin);
        }
        RECT {
            left: origin.x,
            top: origin.y,
            right: origin.x + client.right,
            bottom: origin.y + client.bottom,
        }
    } else {
        under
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
            &driver.session().shared.shell.shared.clone(),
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

/// A held alert, whatever it blocks, is up when `pump` returns: it can be
/// read, the app goes on under it as far as the alert lets it, and the next
/// answer armed goes to it.
#[test]
fn a_held_alert_lets_the_test_go_on_until_it_is_answered() {
    let _serial = serial();
    let mut driver = two_windows();
    for behavior in [
        AlertBehavior::Block,
        AlertBehavior::BlockApp,
        AlertBehavior::NonBlocking,
    ] {
        driver.hold_next_alert();
        ask(&mut driver, ONE, "Alert", behavior);
        // One pump, and all of the dialog is there to be read.
        driver.pump(SETTLE);
        assert_eq!(driver.alert_titles(ONE), ["Alert"], "{behavior:?}");
        assert_eq!(driver.alert_titles(TWO), [""; 0], "{behavior:?}");
        let dialog = driver.alert_dialogs(ONE)[0];
        assert!(visible(dialog) && enabled(dialog), "{behavior:?}");
        assert_eq!(logged(), [""; 0], "{behavior:?}: answered");
        let usable = [ONE, TWO].map(|window| enabled(hwnd(&driver, window)));
        let expected = match behavior {
            AlertBehavior::Block => [false, true],
            AlertBehavior::NonBlocking => [true, true],
            _ => [false, false],
        };
        assert_eq!(usable, expected, "{behavior:?}");
        if behavior != AlertBehavior::BlockApp {
            // Two's click and what it does run in the alert's own loop.
            assert_usable(&mut driver, TWO, "Two");
            assert_eq!(driver.alert_dialogs(ONE), [dialog], "{behavior:?}");
        }
        BackendTestDriver::respond_to_next_alert(&mut driver, AlertResponse::Button(0)).unwrap();
        expect_log(&mut driver, &["Alert: Some(0)"]);
        assert!(driver.alert_dialogs(ONE).is_empty(), "{behavior:?}");
        for (window, name) in [(ONE, "One"), (TWO, "Two")] {
            assert_usable(&mut driver, window, name);
        }
    }
    // Held again: one answer leaves it up, and the next ends it.
    driver.hold_next_alert();
    ask(&mut driver, ONE, "Alert", AlertBehavior::Block);
    driver.run_for(SETTLE);
    driver.hold_next_alert();
    driver.run_for(SETTLE * 2);
    assert_eq!(driver.alert_titles(ONE), ["Alert"]);
    BackendTestDriver::respond_to_next_alert(&mut driver, AlertResponse::Dismiss).unwrap();
    expect_log(&mut driver, &["Alert: None"]);
    assert!(driver.take_error().is_none());
}

/// A held alert ends with its window or with the driver, and the app hears
/// nothing: its dialog is gone, and the thread is as before for the next
/// driver.
#[test]
fn a_held_alert_ends_with_its_window_and_with_the_driver() {
    let _serial = serial();
    // SAFETY: a plain query; any handle is accepted.
    let exists = |window: HWND| unsafe { IsWindow(Some(window)) }.as_bool();
    for behavior in [
        AlertBehavior::Block,
        AlertBehavior::BlockApp,
        AlertBehavior::NonBlocking,
    ] {
        for window_closes in [true, false] {
            let what = format!("{behavior:?}, its window closes: {window_closes}");
            let mut driver = two_windows();
            driver.hold_next_alert();
            ask(&mut driver, ONE, "Alert", behavior);
            until(&mut driver, &what, |d| !d.alert_dialogs(ONE).is_empty());
            driver.run_for(SETTLE);
            let dialog = driver.alert_dialogs(ONE)[0];
            if window_closes {
                // By the app: the close button of a blocked window is blocked.
                let handle = driver.session().shared.core.handle();
                handle
                    .run_on_ui(|| ASKED.with(|a| a.borrow().as_ref().expect("One").close()))
                    .unwrap();
                until(&mut driver, &what, |_| !exists(dialog));
                driver.run_for(SETTLE);
                assert_eq!(driver.windows(), [TWO], "{what}");
                assert!(enabled(hwnd(&driver, TWO)), "{what}");
                assert!(driver.take_error().is_none(), "{what}");
            }
            drop(driver);
            assert!(!exists(dialog), "{what}: the alert is left");
            assert_eq!(logged(), [""; 0], "{what}");
        }
    }
    // With no window, nothing that closes takes it along.
    let mut driver = two_windows();
    driver.hold_next_alert();
    let handle = driver.session().shared.core.handle();
    handle
        .run_on_ui(|| show_alert(AlertOptions::new("Alert"), |_| {}))
        .unwrap();
    until(&mut driver, "the app's alert", |d| {
        d.alert_dialog().is_some()
    });
    driver.run_for(SETTLE);
    let dialog = driver.alert_dialog().expect("still up");
    drop(driver);
    assert!(!exists(dialog), "the app's alert is left");

    let mut driver = two_windows();
    BackendTestDriver::respond_to_next_alert(&mut driver, AlertResponse::Button(0)).unwrap();
    ask(&mut driver, ONE, "Alert", AlertBehavior::Block);
    expect_log(&mut driver, &["Alert: Some(0)"]);
}

/// A panic in the app under a held alert ends the session as it does
/// without one, rather than being lost on the pump's other stack.
#[test]
fn a_panic_under_a_held_alert_reaches_the_driver() {
    let _serial = serial();
    logged();
    let mut driver = start(
        App::new()
            .window(
                Window::new("One", || Button::new("Ask").on_click(show_next).into())
                    .size(240.0, 160.0),
            )
            .window(
                Window::new("Two", || {
                    Button::new("Panic")
                        .on_click(|| panic!("on purpose"))
                        .into()
                })
                .size(240.0, 160.0),
            ),
    );
    driver.hold_next_alert();
    NEXT.with(|n| *n.borrow_mut() = Some(AlertOptions::new("Alert")));
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    driver.run_for(SETTLE);
    assert_eq!(driver.alert_titles(ONE), ["Alert"]);
    driver.perform(nth(&driver, WidgetKind::Button, 1), NativeAction::Click);
    driver.run_for(SETTLE);
    assert!(driver.take_error().is_some(), "the panic was lost");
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
        let later = |s: &Rc<super::content::Win32Content>| {
            of(s, WindowId(3)).filter(|h| visible(*h)).map(enabled)
        };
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

/// The alert's window takes nothing from an assistive app either: real UI
/// Automation calls, from another process's place (another thread), on the
/// toolkit's own controls and on the system's.
#[test]
fn block_refuses_assistive_input_in_its_window() {
    let _serial = serial();
    logged();
    let mut driver = start(
        App::new().window(
            Window::new("Form", || {
                Column::new()
                    .child(Button::new("Press").on_click(|| log("button")))
                    .child(Button::new("Ask").on_click(show_next))
                    .child(Checkbox::new("Check").on_toggle(|on| log(format!("check {on}"))))
                    .child(
                        TextInput::new()
                            .text(|| "field".into())
                            .on_input(|t| log(format!("text {t}"))),
                    )
                    .child(
                        Surface::new()
                            .a11y_label("Card")
                            .on_click(|| log("surface"))
                            .child(Text::new("card")),
                    )
                    .into()
            })
            .size(320.0, 320.0),
        ),
    );
    driver.leave_unarmed_dialogs_open();
    let handle = |driver: &Win32TestDriver, kind, n| {
        driver.hwnd(nth(driver, kind, n)).expect("a control").0 as isize
    };
    let controls = [
        handle(&driver, WidgetKind::Button, 0),
        handle(&driver, WidgetKind::Checkbox, 0),
        handle(&driver, WidgetKind::TextInput, 0),
        handle(&driver, WidgetKind::Surface, 0),
    ];
    let probe = UiProbe::new(&driver);
    let helper = std::thread::spawn(move || {
        let up = probe.wait(|s| s.alerts.borrow().dialog.is_some());
        std::thread::sleep(Duration::from_millis(300));
        assistive_input(controls);
        default_actions(controls);
        std::thread::sleep(Duration::from_millis(300));
        let under = probe.ask(|_| logged());
        let _ = probe.ask(|s| cancel(s.alerts.borrow().dialog));
        (up, under)
    });
    ask(&mut driver, ONE, "Alert", AlertBehavior::Block);
    let (up, under) = pump_until_joined(&mut driver, helper);
    assert!(up, "the alert opened");
    assert_eq!(under, Some(vec![]), "refused");
    let field = driver.snapshot(nth(&driver, WidgetKind::TextInput, 0));
    assert_eq!(field.unwrap().text.as_deref(), Some("field"));
    expect_log(&mut driver, &["Alert: None"]);
    let helper = std::thread::spawn(move || assistive_input(controls));
    pump_until_joined(&mut driver, helper);
    expect_log(
        &mut driver,
        &["button", "check true", "text set", "surface"],
    );
    let helper = std::thread::spawn(move || default_actions(controls));
    pump_until_joined(&mut driver, helper);
    expect_log(&mut driver, &["button", "check false", "surface"]);
}

/// Every standard control in a window an alert disabled refuses what
/// reaches it by message, as an assistive app's actions do: it shows what
/// it showed, and the app hears nothing. Enabled again, each reports.
#[test]
fn controls_in_a_disabled_window_refuse_what_arrives_by_message() {
    use NativeAction as A;
    use WidgetKind as K;
    let _serial = serial();
    logged();
    let mut driver = start(
        App::new().window(
            Window::new("Form", || {
                Column::new()
                    .child(Button::new("Press").on_click(|| log("button")))
                    .child(Checkbox::new("Check").on_toggle(|on| log(format!("check {on}"))))
                    .child(Switch::new().on_toggle(|on| log(format!("switch {on}"))))
                    .child(Slider::new(0.0, 10.0).on_change(|v| log(format!("slider {v}"))))
                    .child(NumberInput::new(0.0, 10.0).on_change(|v| log(format!("number {v}"))))
                    .child(
                        TextInput::new()
                            .text(|| "field".into())
                            .on_input(|t| log(format!("field {t}"))),
                    )
                    .child(
                        TextArea::new()
                            .text(|| "area".into())
                            .on_input(|t| log(format!("area {t}"))),
                    )
                    .child(Select::new(["Pear", "Plum"]).on_select(|i| log(format!("select {i}"))))
                    .child(
                        RadioGroup::new(["Small", "Large"])
                            .on_select(|i| log(format!("radio {i}"))),
                    )
                    .into()
            })
            .size(320.0, 520.0),
        ),
    );
    let actions = [
        (K::Button, A::Click, vec!["button"]),
        (K::Checkbox, A::Toggle, vec!["check true"]),
        (K::Switch, A::Toggle, vec!["switch true"]),
        (K::Slider, A::SetValue(5.0), vec!["slider 5"]),
        (K::NumberInput, A::Step(true), vec!["number 1"]),
        (
            K::TextInput,
            A::SetText("typed".into()),
            vec!["field typed"],
        ),
        (
            K::TextArea,
            A::SetText("typed".into()),
            vec!["area ", "area typed"],
        ),
        (K::Select, A::Select(1), vec!["select 1"]),
        (K::RadioGroup, A::Select(1), vec!["radio 1"]),
    ];
    let shown = |driver: &Win32TestDriver| {
        actions.clone().map(|(kind, ..)| {
            let s = driver.snapshot(nth(driver, kind, 0)).expect("a snapshot");
            format!(
                "{:?} {:?} {:?} {:?}",
                s.text, s.checked, s.value, s.selected
            )
        })
    };
    let before = shown(&driver);
    let top = hwnd(&driver, ONE);
    // SAFETY: plain calls on a live window of this thread.
    let enable = |on: bool| unsafe {
        let _ = EnableWindow(top, on);
    };
    enable(false);
    for (kind, action, _) in actions.clone() {
        driver.perform(nth(&driver, kind, 0), action);
    }
    // SAFETY: as above.
    unsafe { PostMessageW(Some(top), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
    driver.run_for(SETTLE);
    assert_eq!(logged(), [""; 0]);
    assert_eq!(shown(&driver), before);
    assert_eq!(driver.windows(), [ONE], "its close button");
    enable(true);
    for (kind, action, says) in actions.clone() {
        driver.perform(nth(&driver, kind, 0), action);
        expect_log(&mut driver, &says);
    }
}

/// The older way (MSAA), which does not ask whether the window is enabled:
/// the default action of the button, the checkbox and the surface.
fn default_actions([button, check, _, surface]: [isize; 4]) {
    use windows::core::Interface;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{AccessibleObjectFromWindow, IAccessible};
    use windows::Win32::UI::WindowsAndMessaging::OBJID_CLIENT;
    // SAFETY: COM on this thread, which has no windows, and calls on a live
    // object, released before the end.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).unwrap();
        for control in [button, check, surface] {
            let mut object: Option<IAccessible> = None;
            AccessibleObjectFromWindow(
                HWND(control as *mut _),
                OBJID_CLIENT.0 as u32,
                &IAccessible::IID,
                &mut object as *mut _ as *mut _,
            )
            .expect("its accessible object");
            // Windows may refuse it itself.
            let _ = object.unwrap().accDoDefaultAction(&VARIANT::from(0));
            std::thread::sleep(Duration::from_millis(200));
        }
        CoUninitialize();
    }
}

/// Invoke the button and the surface, toggle the checkbox and set the text,
/// as a screen reader does. Windows may refuse any of them itself.
fn assistive_input([button, check, field, surface]: [isize; 4]) {
    use windows::core::{Interface, BSTR};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationInvokePattern, IUIAutomationTogglePattern,
        IUIAutomationValuePattern, UIA_InvokePatternId, UIA_TogglePatternId, UIA_ValuePatternId,
        UIA_PATTERN_ID,
    };
    // SAFETY: COM on this thread, which has no windows; standard in-process
    // activation and calls on live objects, all released before the end.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).unwrap();
        {
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).expect("UIA");
            fn pattern<T: Interface>(
                automation: &IUIAutomation,
                control: isize,
                id: UIA_PATTERN_ID,
            ) -> Option<T> {
                // SAFETY: as above.
                unsafe {
                    let element = automation.ElementFromHandle(HWND(control as *mut _)).ok()?;
                    element.GetCurrentPatternAs(id).ok()
                }
            }
            let invoke = |control| {
                let invoke: Option<IUIAutomationInvokePattern> =
                    pattern(&automation, control, UIA_InvokePatternId);
                if let Some(invoke) = invoke {
                    let _ = invoke.Invoke();
                }
            };
            invoke(button);
            let toggle: Option<IUIAutomationTogglePattern> =
                pattern(&automation, check, UIA_TogglePatternId);
            if let Some(toggle) = toggle {
                let _ = toggle.Toggle();
            }
            let value: Option<IUIAutomationValuePattern> =
                pattern(&automation, field, UIA_ValuePatternId);
            if let Some(value) = value {
                let _ = value.SetValue(&BSTR::from("set"));
            }
            invoke(surface);
        }
        CoUninitialize();
    }
}

/// An alert with no default drops Return for its own dialog only: another
/// dialog its loop runs (a file chooser the user opened in a window that
/// works) gets it.
#[test]
fn an_alert_without_a_default_drops_return_in_its_own_dialog_only() {
    use super::alerts::{filter_key, DialogKeys};
    use windows::Win32::UI::WindowsAndMessaging::MSG;
    let _serial = serial();
    let driver = two_windows();
    // Their windows stand in for the two dialogs.
    let [alert, chooser] = [ONE, TWO].map(|window| hwnd(&driver, window));
    let inside = |window| driver.hwnd(button(&driver, window, 0)).unwrap();
    let dropped = |hwnd| {
        filter_key(&MSG {
            hwnd,
            message: WM_KEYDOWN,
            wParam: WPARAM(VK_RETURN.0.into()),
            ..Default::default()
        })
    };
    let _keys = DialogKeys::install(None, true, Vec::new());
    DialogKeys::created(alert);
    assert!(dropped(alert) && dropped(inside(ONE)), "the alert's own");
    assert!(!dropped(chooser) && !dropped(inside(TWO)), "the chooser's");
}

/// Alerts that block the whole app show one at a time, from a window or
/// from none, and the one up is enabled and takes its answer, also after a
/// window opened under it.
#[test]
fn app_wide_alerts_take_turns() {
    thread_local! {
        static ASK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    fn alert(title: &'static str) {
        let options = AlertOptions::new(title).behavior(AlertBehavior::BlockApp);
        show_alert(options, move |choice| log(format!("{title}: {choice:?}")));
    }
    /// From One's timer, or with no window from posted work.
    fn request(windowed: bool) {
        match windowed {
            true => ASK.with(|a| a.set(true)),
            false => alert("None"),
        }
    }
    let _serial = serial();
    for windowed_first in [true, false] {
        logged();
        let mut driver = start(
            App::new().window(
                Window::new("One", || {
                    let timer = interval(20, || {
                        if ASK.with(|a| a.replace(false)) {
                            alert("One");
                        }
                    });
                    std::mem::forget(timer); // it stops with the window
                    Text::new("one").into()
                })
                .size(320.0, 220.0),
            ),
        );
        driver.leave_unarmed_dialogs_open();
        let probe = UiProbe::new(&driver);
        let helper = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for turn in 0..2 {
                let up = probe.wait(|s| s.alerts.borrow().dialog.is_some_and(visible));
                if turn == 0 {
                    let _ = probe.ask(move |_| {
                        request(!windowed_first);
                        let later = Window::new("Later", || Text::new("hi").into());
                        aluminium_core::runtime::open_window(later);
                    });
                    probe.wait(|s| of(s, TWO).is_some_and(visible));
                }
                std::thread::sleep(Duration::from_millis(300));
                let works = probe.ask(|s| {
                    let dialog = s.alerts.borrow().dialog;
                    let windows = [ONE, TWO].map(|w| of(s, w).map(enabled));
                    if let Some(dialog) = dialog {
                        press(dialog);
                    }
                    (dialog.map(enabled), windows)
                });
                seen.push((up, works));
                probe.wait(move |_| LOG.with(|l| l.borrow().len()) > turn);
            }
            seen
        });
        let handle = driver.session().shared.core.handle();
        handle.run_on_ui(move || request(windowed_first)).unwrap();
        let seen = pump_until_joined(&mut driver, helper);
        let one = (true, Some((Some(true), [Some(false); 2])));
        assert_eq!(seen, [one, one], "the alert works, the windows do not");
        let mut want = ["None: Some(0)", "One: Some(0)"];
        if windowed_first {
            want.reverse();
        }
        expect_log(&mut driver, &want);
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

super::tests::with_task_dialogs_too!(
    block_blocks_its_window_and_leaves_the_other_usable,
    non_blocking_leaves_every_window_usable,
    non_blocking_with_no_window_leaves_every_window_usable,
    non_blocking_takes_the_keyboard_from_its_own_window_only,
    non_blocking_alerts_are_answered_in_any_order,
    a_second_non_blocking_alert_waits_for_the_first,
    an_app_wide_alert_blocks_a_non_blocking_one,
    a_non_blocking_alert_goes_with_its_window_and_the_session,
    a_non_blocking_alert_takes_armed_answers,
    a_held_alert_lets_the_test_go_on_until_it_is_answered,
    a_held_alert_ends_with_its_window_and_with_the_driver,
    a_panic_under_a_held_alert_reaches_the_driver,
    block_refuses_assistive_input_in_its_window,
    app_wide_alerts_take_turns,
);
