//! Images: file-backed and SF Symbol images on a layer-backed view.

use aluminium_core::protocol::{ImageFit, Prop, Rgba};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, AnyThread, MainThreadMarker};
use objc2_app_kit::{NSColor, NSImage, NSImageSymbolConfiguration, NSView};
use objc2_foundation::{ns_string, NSString};

use super::color::resolve_color;
use super::widget::{NativeWidget, WidgetEntry};

pub(super) fn create_image(mtm: MainThreadMarker) -> NativeWidget {
    // A plain layer-backed view: `contentsGravity` covers all
    // three fit modes, whereas `NSImageView` has no aspect-fill
    // scaling.
    let view = NSView::new(mtm);
    view.setWantsLayer(true);
    if let Some(layer) = backing_layer(&view) {
        // Cover must crop to the frame; Contain and Stretch
        // never overflow, so clipping unconditionally is safe.
        // SAFETY: `masksToBounds` is a BOOL property.
        let _: () = unsafe { msg_send![&*layer, setMasksToBounds: true] };
        // The layer default is `resize` (stretch); the contract
        // default is Contain, applied here in case no `Fit`
        // prop ever arrives.
        if let Some(gravity) = gravity_for(ImageFit::Contain) {
            // SAFETY: `contentsGravity` is a copied NSString property.
            let _: () = unsafe { msg_send![&*layer, setContentsGravity: gravity] };
        }
    }
    NativeWidget::Image {
        view,
        symbol: None,
        tint: None,
    }
}

/// Apply an image prop: `Source`, `Symbol`, `ImageTint`, `Fit`. Other props
/// do not apply.
pub(super) fn apply_prop(entry: &mut WidgetEntry, prop: Prop) {
    let NativeWidget::Image { view, symbol, tint } = &mut entry.widget else {
        return;
    };
    match prop {
        Prop::Source(path) => {
            *symbol = None;
            let image =
                NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(&path));
            if image.is_none() {
                // Contract: a path that fails to load renders empty;
                // log and move on, never panic.
                eprintln!("aluminium-macos: could not load image {path:?}");
            }
            if let Some(layer) = backing_layer(view) {
                // SAFETY: `contents` accepts an `NSImage *` (or nil) on
                // macOS; AppKit picks the best representation for the
                // backing store's scale.
                let _: () = unsafe { msg_send![&*layer, setContents: image.as_deref()] };
            }
        }
        Prop::Symbol(name) => {
            *symbol = Some(name);
            update_symbol_image(view, symbol.as_deref(), *tint);
        }
        Prop::ImageTint(color) => {
            *tint = Some(resolve_color(color));
            update_symbol_image(view, symbol.as_deref(), *tint);
        }
        Prop::Fit(fit) => {
            // An unknown fit keeps the current gravity.
            if let (Some(layer), Some(gravity)) = (backing_layer(view), gravity_for(fit)) {
                // SAFETY: `contentsGravity` is a copied NSString property.
                let _: () = unsafe { msg_send![&*layer, setContentsGravity: gravity] };
            }
        }
        _ => {}
    }
}

/// The Core Animation layer backing a layer-backed view, as an opaque
/// object. The typed `CALayer` API sits behind an `objc2-quartz-core`
/// dependency this crate doesn't take; the widgets need only a few layer
/// properties, so they go through `msg_send!` instead.
pub(super) fn backing_layer(view: &NSView) -> Option<Retained<AnyObject>> {
    // SAFETY: `-[NSView layer]` takes no arguments and returns `CALayer *`
    // or nil.
    unsafe { msg_send![view, layer] }
}

fn update_symbol_image(view: &NSView, name: Option<&str>, tint: Option<Rgba>) {
    let image = name.and_then(|name| {
        let base = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(name),
            None,
        );
        let base = base?;
        let color = match tint {
            Some(Rgba { r, g, b, a }) => NSColor::colorWithSRGBRed_green_blue_alpha(
                f64::from(r) / 255.0,
                f64::from(g) / 255.0,
                f64::from(b) / 255.0,
                f64::from(a) / 255.0,
            ),
            None => NSColor::secondaryLabelColor(),
        };
        let configuration = NSImageSymbolConfiguration::configurationWithHierarchicalColor(&color);
        base.imageWithSymbolConfiguration(&configuration)
    });
    if image.is_none() && name.is_some() {
        eprintln!(
            "aluminium-macos: unknown SF Symbol {:?}",
            name.unwrap_or_default()
        );
    }
    if let Some(layer) = backing_layer(view) {
        let _: () = unsafe { msg_send![&*layer, setContents: image.as_deref()] };
    }
}

/// The `kCAGravity*` constant for a fit mode, spelled by its documented
/// string value so no QuartzCore linkage is needed. `None` for a fit this
/// backend does not know; the caller then leaves the current gravity alone.
fn gravity_for(fit: ImageFit) -> Option<&'static NSString> {
    match fit {
        ImageFit::Contain => Some(ns_string!("resizeAspect")),
        ImageFit::Cover => Some(ns_string!("resizeAspectFill")),
        ImageFit::Stretch => Some(ns_string!("resize")),
        other => {
            aluminium_core::unhandled!("appkit", "ImageFit", &other);
            None
        }
    }
}
