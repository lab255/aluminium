//! Colour conversion between the protocol and AppKit.

use std::cell::Cell;

use aluminium_core::protocol::{ColorValue, Rgba};
use block2::StackBlock;
use objc2::rc::Retained;
use objc2::sel;
use objc2_app_kit::{NSAppearance, NSAppearanceCustomization, NSColor, NSView};
use objc2_foundation::NSObjectProtocol;

/// Resolve a protocol colour to sRGB.
///
/// PLACEHOLDER (WS-4): `ColorValue::System` goes through the core's static
/// light-appearance table. Replace it with the dynamic `NSColor`s
/// (`labelColor`, `controlAccentColor`, ...) so system colours follow
/// appearance, accent and contrast changes.
pub(super) fn resolve_color(color: ColorValue) -> Rgba {
    match color {
        ColorValue::Rgba(rgba) => rgba,
        ColorValue::System(system) => system.placeholder_rgba(),
        other => {
            aluminium_core::unhandled!("appkit", "ColorValue", &other);
            other.placeholder_rgba()
        }
    }
}

pub(super) fn ns_color(Rgba { r, g, b, a }: Rgba) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(
        f64::from(r) / 255.0,
        f64::from(g) / 255.0,
        f64::from(b) / 255.0,
        f64::from(a) / 255.0,
    )
}

/// Run `f` with `view`'s effective appearance as the current drawing
/// appearance, so dynamic colours and symbol images resolve to what the
/// view will draw (its window may be dark while the app is light).
pub(super) fn with_appearance_of<R>(view: &NSView, f: impl FnOnce() -> R) -> R {
    let appearance = view.effectiveAppearance();
    let f = Cell::new(Some(f));
    let result = Cell::new(None);
    let run = || {
        if let Some(f) = f.take() {
            result.set(Some(f()));
        }
    };
    if appearance.respondsToSelector(sel!(performAsCurrentDrawingAppearance:)) {
        appearance.performAsCurrentDrawingAppearance(&StackBlock::new(run));
    } else {
        // Before macOS 11, the current appearance is a settable global.
        #[allow(deprecated)]
        {
            let previous = NSAppearance::currentAppearance();
            // SAFETY: restored right after `run`, on the main thread.
            unsafe { NSAppearance::setCurrentAppearance(Some(&appearance)) };
            run();
            // SAFETY: as above.
            unsafe { NSAppearance::setCurrentAppearance(previous.as_deref()) };
        }
    }
    result
        .into_inner()
        .expect("the appearance block runs synchronously")
}
