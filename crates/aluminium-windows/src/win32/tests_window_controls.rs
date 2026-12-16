//! Native tests for phase 5b-5's window controls and placement
//! (`CreateWindow`'s `controls` and `placement`): what is off is refused
//! on every path Windows has to it, the custom title band shows the
//! buttons Windows would, and a placed window opens where the contract
//! says.

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, WindowId, WindowStyle};

use super::driver::Win32TestDriver;
use super::tests::{native, screen_rect, serial, SETTLE};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetMenuState, GetSystemMenu, GetWindowLongPtrW, IsIconic, IsWindowVisible,
    IsZoomed, SendMessageW, GWL_STYLE, HTCAPTION, HTCLOSE, HTLEFT, HTMAXBUTTON, HTMINBUTTON, HTTOP,
    MF_BYCOMMAND, MF_GRAYED, SC_CLOSE, SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE, SC_SIZE, WM_CLOSE,
    WM_NCHITTEST, WM_SYSCOMMAND, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_THICKFRAME,
};

const W: WindowId = WindowId(1);

fn content() -> View {
    Text::new("Controls").into()
}

fn launch(window: Window) -> Win32TestDriver {
    let mut driver =
        Win32TestDriver::new(native(App::new().window(window))).expect("start the Win32 backend");
    driver.pump(SETTLE);
    driver.take_events();
    driver
}

fn style(hwnd: HWND) -> u32 {
    // SAFETY: plain query on a live window.
    unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 }
}

/// What the title bar, the system menu, Alt+F4 and Win+arrow send.
fn command(driver: &mut Win32TestDriver, hwnd: HWND, command: u32) {
    // SAFETY: a synchronous system command to a live window of this thread.
    unsafe {
        SendMessageW(
            hwnd,
            WM_SYSCOMMAND,
            Some(WPARAM(command as usize)),
            Some(LPARAM(0)),
        );
    }
    driver.pump(SETTLE);
}

fn close_greyed(hwnd: HWND) -> bool {
    // SAFETY: plain queries on a live window's own system menu.
    unsafe {
        let menu = GetSystemMenu(hwnd, false);
        GetMenuState(menu, SC_CLOSE, MF_BYCOMMAND) & MF_GRAYED.0 != 0
    }
}

fn close_requests(events: &[Event]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, Event::WindowCloseRequested { .. }))
        .count()
}

fn hit(hwnd: HWND, at: POINT) -> u32 {
    let lparam = ((at.y as u16 as isize) << 16) | (at.x as u16 as isize);
    // SAFETY: a synchronous hit-test query on a live window of this thread.
    unsafe { SendMessageW(hwnd, WM_NCHITTEST, Some(WPARAM(0)), Some(LPARAM(lparam))) }.0 as u32
}

/// The frame the user sees, on the screen (DWM's extended frame bounds).
pub(super) fn visible_frame(hwnd: HWND) -> RECT {
    let mut rect = screen_rect(hwnd);
    // SAFETY: rect is a RECT, as the attribute is.
    unsafe {
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        );
    }
    rect
}

/// The primary display's work area: with no window active as the window
/// opens, a placed window opens there.
pub(super) fn primary_work_area() -> RECT {
    // SAFETY: plain monitor queries.
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        assert!(GetMonitorInfoW(monitor, &mut info).as_bool());
        info.rcWork
    }
}

/// By default the window has every control, and each works.
#[test]
fn a_window_has_every_control_by_default() {
    let _guard = serial();
    let mut driver = launch(Window::new("Controls", content).size(420.0, 300.0));
    let hwnd = driver.window_hwnd(W).unwrap();
    let bits = style(hwnd);
    for (bit, name) in [
        (WS_THICKFRAME.0, "a sizing frame"),
        (WS_MINIMIZEBOX.0, "a minimise box"),
        (WS_MAXIMIZEBOX.0, "a maximise box"),
    ] {
        assert!(bits & bit != 0, "no {name}");
    }
    assert!(!close_greyed(hwnd));
    command(&mut driver, hwnd, SC_MAXIMIZE);
    // SAFETY: plain query.
    assert!(unsafe { IsZoomed(hwnd) }.as_bool(), "maximised");
    command(&mut driver, hwnd, SC_RESTORE);
    command(&mut driver, hwnd, SC_MINIMIZE);
    // SAFETY: plain query.
    assert!(unsafe { IsIconic(hwnd) }.as_bool(), "minimised");
    command(&mut driver, hwnd, SC_RESTORE);
    driver.take_events();
    command(&mut driver, hwnd, SC_CLOSE);
    assert_eq!(
        close_requests(&driver.take_events()),
        1,
        "the close is asked"
    );
}

