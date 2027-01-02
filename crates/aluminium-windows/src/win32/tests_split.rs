//! Native tests of the divider of a split view, which the core makes here.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{WidgetKind, WindowId};
use aluminium_core::{Pane, SplitView};

use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, SetCursorPos, WindowFromPoint, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL,
};

use super::driver::Win32TestDriver;
use super::tests::{nth, screen_rect, serial, start, SETTLE};

const W: WindowId = WindowId(1);

/// The wheel over a view that touches the line turns it, at each scale. Also over the
/// two points that a press loses to the divider: the wheel goes to the scrolling
/// view under it, and a divider is none.
#[test]
fn the_wheel_beside_a_divider_is_the_scroll_bars() {
    let _serial = serial();
    for scale in [1.0, 1.5] {
        let mut driver = start(
            App::new().window(
                Window::new("Split", || {
                    let rows = (0..60).map(|n| Text::new(format!("row {n}")));
                    let rows = rows.fold(Column::new(), |column, row| column.child(row));
                    SplitView::new()
                        .pane(Pane::new(Scroll::new(rows)).size(200.0))
                        .pane(Pane::new(Text::new("content")))
                        .into()
                })
                .size(600.0, 300.0),
            ),
        );
        driver.simulate_scale(W, scale).unwrap();
        driver.pump(SETTLE);
        let row = nth(&driver, WidgetKind::Label, 0);
        let top = |driver: &Win32TestDriver| screen_rect(driver.hwnd(row).unwrap()).top;
        for (x, turns) in [(202.0, false), (198.5, true), (195.0, true), (100.0, true)] {
            let before = top(&driver);
            let window = driver.window_hwnd(W).unwrap();
            let mut at = POINT {
                x: (x * scale) as i32,
                y: (150.0 * scale) as i32,
            };
            // SAFETY: a live window of this thread; the point is valid for writes.
            unsafe {
                assert!(ClientToScreen(window, &mut at).as_bool());
                let at = LPARAM((at.y as isize) << 16 | (at.x as isize & 0xFFFF));
                let down = WPARAM((-120i16 as u16 as usize) << 16);
                SendMessageW(window, WM_MOUSEWHEEL, Some(down), Some(at));
            }
            driver.pump(SETTLE);
            assert_eq!(top(&driver) < before, turns, "at {x}, scale {scale}");
        }
    }
}

/// The scroll indicator of a list that touches the line is whole at each scale, thin
/// and wide: the divider's surface, which shows a print of what it covers, lies beside
/// it. Each of its pixels is drawn and takes the pointer, and its last one drags it.
#[test]
fn a_divider_covers_nothing_of_a_scroll_indicator() {
    let _serial = serial();
    for scale in [1.0, 1.25, 1.5, 2.0] {
        // Where the line falls between pixels too.
        for size in [200.0, 201.0, 202.0, 203.0] {
            let count = signal(3);
            let mut driver = start(
                App::new().window(
                    Window::new("Split", move || {
                        let rows = Dyn::new(move || {
                            let rows = (0..count.get()).map(|n| Text::new(format!("row {n}")));
                            let rows = rows.fold(Column::new(), |column, row| column.child(row));
                            rows.into()
                        });
                        let more = Button::new("more").on_click(move || count.set(25));
                        // In a surface of its own, which leaves out what the divider's
                        // covers.
                        let list = Surface::new().child(Scroll::new(rows).height(280.0));
                        SplitView::new()
                            .pane(Pane::new(list).size(size))
                            .pane(Pane::new(more))
                            .test_id("split")
                            .into()
                    })
                    .size(600.0, 300.0),
                ),
            );
            driver.simulate_scale(W, scale).unwrap();
            driver.pump(SETTLE);
            let what = format!("scale {scale}, size {size}");
            // It is there from now on.
            let more = nth(&driver, WidgetKind::Button, 0);
            driver.perform(more, NativeAction::Click);
            driver.pump(SETTLE);
            let scroll = nth(&driver, WidgetKind::Scroll, 0);
            let bar = driver.session().shared.state.borrow().widgets[&scroll.0].indicator;
            let whole = |driver: &mut Win32TestDriver, wide: bool| {
                driver.pump(SETTLE);
                let pixel = pixels(driver);
                let r = screen_rect(bar);
                let y = r.bottom - (r.bottom - r.top) / 4;
                let points = if wide { 6.0 } else { 3.0 };
                let width = (points * scale).round() as i32;
                assert_eq!(r.right - r.left, width, "{what}, wide: {wide}");
                let beside = pixel(r.left - 4, y);
                for x in r.left..r.right {
                    assert_ne!(pixel(x, y), beside, "{what}, wide: {wide}: {x} of {r:?}");
                    // SAFETY: a plain query.
                    let under = unsafe { WindowFromPoint(POINT { x, y }) };
                    assert!(under == bar, "{what}, wide: {wide}: {x} of {r:?}");
                }
                (r.right - 1, y)
            };
            let (x, y) = whole(&mut driver, false);
            let mouse = |message: u32, y: i32| {
                // SAFETY: the pointer, and a message to a live window of this thread,
                // which reads where the pointer is.
                unsafe {
                    SetCursorPos(x, y).unwrap();
                    SendMessageW(bar, message, Some(WPARAM(0)), Some(LPARAM(0)));
                }
            };
            let row = nth(&driver, WidgetKind::Label, 0);
            let top = |driver: &Win32TestDriver| screen_rect(driver.hwnd(row).unwrap()).top;
            let before = top(&driver);
            // It is wide for as long as it is held.
            mouse(WM_LBUTTONDOWN, y);
            whole(&mut driver, true);
            mouse(WM_MOUSEMOVE, y + 40);
            mouse(WM_LBUTTONUP, y + 40);
            driver.pump(SETTLE);
            assert!(top(&driver) < before, "{what}: it is dragged");
        }
    }
}

