//! Native tests for the driver's pointer input under other windows
//! (`driver_front.rs`): a window of another thread, topmost and in the
//! foreground over the test window, no longer takes the driver's clicks,
//! and a window that stays over the point fails the click with its class,
//! title and owner named.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc;

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Modifiers, WindowId};

use super::driver::Win32TestDriver;
use super::tests::{screen_rect, serial, start, window, SETTLE};
use super::tests_interaction::button_named;

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetAncestor, GetForegroundWindow,
    GetMessageW, PostThreadMessageW, SetForegroundWindow, WindowFromPoint, GA_ROOT, MSG,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_QUIT, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

const W: WindowId = WindowId(1);

/// `SS_NOTIFY`: a static control answers hit tests instead of passing
/// them through (`HTTRANSPARENT`), so it covers what is under it.
const SS_NOTIFY: u32 = 0x0100;

/// A window with one button that counts its clicks.
fn counter(clicks: Rc<Cell<u32>>) -> App {
    window(move || {
        let clicks = clicks.clone();
        Column::new()
            .child(Button::new("Press").on_click(move || clicks.set(clicks.get() + 1)))
            .into()
    })
}

/// The button's centre: in screen pixels, and in logical points from the
/// window's client origin.
fn press_point(driver: &Win32TestDriver) -> (POINT, (f32, f32)) {
    let scale = driver.window_scale(W);
    let top = driver.window_hwnd(W).unwrap();
    let r = screen_rect(driver.hwnd(button_named(driver, "Press")).unwrap());
    let centre = POINT {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    };
    let mut origin = POINT::default();
    // SAFETY: plain coordinate query on a live window.
    unsafe {
        let _ = ClientToScreen(top, &mut origin);
    }
    let at = (
        (centre.x - origin.x) as f32 / scale,
        (centre.y - origin.y) as f32 / scale,
    );
    (centre, at)
}

/// A press and release at `at`.
fn click(driver: &mut Win32TestDriver, at: (f32, f32)) -> Result<(), String> {
    driver.pointer_down(W, at, PointerButton::Primary, Modifiers::NONE)?;
    driver.pointer_up(W, at, PointerButton::Primary, Modifiers::NONE)?;
    driver.pump(SETTLE);
    Ok(())
}

/// A popup `STATIC` window titled `title` over `rect`, owned by `owner`.
fn cover(title: windows::core::PCWSTR, ex: WINDOW_EX_STYLE, rect: RECT, owner: HWND) -> HWND {
    // SAFETY: creates a window of a system class with valid strings.
    unsafe {
        CreateWindowExW(
            ex | WS_EX_TOOLWINDOW,
            w!("STATIC"),
            title,
            WS_POPUP | WS_VISIBLE | WINDOW_STYLE(SS_NOTIFY),
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            Some(owner),
            None,
            None,
            None,
        )
    }
    .expect("create the cover")
}

/// The top-level window under screen point `p`.
fn root_at(p: POINT) -> HWND {
    // SAFETY: plain hit-test queries.
    unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) }
}

/// The CI fix for the runner's own windows: another thread's window (as
/// another app's would be), topmost and in the foreground over the whole
/// test window, as a runner's console was. The driver puts its window in
/// front before the press, so the click reaches the button, and the test
/// window has the foreground afterwards, as it would for a user's click.
#[test]
fn a_click_reaches_the_window_under_another_apps_foreground_window() {
    let _serial = serial();
    let clicks = Rc::new(Cell::new(0));
    let mut driver = start(counter(clicks.clone()));
    let root = driver.window_hwnd(W).unwrap();
    let (centre, at) = press_point(&driver);
    let rect = screen_rect(root);

    let (tx, rx) = mpsc::channel();
    let other = std::thread::spawn(move || {
        let hwnd = cover(w!("Foreign cover"), WS_EX_TOPMOST, rect, HWND::default());
        // SAFETY: plain calls on this thread's window and queue.
        unsafe {
            let _ = SetForegroundWindow(hwnd);
            tx.send((hwnd.0 as isize, GetCurrentThreadId())).unwrap();
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                DispatchMessageW(&msg);
            }
            let _ = DestroyWindow(hwnd);
        }
    });
    let (foreign, thread) = rx.recv().expect("the cover is up");
    let foreign = HWND(foreign as *mut _);
    driver.pump(SETTLE);
    assert_eq!(
        root_at(centre),
        foreign,
        "the other window covers the button"
    );

    let delivered = click(&mut driver, at);
    // SAFETY: plain queries; the other thread quits its loop.
    let front = unsafe { GetForegroundWindow() };
    let over = root_at(centre);
    unsafe {
        let _ = PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0));
    }
    other.join().unwrap();

    delivered.expect("the click is delivered");
    assert_eq!(clicks.get(), 1, "the button took the click");
    assert_eq!(over, root, "the test window is over the point");
    assert_eq!(front, root, "the test window has the foreground");
}

/// A window that stays over the point (a popup the test window owns is
/// always above it) fails the click, naming the window, its class and its
/// owner, and the button is not clicked.
#[test]
fn a_click_on_a_covered_point_names_the_window_over_it() {
    let _serial = serial();
    let clicks = Rc::new(Cell::new(0));
    let mut driver = start(counter(clicks.clone()));
    let root = driver.window_hwnd(W).unwrap();
    let (centre, at) = press_point(&driver);
    let over = RECT {
        left: centre.x - 20,
        top: centre.y - 20,
        right: centre.x + 20,
        bottom: centre.y + 20,
    };
    let popup = cover(w!("Cover"), WINDOW_EX_STYLE(0), over, root);
    driver.pump(SETTLE);

    let err = click(&mut driver, at).expect_err("the point is covered");
    // SAFETY: the popup is this thread's.
    unsafe {
        let _ = DestroyWindow(popup);
    }
    let pid = std::process::id();
    assert!(err.contains("not over"), "{err}");
    assert!(err.contains("of class \"Static\""), "{err}");
    assert!(err.contains("titled \"Cover\""), "{err}");
    assert!(err.contains(&format!("this process (pid {pid})")), "{err}");
    assert_eq!(clicks.get(), 0, "the button was not clicked");
}