/// A window of fixed size has no frame to drag, does not maximise or snap,
/// and opens at exactly its size, under its minimum too.
#[test]
fn a_window_of_fixed_size_cannot_be_resized_or_maximised() {
    let _guard = serial();
    let mut driver = launch(
        Window::new("Fixed", content)
            .size(300.0, 200.0)
            .min_size(400.0, 300.0)
            .resizable(false),
    );
    let hwnd = driver.window_hwnd(W).unwrap();
    let scale = driver.window_scale(W);
    let bits = style(hwnd);
    assert_eq!(bits & WS_THICKFRAME.0, 0, "no sizing frame");
    assert_eq!(bits & WS_MAXIMIZEBOX.0, 0, "zoom goes with it");
    assert!(bits & WS_MINIMIZEBOX.0 != 0, "minimise stays");
    let mut client = RECT::default();
    // SAFETY: plain query.
    unsafe { GetClientRect(hwnd, &mut client) }.unwrap();
    assert_eq!(
        (client.right, client.bottom),
        (
            (300.0 * scale).round() as i32,
            (200.0 * scale).round() as i32
        ),
        "the size, not the minimum"
    );
    let before = screen_rect(hwnd);
    // The left edge is no border to drag.
    let window = screen_rect(hwnd);
    let y = (window.top + window.bottom) / 2;
    assert_ne!(
        hit(
            hwnd,
            POINT {
                x: window.left + 1,
                y
            }
        ),
        HTLEFT
    );
    command(&mut driver, hwnd, SC_SIZE);
    command(&mut driver, hwnd, SC_MAXIMIZE);
    // SAFETY: plain query.
    assert!(!unsafe { IsZoomed(hwnd) }.as_bool(), "not maximised");
    assert_eq!(screen_rect(hwnd), before);
    command(&mut driver, hwnd, SC_MINIMIZE);
    // SAFETY: plain query.
    assert!(unsafe { IsIconic(hwnd) }.as_bool(), "it still minimises");
}

#[test]
fn each_control_that_is_off_is_refused_and_the_others_work() {
    let _guard = serial();
    let mut driver = launch(Window::new("No minimise", content).minimizable(false));
    let hwnd = driver.window_hwnd(W).unwrap();
    assert_eq!(style(hwnd) & WS_MINIMIZEBOX.0, 0);
    command(&mut driver, hwnd, SC_MINIMIZE);
    // SAFETY: plain queries.
    assert!(!unsafe { IsIconic(hwnd) }.as_bool(), "not minimised");
    command(&mut driver, hwnd, SC_MAXIMIZE);
    // SAFETY: plain query.
    assert!(unsafe { IsZoomed(hwnd) }.as_bool(), "maximise stays");
    drop(driver);

    let mut driver = launch(Window::new("No zoom", content).zoomable(false));
    let hwnd = driver.window_hwnd(W).unwrap();
    assert_eq!(style(hwnd) & WS_MAXIMIZEBOX.0, 0);
    assert!(style(hwnd) & WS_THICKFRAME.0 != 0, "it still resizes");
    command(&mut driver, hwnd, SC_MAXIMIZE);
    // SAFETY: plain query.
    assert!(!unsafe { IsZoomed(hwnd) }.as_bool(), "not maximised");
}

/// A window that is not closable greys Close and refuses every user's
/// close without asking the core; the app still closes it.
#[test]
fn a_window_that_is_not_closable_refuses_the_users_close() {
    let _guard = serial();
    let mut driver = launch(Window::new("No close", content).closable(false));
    let hwnd = driver.window_hwnd(W).unwrap();
    assert!(close_greyed(hwnd), "Close is greyed in the system menu");
    command(&mut driver, hwnd, SC_CLOSE);
    driver.request_window_close(W).unwrap();
    // SAFETY: a synchronous close request to a live window.
    unsafe {
        SendMessageW(hwnd, WM_CLOSE, None, None);
    }
    driver.pump(SETTLE);
    assert_eq!(close_requests(&driver.take_events()), 0, "nobody asked");
    // SAFETY: plain query.
    assert!(unsafe { IsWindowVisible(hwnd) }.as_bool(), "still open");
}

