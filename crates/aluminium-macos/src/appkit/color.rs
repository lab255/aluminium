//! Colour conversion between the protocol and AppKit.

use aluminium_core::protocol::{ColorValue, Rgba};
use objc2::rc::Retained;
use objc2_app_kit::NSColor;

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
