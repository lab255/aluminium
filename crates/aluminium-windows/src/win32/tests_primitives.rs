//! Native tests for the drawing and interaction primitives: images,
//! surfaces drawn with Direct2D, shapes, pointer events and cursors.

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Rect, WidgetKind};

use super::tests::{nth, screen_rect, serial, start};

/// A bitmap STATIC resizes itself to its bitmap unless told not to; an
/// image whose file is missing has none, and used to end up 0x0.
#[test]
fn an_image_that_fails_to_load_keeps_its_frame() {
    let _serial = serial();
    let driver = start(
        App::new().window(
            Window::new("Images", || {
                Column::new()
                    .padding(16.0)
                    .child(Image::new("does-not-exist.png").width(64.0).height(48.0))
                    .into()
            })
            .size(200.0, 120.0),
        ),
    );
    let image = nth(&driver, WidgetKind::Image, 0);
    let frame = driver
        .snapshot(image)
        .expect("the image has a control")
        .frame;
    assert_eq!(frame, Rect::new(16.0, 16.0, 64.0, 48.0));
    let rect = screen_rect(driver.hwnd(image).unwrap());
    assert!(rect.right > rect.left && rect.bottom > rect.top, "{rect:?}");
}