/// A custom title band shows the buttons Windows would: none of minimise
/// and maximise without both boxes, and a button that is off inert.
#[test]
fn a_custom_title_band_shows_only_the_buttons_that_act() {
    let _guard = serial();
    let driver = launch(
        Window::new("Band", content)
            .style(WindowStyle::FullSizeContent)
            .size(480.0, 320.0)
            .minimizable(false)
            .zoomable(false),
    );
    let hwnd = driver.window_hwnd(W).unwrap();
    let scale = driver.window_scale(W);
    let insets = driver.window_snapshot(W).unwrap().insets;
    let button = (46.0 * scale).round() as i32;
    assert!(
        (insets.trailing * scale - button as f32).abs() <= 1.0,
        "one caption button: {insets:?} at {scale}"
    );
    let mut origin = POINT::default();
    let mut client = RECT::default();
    // SAFETY: plain queries.
    unsafe {
        let _ = ClientToScreen(hwnd, &mut origin);
        let _ = GetClientRect(hwnd, &mut client);
    }
    let y = origin.y + (insets.top * scale) as i32 / 2 + 2;
    let right = origin.x + client.right;
    assert_eq!(
        hit(
            hwnd,
            POINT {
                x: right - button / 2,
                y
            }
        ),
        HTCLOSE
    );
    for (i, gone) in [(1, HTMAXBUTTON), (2, HTMINBUTTON)] {
        let at = POINT {
            x: right - button * i - button / 2,
            y,
        };
        assert_eq!(hit(hwnd, at), HTCAPTION, "no {gone} button");
    }
    drop(driver);

    // A band of a window of fixed size has no top border to drag.
    let driver = launch(
        Window::new("Fixed band", content)
            .style(WindowStyle::FullSizeContent)
            .size(480.0, 320.0)
            .resizable(false),
    );
    let hwnd = driver.window_hwnd(W).unwrap();
    let window = screen_rect(hwnd);
    let at = POINT {
        x: (window.left + window.right) / 2,
        y: window.top + 1,
    };
    assert_ne!(hit(hwnd, at), HTTOP);
}

/// `Centered` is the middle of the primary display's work area; `At` is
/// that far from its corner, kept inside it even when the app asks for a
/// place partly off it.
#[test]
fn a_window_opens_where_the_app_placed_it() {
    let _guard = serial();
    let work = primary_work_area();
    let driver = launch(
        Window::new("Centered", content)
            .size(400.0, 300.0)
            .placement(WindowPlacement::Centered),
    );
    let frame = visible_frame(driver.window_hwnd(W).unwrap());
    let centre = |a: i32, b: i32| (a + b) / 2;
    assert!(
        (centre(frame.left, frame.right) - centre(work.left, work.right)).abs() <= 2
            && (centre(frame.top, frame.bottom) - centre(work.top, work.bottom)).abs() <= 2,
        "centred: {frame:?} in {work:?}"
    );
    drop(driver);

    let driver = launch(
        Window::new("At", content)
            .size(400.0, 300.0)
            .placement(WindowPlacement::At { x: 40.0, y: 30.0 }),
    );
    let hwnd = driver.window_hwnd(W).unwrap();
    let scale = driver.window_scale(W);
    let frame = visible_frame(hwnd);
    assert!(
        (frame.left - work.left - (40.0 * scale).round() as i32).abs() <= 1
            && (frame.top - work.top - (30.0 * scale).round() as i32).abs() <= 1,
        "at (40, 30): {frame:?} in {work:?}"
    );
    drop(driver);

    for (x, y) in [(-50.0, 30.0), (1e4, 30.0), (40.0, -50.0), (40.0, 1e4)] {
        let driver = launch(
            Window::new("Off", content)
                .size(400.0, 300.0)
                .placement(WindowPlacement::At { x, y }),
        );
        let frame = visible_frame(driver.window_hwnd(W).unwrap());
        assert!(
            frame.left >= work.left
                && frame.top >= work.top
                && frame.right <= work.right
                && frame.bottom <= work.bottom,
            "({x}, {y}) is kept inside: {frame:?} in {work:?}"
        );
        let touches = match (x < 0.0, x > 1e3, y < 0.0) {
            (true, _, _) => frame.left == work.left,
            (_, true, _) => frame.right == work.right,
            (_, _, true) => frame.top == work.top,
            _ => frame.bottom == work.bottom,
        };
        assert!(
            touches,
            "({x}, {y}) against the edge: {frame:?} in {work:?}"
        );
    }
}

