//! Native tests for window chrome: the custom title band of
//! `FullSizeContent` windows (`chrome.rs`), its hit tests and insets, and
//! window capture.

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, WidgetKind, WindowId, WindowInsets, WindowStyle};

use super::driver::Win32TestDriver;
use super::tests::{native, nth, screen_rect, serial, SETTLE};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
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

/// The caption buttons' rectangle on the screen: Fluent's three 46-point
/// buttons at the client's trailing edge, as tall as the band.
fn caption_buttons(hwnd: HWND, scale: f32, band: i32) -> RECT {
    let mut client = RECT::default();
    // SAFETY: plain query on a live window.
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client);
    }
    let top_left = client_point(hwnd, 0, 0);
    let right = top_left.x + client.right;
    RECT {
        left: right - 3 * (46.0 * scale).round() as i32,
        top: top_left.y,
        right,
        bottom: top_left.y + band,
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
    // The caption buttons, in thirds: minimise, maximise (whose
    // HTMAXBUTTON opens the snap-layout flyout) and close.
    let buttons = caption_buttons(hwnd, scale, band);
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
    assert_eq!(driver.reported_window_insets(W), Some(insets));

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
    assert_eq!(driver.reported_window_insets(W), None);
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

/// W4 (wave 4b design pass): the window paints Fluent's window colour,
/// #F3F3F3 light and #202020 dark, not the classic button face.
#[test]
fn the_window_paints_fluents_window_colour_in_both_appearances() {
    let _serial = serial();
    let mut driver = super::tests::start(super::tests::window(|| {
        Column::new()
            .padding(12.0)
            .child(Text::new("Colour"))
            .into()
    }));
    for (appearance, expected) in [
        (Appearance::Light, [243, 243, 243]),
        (Appearance::Dark, [32, 32, 32]),
    ] {
        driver.set_system_appearance(Some(appearance));
        driver.pump(SETTLE);
        let capture = driver.capture(W).expect("PrintWindow capture");
        // An empty spot well away from the label.
        let (x, y) = (capture.width - 8, capture.height - 8);
        let i = ((y * capture.width + x) * 4) as usize;
        assert_eq!(
            [capture.rgba[i], capture.rgba[i + 1], capture.rgba[i + 2]],
            expected,
            "{appearance:?} window colour"
        );
    }
}

/// W4: a translucent border (a kit's hairline separator) blends with the
/// surface under it rather than drawing opaque.
#[test]
fn a_translucent_border_blends_with_the_fill_under_it() {
    let _serial = serial();
    let driver = super::tests::start(super::tests::window(|| {
        Column::new()
            .padding(12.0)
            .child(
                Surface::new()
                    .width(120.0)
                    .height(40.0)
                    .background(Rgba::rgb(255, 255, 255))
                    .border_color(Rgba::new(0, 0, 0, 41))
                    .border_width(1.0),
            )
            .into()
    }));
    let capture = driver.capture(W).expect("PrintWindow capture");
    let scale = driver.window_scale(W);
    // The surface's left border, halfway down.
    let (x, y) = ((12.0 * scale) as u32, ((12.0 + 20.0) * scale) as u32);
    let i = ((y * capture.width + x) * 4) as usize;
    let got = [capture.rgba[i], capture.rgba[i + 1], capture.rgba[i + 2]];
    // 16% black over white: 214.
    assert!(
        got.iter().all(|&c| (210..=218).contains(&c)),
        "border pixel {got:?}"
    );
}

/// The custom band draws Fluent's caption buttons itself, in a caption
/// window above content placed in the band (the test's surface runs under
/// it): the close button turns red under the pointer, and a press and release on the
/// maximise button maximises (and restores) the window. Content in the
/// band keeps its own colour (no compositor wash-out).
#[test]
fn the_caption_buttons_hover_and_act_on_release() {
    use windows::Win32::UI::WindowsAndMessaging::{
        IsZoomed, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSEMOVE,
    };
    let _serial = serial();
    let (mut driver, _) = launch(chrome_app(WindowStyle::FullSizeContent));
    let hwnd = driver.window_hwnd(W).unwrap();
    let scale = driver.window_scale(W);
    let band = (driver.window_snapshot(W).unwrap().insets.top * scale).round() as i32;
    let buttons = caption_buttons(hwnd, scale, band);
    let third = (buttons.right - buttons.left) / 3;
    let at = |i: i32| POINT {
        x: buttons.left + third * i + third / 2,
        y: (buttons.top + buttons.bottom) / 2,
    };
    let lparam = |p: POINT| LPARAM(((p.y as u16 as isize) << 16) | (p.x as u16 as isize));
    // The buttons live in the caption window, above the content in the
    // band; it answers the hit test with their codes.
    // SAFETY: plain query on a live window.
    let caption = unsafe {
        windows::Win32::UI::WindowsAndMessaging::FindWindowExW(
            Some(hwnd),
            None,
            super::chrome::CAPTION_CLASS,
            windows::core::PCWSTR::null(),
        )
    }
    .expect("a caption window");
    for (i, expected) in [HTMINBUTTON, HTMAXBUTTON, HTCLOSE].into_iter().enumerate() {
        assert_eq!(
            hit(caption, at(i as i32)),
            expected,
            "caption window button {i}"
        );
    }
    let send = |msg: u32, hit: u32, p: POINT| {
        // SAFETY: synchronous messages to a live window of this thread.
        unsafe { SendMessageW(caption, msg, Some(WPARAM(hit as usize)), Some(lparam(p))) };
    };

    // The caption window is shown over the buttons' rectangle, less the
    // restored window's top resize strip, above every widget (the test's
    // surface runs under it).
    let rect = screen_rect(caption);
    assert_eq!(
        (rect.left, rect.right, rect.bottom),
        (buttons.left, buttons.right, buttons.bottom),
        "caption window placement"
    );
    assert!(
        rect.top > buttons.top,
        "the top strip is left to the window"
    );
    // Review finding 2: one pixel below the top edge, over Close, the
    // window under the pointer is the top-level window, which resizes.
    let edge = POINT {
        x: at(2).x,
        y: screen_rect(hwnd).top + 1,
    };
    // SAFETY: plain query.
    let under = unsafe { windows::Win32::UI::WindowsAndMessaging::WindowFromPoint(edge) };
    assert_eq!(
        under, hwnd,
        "the top strip over Close belongs to the window"
    );
    assert_eq!(hit(hwnd, edge), HTTOP, "and resizes it");
    // SAFETY: plain queries on live windows.
    unsafe {
        assert!(windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(caption).as_bool());
        assert_eq!(
            windows::Win32::UI::WindowsAndMessaging::GetTopWindow(Some(hwnd)).ok(),
            Some(caption),
            "the caption window is the topmost child"
        );
    }

    send(WM_NCMOUSEMOVE, HTCLOSE, at(2));
    // What the caption window draws, printed into a memory DC: the close
    // button's red beside its glyph, the minimise button plain.
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    let printed = |x: i32, y: i32| -> [u8; 3] {
        use windows::Win32::Graphics::Gdi::*;
        // SAFETY: a memory DC and bitmap, both deleted here; the bitmap
        // is deselected first.
        unsafe {
            let screen = GetDC(None);
            let hdc = CreateCompatibleDC(Some(screen));
            let bitmap = CreateCompatibleBitmap(screen, w, h);
            let old = SelectObject(hdc, bitmap.into());
            SendMessageW(
                caption,
                windows::Win32::UI::WindowsAndMessaging::WM_PRINTCLIENT,
                Some(WPARAM(hdc.0 as usize)),
                Some(LPARAM(4)), // PRF_CLIENT
            );
            let c = GetPixel(hdc, x, y).0;
            SelectObject(hdc, old);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(hdc);
            ReleaseDC(None, screen);
            [
                (c & 0xFF) as u8,
                ((c >> 8) & 0xFF) as u8,
                ((c >> 16) & 0xFF) as u8,
            ]
        }
    };
    assert_eq!(
        printed(2 * third + 3, 3),
        [196, 43, 28],
        "hovered close button"
    );
    let plain = printed(3, h / 2 - 2);
    assert_ne!(plain, [196, 43, 28], "the minimise button stays plain");

    send(WM_NCLBUTTONDOWN, HTMAXBUTTON, at(1));
    // SAFETY: plain query.
    assert!(
        !unsafe { IsZoomed(hwnd) }.as_bool(),
        "acts on release, not press"
    );
    send(WM_NCLBUTTONUP, HTMAXBUTTON, at(1));
    // SAFETY: plain query.
    assert!(unsafe { IsZoomed(hwnd) }.as_bool(), "maximised");
    driver.pump(SETTLE);
    let band = (driver.window_snapshot(W).unwrap().insets.top * scale).round() as i32;
    let buttons = caption_buttons(hwnd, scale, band);
    let restore = POINT {
        x: buttons.left + third + third / 2,
        y: (buttons.top + buttons.bottom) / 2,
    };
    send(WM_NCLBUTTONDOWN, HTMAXBUTTON, restore);
    send(WM_NCLBUTTONUP, HTMAXBUTTON, restore);
    // SAFETY: plain query.
    assert!(!unsafe { IsZoomed(hwnd) }.as_bool(), "restored");
}

/// A menu bar takes a `FullSizeContent` window back to the standard title
/// bar; the backend says so rather than dropping the style silently.
#[test]
fn a_menu_bar_on_a_full_size_content_window_is_a_logged_refusal() {
    let _serial = serial();
    let (driver, events) = launch(native(
        App::new()
            .window(
                Window::new("Chrome", || Text::new("Body").into())
                    .style(WindowStyle::FullSizeContent)
                    .size(480.0, 320.0),
            )
            .menu_bar(|| {
                MenuBar::new().menu(Menu::new("File").item(MenuItem::role(MenuRole::Quit)))
            }),
    ));
    let refusals = driver.refusals();
    assert!(
        refusals
            .iter()
            .any(|r| r.contains("FullSizeContent") && r.contains("menu bar")),
        "{refusals:?}"
    );
    // The insets it settles on are the standard title bar's: none.
    assert_eq!(
        insets_reports(&events).last().copied().unwrap_or_default(),
        WindowInsets::default(),
        "{events:?}"
    );
}

/// A pill radius (kits send `CornerRadius(999)`) is fitted to the surface
/// as CSS does: the surface still draws, with half-height ends.
#[test]
fn a_pill_radius_draws_a_pill_not_nothing() {
    let _serial = serial();
    let driver = super::tests::start(super::tests::window(|| {
        Column::new()
            .padding(12.0)
            .child(
                Surface::new()
                    .width(120.0)
                    .height(32.0)
                    .background(Rgba::rgb(200, 30, 30))
                    .corner_radius(999.0),
            )
            .into()
    }));
    let capture = driver.capture(W).expect("PrintWindow capture");
    let scale = driver.window_scale(W);
    let px = |x: f32, y: f32| {
        let (x, y) = (((12.0 + x) * scale) as u32, ((12.0 + y) * scale) as u32);
        let i = ((y * capture.width + x) * 4) as usize;
        [capture.rgba[i], capture.rgba[i + 1], capture.rgba[i + 2]]
    };
    let red = [200, 30, 30];
    assert_eq!(px(60.0, 16.0), red, "centre");
    assert_eq!(px(60.0, 2.0), red, "top edge, mid-length");
    assert_eq!(px(3.0, 16.0), red, "left end, mid-height");
    assert_ne!(px(1.0, 1.0), red, "the rounded corner");
}
