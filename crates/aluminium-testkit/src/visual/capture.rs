//! Which path produces a capture's pixels (`DESIGN_SYSTEM.md` §9.2).
//!
//! On AppKit and Win32 the backend's own [`BackendTestDriver::capture`]
//! comes first. Only when it returns `None` (the backend cannot read pixels
//! back yet) does the test kit render the window in process itself:
//! AppKit's `cacheDisplayInRect:`, Win32's `PrintWindow`. On GTK it always
//! does, through a widget paintable of the window: the backend's capture is
//! what the app drew, without the window's background and without the alert
//! libadwaita draws over it. The image records which one it was ([`Image::source`]),
//! and the report shows it beside the capture and the baseline.
//!
//! The native drivers call [`driver_first`] from inside their caret
//! hiding (GTK's renders from inside its own), so whichever path renders, the caret is hidden and no state
//! changes.

use super::Image;
use aluminium_core::inspect::{BackendTestDriver, WindowCapture};
use aluminium_core::WindowId;

/// [`Image::source`] for pixels from the backend's driver.
pub const DRIVER: &str = "driver: BackendTestDriver::capture";

/// [`Image::source`] for pixels the test kit rendered itself, `how` naming
/// the platform call (`"PrintWindow"`).
pub fn in_process(how: &str) -> String {
    format!("test kit: {how}")
}

/// The image of a driver's [`WindowCapture`], at `scale` device pixels per
/// point (the capture is in device pixels; the driver does not say its
/// scale, the window does).
pub fn from_driver(capture: WindowCapture, scale: f32) -> Image {
    Image {
        width: capture.width,
        height: capture.height,
        scale,
        pixels: capture.rgba,
        source: Some(DRIVER.to_string()),
    }
}

/// `driver`'s capture of `window` if it has one; otherwise `fallback`,
/// the test kit's own in-process rendering, named `how`
/// ([`in_process`]). The fallback is not called when the driver
/// captures. Either way the image records its source.
pub fn driver_first<D: BackendTestDriver + ?Sized>(
    driver: &D,
    window: WindowId,
    scale: f32,
    how: &str,
    fallback: impl FnOnce() -> Result<Image, String>,
) -> Result<Image, String> {
    choose(driver.capture(window), scale, how, fallback)
}

/// [`driver_first`] on a capture already asked for.
pub fn choose(
    from_backend: Option<WindowCapture>,
    scale: f32,
    how: &str,
    fallback: impl FnOnce() -> Result<Image, String>,
) -> Result<Image, String> {
    match from_backend {
        Some(capture) => Ok(from_driver(capture, scale)),
        None => fallback()
            .map(|mut image| {
                image.source = Some(in_process(how));
                image
            })
            .map_err(|why| {
                format!("the driver cannot capture, and the test kit's {how} failed: {why}")
            }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aluminium_core::inspect::{NativeAction, WidgetSnapshot};
    use aluminium_core::WidgetId;
    use std::cell::Cell;
    use std::time::Duration;

    /// A driver whose capture is whatever the test says.
    struct Fake(Option<WindowCapture>);

    impl BackendTestDriver for Fake {
        fn pump(&mut self, _: Duration) {}
        fn snapshot(&self, _: WidgetId) -> Option<WidgetSnapshot> {
            None
        }
        fn perform(&mut self, _: WidgetId, _: NativeAction) {}
        fn capture(&self, _: WindowId) -> Option<WindowCapture> {
            self.0.clone()
        }
    }

    fn red() -> WindowCapture {
        WindowCapture::new(2, 1, vec![255, 0, 0, 255, 255, 0, 0, 255])
    }

    #[test]
    fn the_drivers_capture_is_preferred() {
        let called = Cell::new(false);
        let image = driver_first(&Fake(Some(red())), WindowId(1), 2.0, "PrintWindow", || {
            called.set(true);
            Ok(Image::filled(2, 1, [0, 0, 255, 255]))
        })
        .unwrap();
        assert!(!called.get(), "the fallback ran though the driver captured");
        assert_eq!(image.pixel(0, 0), [255, 0, 0, 255]);
        assert_eq!((image.width, image.height, image.scale), (2, 1, 2.0));
        assert_eq!(image.source.as_deref(), Some(DRIVER));
    }

    #[test]
    fn the_test_kit_renders_when_the_driver_cannot() {
        let image = driver_first(&Fake(None), WindowId(1), 1.0, "PrintWindow", || {
            Ok(Image::filled(2, 1, [0, 0, 255, 255]))
        })
        .unwrap();
        assert_eq!(image.pixel(0, 0), [0, 0, 255, 255]);
        assert_eq!(image.source.as_deref(), Some("test kit: PrintWindow"));
        // A failing fallback says both paths were tried.
        let why = driver_first(&Fake(None), WindowId(1), 1.0, "PrintWindow", || {
            Err("PrintWindow failed".into())
        })
        .unwrap_err();
        assert!(why.contains("driver cannot capture") && why.contains("PrintWindow failed"));
    }

    /// The default `BackendTestDriver::capture` (a backend that has not
    /// implemented it) falls back too.
    #[test]
    fn a_driver_without_capture_falls_back() {
        struct Plain;
        impl BackendTestDriver for Plain {
            fn pump(&mut self, _: Duration) {}
            fn snapshot(&self, _: WidgetId) -> Option<WidgetSnapshot> {
                None
            }
            fn perform(&mut self, _: WidgetId, _: NativeAction) {}
        }
        let image = driver_first(&Plain, WindowId(1), 1.0, "GtkWidgetPaintable", || {
            Ok(Image::filled(1, 1, [0, 0, 0, 255]))
        })
        .unwrap();
        assert_eq!(
            image.source.as_deref(),
            Some("test kit: GtkWidgetPaintable")
        );
    }
}