/// The ring of a divider is whole between panes that paint up to the line, and where
/// one or both of them are collapsed: both of its sides are there.
#[test]
fn nothing_of_a_pane_covers_a_dividers_ring() {
    let _serial = serial();
    // Which panes are collapsed, and whose divider has the focus.
    let cases = [
        ([false, false], 0),
        ([true, false], 0),
        ([false, true], 0),
        ([false, true], 1),
        ([true, true], 0),
        ([true, true], 1),
    ];
    for scale in [1.0, 1.5, 2.0] {
        for (collapsed, focus) in cases {
            let what = format!("scale {scale}, collapsed {collapsed:?}, divider {focus}");
            let mut driver = start(
                App::new().window(
                    Window::new("Split", move || {
                        let fill = || {
                            Surface::new()
                                .grow()
                                .background(Rgba::rgb(120, 170, 220))
                                .on_click(|| ())
                        };
                        let pane = |n: usize| {
                            let pane = Pane::new(fill()).size(120.0).limits(80.0, 200.0);
                            match collapsed[n] {
                                true => pane.collapsible().collapsed(),
                                false => pane.collapsible(),
                            }
                        };
                        SplitView::new()
                            .pane(pane(0))
                            .pane(pane(1))
                            .pane(Pane::new(fill()))
                            .test_id("split")
                            .into()
                    })
                    .size(400.0, 120.0),
                ),
            );
            driver.simulate_scale(W, scale).unwrap();
            driver.pump(SETTLE);
            let divider = {
                let st = driver.session().shared.state.borrow();
                let id = format!("split-divider-{focus}");
                let mut all = driver.widgets().into_iter();
                let all = all.find(|w| {
                    let w = &st.widgets[&w.0];
                    !w.hidden && w.a11y.identifier == id
                });
                all.unwrap_or_else(|| panic!("{what}: no divider"))
            };
            driver.perform(divider, NativeAction::Focus);
            super::tests_primitives::focus_cues(&mut driver, true);
            driver.pump(SETTLE);
            assert_eq!(driver.focused(), Some(divider), "{what}");
            let r = screen_rect(driver.hwnd(divider).unwrap());
            let (pixel, y) = (pixels(&mut driver), (r.top + r.bottom) / 2);
            // The outer point of each side: the rest may be smoothed.
            let band = scale as i32;
            for x in (r.left..r.left + band).chain(r.right - band..r.right) {
                // Nearly black or white, and some of what it lies on.
                let [red, ..] = pixel(x, y);
                assert!(red.abs_diff(120) > 60, "{what}: {red} at {x} of {r:?}");
            }
        }
    }
}

/// What the window shows, by the pixel on the screen.
fn pixels(driver: &mut Win32TestDriver) -> impl Fn(i32, i32) -> [u8; 4] {
    let shot = driver.capture(W).unwrap();
    let mut origin = POINT::default();
    // SAFETY: a live window of this thread; the point is valid for writes.
    let _ = unsafe { ClientToScreen(driver.window_hwnd(W).unwrap(), &mut origin) };
    move |x, y| {
        let at = (y - origin.y) as usize * shot.width as usize + (x - origin.x) as usize;
        shot.rgba[at * 4..at * 4 + 4].try_into().unwrap()
    }
}

/// Each move of the pointer moves the divider, also two of the same length one after the
/// other: the surface went with the first, and has the second at the same place in it.
#[test]
fn a_divider_follows_each_move_of_the_same_length() {
    let _serial = serial();
    let mut driver = start(
        App::new().window(
            Window::new("Split", || {
                SplitView::new()
                    .pane(Pane::new(Text::new("list")).size(200.0))
                    .pane(Pane::new(Text::new("content")))
                    .test_id("split")
                    .into()
            })
            .size(600.0, 300.0),
        ),
    );
    driver.simulate_scale(W, 1.0).unwrap();
    driver.pump(SETTLE);
    let divider = nth(&driver, WidgetKind::Surface, 0);
    let divider = driver.hwnd(divider).unwrap();
    let begin = screen_rect(divider);
    let (x, y) = (begin.left + 3, (begin.top + begin.bottom) / 2);
    // With nothing pumped between them, as Windows sends a move of its own once a window
    // under the pointer has moved.
    let mouse = |message: u32, x: i32| {
        let r = screen_rect(divider);
        let at = LPARAM(((y - r.top) as isize) << 16 | ((x - r.left) as isize & 0xFFFF));
        // SAFETY: the pointer, and a message to a live window of this thread.
        unsafe {
            SetCursorPos(x, y).unwrap();
            SendMessageW(divider, message, Some(WPARAM(1)), Some(at));
        }
    };
    mouse(WM_LBUTTONDOWN, x);
    for by in [10, 20, 30, 40, 50, 60] {
        mouse(WM_MOUSEMOVE, x + by);
        assert_eq!(screen_rect(divider).left - begin.left, by);
    }
    mouse(WM_LBUTTONUP, x + 60);
    driver.pump(SETTLE);
    assert_eq!(screen_rect(divider).left - begin.left, 60);
}
