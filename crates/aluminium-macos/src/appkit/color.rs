//! Colour conversion between the protocol and AppKit.

use std::cell::Cell;

use aluminium_core::protocol::{ColorValue, Rgba, SystemColor};
use block2::StackBlock;
use objc2::rc::Retained;
use objc2::{msg_send, sel};
use objc2_app_kit::{NSAppearance, NSAppearanceCustomization, NSColor, NSView};

use super::image::backing_layer;

/// The `NSColor` for a protocol colour. System colours are AppKit's own
/// dynamic colours, which follow the appearance, accent colour and contrast
/// settings of whatever draws them. Controls that take an `NSColor` resolve
/// them per draw; for a layer, which takes a static `CGColor`, see
/// [`cg_color`].
pub(super) fn ns_color(color: ColorValue) -> Retained<NSColor> {
    match color {
        ColorValue::Rgba(rgba) => srgb(rgba),
        ColorValue::System(system) => system_color(system),
        other => {
            aluminium_core::unhandled!("appkit", "ColorValue", &other);
            srgb(other.placeholder_rgba())
        }
    }
}

fn system_color(color: SystemColor) -> Retained<NSColor> {
    match color {
        SystemColor::Label => NSColor::labelColor(),
        SystemColor::SecondaryLabel => NSColor::secondaryLabelColor(),
        SystemColor::TertiaryLabel => NSColor::tertiaryLabelColor(),
        SystemColor::PlaceholderText => NSColor::placeholderTextColor(),
        SystemColor::Link => NSColor::linkColor(),
        SystemColor::Accent => NSColor::controlAccentColor(),
        SystemColor::WindowBackground => NSColor::windowBackgroundColor(),
        SystemColor::ControlBackground => NSColor::controlBackgroundColor(),
        SystemColor::Separator => NSColor::separatorColor(),
        SystemColor::SelectedContentBackground => NSColor::selectedContentBackgroundColor(),
        // Text on an accent fill and on a selected row: the same AppKit
        // colour, which follows the accent and the window's key state.
        SystemColor::TextOnAccent | SystemColor::SelectedContentText => {
            NSColor::alternateSelectedControlTextColor()
        }
        other => {
            aluminium_core::unhandled!("appkit", "SystemColor", &other);
            srgb(other.placeholder_rgba())
        }
    }
}

/// A static colour from sRGB components.
pub(super) fn srgb(Rgba { r, g, b, a }: Rgba) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(
        f64::from(r) / 255.0,
        f64::from(g) / 255.0,
        f64::from(b) / 255.0,
        f64::from(a) / 255.0,
    )
}

/// A colour property of a view's backing layer.
#[derive(Clone, Copy)]
pub(super) enum LayerColor {
    Background,
    Border,
    Shadow,
    /// A `CAShapeLayer`'s fill and stroke.
    Fill,
    Stroke,
}

/// Set a colour property of `view`'s backing layer to `color` resolved for
/// `appearance_of`'s effective appearance; `None` clears it. A layer keeps
/// the static `CGColor` it is given, so redo this when the appearance
/// changes (`viewDidChangeEffectiveAppearance`).
///
/// Pass the view whose appearance changed as `appearance_of`: while its
/// `viewDidChangeEffectiveAppearance` runs, its subviews may still report
/// the old appearance.
pub(super) fn set_layer_color(
    view: &NSView,
    appearance_of: &NSView,
    property: LayerColor,
    color: Option<&NSColor>,
) {
    let Some(layer) = backing_layer(view) else {
        return;
    };
    with_appearance_of(appearance_of, || {
        let cg = color.map(|color| color.CGColor());
        // SAFETY: each CALayer property takes a `CGColorRef` (or NULL).
        unsafe {
            match property {
                LayerColor::Background => {
                    let _: () = msg_send![&*layer, setBackgroundColor: cg.as_deref()];
                }
                LayerColor::Border => {
                    let _: () = msg_send![&*layer, setBorderColor: cg.as_deref()];
                }
                LayerColor::Shadow => {
                    let _: () = msg_send![&*layer, setShadowColor: cg.as_deref()];
                }
                // SAFETY (also): only sent to a view backed by a
                // `CAShapeLayer`, which has these properties.
                LayerColor::Fill => {
                    let _: () = msg_send![&*layer, setFillColor: cg.as_deref()];
                }
                LayerColor::Stroke => {
                    let _: () = msg_send![&*layer, setStrokeColor: cg.as_deref()];
                }
            }
        }
    });
}

/// Run `f` with `view`'s effective appearance as the current drawing
/// appearance, so dynamic colours and symbol images resolve to what the
/// view will draw (its window may be dark while the app is light).
pub(super) fn with_appearance_of<R>(view: &NSView, f: impl FnOnce() -> R) -> R {
    with_appearance(&view.effectiveAppearance(), f)
}

/// Run `f` with `appearance` as the current drawing appearance.
pub(super) fn with_appearance<R>(appearance: &NSAppearance, f: impl FnOnce() -> R) -> R {
    let f = Cell::new(Some(f));
    let result = Cell::new(None);
    let run = || {
        if let Some(f) = f.take() {
            result.set(Some(f()));
        }
    };
    if super::availability::responds(appearance, sel!(performAsCurrentDrawingAppearance:)) {
        appearance.performAsCurrentDrawingAppearance(&StackBlock::new(run));
    } else {
        // Before macOS 11, the current appearance is a settable global.
        #[allow(deprecated)]
        {
            let previous = NSAppearance::currentAppearance();
            // SAFETY: restored right after `run`, on the main thread.
            unsafe { NSAppearance::setCurrentAppearance(Some(appearance)) };
            run();
            // SAFETY: as above.
            unsafe { NSAppearance::setCurrentAppearance(previous.as_deref()) };
        }
    }
    result
        .into_inner()
        .expect("the appearance block runs synchronously")
}
