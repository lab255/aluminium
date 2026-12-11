//! Images: file-backed and SF Symbol images on a layer-backed view.

use std::cell::RefCell;

use aluminium_core::protocol::{ColorValue, ImageFit, Prop};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSColor, NSColorSpace, NSImage, NSImageSymbolConfiguration, NSView};
use objc2_foundation::{ns_string, NSObjectProtocol, NSRect, NSString};

use super::color::{ns_color, resolve_color, with_appearance_of};
use super::widget::{NativeWidget, WidgetEntry};

pub(super) fn create_image(mtm: MainThreadMarker) -> NativeWidget {
    // A plain layer-backed view: `contentsGravity` covers all
    // three fit modes, whereas `NSImageView` has no aspect-fill
    // scaling.
    let view = ImageView::new(mtm);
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
    NativeWidget::Image(view)
}

/// Apply an image prop: `Source`, `Symbol`, `ImageTint`, `Fit`. Other props
/// do not apply.
pub(super) fn apply_prop(entry: &mut WidgetEntry, prop: Prop) {
    let NativeWidget::Image(view) = &entry.widget else {
        return;
    };
    match prop {
        Prop::Source(path) => {
            *view.ivars().symbol.borrow_mut() = None;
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
            *view.ivars().symbol.borrow_mut() = Some(name);
            view.update_symbol_image();
        }
        Prop::ImageTint(color) => {
            *view.ivars().tint.borrow_mut() = Some(color);
            view.update_symbol_image();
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

pub(super) struct ImageViewIvars {
    /// The SF Symbol shown, if any (a `Source` image clears it).
    symbol: RefCell<Option<String>>,
    /// The symbol's tint; `None` draws it in the secondary label colour.
    tint: RefCell<Option<ColorValue>>,
}

define_class!(
    // SAFETY: NSView has no subclassing requirements beyond calling super
    // initializers (done in `new`); `ImageView` has no `Drop` impl.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumImageView"]
    #[ivars = ImageViewIvars]
    /// The image widget's view: the image is its layer's contents.
    pub(super) struct ImageView;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for ImageView {}

    impl ImageView {
        /// A symbol image is drawn in colours resolved for one appearance
        /// (see `update_symbol_image`), so it would keep the old
        /// appearance's colours (dark grey on a dark window, say). Rebuild
        /// it for the new one.
        // SAFETY: overrides the NSView method with the same signature.
        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn view_did_change_effective_appearance(&self) {
            // SAFETY: calls the superclass implementation, which takes no
            // arguments.
            let _: () = unsafe { msg_send![super(self), viewDidChangeEffectiveAppearance] };
            self.update_symbol_image();
        }
    }
);

impl ImageView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ImageViewIvars {
            symbol: RefCell::new(None),
            tint: RefCell::new(None),
        });
        // SAFETY: `NSView`'s designated initializer, called on an allocated
        // instance with initialized ivars.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    /// Render the symbol, if one is shown, into the layer under this view's
    /// effective appearance, so its colours match the window it is in.
    fn update_symbol_image(&self) {
        let Some(name) = self.ivars().symbol.borrow().clone() else {
            return;
        };
        let tint = *self.ivars().tint.borrow();
        let Some(layer) = backing_layer(self) else {
            return;
        };
        with_appearance_of(self, || {
            let dynamic = match tint {
                Some(color) => ns_color(resolve_color(color)),
                None => NSColor::secondaryLabelColor(),
            };
            // Resolve the colour now, under this view's appearance. A
            // dynamic colour would be resolved later, when Core Animation
            // renders the layer, under whatever appearance is current then
            // (the app's, not this window's).
            let color = dynamic
                .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
                .unwrap_or(dynamic);
            let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(&name),
                None,
            )
            .and_then(|base| {
                let configuration =
                    NSImageSymbolConfiguration::configurationWithHierarchicalColor(&color);
                base.imageWithSymbolConfiguration(&configuration)
            });
            if image.is_none() {
                eprintln!("aluminium-macos: unknown SF Symbol {name:?}");
            }
            // SAFETY: `contents` accepts an `NSImage *` (or nil); set under
            // the appearance so AppKit rasterizes it with this view's
            // colours.
            let _: () = unsafe { msg_send![&*layer, setContents: image.as_deref()] };
        });
    }
}
