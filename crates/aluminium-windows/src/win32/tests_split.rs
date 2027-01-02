//! Native tests of the divider of a split view, which the core makes here.

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{WidgetKind, WindowId};
use aluminium_core::{Pane, SplitView};

use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_MOUSEWHEEL};

use super::driver::Win32TestDriver;
use super::tests::{nth, screen_rect, serial, start, SETTLE};

const W: WindowId = WindowId(1);

/// The wheel over a view that touches the line turns it, at each scale. Also over the
/// three points that a press loses to the divider: the wheel goes to the scrolling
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
