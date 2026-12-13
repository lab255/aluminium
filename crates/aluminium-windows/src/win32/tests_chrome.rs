//! Native tests for window chrome: the custom title band of
//! `FullSizeContent` windows (`chrome.rs`), its hit tests and insets, and
//! window capture.

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, WidgetKind, WindowId, WindowInsets, WindowStyle};

use super::driver::Win32TestDriver;
use super::tests::{native, nth, screen_rect, serial, SETTLE};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CAPTION_BUTTON_BOUNDS};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, HTBOTTOM, HTCAPTION, HTCLIENT, HTCLOSE, HTLEFT, HTMAXBUTTON, HTMINBUTTON,
    HTRIGHT, HTTOP, WM_NCHITTEST,
};

const W: WindowId = WindowId(1);

fn chrome_app(style: WindowStyle) -> App {
    native(
        App::new().window(
            Window::new("Chrome", || {
                Column::new()
                    .child(
                        Surface::new()
                            .height(20.0)
                            .background(Rgba::rgb(10, 120, 200)),
                    )
                    .child(Text::new("Body"))
                    .into()
            })
            .style(style)
            .size(480.0, 320.0),
        ),
    )
}

/// Start `app` and keep the events of its creation.
fn launch(app: App) -> (Win32TestDriver, Vec<Event>) {
    let mut driver = Win32TestDriver::new(app).expect("start the Win32 backend");
    driver.pump(SETTLE);
    let events = driver.take_events();
    (driver, events)
}

fn insets_reports(events: &[Event]) -> Vec<WindowInsets> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::WindowInsetsChanged { insets, .. } => Some(*insets),
            _ => None,
        })
        .collect()
}

/// What the window answers to `WM_NCHITTEST` at screen point `at`.
fn hit(hwnd: HWND, at: POINT) -> u32 {
    let lparam = ((at.y as u16 as isize) << 16) | (at.x as u16 as isize);
    // SAFETY: a synchronous hit-test query on a live window of this thread.
    unsafe { SendMessageW(hwnd, WM_NCHITTEST, Some(WPARAM(0)), Some(LPARAM(lparam))) }.0 as u32
}

/// The client point `(x, y)` (pixels) of `hwnd` on the screen.
fn client_point(hwnd: HWND, x: i32, y: i32) -> POINT {
    let mut p = POINT { x, y };
    // SAFETY: p is valid for reads and writes.
    unsafe {
        let _ = ClientToScreen(hwnd, &mut p);
    }
    p
}

/// The caption buttons' rectangle on the screen, as the DWM reports it.
fn caption_buttons(hwnd: HWND) -> RECT {
    let mut bounds = RECT::default();
    // SAFETY: bounds is valid for writes, of the size passed.
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_BUTTON_BOUNDS,
            &mut bounds as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .expect("DWMWA_CAPTION_BUTTON_BOUNDS");
    let window = screen_rect(hwnd);
    RECT {
        left: window.left + bounds.left,
        top: window.top + bounds.top,
        right: window.left + bounds.right,
        bottom: window.top + bounds.bottom,
    }
}

/// Every hit-test region of a custom title band, at the window's current
/// scale: the caption over the band, the three caption buttons, the top,
/// side and bottom resize borders, and the client below the band.
fn assert_band_hit_tests(driver: &Win32TestDriver) {
    let hwnd = driver.window_hwnd(W).unwrap();
    let scale = driver.window_scale(W);
    let insets = driver.window_snapshot(W).unwrap().insets;
    let band = (insets.top * scale).round() as i32;
    assert!(band > 0, "no band at scale {scale}: {insets:?}");
    let window = screen_rect(hwnd);
    let mid_x = (window.left + window.right) / 2;
    let label = |what: &str| format!("{what} at scale {scale} (band {band}px, {insets:?})");

    // The band, away from the buttons and the top border.
    assert_eq!(
        hit(hwnd, client_point(hwnd, 60, band / 2 + 2)),
        HTCAPTION,
        "{}",
        label("the band")
    );
    // The top edge of a restored window resizes it.
    assert_eq!(
        hit(
            hwnd,
            POINT {
                x: mid_x,
                y: window.top + 1
            }
        ),
        HTTOP,
        "{}",
        label("the top edge")
    );
    // The caption buttons, in thirds of the DWM's rectangle: minimise,
    // maximise (whose HTMAXBUTTON opens the snap-layout flyout) and close.
    let buttons = caption_buttons(hwnd);
    let third = (buttons.right - buttons.left) / 3;
    let y = (buttons.top + buttons.bottom) / 2 + 2;
    for (i, expected) in [HTMINBUTTON, HTMAXBUTTON, HTCLOSE].into_iter().enumerate() {
        let x = buttons.left + third * i as i32 + third / 2;
        assert_eq!(
            hit(hwnd, POINT { x, y }),
            expected,
            "{}",
            label(&format!(
                "caption button {i} at ({x}, {y}), buttons {buttons:?}"
            ))
        );
    }
    // The trailing inset covers the buttons.
    let mut origin = client_point(hwnd, 0, 0);
    origin.x += ((driver.window_snapshot(W).unwrap().width - insets.trailing) * scale) as i32;
    assert!(
        origin.x <= buttons.left + 1,
        "{}",
        label(&format!(
            "the trailing inset starts at {} past the buttons",
            origin.x
        ))
    );
    // The side and bottom borders stay the frame's.
    let mid_y = (window.top + window.bottom) / 2;
    assert_eq!(
        hit(
            hwnd,
            POINT {
                x: window.left + 2,
                y: mid_y
            }
        ),
        HTLEFT
    );
    assert_eq!(
        hit(
            hwnd,
            POINT {
                x: window.right - 2,
                y: mid_y
            }
        ),
        HTRIGHT
    );
    assert_eq!(
        hit(
            hwnd,
            POINT {
                x: mid_x,
                y: window.bottom - 2
            }
        ),
        HTBOTTOM
    );
    // Below the band is content.
    assert_eq!(
        hit(hwnd, client_point(hwnd, 60, band + 10)),
        HTCLIENT,
        "{}",
        label("below the band")
    );
}