/// A resizable window with zoom and minimise off refuses them by every
/// route: a title-bar double-click (what Windows delivers for one, through
/// the window's procedure and `DefWindowProcW`) and the app's own Zoom and
/// Minimize role items' shortcuts, which go through `WM_SYSCOMMAND` as the
/// title bar does. A window with every control takes the same input, so
/// the input is real.
#[test]
fn zoom_and_minimise_off_are_off_by_every_route() {
    use aluminium_core::{Key, MenuRole, Modifiers, Shortcut};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_NCLBUTTONDBLCLK};
    let _guard = serial();
    let open = |window: Window| {
        let app = App::new()
            .menu_bar(|| {
                MenuBar::new().menu(
                    Menu::new("Window")
                        .item(
                            MenuItem::role(MenuRole::Zoom)
                                .shortcut(Shortcut::new(Key::Character('j'), Modifiers::CONTROL)),
                        )
                        .item(
                            MenuItem::role(MenuRole::Minimize)
                                .shortcut(Shortcut::new(Key::Character('k'), Modifiers::CONTROL)),
                        ),
                )
            })
            .window(window.size(480.0, 320.0));
        let mut driver = Win32TestDriver::new(native(app)).expect("start the Win32 backend");
        driver.pump(SETTLE);
        driver
    };
    let double_click = |driver: &mut Win32TestDriver, hwnd: HWND| {
        let frame = screen_rect(hwnd);
        let mut origin = POINT::default();
        // SAFETY: plain query on a live window.
        unsafe {
            let _ = ClientToScreen(hwnd, &mut origin);
        }
        // Left of the centre, clear of the caption buttons, and above the
        // client area and the menu bar: the first caption pixel going up,
        // then a few more.
        let x = frame.left + (frame.right - frame.left) / 3;
        let first = (frame.top..origin.y)
            .rev()
            .find(|&y| hit(hwnd, POINT { x, y }) == HTCAPTION)
            .expect("a caption above the client area");
        let at = POINT {
            x,
            y: (first - 6).max(frame.top + 1),
        };
        assert_eq!(hit(hwnd, at), HTCAPTION, "the title bar is there");
        let lparam = ((at.y as u16 as isize) << 16) | (at.x as u16 as isize);
        // SAFETY: a posted message to a live window of this thread.
        unsafe {
            let _ = PostMessageW(
                Some(hwnd),
                WM_NCLBUTTONDBLCLK,
                WPARAM(HTCAPTION as usize),
                LPARAM(lparam),
            );
        }
        driver.pump(SETTLE);
    };
    let restore = |driver: &mut Win32TestDriver, hwnd: HWND| command(driver, hwnd, SC_RESTORE);
    let zoomed = |hwnd: HWND| {
        // SAFETY: plain query on a live window.
        unsafe { IsZoomed(hwnd) }.as_bool()
    };
    let iconic = |hwnd: HWND| {
        // SAFETY: plain query on a live window.
        unsafe { IsIconic(hwnd) }.as_bool()
    };

    // Every control: each route acts.
    let mut driver = open(Window::new("All", content));
    let hwnd = driver.window_hwnd(W).unwrap();
    double_click(&mut driver, hwnd);
    assert!(zoomed(hwnd), "a double-click maximises a window that may");
    restore(&mut driver, hwnd);
    driver
        .key_press(W, Key::Character('j'), Modifiers::CONTROL)
        .unwrap();
    driver.pump(SETTLE);
    assert!(zoomed(hwnd), "the Zoom role's shortcut");
    restore(&mut driver, hwnd);
    driver
        .key_press(W, Key::Character('k'), Modifiers::CONTROL)
        .unwrap();
    driver.pump(SETTLE);
    assert!(iconic(hwnd), "the Minimize role's shortcut");
    drop(driver);

    // Zoom and minimise off: none does, and it still resizes.
    let mut driver = open(
        Window::new("Off", content)
            .zoomable(false)
            .minimizable(false),
    );
    let hwnd = driver.window_hwnd(W).unwrap();
    assert!(style(hwnd) & WS_THICKFRAME.0 != 0, "it still resizes");
    double_click(&mut driver, hwnd);
    assert!(!zoomed(hwnd), "a double-click on the title bar");
    for key in ['j', 'k'] {
        driver
            .key_press(W, Key::Character(key), Modifiers::CONTROL)
            .unwrap();
        driver.pump(SETTLE);
    }
    assert!(!zoomed(hwnd), "the Zoom role's shortcut");
    assert!(!iconic(hwnd), "the Minimize role's shortcut");
}