#[test]
fn a_full_size_content_window_reports_its_title_band_once() {
    let _serial = serial();
    let (mut driver, events) = launch(chrome_app(WindowStyle::FullSizeContent));
    let reports = insets_reports(&events);
    assert_eq!(reports.len(), 1, "one report after creation: {events:?}");
    let insets = reports[0];
    let scale = driver.window_scale(W);
    // A standard caption is 30 to 48 points tall, and the three caption
    // buttons are wider than 90 points, on every Windows 10 and 11 metric.
    assert!(
        (24.0..=56.0).contains(&insets.top),
        "the band is {} pt at scale {scale}",
        insets.top
    );
    assert!(insets.trailing >= 90.0, "the buttons cover {insets:?}");
    assert_eq!(insets.leading, 0.0);
    assert_eq!(driver.window_snapshot(W).unwrap().insets, insets);

    // A resize that keeps the window restored changes nothing.
    driver.resize_window(W, 520.0, 360.0).unwrap();
    driver.pump(SETTLE);
    let resized = driver.take_events();
    assert!(
        insets_reports(&resized).is_empty(),
        "unchanged insets were reported again: {resized:?}"
    );
}

#[test]
fn a_full_size_content_window_runs_its_content_to_the_top_edge() {
    let _serial = serial();
    let (driver, _) = launch(chrome_app(WindowStyle::FullSizeContent));
    let hwnd = driver.window_hwnd(W).unwrap();
    // The content area is the size the app asked for, band included.
    let snapshot = driver.window_snapshot(W).unwrap();
    assert!(
        (snapshot.width - 480.0).abs() < 1.0 && (snapshot.height - 320.0).abs() < 1.0,
        "content {}x{}",
        snapshot.width,
        snapshot.height
    );
    // The first child sits at the window's top edge, under the band.
    let surface = nth(&driver, WidgetKind::Surface, 0);
    let top = screen_rect(driver.hwnd(surface).unwrap()).top;
    assert_eq!(
        top,
        screen_rect(hwnd).top,
        "the content starts below the top edge"
    );
}

#[test]
fn a_plain_window_keeps_its_title_bar_and_reports_no_insets() {
    let _serial = serial();
    let (driver, events) = launch(chrome_app(WindowStyle::Plain));
    assert!(insets_reports(&events).is_empty(), "{events:?}");
    let hwnd = driver.window_hwnd(W).unwrap();
    let surface = nth(&driver, WidgetKind::Surface, 0);
    let top = screen_rect(driver.hwnd(surface).unwrap()).top;
    assert!(
        top > screen_rect(hwnd).top + 10,
        "the content is under the title bar"
    );
    assert_eq!(
        driver.window_snapshot(W).unwrap().insets,
        WindowInsets::ZERO
    );
}

#[test]
fn the_title_band_hit_tests_caption_buttons_and_borders_at_100_and_150_percent() {
    let _serial = serial();
    let (mut driver, _) = launch(chrome_app(WindowStyle::FullSizeContent));
    if (driver.window_scale(W) - 1.0).abs() > f32::EPSILON {
        // The runner's display is 100%; elsewhere 100% is simulated below.
        driver.simulate_scale(W, 1.0).unwrap();
    }
    assert_band_hit_tests(&driver);
    driver.simulate_scale(W, 1.5).unwrap();
    driver.pump(SETTLE);
    assert_eq!(driver.window_scale(W), 1.5);
    assert_band_hit_tests(&driver);
}

#[test]
fn a_capture_holds_the_whole_content_area_including_the_band() {
    let _serial = serial();
    let (driver, _) = launch(chrome_app(WindowStyle::FullSizeContent));
    let capture = driver.capture(W).expect("PrintWindow capture");
    let scale = driver.window_scale(W);
    assert_eq!(capture.width, (480.0 * scale).round() as u32);
    assert_eq!(capture.height, (320.0 * scale).round() as u32);
    // The 20-point surface at the top, under the band, is in the capture.
    let at = |x: u32, y: u32| {
        let i = ((y * capture.width + x) * 4) as usize;
        [capture.rgba[i], capture.rgba[i + 1], capture.rgba[i + 2]]
    };
    assert_eq!(at(20, (10.0 * scale) as u32), [10, 120, 200]);
}
